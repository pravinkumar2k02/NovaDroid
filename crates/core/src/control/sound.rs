//! Android's sound: taken from the engine over gRPC and played by NovaDroid. The engine's own Windows
//! output breaks the sound up several times a second, so it is switched off for this.

use std::sync::Arc;
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use super::EmulatorControl;
use crate::hardware::{Player, PlayerFeed, SAMPLE_RATE};
use crate::log;
use crate::proto::{AudioFormat, audio_format};

pub struct Sound {
    player: Player,
    lifetime: CancellationToken,
}

impl Sound {
    /// Must be called inside the async runtime.
    pub fn start(control: Arc<EmulatorControl>) -> Self {
        let player = Player::start();
        let lifetime = CancellationToken::new();
        tokio::spawn(run(control, player.feed(), lifetime.clone()));
        Self { player, lifetime }
    }

    pub fn set_muted(&self, muted: bool) {
        self.player.set_muted(muted);
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        self.lifetime.cancel();
    }
}

async fn run(control: Arc<EmulatorControl>, feed: PlayerFeed, lifetime: CancellationToken) {
    while !lifetime.is_cancelled() && !control.closed().is_cancelled() {
        let format = AudioFormat {
            sampling_rate: SAMPLE_RATE.into(),
            channels: audio_format::Channels::Stereo.into(),
            format: audio_format::SampleFormat::AudFmtS16.into(),
            ..Default::default()
        };
        let stream = async {
            let request = control.request(format, None);
            let mut call = control.client().stream_audio(request).await?.into_inner();
            while let Some(packet) = call.message().await? {
                feed.push(&packet.audio);
            }
            Ok::<(), tonic::Status>(())
        };
        let ended = tokio::select! {
            _ = lifetime.cancelled() => break,
            _ = control.closed().cancelled() => break,
            ended = stream => ended,
        };
        if let Err(status) = ended {
            log::warn("audio", format!("Sound stream interrupted: {:?} {}", status.code(), status.message()));
        }
        tokio::select! {
            _ = lifetime.cancelled() => break,
            _ = tokio::time::sleep(Duration::from_secs(1)) => {}
        }
    }
}
