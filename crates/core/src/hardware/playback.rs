//! Plays 48 kHz stereo sound on the Windows default device, following it when the user switches to
//! another. Used for Android's sound, which NovaDroid plays itself because the engine's own Windows
//! output breaks it up.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Media::Audio::{
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioClient, IAudioRenderClient, IMMDevice, IMMDeviceEnumerator,
    MMDeviceEnumerator, WAVE_FORMAT_PCM, WAVEFORMATEX, eMultimedia, eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::Result;

use crate::log;

pub const SAMPLE_RATE: u32 = 48_000;
/// Interleaved stereo samples in one millisecond.
const PER_MS: usize = SAMPLE_RATE as usize / 1000 * 2;
/// How far ahead Windows is kept supplied, in frames.
const AHEAD: u32 = SAMPLE_RATE / 1000 * 30;
/// Collected before playing starts, to ride out pieces that arrive unevenly.
const START: usize = 60 * PER_MS;
/// More than this waiting means playing has fallen behind; all but `START` is dropped.
const MOST: usize = 200 * PER_MS;
/// A sound shorter than `START` is played once nothing more has arrived for this long.
const SETTLE: Duration = Duration::from_millis(40);

#[derive(Default)]
pub(crate) struct Queue {
    samples: VecDeque<i16>,
    flowing: bool,
    last: Option<Instant>,
}

impl Queue {
    fn push(&mut self, samples: impl Iterator<Item = i16>, now: Instant) {
        self.samples.extend(samples);
        if self.samples.len() > MOST {
            let excess = (self.samples.len() - START) & !1;
            self.samples.drain(..excess);
        }
        self.last = Some(now);
    }

    /// How many of the `room` frames to hand over now. `dry` says Windows has nothing left to play.
    fn ready(&mut self, room: u32, dry: bool, now: Instant) -> u32 {
        let settled = self.last.is_some_and(|at| now.duration_since(at) >= SETTLE);
        if dry && self.samples.len() < START {
            self.flowing = false;
        }
        if self.samples.len() >= START || (settled && !self.samples.is_empty()) {
            self.flowing = true;
        }
        if self.flowing { room.min((self.samples.len() / 2) as u32) } else { 0 }
    }

    /// Fills `out`, which `ready` said there is enough for.
    fn take(&mut self, out: &mut [i16]) {
        let count = out.len().min(self.samples.len());
        for (target, sample) in out.iter_mut().zip(self.samples.drain(..count)) {
            *target = sample;
        }
    }
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    muted: AtomicBool,
    stop: AtomicBool,
}

impl Shared {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Where the sound to be played is put.
#[derive(Clone)]
pub struct PlayerFeed(Arc<Shared>);

impl PlayerFeed {
    /// Takes whole frames of 16-bit little-endian stereo.
    pub fn push(&self, bytes: &[u8]) {
        let frames = bytes.as_chunks::<4>().0.iter();
        let samples = frames.flat_map(|f| [[f[0], f[1]], [f[2], f[3]]]).map(i16::from_le_bytes);
        self.0.queue().push(samples, Instant::now());
    }
}

pub struct Player {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Player {
    pub fn start() -> Self {
        let shared = Arc::new(Shared::default());
        let inside = shared.clone();
        let thread = std::thread::Builder::new().name("sound".into()).spawn(move || run(&inside));
        if let Err(error) = &thread {
            log::warn("audio", format!("Android's sound cannot be played: {error}"));
        }
        Self { shared, thread: thread.ok() }
    }

    pub fn feed(&self) -> PlayerFeed {
        PlayerFeed(self.shared.clone())
    }

