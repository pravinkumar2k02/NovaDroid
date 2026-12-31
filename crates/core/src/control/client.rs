//! Client for the engine's local gRPC control interface. The connection is bound to loopback and
//! authenticated with the per-launch token the engine generates.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::{Notify, mpsc};
use tokio_stream::wrappers::ReceiverStream;
use tokio_util::sync::{CancellationToken, DropGuard};
use tonic::metadata::{Ascii, MetadataValue};
use tonic::transport::{Channel, Endpoint};
use tonic::{Request, Status};

use crate::proto::emulator_controller_client::EmulatorControllerClient;
use crate::proto::{
    ClipData, ImageFormat, InputEvent, KeyboardEvent, ParameterValue, PhysicalModelValue, Touch, TouchEvent,
    image_format, input_event, keyboard_event, physical_model_value,
};
use crate::{Error, Result, log};

const INPUT_QUEUE: usize = 512;
const MAX_MESSAGE: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TouchPoint {
    pub id: i32,
    pub x: i32,
    pub y: i32,
    pub down: bool,
}

/// Input waiting to be sent. When the engine falls behind, the oldest entries are dropped.
#[derive(Default)]
struct InputQueue {
    events: Mutex<VecDeque<InputEvent>>,
    added: Notify,
}

impl InputQueue {
    fn push(&self, event: InputEvent) {
        let mut events = self.events.lock().unwrap_or_else(PoisonError::into_inner);
        if events.len() >= INPUT_QUEUE {
            events.pop_front();
        }
        events.push_back(event);
        drop(events);
        self.added.notify_one();
    }

    async fn pop(&self) -> InputEvent {
        loop {
            if let Some(event) = self.events.lock().unwrap_or_else(PoisonError::into_inner).pop_front() {
                return event;
            }
            self.added.notified().await;
        }
    }
}

pub struct EmulatorControl {
    client: EmulatorControllerClient<Channel>,
    authorization: Option<MetadataValue<Ascii>>,
    input: Arc<InputQueue>,
    lifetime: CancellationToken,
    _stop: DropGuard,
}

impl EmulatorControl {
    /// Must be called inside the async runtime. The connection is made when first used.
    pub fn new(port: u16, token: &str) -> Result<Self> {
        let channel = Endpoint::from_shared(format!("http://127.0.0.1:{port}"))
            .map_err(|e| Error::Other(e.to_string()))?
            .connect_lazy();
        let client = EmulatorControllerClient::new(channel).max_decoding_message_size(MAX_MESSAGE);
        let authorization = if token.is_empty() { None } else { format!("Bearer {token}").parse().ok() };
        let lifetime = CancellationToken::new();
        let input = Arc::new(InputQueue::default());

        tokio::spawn(pump_input(client.clone(), authorization.clone(), input.clone(), lifetime.clone()));
        Ok(Self { client, authorization, input, _stop: lifetime.clone().drop_guard(), lifetime })
    }

    pub(crate) fn client(&self) -> EmulatorControllerClient<Channel> {
        self.client.clone()
    }

    /// Cancelled once the connection has been given up.
    pub(crate) fn closed(&self) -> &CancellationToken {
        &self.lifetime
    }

    /// Ends the input and clipboard streams, even while others still hold this value.
    pub fn close(&self) {
        self.lifetime.cancel();
    }

    pub(crate) fn request<T>(&self, message: T, timeout: Option<Duration>) -> Request<T> {
        request(&self.authorization, message, timeout)
    }

    pub async fn is_booted(&self) -> std::result::Result<bool, Status> {
        let request = self.request((), Some(Duration::from_secs(5)));
        Ok(self.client().get_status(request).await?.into_inner().booted)
    }

    // ---- Input: one ordered stream, so touches arrive in the order they happened ----

    pub fn touch(&self, points: &[TouchPoint]) {
        let touches = points
            .iter()
            .map(|point| Touch {
                x: point.x,
                y: point.y,
                identifier: point.id,
                pressure: if point.down { 1024 } else { 0 },
                touch_major: if point.down { 12 } else { 0 },
                touch_minor: if point.down { 12 } else { 0 },
                ..Default::default()
            })
            .collect();
        self.send(input_event::Type::TouchEvent(TouchEvent { touches, ..Default::default() }));
    }

    /// Sends a W3C UI key value such as "Enter", "ArrowUp", "GoBack" or "a".
    pub fn key(&self, key: &str, down: bool) {
        let kind = if down { keyboard_event::KeyEventType::Keydown } else { keyboard_event::KeyEventType::Keyup };
        self.keyboard(KeyboardEvent { key: key.into(), event_type: kind.into(), ..Default::default() });
    }

