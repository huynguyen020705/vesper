import { Channel, convertFileSrc, invoke } from "@tauri-apps/api/core";
import type {
  AlbumSummary,
  ArtistSummary,
  AudioConfig,
  AudioDeviceInfo,
  AutoDjConfig,
  ClipTelemetry,
  CrossfeedConfig,
  DitherMode,
  DsdMode,
  DsdPcmConfig,
  EqConfig,
  FetchedLyricsResult,
  FilterPhase,
  FilterRollOff,
  FocusFilter,
  FolderNode,
  ListeningStats,
  LyricsPayload,
  M3uImportResult,
  MemoryPlayConfig,
  OutputMode,
  PcmToDsdConfig,
  PlayHistoryEntry,
  PlayerSnapshot,
  PlaylistSummary,
  QueueSnapshot,
  RepeatMode,
  ReplayGainMode,
  SignalPath,
  SmartPlaylist,
  SpectrogramData,
  TagEditPayload,
  TaskbarIslandConfig,
  TrackRecord,
  UpdateCheckResult,
  UpsamplingMode,
  VolumeMode,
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
  // Playback & Auto-DJ
  getPlayerSnapshot: () => invoke<PlayerSnapshot>("get_player_snapshot"),
  playQueue: (trackIds: number[], startIndex: number) =>
    invoke<void>("play_queue", { trackIds, startIndex }),
  playNextInQueue: (trackId: number) =>
    invoke<void>("play_next_in_queue", { trackId }),
  queueLastInQueue: (trackId: number) =>
    invoke<void>("queue_last_in_queue", { trackId }),
  removeFromQueue: (index: number) =>
    invoke<QueueSnapshot>("remove_from_queue", { index }),
  togglePlay: () => invoke<void>("toggle_play"),
  seekTrack: (positionMs: number) =>
    invoke<void>("seek_track", { positionMs: Math.max(0, Math.round(positionMs)) }),
  nextTrack: () => invoke<void>("next_track"),
  prevTrack: () => invoke<void>("prev_track"),
  setSharedVolume: (linear: number, persist = true) =>
    invoke<void>("set_shared_volume", { linear, persist }),
  setShuffle: (shuffle: boolean) => invoke<void>("set_shuffle", { shuffle }),
  setRepeat: (mode: RepeatMode) => invoke<void>("set_repeat", { mode }),
  getAutoDjConfig: () => invoke<AutoDjConfig>("get_auto_dj_config"),
  updateAutoDjConfig: (config: AutoDjConfig) =>
    invoke<AutoDjConfig>("update_auto_dj_config", { config }),
  toggleAutoDj: (enabled: boolean) =>
    invoke<AutoDjConfig>("toggle_auto_dj", { enabled }),
  regenerateAutoDjUpcoming: () =>
    invoke<QueueSnapshot>("regenerate_auto_dj_upcoming"),
  seedAutoDjFromTrack: (trackId: number) =>
    invoke<QueueSnapshot>("seed_auto_dj_from_track", { trackId }),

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
  openAsioControlPanel: (deviceId: string | null) =>
    invoke<void>("open_asio_control_panel", { deviceId }),
  setMemoryPlay: (memoryPlay: MemoryPlayConfig) =>
    invoke<AudioConfig>("set_memory_play", { memoryPlay }),
  setVolumeMode: (mode: VolumeMode) =>
    invoke<AudioConfig>("set_volume_mode", { mode }),
  setExclusiveVolume: (volumeLinear: number, persist = true) =>
    invoke<AudioConfig>("set_exclusive_volume", { volumeLinear, persist }),
  getClipTelemetry: () => invoke<ClipTelemetry>("get_clip_telemetry"),
  resetClipCounter: () => invoke<ClipTelemetry>("reset_clip_counter"),
  openExternalPaths: (paths: string[]) =>
    invoke<number>("open_external_paths", { paths }),
  getTaskbarIslandConfig: () =>
    invoke<TaskbarIslandConfig>("get_taskbar_island_config"),
  updateTaskbarIslandConfig: (config: TaskbarIslandConfig) =>
    invoke<TaskbarIslandConfig>("update_taskbar_island_config", { config }),
  setTaskbarIslandExpanded: (expanded: boolean) =>
    invoke<void>("set_taskbar_island_expanded", { expanded }),
  setTaskbarIslandOffsetX: (offsetX: number | null, persist = true) =>
    invoke<TaskbarIslandConfig>("set_taskbar_island_offset_x", {
      offsetX,
      persist,
    }),
  showMainWindow: (openSettings = false) =>
    invoke<void>("show_main_window", { openSettings }),
  showTaskbarIslandMenu: () => invoke<void>("show_taskbar_island_menu"),
  quitApp: () => invoke<void>("quit_app"),

  // DSP
  setDspBypass: (bypass: boolean) =>
    invoke<AudioConfig>("set_dsp_bypass", { bypass }),
  updateEq: (eq: EqConfig, persist = true) =>
    invoke<AudioConfig>("update_eq", { eq, persist }),
  setHeadroomDb: (headroomDb: number, persist = true) =>
    invoke<AudioConfig>("set_headroom_db", { headroomDb, persist }),
  setReplayGainMode: (mode: ReplayGainMode) =>
    invoke<AudioConfig>("set_replaygain_mode", { mode }),
  importAutoEq: (path: string) => invoke<AudioConfig>("import_autoeq", { path }),
  exportAutoEq: (path: string) => invoke<void>("export_autoeq", { path }),
  setDsdPcmConfig: (dsdPcm: DsdPcmConfig) =>
    invoke<AudioConfig>("set_dsd_pcm_config", { dsdPcm }),
  setPcmToDsd: (pcmToDsd: PcmToDsdConfig) =>
    invoke<AudioConfig>("set_pcm_to_dsd", { pcmToDsd }),
  loadConvolutionIr: (path: string) =>
    invoke<AudioConfig>("load_convolution_ir", { path }),
  setConvolutionConfig: (enabled: boolean, gainDb: number, persist = true) =>
    invoke<AudioConfig>("set_convolution_config", { enabled, gainDb, persist }),
  clearConvolutionIr: () => invoke<AudioConfig>("clear_convolution_ir"),
  setCrossfeedConfig: (crossfeed: CrossfeedConfig, persist = true) =>
    invoke<AudioConfig>("set_crossfeed_config", { crossfeed, persist }),

  // Library
  getWatchedFolders: () => invoke<string[]>("get_watched_folders"),
  addMusicFolder: (path: string) => invoke<number>("add_music_folder", { path }),
  removeMusicFolder: (path: string) =>
    invoke<void>("remove_music_folder", { path }),
  rescanLibrary: (force = false) => invoke<void>("rescan_library", { force }),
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
  getLyrics: (trackId: number, path?: string | null) =>
    invoke<LyricsPayload>("get_lyrics", { trackId, path: path ?? null }),
  setLyricsOffset: (trackId: number, offsetMs: number, path?: string | null) =>
    invoke<LyricsPayload | null>("set_lyrics_offset", {
      trackId,
      path: path ?? null,
      offsetMs: Math.round(offsetMs),
    }),
  getEmbeddedLyrics: (trackId: number) =>
    invoke<string | null>("get_embedded_lyrics", { trackId }),
  startLoudnessScan: (force = false) =>
    invoke<void>("start_loudness_scan", { force }),
  cancelLoudnessScan: () => invoke<void>("cancel_loudness_scan"),
  analyzeSingleTrack: (trackId: number) =>
    invoke<TrackRecord>("analyze_single_track", { trackId }),
  editTrackTags: (trackId: number, payload: TagEditPayload) =>
    invoke<TrackRecord>("edit_track_tags", { trackId, payload }),
  editAlbumTags: (trackIds: number[], payload: import("./types").AlbumTagEditPayload) =>
    invoke<import("./types").BatchTagEditResult>("edit_album_tags", { trackIds, payload }),
  getAlbumEditions: (canonicalKey: string) =>
    invoke<AlbumSummary[]>("get_album_editions", { canonicalKey }),
  queryFocusTracks: (filter: FocusFilter) =>
    invoke<TrackRecord[]>("query_focus_tracks", { filter }),
  getSmartPlaylists: () => invoke<SmartPlaylist[]>("get_smart_playlists"),
  createSmartPlaylist: (name: string, filter: FocusFilter) =>
    invoke<SmartPlaylist>("create_smart_playlist", { name, filter }),
  deleteSmartPlaylist: (id: number) =>
    invoke<void>("delete_smart_playlist", { id }),
  getSmartPlaylistTracks: (id: number) =>
    invoke<TrackRecord[]>("get_smart_playlist_tracks", { id }),
  importM3u8Playlist: (path: string) =>
    invoke<M3uImportResult>("import_m3u8_playlist", { path }),
  exportM3u8Playlist: (playlistId: number, path: string) =>
    invoke<void>("export_m3u8_playlist", { playlistId, path }),
  getPlayHistory: (limit = 100) =>
    invoke<PlayHistoryEntry[]>("get_play_history", { limit }),
  getListeningStats: () => invoke<ListeningStats>("get_listening_stats"),
  fetchAndSaveLyrics: (trackId: number, saveLocal = true) =>
    invoke<FetchedLyricsResult>("fetch_and_save_lyrics", { trackId, saveLocal }),
  checkForUpdates: () => invoke<UpdateCheckResult>("check_for_updates"),
  installUpdate: (installerUrl: string, installerName: string, checksumsUrl: string) =>
    invoke<void>("install_update", { installerUrl, installerName, checksumsUrl }),
  stageCoverPreview: (sourcePath: string) =>
    invoke<string>("stage_cover_preview", { sourcePath }),
  getBookletInfo: (bookletPath: string) =>
    invoke<import("./types").BookletInfo>("get_booklet_info", { bookletPath }),
  readBookletPage: (bookletPath: string, pageIndex: number) =>
    invoke<ArrayBuffer>("read_booklet_page", { bookletPath, pageIndex }),
  openBookletExternal: (bookletPath: string) =>
    invoke<void>("open_booklet_external", { bookletPath }),
  setTrackExcludeFromAutoDj: (trackId: number, excluded: boolean) =>
    invoke<TrackRecord>("set_track_exclude_from_auto_dj", { trackId, excluded }),
  setAlbumExcludeFromAutoDj: (album: string, albumArtist: string, excluded: boolean) =>
    invoke<number>("set_album_exclude_from_auto_dj", { album, albumArtist, excluded }),
  getExcludedAutoDjTracks: () =>
    invoke<TrackRecord[]>("get_excluded_auto_dj_tracks"),

  // Analysis
  subscribeFft: (generation: number, onFrame: (bins: Uint8Array) => void) => {
    const channel = new Channel<number[]>();
    channel.onmessage = (payload) => {
      onFrame(Uint8Array.from(payload));
    };
    return invoke<void>("subscribe_fft", { generation, channel });
  },
  unsubscribeFft: (generation: number) =>
    invoke<void>("unsubscribe_fft", { generation }),
  inspectSpectrogram: (trackId: number, path?: string | null) =>
    invoke<SpectrogramData>("inspect_spectrogram", { trackId, path: path ?? null }),
};
