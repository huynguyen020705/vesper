//! Real-time FFT IPC Channel streaming and offline Spectrogram Inspector commands.

use std::path::PathBuf;

use tauri::ipc::Channel;
use tauri::State;

use crate::audio::analysis::{compute_offline_spectrogram, SpectrogramData};
use crate::state::AppState;

#[tauri::command]
pub fn subscribe_fft(state: State<'_, AppState>, generation: u64, channel: Channel<Vec<u8>>) {
    state.fft_channel.lock().subscribe(generation, channel);
}

#[tauri::command]
pub fn unsubscribe_fft(state: State<'_, AppState>, generation: u64) {
    state.fft_channel.lock().unsubscribe(generation);
}

#[tauri::command]
pub async fn inspect_spectrogram(
    state: State<'_, AppState>,
    track_id: i64,
) -> Result<SpectrogramData, String> {
    let track = state
        .db
        .get_track_by_id(track_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "track not found".to_owned())?;
    let path = PathBuf::from(track.path);

    tokio::task::spawn_blocking(move || compute_offline_spectrogram(&path, 256, 128))
        .await
        .map_err(|e| format!("spectrogram task panicked: {e}"))?
        .map_err(|e| e.to_string())
}
