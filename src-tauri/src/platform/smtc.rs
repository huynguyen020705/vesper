//! Windows System Media Transport Controls (SMTC) integration via WinRT (`windows 0.62`).
//!
//! Synchronizes Vesper's current track title, artist, album, cover artwork, timeline, and
//! playback status with hardware media keys, Bluetooth headsets, and the Windows 11 media flyout.

use std::path::Path;
use std::sync::Arc;

use parking_lot::Mutex;
use tauri::{AppHandle, Emitter, Manager};
use windows::core::HSTRING;
use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Media::{
    MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls,
    SystemMediaTransportControlsButton, SystemMediaTransportControlsButtonPressedEventArgs,
    SystemMediaTransportControlsTimelineProperties,
};
use windows::Storage::StorageFile;
use windows::Storage::Streams::RandomAccessStreamReference;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;

use crate::audio::PlaybackState;
use crate::library::TrackRecord;
use crate::state::{track_to_request, AppState};

/// Thread-safe handle wrapping Windows SMTC for the main application window.
#[derive(Clone, Default)]
pub struct SmtcController {
    inner: Arc<Mutex<Option<SystemMediaTransportControls>>>,
}

// SAFETY: `SystemMediaTransportControls` is a WinRT agile COM interface marshaled safely across threads.
unsafe impl Send for SmtcController {}
unsafe impl Sync for SmtcController {}

impl SmtcController {
    /// Attaches SMTC to the given main-window HWND and registers media key handlers.
    ///
    /// Fails gracefully (returning an inert controller) if WinRT SMTC is unavailable.
    pub fn attach(app: &AppHandle, hwnd_raw: isize) -> Self {
        let controller = Self::default();
        if hwnd_raw == 0 {
            return controller;
        }

        let init_res = (|| -> windows::core::Result<SystemMediaTransportControls> {
            unsafe {
                let _ = RoInitialize(RO_INIT_MULTITHREADED);
            }
            let interop: ISystemMediaTransportControlsInterop =
                windows::core::factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()?;
            let smtc: SystemMediaTransportControls =
                unsafe { interop.GetForWindow(HWND(hwnd_raw as *mut _))? };

            smtc.SetIsEnabled(true)?;
            smtc.SetIsPlayEnabled(true)?;
            smtc.SetIsPauseEnabled(true)?;
            smtc.SetIsNextEnabled(true)?;
            smtc.SetIsPreviousEnabled(true)?;
            smtc.SetIsStopEnabled(true)?;
            smtc.SetPlaybackStatus(MediaPlaybackStatus::Stopped)?;

            let app_clone = app.clone();
            let handler = TypedEventHandler::<
                SystemMediaTransportControls,
                SystemMediaTransportControlsButtonPressedEventArgs,
            >::new(move |_sender, args| {
                if let Some(args) = args.as_ref()
                    && let Ok(btn) = args.Button()
                {
                    dispatch_smtc_button(&app_clone, btn);
                }
                Ok(())
            });
            let _ = smtc.ButtonPressed(&handler)?;

            Ok(smtc)
        })();

        if let Ok(smtc) = init_res {
            *controller.inner.lock() = Some(smtc);
        }
        controller
    }

    /// Updates SMTC playback status (`Playing` / `Paused` / `Stopped`).
    pub fn set_state(&self, state: PlaybackState) {
        let guard = self.inner.lock();
        let Some(smtc) = guard.as_ref() else {
            return;
        };
        let status = match state {
            PlaybackState::Playing => MediaPlaybackStatus::Playing,
            PlaybackState::Paused => MediaPlaybackStatus::Paused,
            PlaybackState::Stopped => MediaPlaybackStatus::Stopped,
        };
        let _ = smtc.SetPlaybackStatus(status);
    }

    /// Updates SMTC metadata (title, artist, album, and cover art thumbnail) for `track`.
    pub fn set_track(&self, track: &TrackRecord) {
        let guard = self.inner.lock();
        let Some(smtc) = guard.as_ref() else {
            return;
        };
        let Ok(updater) = smtc.DisplayUpdater() else {
            return;
        };
        let _ = updater.SetType(MediaPlaybackType::Music);
        if let Ok(music) = updater.MusicProperties() {
            let _ = music.SetTitle(&HSTRING::from(&track.title));
            let _ = music.SetArtist(&HSTRING::from(&track.artist));
            let _ = music.SetAlbumTitle(&HSTRING::from(&track.album));
        }

        if let Some(cover) = track.cover_path.as_deref()
            && Path::new(cover).exists()
            && let Ok(op) = StorageFile::GetFileFromPathAsync(&HSTRING::from(cover))
            && let Ok(file) = op.join()
            && let Ok(thumb) = RandomAccessStreamReference::CreateFromFile(&file)
        {
            let _ = updater.SetThumbnail(&thumb);
        } else {
            let _ = updater.SetThumbnail(None);
        }

        let _ = updater.Update();
        drop(guard);
        self.set_timeline(0, track.duration_ms);
    }

    /// Synchronizes SMTC timeline progress (`position_ms`, `duration_ms`).
    pub fn set_timeline(&self, position_ms: u64, duration_ms: u64) {
        let guard = self.inner.lock();
        let Some(smtc) = guard.as_ref() else {
            return;
        };
        let Ok(props) = SystemMediaTransportControlsTimelineProperties::new() else {
            return;
        };
        let end_ms = duration_ms.max(position_ms);
        let _ = props.SetStartTime(TimeSpan { Duration: 0 });
        let _ = props.SetMinSeekTime(TimeSpan { Duration: 0 });
        let _ = props.SetPosition(TimeSpan {
            Duration: (position_ms as i64).saturating_mul(10_000),
        });
        let _ = props.SetEndTime(TimeSpan {
            Duration: (end_ms as i64).saturating_mul(10_000),
        });
        let _ = props.SetMaxSeekTime(TimeSpan {
            Duration: (end_ms as i64).saturating_mul(10_000),
        });
        let _ = smtc.UpdateTimelineProperties(&props);
    }
}

fn dispatch_smtc_button(app: &AppHandle, button: SystemMediaTransportControlsButton) {
    let state = app.state::<AppState>();
    match button {
        SystemMediaTransportControlsButton::Play => state.engine.resume(),
        SystemMediaTransportControlsButton::Pause => state.engine.pause(),
        SystemMediaTransportControlsButton::Stop => state.engine.stop(),
        SystemMediaTransportControlsButton::Next => {
            let next = {
                let mut q = state.queue.lock();
                let Some(idx) = q.next_index() else {
                    return;
                };
                q.current_index = Some(idx);
                q.tracks.get(idx).cloned()
            };
            if let Some(track) = next {
                let _ = state.engine.play_track(track_to_request(&track));
                state.engine.resume();
                state.sync_gapless_preload();
                let _ = app.emit("player://progress", 0_u64);
                let _ = app.emit("player://track-changed", &track);
            }
        }
        SystemMediaTransportControlsButton::Previous => {
            if state.engine.position_ms() > 3000 {
                state.engine.seek(0);
                let _ = app.emit("player://progress", 0_u64);
                return;
            }
            let prev = {
                let mut q = state.queue.lock();
                let Some(idx) = q.prev_index() else {
                    return;
                };
                q.current_index = Some(idx);
                q.tracks.get(idx).cloned()
            };
            if let Some(track) = prev {
                let _ = state.engine.play_track(track_to_request(&track));
                state.engine.resume();
                state.sync_gapless_preload();
                let _ = app.emit("player://progress", 0_u64);
                let _ = app.emit("player://track-changed", &track);
            }
        }
        _ => {}
    }
}
