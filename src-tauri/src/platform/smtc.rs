//! Windows System Media Transport Controls (SMTC) integration via WinRT (`windows 0.62`).
//!
//! Synchronizes Vesper's current track title, artist, album, cover artwork, timeline, and
//! playback status with hardware media keys, Bluetooth headsets, and the Windows 11 media flyout.
//! Metadata & thumbnail I/O runs asynchronously on a dedicated `vesper-smtc` background worker
//! so Play/Next/Prev commands never block on `StorageFile::GetFileFromPathAsync`.

use std::path::Path;
use std::thread;

use crossbeam_channel::{unbounded, Sender, TryRecvError};
use tauri::{AppHandle, Manager};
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
use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

use crate::audio::PlaybackState;
use crate::library::TrackRecord;
use crate::state::AppState;

enum SmtcCommand {
    State(PlaybackState),
    Track {
        title: String,
        artist: String,
        album: String,
        cover_path: Option<String>,
        position_ms: u64,
        duration_ms: u64,
    },
    Timeline {
        position_ms: u64,
        duration_ms: u64,
    },
}

/// Thread-safe asynchronous handle wrapping Windows SMTC for the main application window.
#[derive(Clone, Default)]
pub struct SmtcController {
    tx: Option<Sender<SmtcCommand>>,
}

impl SmtcController {
    /// Attaches SMTC to the given main-window HWND and spawns the `vesper-smtc` worker thread.
    ///
    /// Fails gracefully (returning an inert controller) if WinRT SMTC is unavailable.
    pub fn attach(app: &AppHandle, hwnd_raw: isize) -> Self {
        if hwnd_raw == 0 {
            return Self::default();
        }
        let (tx, rx) = unbounded::<SmtcCommand>();
        let app_for_worker = app.clone();
        let spawned = thread::Builder::new()
            .name("vesper-smtc".to_owned())
            .spawn(move || {
                // SAFETY: initializes WinRT MTA once for this dedicated background worker thread.
                unsafe {
                    let _ = RoInitialize(RO_INIT_MULTITHREADED);
                }
                let init_res = (|| -> windows::core::Result<SystemMediaTransportControls> {
                    let interop: ISystemMediaTransportControlsInterop = windows::core::factory::<
                        SystemMediaTransportControls,
                        ISystemMediaTransportControlsInterop,
                    >()?;
                    // SAFETY: `hwnd_raw` comes from the live main Tauri window handle.
                    let smtc: SystemMediaTransportControls =
                        unsafe { interop.GetForWindow(HWND(hwnd_raw as *mut _))? };

                    smtc.SetIsEnabled(true)?;
                    smtc.SetIsPlayEnabled(true)?;
                    smtc.SetIsPauseEnabled(true)?;
                    smtc.SetIsNextEnabled(true)?;
                    smtc.SetIsPreviousEnabled(true)?;
                    smtc.SetIsStopEnabled(true)?;
                    smtc.SetPlaybackStatus(MediaPlaybackStatus::Stopped)?;

                    let app_clone = app_for_worker.clone();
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

                let Ok(smtc) = init_res else {
                    return;
                };

                let mut pending: Option<SmtcCommand> = None;
                loop {
                    let cmd = match pending.take() {
                        Some(c) => c,
                        None => match rx.recv() {
                            Ok(c) => c,
                            Err(_) => break,
                        },
                    };

                    match cmd {
                        SmtcCommand::State(state) => {
                            let status = match state {
                                PlaybackState::Playing => MediaPlaybackStatus::Playing,
                                PlaybackState::Paused => MediaPlaybackStatus::Paused,
                                PlaybackState::Stopped => MediaPlaybackStatus::Stopped,
                            };
                            let _ = smtc.SetPlaybackStatus(status);
                        }
                        SmtcCommand::Track {
                            mut title,
                            mut artist,
                            mut album,
                            mut cover_path,
                            mut position_ms,
                            mut duration_ms,
                        } => {
                            // Coalesce consecutive Track updates so rapid skips never block on
                            // obsolete thumbnail reads.
                            loop {
                                match rx.try_recv() {
                                    Ok(SmtcCommand::Track {
                                        title: nt,
                                        artist: na,
                                        album: nal,
                                        cover_path: nc,
                                        position_ms: np,
                                        duration_ms: nd,
                                    }) => {
                                        title = nt;
                                        artist = na;
                                        album = nal;
                                        cover_path = nc;
                                        position_ms = np;
                                        duration_ms = nd;
                                    }
                                    Ok(other) => {
                                        pending = Some(other);
                                        break;
                                    }
                                    Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
                                }
                            }
                            apply_track(
                                &smtc,
                                &title,
                                &artist,
                                &album,
                                cover_path.as_deref(),
                                position_ms,
                                duration_ms,
                            );
                        }
                        SmtcCommand::Timeline {
                            position_ms,
                            duration_ms,
                        } => {
                            apply_timeline(&smtc, position_ms, duration_ms);
                        }
                    }
                }
            });

        if spawned.is_ok() {
            Self { tx: Some(tx) }
        } else {
            Self::default()
        }
    }

    /// Updates SMTC playback status (`Playing` / `Paused` / `Stopped`) non-blockingly.
    pub fn set_state(&self, state: PlaybackState) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(SmtcCommand::State(state));
        }
    }

