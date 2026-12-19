import { Channel, convertFileSrc, invoke } from "@tauri-apps/api/core";
import type {
  AlbumSummary,
  ArtistSummary,
  AudioConfig,
  AudioDeviceInfo,
  DitherMode,
  DsdMode,
  EqConfig,
  FilterPhase,
  FilterRollOff,
  FolderNode,
  LyricsPayload,
  OutputMode,
  PlayerSnapshot,
  PlaylistSummary,
  RepeatMode,
  ReplayGainMode,
  SignalPath,
  SpectrogramData,
  TrackRecord,
  UpsamplingMode,
} from "./types";

export function coverUrl(path: string | null): string | null {
  if (!path) return null;
  try {
    return convertFileSrc(path);
  } catch {
    return null;
  }
}

export const api = {
  // Playback
  getPlayerSnapshot: () => invoke<PlayerSnapshot>("get_player_snapshot"),
  playQueue: (trackIds: number[], startIndex: number) =>
    invoke<void>("play_queue", { trackIds, startIndex }),
  playNextInQueue: (trackId: number) =>
    invoke<void>("play_next_in_queue", { trackId }),
  togglePlay: () => invoke<void>("toggle_play"),
  seekTrack: (positionMs: number) =>
    invoke<void>("seek_track", { positionMs: Math.max(0, Math.round(positionMs)) }),
  nextTrack: () => invoke<void>("next_track"),
  prevTrack: () => invoke<void>("prev_track"),
  setSharedVolume: (linear: number) =>
    invoke<void>("set_shared_volume", { linear }),
  setShuffle: (shuffle: boolean) => invoke<void>("set_shuffle", { shuffle }),
  setRepeat: (mode: RepeatMode) => invoke<void>("set_repeat", { mode }),

  // Audio Settings
  listAudioDevices: () => invoke<AudioDeviceInfo[]>("list_audio_devices"),
  getAudioConfig: () => invoke<AudioConfig>("get_audio_config"),
  getSignalPath: () => invoke<SignalPath | null>("get_signal_path"),
  setOutputDevice: (deviceId: string | null) =>
    invoke<AudioConfig>("set_output_device", { deviceId }),
  setOutputMode: (mode: OutputMode) =>
    invoke<AudioConfig>("set_output_mode", { mode }),
  setBufferMs: (bufferMs: number) =>
    invoke<AudioConfig>("set_buffer_ms", { bufferMs }),
  setDsdMode: (mode: DsdMode) => invoke<AudioConfig>("set_dsd_mode", { mode }),
  setUpsampling: (
    upsampling: UpsamplingMode,
    filterPhase: FilterPhase,
    filterRollOff: FilterRollOff,
    dither: DitherMode,
  ) =>
    invoke<AudioConfig>("set_upsampling", {
      upsampling,
      filterPhase,
      filterRollOff,
      dither,
    }),

  // DSP
  setDspBypass: (bypass: boolean) =>
    invoke<AudioConfig>("set_dsp_bypass", { bypass }),
  updateEq: (eq: EqConfig) => invoke<AudioConfig>("update_eq", { eq }),
  setReplayGainMode: (mode: ReplayGainMode) =>
    invoke<AudioConfig>("set_replaygain_mode", { mode }),
  importAutoEq: (path: string) => invoke<AudioConfig>("import_autoeq", { path }),
  exportAutoEq: (path: string) => invoke<void>("export_autoeq", { path }),

  // Library
  getWatchedFolders: () => invoke<string[]>("get_watched_folders"),
  addMusicFolder: (path: string) => invoke<number>("add_music_folder", { path }),
  removeMusicFolder: (path: string) =>
    invoke<void>("remove_music_folder", { path }),
  rescanLibrary: () => invoke<void>("rescan_library"),
  getAlbums: () => invoke<AlbumSummary[]>("get_albums"),
  getAlbumTracks: (album: string, albumArtist: string) =>
    invoke<TrackRecord[]>("get_album_tracks", { album, albumArtist }),
  getArtists: () => invoke<ArtistSummary[]>("get_artists"),
  getAllTracks: () => invoke<TrackRecord[]>("get_all_tracks"),
  getFavoriteTracks: () => invoke<TrackRecord[]>("get_favorite_tracks"),
  getFolderTree: () => invoke<FolderNode[]>("get_folder_tree"),
  getTracksInFolder: (folder: string) =>
    invoke<TrackRecord[]>("get_tracks_in_folder", { folder }),
  searchLibrary: (query: string) =>
    invoke<TrackRecord[]>("search_library", { query }),
  toggleFavorite: (trackId: number) =>
    invoke<boolean>("toggle_favorite", { trackId }),
  getPlaylists: () => invoke<PlaylistSummary[]>("get_playlists"),
  createPlaylist: (name: string) =>
    invoke<PlaylistSummary>("create_playlist", { name }),
  deletePlaylist: (playlistId: number) =>
    invoke<void>("delete_playlist", { playlistId }),
  addTrackToPlaylist: (playlistId: number, trackId: number) =>
    invoke<void>("add_track_to_playlist", { playlistId, trackId }),
  removeTrackFromPlaylist: (playlistId: number, trackId: number) =>
    invoke<void>("remove_track_from_playlist", { playlistId, trackId }),
  getPlaylistTracks: (playlistId: number) =>
    invoke<TrackRecord[]>("get_playlist_tracks", { playlistId }),
  getLyrics: (trackId: number) => invoke<LyricsPayload>("get_lyrics", { trackId }),

  // Analysis
  subscribeFft: (onFrame: (bins: Uint8Array) => void) => {
    const channel = new Channel<number[]>();
    channel.onmessage = (payload) => {
      onFrame(Uint8Array.from(payload));
    };
    return invoke<void>("subscribe_fft", { channel });
  },
  unsubscribeFft: () => invoke<void>("unsubscribe_fft"),
  inspectSpectrogram: (trackId: number) =>
    invoke<SpectrogramData>("inspect_spectrogram", { trackId }),
};
