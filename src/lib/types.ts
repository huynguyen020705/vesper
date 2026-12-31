export type PlaybackState = "Stopped" | "Playing" | "Paused";
export type OutputMode = "WasapiExclusive" | "Asio" | "WasapiShared";
export type AudioDeviceBackend = "Wasapi" | "Asio";
export type VolumeMode =
  | "FixedFullScale"
  | "HardwareEndpoint"
  | "Software64BitDithered";
export type FilterPhase = "LinearPhase" | "MinimumPhase";
export type FilterRollOff = "Steep" | "Gentle";
export type DitherMode = "Off" | "Tpdf";
export type ReplayGainMode = "Off" | "Track" | "Album";
export type DsdMode = "DoP" | "NativeDsd" | "Pcm";
export type PcmToDsdRate = "Off" | "Dsd64" | "Dsd128" | "Dsd256";
export type PcmToDsdOrder = "Order5" | "Order7";
export type CrossfeedPreset = "Off" | "Default" | "ChuMoy" | "JanMeier" | "Custom";

export interface DsdPcmConfig {
  target_rate_hz: number;
  lowpass_hz: number;
  gain_db: number;
}

export interface PcmToDsdConfig {
  rate: PcmToDsdRate;
  order: PcmToDsdOrder;
}

export interface ConvolutionConfig {
  enabled: boolean;
  ir_path: string | null;
  gain_db: number;
  ir_channels: number;
  ir_sample_rate: number;
  ir_frames: number;
}

export interface CrossfeedConfig {
  preset: CrossfeedPreset;
  fcut_hz: number;
  feed_db: number;
}
export type RepeatMode = "off" | "all" | "one";
export type SignalQuality = "BitPerfect" | "Enhanced" | "Shared";
export type NodeStatus = "bitperfect" | "enhanced" | "shared" | "bypassed";
export type EqFilterType = "Peaking" | "LowShelf" | "HighShelf";

export type UpsamplingMode =
  | "Off"
  | "Integer2x"
  | "Integer4x"
  | { FixedRate: number };

export interface EqBand {
  enabled: boolean;
  filter_type: EqFilterType;
  freq_hz: number;
  gain_db: number;
  q: number;
}

export interface EqConfig {
  enabled: boolean;
  preamp_db: number;
  bands: EqBand[];
}

export interface MemoryPlayConfig {
  enabled: boolean;
  max_budget_mb: number;
}

export interface ClipTelemetry {
  clipCount: number;
  peakDbfs: number;
}

export interface DspConfig {
  hard_bypass: boolean;
  upsampling: UpsamplingMode;
  filter_phase: FilterPhase;
  filter_roll_off: FilterRollOff;
  dither: DitherMode;
  replay_gain: ReplayGainMode;
  headroom_db: number;
  dsd_pcm: DsdPcmConfig;
  pcm_to_dsd: PcmToDsdConfig;
  convolution: ConvolutionConfig;
  crossfeed: CrossfeedConfig;
  eq: EqConfig;
}

export interface AudioConfig {
  device_id: string | null;
  asio_device_id: string | null;
  output_mode: OutputMode;
  buffer_ms: number;
  dsd_mode: DsdMode;
  volume_mode: VolumeMode;
  exclusive_volume_linear: number;
  shared_volume_linear: number;
  memory_play: MemoryPlayConfig;
  dsp: DspConfig;
}

export interface AudioDeviceInfo {
  id: string;
  name: string;
  description: string;
  isDefault: boolean;
  supportedExclusiveRates: number[];
  mixRate: number;
  mixChannels: number;
  backend: AudioDeviceBackend;
  supportsNativeDsd: boolean;
  supportsHardwareVolume: boolean;
}

export interface SignalNode {
  stage: string;
  label: string;
  detail: string;
  status: NodeStatus;
}

export interface SignalPath {
  classification: SignalQuality;
  classificationDetail?: string | null;
  ramCached?: boolean;
  volumeControllable?: boolean;
  outputMode: OutputMode;
  deviceName: string;
  nodes: SignalNode[];
}

