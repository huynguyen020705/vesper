//! Real-time FFT IPC Channel streaming and offline Spectrogram Inspector commands.

use std::path::PathBuf;

use tauri::ipc::Channel;
use tauri::{State, WebviewWindow};

use crate::audio::analysis::{compute_offline_spectrogram, SpectrogramData};
use crate::state::AppState;

#[tauri::command]
pub fn subscribe_fft(
    window: WebviewWindow,
    state: State<'_, AppState>,
    generation: u64,
    channel: Channel<Vec<u8>>,
) {
    state
        .fft_channels
        .lock()
        .entry(window.label().to_owned())
        .or_default()
        .subscribe(generation, channel);
}

#[tauri::command]
pub fn unsubscribe_fft(window: WebviewWindow, state: State<'_, AppState>, generation: u64) {
    let mut map = state.fft_channels.lock();
    if let Some(slot) = map.get_mut(window.label()) {
        slot.unsubscribe(generation);
        if slot.channel.is_none() {
            map.remove(window.label());
        }
    }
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
