//! Controls the engine's entry in the Windows volume mixer, so muting NovaDroid never touches the
//! system volume or other programs. All calls are no-ops while the engine has made no sound yet.

use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{
    IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator,
    eMultimedia, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};
use windows::core::{Interface as _, Result};

use crate::log;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AudioSessionState {
    pub volume: f32,
    pub muted: bool,
    pub peak: f32,
}

pub fn read_audio(process_id: u32) -> Option<AudioSessionState> {
    let mut state: Option<AudioSessionState> = None;
    visit(process_id, |volume, meter| {
        // SAFETY: both interfaces belong to a live audio session.
        let (level, muted, peak) = unsafe {
            (
                volume.GetMasterVolume()?,
                volume.GetMute()?.as_bool(),
                meter.and_then(|m| m.GetPeakValue().ok()).unwrap_or(0.0),
            )
        };
        match &mut state {
            Some(state) => state.peak = state.peak.max(peak),
            None => state = Some(AudioSessionState { volume: level, muted, peak }),
        }
        Ok(())
    });
    state
}

pub fn set_mute(process_id: u32, muted: bool) -> bool {
    // SAFETY: the interface belongs to a live audio session; no event context is given.
    visit(process_id, |volume, _| unsafe { volume.SetMute(muted, std::ptr::null()) })
}

pub fn set_volume(process_id: u32, level: f32) -> bool {
    // SAFETY: as above.
    visit(process_id, |volume, _| unsafe { volume.SetMasterVolume(level.clamp(0.0, 1.0), std::ptr::null()) })
}

/// Runs `action` for every audio session of the process; true when there was at least one.
fn visit(
    process_id: u32,
    mut action: impl FnMut(&ISimpleAudioVolume, Option<&IAudioMeterInformation>) -> Result<()>,
) -> bool {
    let mut found = false;
    // SAFETY: COM is initialised for this thread for as long as the interfaces below live, and
    // released only if this call initialised it.
    unsafe {
        let initialized = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let outcome = (|| -> Result<()> {
            let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = devices.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
            let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
            let sessions = manager.GetSessionEnumerator()?;
            for index in 0..sessions.GetCount()? {
                let session = sessions.GetSession(index)?;
                let Ok(control) = session.cast::<IAudioSessionControl2>() else { continue };
                if control.GetProcessId().unwrap_or(0) != process_id {
                    continue;
                }
                let Ok(volume) = session.cast::<ISimpleAudioVolume>() else { continue };
                action(&volume, session.cast::<IAudioMeterInformation>().ok().as_ref())?;
                found = true;
            }
            Ok(())
        })();
        // No audio device, or the audio service is unavailable.
        if let Err(error) = outcome {
            log::debug("audio", format!("Windows audio sessions are unavailable: {}", error.message()));
        }
        if initialized {
            CoUninitialize();
        }
    }
    found
}
