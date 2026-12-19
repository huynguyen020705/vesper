//! DSP bypass, 10-band Parametric EQ, AutoEQ import/export, and ReplayGain IPC commands.

use std::fs;

use tauri::State;

use crate::audio::dsp::eq::{export_autoeq_txt, parse_autoeq_txt};
use crate::audio::types::{AudioConfig, EqConfig, ReplayGainMode};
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
pub fn update_eq(state: State<'_, AppState>, eq: EqConfig) -> Result<AudioConfig, String> {
    let mut cfg = state.engine.config();
    cfg.dsp.eq = eq;
    state
        .engine
        .update_config(cfg.clone())
        .map_err(|e| e.to_string())?;
    state.save_config();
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