export interface TrackRecord {
  id: number;
  path: string;
  title: string;
  artist: string;
  albumArtist: string;
  album: string;
  trackNumber: number | null;
  discNumber: number | null;
  year: number | null;
  genre: string | null;
  codec: string;
  sampleRate: number;
  bitDepth: number;
  channels: number;
  bitrateKbps: number | null;
  durationMs: number;
  coverPath: string | null;
  isFavorite: boolean;
  cueStartFrame: number | null;
  cueEndFrame: number | null;
  replayGainTrackDb: number | null;
  replayGainAlbumDb: number | null;
  replayGainPeak: number | null;
  composer?: string | null;
  truePeakDbtp?: number | null;
  drScore?: number | null;
  albumDrScore?: number | null;
  canonicalAlbumKey?: string | null;
  editionLabel?: string | null;
  playCount?: number;
  lastPlayedAt?: number | null;
  bookletPath?: string | null;
  isoArea?: string | null;
  isoTrackIndex?: number | null;
  isoStartLsn?: number | null;
  isoEndLsn?: number | null;
  excludeFromAutoDj?: boolean;
}

export interface AlbumSummary {
  album: string;
  albumArtist: string;
  year: number | null;
  coverPath: string | null;
  trackCount: number;
  totalDurationMs: number;
  maxSampleRate: number;
  maxBitDepth: number;
  primaryCodec: string;
  canonicalAlbumKey?: string | null;
  editionLabel?: string | null;
  albumDrScore?: number | null;
  bookletPath?: string | null;
  editionCount?: number;
  allExcludedFromAutoDj?: boolean;
  excludedTrackCount?: number;
}

export interface ArtistSummary {
  artist: string;
  albumCount: number;
  trackCount: number;
  coverPath: string | null;
}

export interface PlaylistSummary {
  id: number;
  name: string;
  trackCount: number;
}

export interface FolderNode {
  path: string;
  name: string;
  trackCount: number;
  children: FolderNode[];
}

export interface LyricWord {
  timeMs: number;
  text: string;
}

export interface LyricLine {
  timeMs: number | null;
  text: string;
  words?: LyricWord[];
}

export interface LyricsPayload {
  synced: boolean;
  source: string;
  offsetMs?: number;
  lines: LyricLine[];
}

export interface ScanProgress {
  scanned: number;
  total: number;
  currentFile: string;
}

export type QueueOrigin = "user" | "autoDj";

export interface QueueEntry {
  track: TrackRecord;
  origin: QueueOrigin;
}

export interface QueueSnapshot {
  entries: QueueEntry[];
  currentIndex: number | null;
  autoDjEnabled: boolean;
  shuffle: boolean;
}

export type AutoDjSource =
  | { kind: "allLibrary" }
  | { kind: "smartPlaylist"; id: number }
  | { kind: "playlist"; id: number }
  | { kind: "folder"; path: string }
  | { kind: "favorites" };

export type AutoDjSelectionMode =
  | "balanced"
  | "preferFavorites"
  | "rediscover"
  | "recentlyAdded"
  | "highDynamicRange";

export type AutoDjUnit = "track" | "album";

export interface AutoDjConfig {
  enabled: boolean;
  source: AutoDjSource;
  customFilter: FocusFilter | null;
  selectionMode: AutoDjSelectionMode;
  unit: AutoDjUnit;
  initialSize: number;
  maintainUpcoming: number;
  retainHistory: number;
  minArtistGap: number;
  minAlbumGap: number;
  noRepeatTrackHours: number;
  similarityEnabled: boolean;
  sameGenreWeight: number;
  eraProximityWeight: number;
  drProximityWeight: number;
  sameSampleRateFamily: boolean;
  artistBias: number;
}

