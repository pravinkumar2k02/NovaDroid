//! Receives the Android screen. The map file must be inside the engine's TEMP folder. The engine
//! writes pixels straight into a memory-mapped file and sends only a notification over gRPC, which
//! avoids serialising every frame.

use std::os::windows::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::EmulatorControl;
use crate::proto::{ImageFormat, ImageTransport, image_format, image_transport};
use crate::{Result, log};

/// One display frame. Pixels are RGBA, top row first, and only valid during the callback.
pub struct FrameInfo<'a> {
    pub pixels: &'a [u8],
    pub width: u32,
    pub height: u32,
    pub rotation: i32,
    pub sequence: u32,
}

#[derive(Default)]
struct Counters {
    frames: AtomicI64,
    last_error: Mutex<Option<String>>,
}

pub struct FrameStream {
    control: Arc<EmulatorControl>,
    map_file: PathBuf,
    lifetime: CancellationToken,
    task: Option<JoinHandle<()>>,
    counters: Arc<Counters>,
}

impl FrameStream {
    pub fn new(control: Arc<EmulatorControl>, map_file: PathBuf) -> Self {
        Self { control, map_file, lifetime: CancellationToken::new(), task: None, counters: Arc::default() }
    }

    /// Frames delivered since the stream started; the screen only produces frames when it changes.
    pub fn frames_received(&self) -> i64 {
        self.counters.frames.load(Ordering::SeqCst)
    }

    pub fn last_error(&self) -> Option<String> {
        self.counters.last_error.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Must be called inside the async runtime.
    pub fn start(&mut self, width: i32, height: i32, on_frame: impl FnMut(FrameInfo) + Send + 'static) {
        let (control, map_file) = (self.control.clone(), self.map_file.clone());
        let (lifetime, counters) = (self.lifetime.clone(), self.counters.clone());
        self.task = Some(tokio::spawn(async move {
            // Sized for either orientation.
            let longest = i64::from(width.max(height));
            let capacity = (i64::from(width) * i64::from(height) * 4).max(4 * longest * i64::from(width.min(height)));
            let outcome = run(&control, &map_file, capacity.max(4) as u64, on_frame, &counters, &lifetime).await;
            if let Err(error) = outcome {
                log::error_with("display", "Screen stream stopped", error.detail());
                *counters.last_error.lock().unwrap_or_else(PoisonError::into_inner) = Some(error.message());
            }
            // The mapping and the file are closed by now, so the file can go too.
            let _ = std::fs::remove_file(&map_file);
        }));
    }

    /// Stops and waits until the shared file is released.
    pub async fn close(mut self) {
        self.lifetime.cancel();
        if let Some(task) = self.task.take() {
            let _ = tokio::time::timeout(Duration::from_secs(3), task).await;
        }
    }
}

impl Drop for FrameStream {
    fn drop(&mut self) {
        self.lifetime.cancel();
    }
}

/// Creates the file the engine writes frames into.
///
/// Others may read and write it but not delete it. Without that, the engine replaces the file with a
/// new one of the same name, and the mapping made here keeps showing the old picture for good.
pub(crate) fn create_map_file(path: &Path, length: u64) -> std::io::Result<std::fs::File> {
    const FILE_SHARE_READ: u32 = 0x1;
    const FILE_SHARE_WRITE: u32 = 0x2;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(path)?;
    file.set_len(length)?;
    Ok(file)
}

/// The address of the shared file in the form the engine expects.
pub fn map_file_uri(file: &Path) -> String {
    let uri = url::Url::from_file_path(file).map(String::from).unwrap_or_default();
    uri.replace('[', "%5B").replace(']', "%5D").replace('^', "%5E").replace('|', "%7C")
}

async fn run(
    control: &EmulatorControl,
    map_file: &Path,
    capacity: u64,
    mut on_frame: impl FnMut(FrameInfo) + Send,
    counters: &Counters,
    lifetime: &CancellationToken,
) -> Result<()> {
    if let Some(folder) = map_file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let file = create_map_file(map_file, capacity)?;
    // SAFETY: the file is ours and keeps its length while mapped. The engine writes into it as
    // frames arrive, which is the point of the mapping; a frame read while it changes only tears.
    let pixels = unsafe { memmap2::Mmap::map(&file) }?;

    while !lifetime.is_cancelled() && !control.closed().is_cancelled() {
        let format = ImageFormat {
            format: image_format::ImgFormat::Rgba8888.into(),
            transport: Some(ImageTransport {
                channel: image_transport::TransportChannel::Mmap.into(),
                handle: map_file_uri(map_file),
            }),
            ..Default::default()
        };
        let stream = async {
            let request = control.request(format, None);
            let mut call = control.client().stream_screenshot(request).await?.into_inner();
            while let Some(image) = call.message().await? {
                let Some(format) = image.format else { continue };
                let (width, height) = (format.width, format.height);
                let size = u64::from(width) * u64::from(height) * 4;
                if width == 0 || height == 0 || size > capacity {
                    continue;
                }
                *counters.last_error.lock().unwrap_or_else(PoisonError::into_inner) = None;
                counters.frames.fetch_add(1, Ordering::SeqCst);
                on_frame(FrameInfo {
                    pixels: &pixels[..size as usize],
                    width,
                    height,
                    rotation: format.rotation.map_or(0, |r| r.rotation),
                    sequence: image.seq,
                });
            }
            Ok::<(), tonic::Status>(())
        };
        let ended = tokio::select! {
            _ = lifetime.cancelled() => break,
            _ = control.closed().cancelled() => break,
            ended = stream => ended,
        };
        if let Err(status) = ended {
            *counters.last_error.lock().unwrap_or_else(PoisonError::into_inner) = Some(status.message().to_string());
            log::warn("display", format!("Screen stream interrupted: {:?} {}", status.code(), status.message()));
        }
        tokio::select! {
            _ = lifetime.cancelled() => break,
            _ = tokio::time::sleep(Duration::from_secs(1)) => {}
        }
    }
    Ok(())
}