    pub fn key_press(&self, key: &str) {
        let kind = keyboard_event::KeyEventType::Keypress;
        self.keyboard(KeyboardEvent { key: key.into(), event_type: kind.into(), ..Default::default() });
    }

    pub fn text(&self, text: &str) {
        let kind = keyboard_event::KeyEventType::Keypress;
        self.keyboard(KeyboardEvent { text: text.into(), event_type: kind.into(), ..Default::default() });
    }

    fn keyboard(&self, event: KeyboardEvent) {
        self.send(input_event::Type::KeyEvent(event));
    }

    fn send(&self, event: input_event::Type) {
        if !self.lifetime.is_cancelled() {
            self.input.push(InputEvent { r#type: Some(event) });
        }
    }

    // ---- Clipboard, rotation, screenshots ----

    pub async fn set_clipboard(&self, text: &str) -> Result<()> {
        let request = self.request(ClipData { text: text.into() }, Some(Duration::from_secs(10)));
        self.client().set_clipboard(request).await?;
        Ok(())
    }

    pub async fn get_clipboard(&self) -> Result<String> {
        let request = self.request((), Some(Duration::from_secs(10)));
        Ok(self.client().get_clipboard(request).await?.into_inner().text)
    }

    /// Calls `changed` with the Android clipboard every time it changes, until cancelled or disconnected.
    pub async fn watch_clipboard(&self, ct: &CancellationToken, mut changed: impl FnMut(String)) -> Result<()> {
        let watch = async {
            let mut stream = self.client().stream_clipboard(self.request((), None)).await?.into_inner();
            while let Some(clip) = stream.message().await? {
                changed(clip.text);
            }
            Ok(())
        };
        tokio::select! {
            _ = ct.cancelled() => Err(Error::Cancelled),
            _ = self.lifetime.cancelled() => Err(Error::Cancelled),
            result = watch => result,
        }
    }

    /// Turns the virtual device to a quarter-turn position: 0 is portrait, 1 landscape.
    pub async fn set_rotation(&self, quarter_turns: i32) -> Result<()> {
        let degrees = match quarter_turns % 4 {
            1 => 90.0,
            2 => 180.0,
            3 => -90.0,
            _ => 0.0,
        };
        let value = PhysicalModelValue {
            target: physical_model_value::PhysicalType::Rotation.into(),
            value: Some(ParameterValue { data: vec![0.0, 0.0, degrees] }),
            ..Default::default()
        };
        let request = self.request(value, Some(Duration::from_secs(10)));
        self.client().set_physical_model(request).await?;
        Ok(())
    }

    pub async fn screenshot_png(&self) -> Result<Vec<u8>> {
        let format = ImageFormat { format: image_format::ImgFormat::Png.into(), ..Default::default() };
        let request = self.request(format, Some(Duration::from_secs(30)));
        Ok(self.client().get_screenshot(request).await?.into_inner().image)
    }
}

fn request<T>(authorization: &Option<MetadataValue<Ascii>>, message: T, timeout: Option<Duration>) -> Request<T> {
    let mut request = Request::new(message);
    if let Some(value) = authorization {
        request.metadata_mut().insert("authorization", value.clone());
    }
    if let Some(timeout) = timeout {
        request.set_timeout(timeout);
    }
    request
}

async fn pump_input(
    mut client: EmulatorControllerClient<Channel>,
    authorization: Option<MetadataValue<Ascii>>,
    input: Arc<InputQueue>,
    lifetime: CancellationToken,
) {
    while !lifetime.is_cancelled() {
        let (sender, receiver) = mpsc::channel(1);
        let call = client.stream_input_event(request(&authorization, ReceiverStream::new(receiver), None));
        let feed = async {
            loop {
                let event = input.pop().await;
                if sender.send(event).await.is_err() {
                    break;
                }
            }
        };
        let interrupted = tokio::select! {
            _ = lifetime.cancelled() => return,
            result = call => result.err().map_or_else(|| "the engine closed it".to_string(), |s| s.message().to_string()),
            _ = feed => "the connection closed".to_string(),
        };
        if lifetime.is_cancelled() {
            return;
        }
        log::warn("input", format!("Input stream was interrupted: {interrupted}"));
        tokio::select! {
            _ = lifetime.cancelled() => return,
            _ = tokio::time::sleep(Duration::from_millis(500)) => {}
        }
    }
}
