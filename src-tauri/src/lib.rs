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

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use parking_lot::{Condvar, Mutex};
use ringbuf::traits::Consumer;
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WindowEvent};

use crate::audio::analysis::{RealtimeFftAnalyzer, FFT_BANDS};
use crate::audio::{AudioEngine, AudioEngineEvent, PlaybackState};
use crate::config::PersistedConfig;
use crate::library::auto_dj::SplitMix64;
use crate::library::db::LibraryDb;
use crate::library::watcher::LibraryWatcher;
use crate::state::{AppState, PlayQueue};

/// Launches the Vesper Tauri v2 desktop application.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            platform::taskbar_island::restore_main_window(app, false);
            if args.len() > 1 {
                let _ = platform::open_paths::handle_external_paths(app, &args[1..]);
            }
        }))
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_denylist(&[platform::taskbar_island::ISLAND_WINDOW_LABEL])
                .build(),
        )
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle();
                let state = app.state::<AppState>();
                if state.app_exiting.load(Ordering::Relaxed) {
                    return;
                }
                match window.label() {
                    "main" => {
                        let behavior = state.taskbar_island_config.lock().close_behavior;
                        if platform::taskbar_island::should_hide_to_tray(
                            behavior,
                            state.engine.is_playing(),
                        ) {
                            api.prevent_close();
                            platform::taskbar_island::hide_main_to_tray(app);
                        } else {
                            platform::taskbar_island::exit_app(app);
                        }
                    }
                    platform::taskbar_island::ISLAND_WINDOW_LABEL => {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                    _ => {}
                }
            }
        })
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
            let auto_dj = Mutex::new(persisted.auto_dj.sanitized());
            let auto_dj_rng = Mutex::new(SplitMix64::from_entropy());
            let taskbar_island_config = Mutex::new(persisted.taskbar_island.sanitized());
            let island_controller = Arc::new(platform::taskbar_island::TaskbarIslandController::new());
            let db = Arc::new(
                LibraryDb::open(&db_path)
                    .map_err(|e| format!("failed to open library database: {e}"))?,
            );
            let _ = db.migrate_external_covers_to_cache(&covers_dir);
            let _ = db.prune_non_audio_tracks();

            for folder in &persisted.watched_folders {
                let _ = db.add_watched_folder(folder);
            }

            let engine = Arc::new(AudioEngine::new(persisted.audio));
            let queue = Arc::new(Mutex::new(PlayQueue::default()));
            let fft_channels = Arc::new(Mutex::new(HashMap::<String, state::FftChannelSlot>::new()));
            let fft_wake = Arc::new(Condvar::new());
            let is_scanning = Arc::new(AtomicBool::new(false));
            let is_analyzing = Arc::new(AtomicBool::new(false));
            let cancel_analysis = Arc::new(AtomicBool::new(false));

            // Handle cold-start File Association / Open With CLI arguments.
            let startup_args: Vec<String> = std::env::args().skip(1).collect();

            // Restore the previous listening session lazily in Paused state when no CLI file was launched.
            let mut restored_pos_ms = 0_u64;
            let mut has_restored = false;
            if startup_args.is_empty()
                && let Some(ref sess) = persisted.last_session
            {
                let fetched_tracks = db
                    .get_tracks_by_ids(&sess.track_ids)
                    .unwrap_or_default();
                let by_id: HashMap<i64, crate::library::TrackRecord> =
                    fetched_tracks.into_iter().map(|t| (t.id, t)).collect();
                let mut restored_entries = Vec::with_capacity(sess.track_ids.len());
                let mut mapped_cur: Option<usize> = None;
                for (i, &id) in sess.track_ids.iter().enumerate() {
                    if let Some(t) = by_id.get(&id) {
                        if i == sess.current_index {
                            mapped_cur = Some(restored_entries.len());
                        }
                        restored_entries.push(state::QueueEntry {
                            track: t.clone(),
                            origin: sess.origin_at(i),
                        });
                    }
                }
                if !restored_entries.is_empty() {
                    let cur = mapped_cur.unwrap_or(0).min(restored_entries.len() - 1);
                    let dur = restored_entries[cur].track.duration_ms;
                    let pos = sess.position_ms.min(dur);
                    let mut q = queue.lock();
                    q.set_entries(restored_entries, cur);
                    q.shuffle = sess.shuffle;
                    q.repeat = sess.repeat;
                    restored_pos_ms = pos;
                    has_restored = true;
                }
            }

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
                auto_dj,
                auto_dj_rng,
                taskbar_island_config,
                island_controller,
                main_visible: AtomicBool::new(true),
                app_exiting: AtomicBool::new(false),
                watcher: Mutex::new(watcher),
                fft_channels: Arc::clone(&fft_channels),
                fft_wake: Arc::clone(&fft_wake),
                restored_position_ms: AtomicU64::new(restored_pos_ms),
                has_restored_session: AtomicBool::new(has_restored),
                is_scanning,
                rescan_pending: Arc::new(AtomicBool::new(false)),
                rescan_force_pending: Arc::new(AtomicBool::new(false)),
                is_analyzing,
                cancel_analysis,
                play_session: Mutex::new(state::PlaySessionTracker::default()),
                booklet_cache: Arc::new(Mutex::new(state::BookletDirCache::default())),
                config_path,
                covers_dir,
                smtc: smtc.clone(),
            };

            if has_restored
                && let Some(track) = app_state.queue.lock().current().cloned()
            {
                smtc.set_track(&track);
                smtc.set_state(PlaybackState::Paused);
                smtc.set_timeline(restored_pos_ms, track.duration_ms);
            }

            app.manage(app_state);

            // Create Taskbar Dynamic Island overlay window & start its idle-sleeping watcher.
            platform::taskbar_island::create_island_window(&app_handle)?;
            platform::taskbar_island::spawn_watcher(app_handle.clone());
            platform::taskbar_island::sync_island_state(&app_handle);

            // Build monochrome HiDPI Windows System Tray icon & context menu.
            setup_tray(&app_handle)?;

            // Spawn background bridge threads.
            spawn_event_bridge(
                app_handle.clone(),
                Arc::clone(&engine),
                smtc,
                Arc::clone(&fft_wake),
            );
            spawn_progress_ticker(app_handle.clone(), Arc::clone(&engine));
            spawn_fft_streamer(Arc::clone(&engine), fft_channels, fft_wake);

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
            // Playback & Auto-DJ
            commands::playback::get_player_snapshot,
            commands::playback::play_queue,
            commands::playback::play_next_in_queue,
            commands::playback::queue_last_in_queue,
            commands::playback::remove_from_queue,
            commands::playback::toggle_play,
            commands::playback::seek_track,
            commands::playback::next_track,
            commands::playback::prev_track,
            commands::playback::set_shared_volume,
            commands::playback::set_shuffle,
            commands::playback::set_repeat,
            commands::playback::get_auto_dj_config,
            commands::playback::update_auto_dj_config,
            commands::playback::toggle_auto_dj,
            commands::playback::regenerate_auto_dj_upcoming,
            commands::playback::seed_auto_dj_from_track,
            commands::playback::set_track_exclude_from_auto_dj,
            commands::playback::set_album_exclude_from_auto_dj,
            commands::playback::get_excluded_auto_dj_tracks,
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
            commands::audio_settings::get_taskbar_island_config,
            commands::audio_settings::update_taskbar_island_config,
            commands::audio_settings::set_taskbar_island_expanded,
            commands::audio_settings::set_taskbar_island_offset_x,
            commands::audio_settings::show_main_window,
            commands::audio_settings::show_taskbar_island_menu,
            commands::audio_settings::quit_app,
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
            commands::library::set_lyrics_offset,
            commands::library::get_embedded_lyrics,
            commands::library::start_loudness_scan,
            commands::library::cancel_loudness_scan,
            commands::library::analyze_single_track,
            commands::library::edit_track_tags,
            commands::library::edit_album_tags,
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
            commands::library::get_booklet_info,
            commands::library::read_booklet_page,
            commands::library::open_booklet_external,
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
                    platform::taskbar_island::restore_main_window(app, false);
                }
                "toggle" => state.toggle_play_or_restore(),
                "next" => {
                    let _ = state.advance_next_track(app);
                }
                "quit" => platform::taskbar_island::exit_app(app),
                _ => {}
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                platform::taskbar_island::restore_main_window(tray.app_handle(), false);
            }
        })
        .build(app)?;
    Ok(())
}

