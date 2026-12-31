//! Audio output device, WASAPI Exclusive, buffer, DSD, and upscaling IPC commands.

use tauri::{AppHandle, Emitter, Manager, State};

use crate::audio::output::{endpoint_volume, AudioDeviceInfo};
use crate::audio::types::{
    AudioConfig, ClipTelemetry, DitherMode, DsdMode, FilterPhase, FilterRollOff, MemoryPlayConfig,
    OutputMode, UpsamplingMode, VolumeMode,
};
use crate::audio::SignalPath;
use crate::platform::taskbar_island::{self, TaskbarIslandConfig};
use crate::state::AppState;

#[tauri::command]
pub fn list_audio_devices(state: State<'_, AppState>) -> Result<Vec<AudioDeviceInfo>, String> {
    state.engine.list_devices().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_audio_config(state: State<'_, AppState>) -> AudioConfig {
    state.engine.config()
}

#[tauri::command]
pub fn get_signal_path(state: State<'_, AppState>) -> Option<SignalPath> {
    state.engine.get_signal_path()
}

#[tauri::command]
pub fn set_output_device(
    state: State<'_, AppState>,
    device_id: Option<String>,
) -> Result<AudioConfig, String> {
    let mut cfg = state.engine.config();
    if let Some(ref id) = device_id
        && id.starts_with("asio:")
    {
        cfg.asio_device_id = Some(id.clone());
    } else {
        cfg.device_id = device_id;
    }
    state
        .engine
        .update_config(cfg.clone())
        .map_err(|e| e.to_string())?;
    state.save_config();
    Ok(cfg)
}

#[tauri::command]
pub fn set_output_mode(
    state: State<'_, AppState>,
    mode: OutputMode,
) -> Result<AudioConfig, String> {
    let mut cfg = state.engine.config();
    cfg.output_mode = mode;
    state
        .engine
        .update_config(cfg.clone())
        .map_err(|e| e.to_string())?;
    state.save_config();
    Ok(cfg)
}

#[tauri::command]
pub fn set_buffer_ms(state: State<'_, AppState>, buffer_ms: u32) -> Result<AudioConfig, String> {
    let mut cfg = state.engine.config();
    cfg.buffer_ms = buffer_ms.clamp(10, 200);
    state
        .engine
        .update_config(cfg.clone())
        .map_err(|e| e.to_string())?;
    state.save_config();
    Ok(cfg)
}

#[tauri::command]
pub fn set_dsd_mode(state: State<'_, AppState>, mode: DsdMode) -> Result<AudioConfig, String> {
    let mut cfg = state.engine.config();
    cfg.dsd_mode = mode;
    state
        .engine
        .update_config(cfg.clone())
        .map_err(|e| e.to_string())?;
    state.save_config();
    Ok(cfg)
}

#[tauri::command]
pub fn set_upsampling(
    state: State<'_, AppState>,
    upsampling: UpsamplingMode,
    filter_phase: FilterPhase,
    filter_roll_off: FilterRollOff,
    dither: DitherMode,
) -> Result<AudioConfig, String> {
    let mut cfg = state.engine.config();
    let enabling_upsampling =
        cfg.dsp.upsampling == UpsamplingMode::Off && upsampling != UpsamplingMode::Off;
    cfg.dsp.upsampling = upsampling;
    cfg.dsp.filter_phase = filter_phase;
    cfg.dsp.filter_roll_off = filter_roll_off;
    cfg.dsp.dither = dither;
    // Smart ISP headroom default when turning on upsampling from 0 dB.
    if enabling_upsampling && !cfg.dsp.hard_bypass && cfg.dsp.headroom_db.abs() < 1e-6 {
        cfg.dsp.headroom_db = -3.0;
    }
    state
        .engine
        .update_config(cfg.clone())
        .map_err(|e| e.to_string())?;
    state.save_config();
    Ok(cfg)
}

#[tauri::command]
pub fn open_asio_control_panel(
    app: AppHandle,
    state: State<'_, AppState>,
    device_id: Option<String>,
) -> Result<(), String> {
    let hwnd = app
        .get_webview_window("main")
        .and_then(|w| w.hwnd().ok())
        .map(|h| h.0 as isize)
        .unwrap_or(0);
    state
        .engine
        .open_asio_panel(device_id.as_deref(), hwnd)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn set_memory_play(
    state: State<'_, AppState>,
    memory_play: MemoryPlayConfig,
) -> Result<AudioConfig, String> {
    let mut cfg = state.engine.config();
    let clamped_budget = match memory_play.max_budget_mb {
        0..=512 => 512,
        513..=1024 => 1024,
        _ => 2048,
    };
    cfg.memory_play = MemoryPlayConfig {
        enabled: memory_play.enabled,
        max_budget_mb: clamped_budget,
    };
    state
        .engine
        .update_config(cfg.clone())
        .map_err(|e| e.to_string())?;
    state.save_config();
    Ok(cfg)
}

#[tauri::command]
pub fn set_volume_mode(
    state: State<'_, AppState>,
    mode: VolumeMode,
) -> Result<AudioConfig, String> {
    let mut cfg = state.engine.config();
    cfg.volume_mode = mode;
    if mode == VolumeMode::HardwareEndpoint
        && let Ok(hw_vol) = endpoint_volume::get_endpoint_volume(cfg.device_id.as_deref())
    {
        cfg.exclusive_volume_linear = hw_vol;
    } else if mode == VolumeMode::FixedFullScale {
        cfg.exclusive_volume_linear = 1.0;
    }
    state
        .engine
        .update_config(cfg.clone())
        .map_err(|e| e.to_string())?;
    state.save_config();
    Ok(cfg)
}

#[tauri::command]
pub fn set_exclusive_volume(
    state: State<'_, AppState>,
    volume_linear: f32,
    persist: Option<bool>,
) -> Result<AudioConfig, String> {
    let clamped = volume_linear.clamp(0.0, 1.0);
    let mut cfg = state.engine.config();
    let should_persist = persist.unwrap_or(true);
    match cfg.volume_mode {
        VolumeMode::FixedFullScale => Ok(cfg),
        VolumeMode::HardwareEndpoint => {
            endpoint_volume::set_endpoint_volume(cfg.device_id.as_deref(), clamped)
                .map_err(|e| e.to_string())?;
            cfg.exclusive_volume_linear = clamped;
            state.engine.set_exclusive_volume_live(clamped);
            state.engine.refresh_signal_path();
            if should_persist {
                state.save_config();
            }
            Ok(cfg)
        }
        VolumeMode::Software64BitDithered => {
            let prev_atten = cfg.exclusive_volume_linear < 0.9999;
            let next_atten = clamped < 0.9999;
            cfg.exclusive_volume_linear = clamped;
            state.engine.set_exclusive_volume_live(clamped);
            if prev_atten != next_atten {
                state
                    .engine
                    .update_config(cfg.clone())
                    .map_err(|e| e.to_string())?;
            } else {
                state.engine.refresh_signal_path();
            }
            if should_persist {
                state.save_config();
            }
            Ok(cfg)
        }
    }
}

#[tauri::command]
pub fn get_clip_telemetry(state: State<'_, AppState>) -> ClipTelemetry {
    state.engine.clip_telemetry()
}

#[tauri::command]
pub fn reset_clip_counter(app: AppHandle, state: State<'_, AppState>) -> ClipTelemetry {
    let t = state.engine.reset_clip_counter();
    let _ = app.emit("audio://clip-telemetry", t);
    t
}

#[tauri::command]
pub fn open_external_paths(app: AppHandle, paths: Vec<String>) -> Result<usize, String> {
    crate::platform::open_paths::handle_external_paths(&app, &paths)
}

#[tauri::command]
pub fn get_taskbar_island_config(app: AppHandle, state: State<'_, AppState>) -> TaskbarIslandConfig {
    let _ = app.emit_to(
        taskbar_island::ISLAND_WINDOW_LABEL,
        "ui://island-visibility",
        state.island_controller.is_actually_visible(),
    );
    state.taskbar_island_config.lock().clone()
}

#[tauri::command]
pub fn update_taskbar_island_config(
    app: AppHandle,
    state: State<'_, AppState>,
    config: TaskbarIslandConfig,
) -> Result<TaskbarIslandConfig, String> {
    let sanitized = config.sanitized();
    *state.taskbar_island_config.lock() = sanitized.clone();
    state.save_config();
    let _ = app.emit("ui://taskbar-island-config", &sanitized);
    taskbar_island::sync_island_state(&app);
    Ok(sanitized)
}

#[tauri::command]
pub fn set_taskbar_island_expanded(app: AppHandle, expanded: bool) {
    taskbar_island::set_expanded(&app, expanded);
}

#[tauri::command]
pub fn set_taskbar_island_offset_x(
    app: AppHandle,
    offset_x: Option<i32>,
    persist: Option<bool>,
) -> TaskbarIslandConfig {
    taskbar_island::set_offset_x(&app, offset_x, persist.unwrap_or(true))
}

#[tauri::command]
pub fn show_main_window(app: AppHandle, open_settings: Option<bool>) {
    taskbar_island::restore_main_window(&app, open_settings.unwrap_or(false));
}

#[tauri::command]
pub fn show_taskbar_island_menu(app: AppHandle) -> Result<(), String> {
    taskbar_island::show_native_context_menu(&app)
}

#[tauri::command]
pub fn quit_app(app: AppHandle) {
    taskbar_island::exit_app(&app);
}
