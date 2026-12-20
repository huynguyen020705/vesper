//! Vesper desktop application library crate.
//!
//! Combines the 100%-native Rust audio engine (`audio`), SQLite music library
//! (`library`), persistent configuration (`config`), and Tauri v2 IPC (`commands`).

pub mod audio;
pub mod commands;
pub mod config;
pub mod library;
pub mod platform;
pub mod state;

use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use parking_lot::Mutex;
use ringbuf::traits::Consumer;
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};

use crate::audio::analysis::{RealtimeFftAnalyzer, FFT_BANDS};
use crate::audio::{AudioEngine, AudioEngineEvent, PlaybackState};
use crate::config::PersistedConfig;
use crate::library::db::LibraryDb;
use crate::library::watcher::LibraryWatcher;
use crate::state::{track_to_request, AppState, PlayQueue};

/// Launches the Vesper Tauri v2 desktop application.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
                let _ = window.set_focus();
            }
            if args.len() > 1 {
                let _ = platform::open_paths::handle_external_paths(app, &args[1..]);
            }
        }))
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let app_handle = app.handle().clone();
            let config_dir = app
                .path()
                .app_config_dir()
                .unwrap_or_else(|_| std::env::temp_dir().join("vesper"));
            let cache_dir = app
                .path()
                .app_cache_dir()
                .unwrap_or_else(|_| config_dir.join("cache"));
            let config_path = config_dir.join("config.json");
            let db_path = config_dir.join("library.sqlite");
            let covers_dir = cache_dir.join("covers");

            let persisted = PersistedConfig::load(&config_path);
            let db = Arc::new(
                LibraryDb::open(&db_path)
                    .map_err(|e| format!("failed to open library database: {e}"))?,
            );
            let _ = db.migrate_external_covers_to_cache(&covers_dir);

            for folder in &persisted.watched_folders {
                let _ = db.add_watched_folder(folder);
            }

            let engine = Arc::new(AudioEngine::new(persisted.audio));
            let queue = Arc::new(Mutex::new(PlayQueue::default()));
            let fft_channel = Arc::new(Mutex::new(state::FftChannelSlot::default()));
            let is_scanning = Arc::new(AtomicBool::new(false));
            let is_analyzing = Arc::new(AtomicBool::new(false));
            let cancel_analysis = Arc::new(AtomicBool::new(false));

            // Start filesystem watcher for automatic incremental library updates.
            let watcher_app = app_handle.clone();
            let watched = db.get_watched_folders().unwrap_or_default();
            let watcher = LibraryWatcher::start(&watched, move || {
                let state = watcher_app.state::<AppState>();
                commands::library::trigger_background_scan(watcher_app.clone(), &state);
            })
            .ok();

            let hwnd_raw = app
                .get_webview_window("main")
                .and_then(|w| w.hwnd().ok())
                .map(|h| h.0 as isize)
                .unwrap_or(0);
            let smtc = platform::smtc::SmtcController::attach(&app_handle, hwnd_raw);

            let app_state = AppState {
                engine: Arc::clone(&engine),
                db: Arc::clone(&db),
                queue: Arc::clone(&queue),
                watcher: Mutex::new(watcher),
                fft_channel: Arc::clone(&fft_channel),
                is_scanning,
                is_analyzing,
                cancel_analysis,
                config_path,
                covers_dir,
                smtc: smtc.clone(),
            };

            app.manage(app_state);

            // Build monochrome HiDPI Windows System Tray icon & context menu.
            setup_tray(&app_handle)?;

            // Spawn background bridge threads.
            spawn_event_bridge(
                app_handle.clone(),
                Arc::clone(&engine),
                Arc::clone(&queue),
                Arc::clone(&db),
                smtc,
            );
            spawn_progress_ticker(app_handle.clone(), Arc::clone(&engine));
            spawn_fft_streamer(Arc::clone(&engine), fft_channel);

            // Handle cold-start File Association / Open With CLI arguments.
            let startup_args: Vec<String> = std::env::args().skip(1).collect();
            if !startup_args.is_empty() {
                let app_open = app_handle.clone();
                let _ = thread::spawn(move || {
                    thread::sleep(Duration::from_millis(250));
                    let _ = platform::open_paths::handle_external_paths(&app_open, &startup_args);
                });
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            // Playback
            commands::playback::get_player_snapshot,
            commands::playback::play_queue,
            commands::playback::play_next_in_queue,
            commands::playback::toggle_play,
            commands::playback::seek_track,
            commands::playback::next_track,
            commands::playback::prev_track,
            commands::playback::set_shared_volume,
            commands::playback::set_shuffle,
            commands::playback::set_repeat,
            // Audio Settings
            commands::audio_settings::list_audio_devices,
            commands::audio_settings::get_audio_config,
            commands::audio_settings::get_signal_path,
            commands::audio_settings::set_output_device,
            commands::audio_settings::set_output_mode,
            commands::audio_settings::set_buffer_ms,
            commands::audio_settings::set_dsd_mode,
            commands::audio_settings::set_upsampling,
            commands::audio_settings::open_asio_control_panel,
            commands::audio_settings::set_memory_play,
            commands::audio_settings::set_volume_mode,
            commands::audio_settings::set_exclusive_volume,
            commands::audio_settings::get_clip_telemetry,
            commands::audio_settings::reset_clip_counter,
            commands::audio_settings::open_external_paths,
            // DSP
            commands::dsp::set_dsp_bypass,
            commands::dsp::update_eq,
            commands::dsp::set_headroom_db,
            commands::dsp::set_replaygain_mode,
            commands::dsp::import_autoeq,
            commands::dsp::export_autoeq,
            commands::dsp::set_dsd_pcm_config,
            commands::dsp::set_pcm_to_dsd,
            commands::dsp::load_convolution_ir,
            commands::dsp::set_convolution_config,
            commands::dsp::clear_convolution_ir,
            commands::dsp::set_crossfeed_config,
            // Library
            commands::library::get_watched_folders,
            commands::library::add_music_folder,
            commands::library::remove_music_folder,
            commands::library::rescan_library,
            commands::library::get_albums,
            commands::library::get_album_tracks,
            commands::library::get_artists,
            commands::library::get_all_tracks,
            commands::library::get_favorite_tracks,
            commands::library::get_folder_tree,
            commands::library::get_tracks_in_folder,
            commands::library::search_library,
            commands::library::toggle_favorite,
            commands::library::get_playlists,
            commands::library::create_playlist,
            commands::library::delete_playlist,
            commands::library::add_track_to_playlist,
            commands::library::remove_track_from_playlist,
            commands::library::get_playlist_tracks,
            commands::library::get_lyrics,
            commands::library::start_loudness_scan,
            commands::library::cancel_loudness_scan,
            commands::library::analyze_single_track,
            commands::library::edit_track_tags,
            commands::library::get_album_editions,
            commands::library::query_focus_tracks,
            commands::library::get_smart_playlists,
            commands::library::create_smart_playlist,
            commands::library::delete_smart_playlist,
            commands::library::get_smart_playlist_tracks,
            commands::library::import_m3u8_playlist,
            commands::library::export_m3u8_playlist,
            commands::library::get_play_history,
            commands::library::get_listening_stats,
            commands::library::fetch_and_save_lyrics,
            commands::library::check_for_updates,
            commands::library::install_update,
            commands::library::stage_cover_preview,
            // Analysis
            commands::analysis::subscribe_fft,
            commands::analysis::unsubscribe_fft,
            commands::analysis::inspect_spectrogram,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Vesper");
}