    /// Silences this player only; the system volume and other programs are not touched.
    pub fn set_muted(&self, muted: bool) {
        self.shared.muted.store(muted, Ordering::SeqCst);
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(shared: &Shared) {
    // SAFETY: COM is set up for this thread and released when it ends, after every interface is gone.
    let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let mut reported = false;
    while !shared.stop.load(Ordering::SeqCst) {
        // Ends without an error when another device became the default, and is then opened on that one.
        if let Err(error) = play(shared) {
            if !std::mem::replace(&mut reported, true) {
                log::warn("audio", format!("Android's sound cannot be played yet: {}", error.message()));
            }
            // No sound device, or it has just been unplugged.
            for _ in 0..10 {
                if !shared.stop.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
    }
    if initialized {
        // SAFETY: pairs with the successful CoInitializeEx above.
        unsafe { CoUninitialize() };
    }
}

fn device_id(device: &IMMDevice) -> Result<String> {
    // SAFETY: the string is allocated by Windows for the caller, who frees it.
    unsafe {
        let id = device.GetId()?;
        let text = id.to_string().unwrap_or_default();
        CoTaskMemFree(Some(id.0.cast()));
        Ok(text)
    }
}

fn play(shared: &Shared) -> Result<()> {
    // SAFETY: the interfaces live in this function; the event outlives the client that signals it,
    // and GetBuffer's memory holds the number of frames asked for until ReleaseBuffer.
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = devices.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
        let id = device_id(&device)?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 2,
            nSamplesPerSec: SAMPLE_RATE,
            nAvgBytesPerSec: SAMPLE_RATE * 4,
            nBlockAlign: 4,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK
            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        // 100 ms of room, in units of 100 ns.
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 1_000_000, 0, &format, None)?;
        let event = CreateEventW(None, false, false, None)?;
        let outcome = (|| -> Result<()> {
            client.SetEventHandle(event)?;
            let render: IAudioRenderClient = client.GetService()?;
            client.Start()?;
            let mut checked = Instant::now();
            while !shared.stop.load(Ordering::SeqCst) {
                WaitForSingleObject(event, 20);
                if checked.elapsed() > Duration::from_secs(1) {
                    checked = Instant::now();
                    if device_id(&devices.GetDefaultAudioEndpoint(eRender, eMultimedia)?)? != id {
                        break;
                    }
                }
                let padding = client.GetCurrentPadding()?;
                let mut queue = shared.queue();
                let frames = queue.ready(AHEAD.saturating_sub(padding), padding == 0, Instant::now());
                if frames > 0 {
                    let data = render.GetBuffer(frames)?;
                    let out = std::slice::from_raw_parts_mut(data.cast::<i16>(), frames as usize * 2);
                    queue.take(out);
                    if shared.muted.load(Ordering::SeqCst) {
                        out.fill(0);
                    }
                    render.ReleaseBuffer(frames, 0)?;
                }
            }
            client.Stop()
        })();
        let _ = CloseHandle(event);
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn samples(ms: usize) -> impl Iterator<Item = i16> {
        std::iter::repeat_n(1, ms * PER_MS)
    }

    #[test]
    fn a_cushion_is_collected_before_playing_and_again_after_running_dry() {
        let mut queue = Queue::default();
        let now = Instant::now();
        queue.push(samples(30), now);
        assert_eq!(queue.ready(AHEAD, true, now), 0);
        queue.push(samples(30), now);
        assert_eq!(queue.ready(AHEAD, true, now), AHEAD);
        queue.take(&mut vec![0; AHEAD as usize * 2]);
        // Still playing: what is left goes out although it is less than a cushion.
        assert_eq!(queue.ready(AHEAD, false, now), AHEAD);
        queue.take(&mut vec![0; AHEAD as usize * 2]);
        queue.push(samples(10), now);
        assert_eq!(queue.ready(AHEAD, true, now), 0);
    }

    #[test]
    fn a_short_sound_is_still_played_and_a_backlog_is_dropped() {
        let mut queue = Queue::default();
        let now = Instant::now();
        queue.push(samples(10), now);
        assert_eq!(queue.ready(AHEAD, true, now), 0);
        assert_eq!(queue.ready(AHEAD, true, now + SETTLE), SAMPLE_RATE / 100);
        queue.push(samples(400), now);
        assert_eq!(queue.samples.len(), START);
    }
}