    /// Updates SMTC metadata & cover thumbnail for `track`, resetting timeline to `0`.
    pub fn set_track(&self, track: &TrackRecord) {
        self.set_track_with_position(track, 0);
    }

    /// Updates SMTC metadata & cover thumbnail for `track` while preserving `position_ms`.
    pub fn set_track_with_position(&self, track: &TrackRecord, position_ms: u64) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(SmtcCommand::Track {
                title: track.title.clone(),
                artist: track.artist.clone(),
                album: track.album.clone(),
                cover_path: track.cover_path.clone(),
                position_ms,
                duration_ms: track.duration_ms,
            });
        }
    }

    /// Synchronizes SMTC timeline progress (`position_ms`, `duration_ms`) non-blockingly.
    pub fn set_timeline(&self, position_ms: u64, duration_ms: u64) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(SmtcCommand::Timeline {
                position_ms,
                duration_ms,
            });
        }
    }
}

fn apply_track(
    smtc: &SystemMediaTransportControls,
    title: &str,
    artist: &str,
    album: &str,
    cover_path: Option<&str>,
    position_ms: u64,
    duration_ms: u64,
) {
    let Ok(updater) = smtc.DisplayUpdater() else {
        return;
    };
    let _ = updater.SetType(MediaPlaybackType::Music);
    if let Ok(music) = updater.MusicProperties() {
        let _ = music.SetTitle(&HSTRING::from(title));
        let _ = music.SetArtist(&HSTRING::from(artist));
        let _ = music.SetAlbumTitle(&HSTRING::from(album));
    }

    if let Some(cover) = cover_path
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
    apply_timeline(smtc, position_ms, duration_ms);
}

fn apply_timeline(smtc: &SystemMediaTransportControls, position_ms: u64, duration_ms: u64) {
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

fn dispatch_smtc_button(app: &AppHandle, button: SystemMediaTransportControlsButton) {
    let state = app.state::<AppState>();
    match button {
        SystemMediaTransportControlsButton::Play => state.toggle_play_or_restore(),
        SystemMediaTransportControlsButton::Pause => state.engine.pause(),
        SystemMediaTransportControlsButton::Stop => state.engine.stop(),
        SystemMediaTransportControlsButton::Next => {
            let _ = state.advance_next_track(app);
        }
        SystemMediaTransportControlsButton::Previous => {
            let _ = state.go_prev_track(app);
        }
        _ => {}
    }
}