fn setup_tray(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let show = MenuItem::with_id(app, "show", "Show Vesper", true, None::<&str>)?;
    let play_pause = MenuItem::with_id(app, "toggle", "Play / Pause", true, None::<&str>)?;
    let next = MenuItem::with_id(app, "next", "Next Track", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Vesper", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &play_pause, &next, &quit])?;

    let tray_icon = Image::from_bytes(include_bytes!("../icons/tray-mono.png"))?;

    TrayIconBuilder::with_id("vesper-tray")
        .icon(tray_icon)
        .tooltip("Vesper")
        .menu(&menu)
        .on_menu_event(|app, event| {
            let state = app.state::<AppState>();
            match event.id.as_ref() {
                "show" => {
                    if let Some(w) = app.get_webview_window("main") {
                        let _ = w.show();
                        let _ = w.set_focus();
                    }
                }
                "toggle" => match state.engine.state() {
                    PlaybackState::Playing => state.engine.pause(),
                    PlaybackState::Paused => state.engine.resume(),
                    PlaybackState::Stopped => {}
                },
                "next" => {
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
                        state.sync_gapless_preload();
                        let _ = app.emit("player://progress", 0_u64);
                        let _ = app.emit("player://track-changed", &track);
                    }
                }
                "quit" => app.exit(0),
                _ => {}
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
                && let Some(w) = tray.app_handle().get_webview_window("main")
            {
                let _ = w.show();
                let _ = w.set_focus();
            }
        })
        .build(app)?;
    Ok(())
}

fn spawn_event_bridge(
    app: AppHandle,
    engine: Arc<AudioEngine>,
    queue: Arc<Mutex<PlayQueue>>,
    db: Arc<LibraryDb>,
    smtc: platform::smtc::SmtcController,
) {
    let rx = engine.subscribe_events();
    let _ = thread::Builder::new()
        .name("vesper-event-bridge".to_owned())
        .spawn(move || {
            while let Ok(evt) = rx.recv() {
                match &evt {
                    AudioEngineEvent::StateChanged { state } => {
                        smtc.set_state(*state);
                        let _ = app.emit("player://state-changed", state);
                    }
                    AudioEngineEvent::SignalPathUpdated { signal_path } => {
                        let _ = app.emit("audio://signal-path", signal_path);
                    }
                    AudioEngineEvent::ClipTelemetryUpdated { telemetry } => {
                        let _ = app.emit("audio://clip-telemetry", telemetry);
                    }
                    AudioEngineEvent::DeviceLost { device_id, reason } => {
                        let _ = app.emit(
                            "audio://device-lost",
                            serde_json::json!({ "deviceId": device_id, "reason": reason }),
                        );
                    }
                    AudioEngineEvent::DevicesChanged => {
                        let _ = app.emit("audio://devices-changed", ());
                    }
                    AudioEngineEvent::Notice { level, message } => {
                        let _ = app.emit(
                            "audio://notice",
                            serde_json::json!({ "level": level, "message": message }),
                        );
                    }
                    AudioEngineEvent::Error { message } => {
                        let _ = app.emit("audio://error", message);
                    }
                    AudioEngineEvent::TrackFinished { .. } => {
                        // Record 100% local play history & advance queue metadata on gapless transition.
                        let finished_track = queue.lock().current().cloned();
                        if let Some(ft) = finished_track {
                            let _ = db.record_play_history(ft.id, ft.duration_ms);
                        }
                        let next_track = {
                            let mut q = queue.lock();
                            if let Some(idx) = q.next_index() {
                                q.current_index = Some(idx);
                                q.tracks.get(idx).cloned()
                            } else {
                                None
                            }
                        };
                        if let Some(track) = next_track {
                            smtc.set_track(&track);
                            let _ = app.emit("player://progress", 0_u64);
                            let _ = app.emit("player://track-changed", &track);
                            let preload = {
                                let q = queue.lock();
                                q.next_index()
                                    .and_then(|i| q.tracks.get(i))
                                    .map(track_to_request)
                            };
                            let _ = engine.preload_next(preload);
                        }
                    }
                    AudioEngineEvent::TrackStarted { .. } => {}
                }
            }
        });
}

fn spawn_progress_ticker(app: AppHandle, engine: Arc<AudioEngine>) {
    let _ = thread::Builder::new()
        .name("vesper-progress-tick".to_owned())
        .spawn(move || {
            let mut last_ms = u64::MAX;
            let mut last_clip_count = 0_u64;
            let mut last_peak_bits = (-120.0_f32).to_bits();
            let mut clip_tick = 0u8;
            loop {
                thread::sleep(Duration::from_millis(100));
                if engine.is_playing() {
                    let pos = engine.position_ms();
                    if pos != last_ms {
                        last_ms = pos;
                        let _ = app.emit("player://progress", pos);
                    }
                    clip_tick = clip_tick.wrapping_add(1);
                    if clip_tick.is_multiple_of(3) {
                        let t = engine.clip_telemetry();
                        let pb = t.peak_dbfs.to_bits();
                        if t.clip_count != last_clip_count || pb != last_peak_bits {
                            last_clip_count = t.clip_count;
                            last_peak_bits = pb;
                            let _ = app.emit("audio://clip-telemetry", t);
                        }
                    }
                } else {
                    last_ms = u64::MAX;
                }
            }
        });
}

fn spawn_fft_streamer(
    engine: Arc<AudioEngine>,
    channel_slot: Arc<Mutex<state::FftChannelSlot>>,
) {
    let Some(mut cons) = engine.take_fft_consumer() else {
        return;
    };
    let _ = thread::Builder::new()
        .name("vesper-fft-stream".to_owned())
        .spawn(move || {
            let mut analyzer = RealtimeFftAnalyzer::new(48_000);
            let mut bars = [0u8; FFT_BANDS];
            let mut drain = [0.0f32; 512];
            loop {
                if !engine.is_playing() {
                    while cons.pop_slice(&mut drain) > 0 {}
                    thread::sleep(Duration::from_millis(120));
                    continue;
                }
                let maybe_ch = channel_slot.lock().channel.clone();
                let Some(ch) = maybe_ch else {
                    thread::sleep(Duration::from_millis(120));
                    continue;
                };
                // ~45 fps binary stream using lock-free atomic telemetry.
                thread::sleep(Duration::from_millis(22));
                let sr = engine.active_sample_rate();
                if sr > 0 {
                    analyzer.set_sample_rate(sr);
                }
                analyzer.poll_from_ringbuf(&mut cons, &mut bars);
                let _ = ch.send(bars.to_vec());
            }
        });
}