export interface PlayerSnapshot {
  state: PlaybackState;
  currentTrack: TrackRecord | null;
  queue: TrackRecord[];
  queueEntries: QueueEntry[];
  currentIndex: number | null;
  shuffle: boolean;
  repeat: RepeatMode;
  autoDjEnabled: boolean;
  positionMs: number;
}

export interface SpectrogramData {
  width: number;
  height: number;
  sampleRate: number;
  durationMs: number;
  cutoffHz: number;
  bins: number[];
}

export interface SmartPlaylist {
  id: number;
  name: string;
  rulesJson: string;
  createdAt: number;
  updatedAt: number;
}

export interface FocusFilter {
  codecs: string[];
  minBitDepth?: number | null;
  maxBitDepth?: number | null;
  minSampleRate?: number | null;
  maxSampleRate?: number | null;
  minDr?: number | null;
  maxDr?: number | null;
  minYear?: number | null;
  maxYear?: number | null;
  genres: string[];
  onlyFavorites: boolean;
  onlyHires: boolean;
  onlyDsd: boolean;
  minPlayCount?: number | null;
}

export interface PlayHistoryEntry {
  id: number;
  trackId: number;
  title: string;
  artist: string;
  album: string;
  codec: string;
  playedAt: number;
  durationPlayedMs: number;
}

export interface CodecListeningStat {
  codec: string;
  plays: number;
  totalMs: number;
}

export interface ListeningStats {
  totalPlays: number;
  totalDurationMs: number;
  topArtists: [string, number][];
  topAlbums: [string, string, number][];
  byCodec: CodecListeningStat[];
}

export interface TagEditPayload {
  title: string;
  artist: string;
  albumArtist: string;
  album: string;
  composer?: string | null;
  year?: number | null;
  genre?: string | null;
  trackNumber?: number | null;
  discNumber?: number | null;
  embeddedLyrics?: string | null;
  coverImagePath?: string | null;
  removeCover: boolean;
}

export interface AlbumTagEditPayload {
  album?: string | null;
  albumArtist?: string | null;
  composer?: string | null;
  year?: number | null;
  genre?: string | null;
  coverImagePath?: string | null;
  removeCover: boolean;
}

export interface BatchTagEditResult {
  updated: number;
  skippedVirtual: number;
  failed: number;
}

export interface M3uImportResult {
  playlist: PlaylistSummary;
  matched: number;
  missing: number;
}

export type BookletKind = "pdf" | "images";

export interface BookletInfo {
  kind: BookletKind;
  path: string;
  pageCount: number;
  pageNames: string[];
}

export interface FetchedLyricsResult {
  synced: boolean;
  lrcContent: string;
  savedPath: string | null;
  payload?: LyricsPayload | null;
  warning?: string | null;
}

export interface UpdateCheckResult {
  currentVersion: string;
  latestVersion: string;
  updateAvailable: boolean;
  releaseUrl: string;
  notes: string;
  installerUrl: string | null;
  installerName: string | null;
  checksumsUrl: string | null;
}

export interface AnalysisProgress {
  analyzed: number;
  total: number;
  currentTitle: string;
  running: boolean;
}

export type NavView =
  | "albums"
  | "artists"
  | "folders"
  | "playlists"
  | "favorites"
  | "tracks"
  | "history";

export type CloseBehavior = "whenPlaying" | "always" | "exit";
export type IslandVisibilityMode = "whenMinimizedToTray" | "always" | "off";
export type IslandDisplayMode = "trackInfo" | "syncedLyrics";

export interface TaskbarIslandConfig {
  closeBehavior: CloseBehavior;
  visibilityMode: IslandVisibilityMode;
  displayMode: IslandDisplayMode;
  hoverExpandEnabled: boolean;
  showMiniFft: boolean;
  widthPx: number;
  offsetXPx: number | null;
}

export type DrawerKind = "output" | "signal" | "eq" | "lyrics-queue" | null;
export type OutputDrawerTab = "output" | "upscaling" | "island";
export type LyricsQueueTab = "lyrics" | "queue" | "auto-dj";
export type TrackSortField = "title" | "artist" | "album";