fn spawn_event_bridge(
    app: AppHandle,
    engine: Arc<AudioEngine>,
    smtc: platform::smtc::SmtcController,
    fft_wake: Arc<Condvar>,
) {
    let rx = engine.subscribe_events();
    let _ = thread::Builder::new()
        .name("vesper-event-bridge".to_owned())
        .spawn(move || {
            while let Ok(evt) = rx.recv() {
                match &evt {
                    AudioEngineEvent::StateChanged { state } => {
                        let app_state = app.state::<AppState>();
                        app_state.on_playback_state_changed(*state);
                        smtc.set_state(*state);
                        if let Some(dur) = app_state.queue.lock().current().map(|t| t.duration_ms) {
                            smtc.set_timeline(engine.position_ms(), dur);
                        }
                        fft_wake.notify_all();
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
                    AudioEngineEvent::GaplessCommitted { .. } => {
                        app.state::<AppState>().on_gapless_committed();
                    }
                    AudioEngineEvent::TrackFinished { .. } => {
                        app.state::<AppState>().advance_on_track_finished(&app);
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
                if !engine.is_playing() {
                    last_ms = u64::MAX;
                    // Sleep completely on Condvar while Stopped/Paused (zero idle CPU wakeups).
                    if !engine.wait_while_not_playing() {
                        break;
                    }
                    continue;
                }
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
                thread::sleep(Duration::from_millis(100));
            }
        });
}

fn spawn_fft_streamer(
    engine: Arc<AudioEngine>,
    channels_map: Arc<Mutex<HashMap<String, state::FftChannelSlot>>>,
    fft_wake: Arc<Condvar>,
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
                let active_channels: Vec<tauri::ipc::Channel<Vec<u8>>> = {
                    let mut map = channels_map.lock();
                    loop {
                        let channels: Vec<tauri::ipc::Channel<Vec<u8>>> = map
                            .values()
                            .filter_map(|slot| slot.channel.clone())
                            .collect();
                        if engine.is_playing() && !channels.is_empty() {
                            break channels;
                        }
                        while cons.pop_slice(&mut drain) > 0 {}
                        // Park deeply until playback starts, a window subscribes, or engine shuts down.
                        if engine.is_shutdown() {
                            return;
                        }
                        fft_wake.wait(&mut map);
                        if engine.is_shutdown() {
                            return;
                        }
                    }
                };
                // ~45 fps binary fan-out to subscribed windows (`main` / `taskbar-island`).
                thread::sleep(Duration::from_millis(22));
                if !engine.is_playing() {
                    continue;
                }
                let sr = engine.fft_sample_rate();
                if sr > 0 {
                    analyzer.set_sample_rate(sr);
                }
                analyzer.poll_from_ringbuf(&mut cons, &mut bars);
                let frame = bars.to_vec();
                for ch in active_channels {
                    let _ = ch.send(frame.clone());
                }
            }
        });
}
