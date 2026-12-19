export type PlaybackState = "Stopped" | "Playing" | "Paused";
export type OutputMode = "WasapiExclusive" | "WasapiShared";
export type FilterPhase = "LinearPhase" | "MinimumPhase";
export type FilterRollOff = "Steep" | "Gentle";
export type DitherMode = "Off" | "Tpdf";
export type ReplayGainMode = "Off" | "Track" | "Album";
export type DsdMode = "DoP" | "Pcm";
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

export interface DspConfig {
  hard_bypass: boolean;
  upsampling: UpsamplingMode;
  filter_phase: FilterPhase;
  filter_roll_off: FilterRollOff;
  dither: DitherMode;
  replay_gain: ReplayGainMode;
  eq: EqConfig;
}

export interface AudioConfig {
  device_id: string | null;
  output_mode: OutputMode;
  buffer_ms: number;
  dsd_mode: DsdMode;
  shared_volume_linear: number;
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
}

export interface SignalNode {
  stage: string;
  label: string;
  detail: string;
  status: NodeStatus;
}

export interface SignalPath {
  classification: SignalQuality;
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
  lines: LyricLine[];
}

export interface ScanProgress {
  scanned: number;
  total: number;
  currentFile: string;
}

export interface PlayerSnapshot {
  state: PlaybackState;
  currentTrack: TrackRecord | null;
  queue: TrackRecord[];
  currentIndex: number | null;
  shuffle: boolean;
  repeat: RepeatMode;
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

export type NavView =
  | "albums"
  | "artists"
  | "folders"
  | "playlists"
  | "favorites"
  | "tracks";

export type DrawerKind = "output" | "signal" | "eq" | "lyrics-queue" | null;
export type LyricsQueueTab = "lyrics" | "queue";
export type TrackSortField = "title" | "artist" | "album";
