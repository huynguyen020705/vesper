//! DSP bypass, 10-band Parametric EQ, AutoEQ import/export, and ReplayGain IPC commands.

use std::fs;

use tauri::State;

use crate::audio::dsp::convolution::load_ir_wav;
use crate::audio::dsp::eq::{export_autoeq_txt, parse_autoeq_txt};
use crate::audio::types::{
    AudioConfig, ConvolutionConfig, CrossfeedConfig, DsdPcmConfig, EqConfig, PcmToDsdConfig,
    ReplayGainMode,
};
use crate::state::AppState;

#[tauri::command]
pub fn set_dsp_bypass(state: State<'_, AppState>, bypass: bool) -> Result<AudioConfig, String> {
    let mut cfg = state.engine.config();
    cfg.dsp.hard_bypass = bypass;
    state
        .engine
        .update_config(cfg.clone())
        .map_err(|e| e.to_string())?;
    state.save_config();
    Ok(cfg)
}

#[tauri::command]
pub fn update_eq(
    state: State<'_, AppState>,
    eq: EqConfig,
    persist: Option<bool>,
) -> Result<AudioConfig, String> {
    let mut cfg = state.engine.config();
    let enabling_eq = !cfg.dsp.eq.enabled && eq.enabled;
    cfg.dsp.eq = eq;
    // Smart ISP headroom default when enabling EQ from 0 dB.
    if enabling_eq && !cfg.dsp.hard_bypass && cfg.dsp.headroom_db.abs() < 1e-6 {
        cfg.dsp.headroom_db = -3.0;
    }
    state
        .engine
        .update_config(cfg.clone())
        .map_err(|e| e.to_string())?;
    if persist.unwrap_or(true) {
        state.save_config();
    }
    Ok(cfg)
}

#[tauri::command]
pub fn set_headroom_db(
    state: State<'_, AppState>,
    headroom_db: f64,
    persist: Option<bool>,
) -> Result<AudioConfig, String> {
    let mut cfg = state.engine.config();
    cfg.dsp.headroom_db = headroom_db.clamp(-6.0, 0.0);
    state
        .engine
        .update_config(cfg.clone())
        .map_err(|e| e.to_string())?;
    if persist.unwrap_or(true) {
        state.save_config();
    }
    Ok(cfg)
}

#[tauri::command]
pub fn set_replaygain_mode(
    state: State<'_, AppState>,
    mode: ReplayGainMode,
) -> Result<AudioConfig, String> {
    let mut cfg = state.engine.config();
    cfg.dsp.replay_gain = mode;
    state
        .engine
        .update_config(cfg.clone())
        .map_err(|e| e.to_string())?;
    state.save_config();
    Ok(cfg)
}

#[tauri::command]
pub fn import_autoeq(state: State<'_, AppState>, path: String) -> Result<AudioConfig, String> {
    let text = fs::read_to_string(&path).map_err(|e| format!("failed to read AutoEQ file: {e}"))?;
    let parsed = parse_autoeq_txt(&text).map_err(|e| e.to_string())?;
    let mut cfg = state.engine.config();
    cfg.dsp.eq = parsed;
    cfg.dsp.hard_bypass = false;
    state
        .engine
        .update_config(cfg.clone())
        .map_err(|e| e.to_string())?;
    state.save_config();
    Ok(cfg)
}

#[tauri::command]
pub fn export_autoeq(state: State<'_, AppState>, path: String) -> Result<(), String> {
    let cfg = state.engine.config();
    let content = export_autoeq_txt(&cfg.dsp.eq);
    fs::write(&path, content).map_err(|e| format!("failed to save AutoEQ file: {e}"))
}

#[tauri::command]
pub fn set_dsd_pcm_config(
    state: State<'_, AppState>,
    dsd_pcm: DsdPcmConfig,
) -> Result<AudioConfig, String> {
    let mut cfg = state.engine.config();
    cfg.dsp.dsd_pcm = DsdPcmConfig {
        target_rate_hz: match dsd_pcm.target_rate_hz {
            0..=100_000 => 88_200,
            100_001..=220_000 => 176_400,
            _ => 352_800,
        },
        lowpass_hz: match dsd_pcm.lowpass_hz {
            0..=26_000 => 24_000,
            26_001..=38_000 => 30_000,
            _ => 50_000,
        },
        gain_db: if dsd_pcm.gain_db >= 3.0 { 6.0 } else { 0.0 },
    };
    state
        .engine
        .update_config(cfg.clone())
        .map_err(|e| e.to_string())?;
    state.save_config();
    Ok(cfg)
}

#[tauri::command]
pub fn set_pcm_to_dsd(
    state: State<'_, AppState>,
    pcm_to_dsd: PcmToDsdConfig,
) -> Result<AudioConfig, String> {
    let mut cfg = state.engine.config();
    cfg.dsp.pcm_to_dsd = pcm_to_dsd;
    state
        .engine
        .update_config(cfg.clone())
        .map_err(|e| e.to_string())?;
    state.save_config();
    Ok(cfg)
}

#[tauri::command]
pub fn load_convolution_ir(
    state: State<'_, AppState>,
    path: String,
) -> Result<AudioConfig, String> {
    let (_planar, info) =
        load_ir_wav(std::path::Path::new(&path)).map_err(|e| e.to_string())?;
    let mut cfg = state.engine.config();
    let was_disabled = !cfg.dsp.convolution.enabled;
    cfg.dsp.convolution = ConvolutionConfig {
        enabled: true,
        ir_path: Some(path),
        gain_db: cfg.dsp.convolution.gain_db,
        ir_channels: info.channels,
        ir_sample_rate: info.sample_rate,
        ir_frames: info.frames,
    };
    if was_disabled && !cfg.dsp.hard_bypass && cfg.dsp.headroom_db.abs() < 1e-6 {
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
pub fn set_convolution_config(
    state: State<'_, AppState>,
    enabled: bool,
    gain_db: f64,
    persist: Option<bool>,
) -> Result<AudioConfig, String> {
    let mut cfg = state.engine.config();
    let enabling = enabled && !cfg.dsp.convolution.enabled;
    cfg.dsp.convolution.enabled = enabled && cfg.dsp.convolution.ir_path.is_some();
    cfg.dsp.convolution.gain_db = gain_db.clamp(-12.0, 6.0);
    if enabling && cfg.dsp.convolution.enabled && !cfg.dsp.hard_bypass && cfg.dsp.headroom_db.abs() < 1e-6 {
        cfg.dsp.headroom_db = -3.0;
    }
    state
        .engine
        .update_config(cfg.clone())
        .map_err(|e| e.to_string())?;
    if persist.unwrap_or(true) {
        state.save_config();
    }
    Ok(cfg)
}

#[tauri::command]
pub fn clear_convolution_ir(state: State<'_, AppState>) -> Result<AudioConfig, String> {
    let mut cfg = state.engine.config();
    cfg.dsp.convolution = ConvolutionConfig::default();
    state
        .engine
        .update_config(cfg.clone())
        .map_err(|e| e.to_string())?;
    state.save_config();
    Ok(cfg)
}

#[tauri::command]
pub fn set_crossfeed_config(
    state: State<'_, AppState>,
    crossfeed: CrossfeedConfig,
    persist: Option<bool>,
) -> Result<AudioConfig, String> {
    let mut cfg = state.engine.config();
    cfg.dsp.crossfeed = crossfeed;
    state
        .engine
        .update_config(cfg.clone())
        .map_err(|e| e.to_string())?;
    if persist.unwrap_or(true) {
        state.save_config();
    }
    Ok(cfg)
}
