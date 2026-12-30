import type { TrackRecord, UpsamplingMode } from "./types";

const DISC_FOLDER_RE = /^(?:cd|disc|disk)[\s._-]*0*([1-9]\d?)$/i;

/**
 * Resolves a track's 1-based disc number from metadata, falling back to its
 * immediate parent folder name (e.g. `CD 1`, `Disc 02`, `disk_3`), and finally `1`.
 */
export function resolveTrackDiscNumber(
  track: Pick<TrackRecord, "discNumber" | "path">,
): number {
  if (typeof track.discNumber === "number" && track.discNumber > 0) {
    return track.discNumber;
  }
  const parts = track.path.split(/[/\\]/).filter(Boolean);
  if (parts.length >= 2) {
    const parent = parts[parts.length - 2].trim();
    const match = DISC_FOLDER_RE.exec(parent);
    if (match) {
      const parsed = Number(match[1]);
      if (Number.isInteger(parsed) && parsed >= 1 && parsed <= 99) {
        return parsed;
      }
    }
  }
  return 1;
}

export function formatDurationMs(ms: number): string {
  if (!Number.isFinite(ms) || ms < 0) return "0:00";
  const totalSec = Math.floor(ms / 1000);
  const hours = Math.floor(totalSec / 3600);
  const mins = Math.floor((totalSec % 3600) / 60);
  const secs = totalSec % 60;
  if (hours > 0) {
    return `${hours}:${String(mins).padStart(2, "0")}:${String(secs).padStart(2, "0")}`;
  }
  return `${mins}:${String(secs).padStart(2, "0")}`;
}

export function formatKhz(rateHz: number): string {
  if (rateHz >= 1_000_000) {
    const mult = Math.round(rateHz / 44_100);
    return `DSD${mult}`;
  }
  if (rateHz % 1000 === 0) {
    return `${rateHz / 1000}KHZ`;
  }
  return `${(rateHz / 1000).toFixed(1)}KHZ`;
}

export function formatKhzShort(rateHz: number): string {
  if (rateHz >= 1_000_000) {
    return `DSD${Math.round(rateHz / 44_100)}`;
  }
  if (rateHz % 1000 === 0) {
    return `${rateHz / 1000}k`;
  }
  return `${(rateHz / 1000).toFixed(1)}k`;
}

export function formatTrackBadge(
  codec: string,
  bitDepth: number,
  sampleRate: number,
): string {
  const c = codec.toUpperCase();
  if (c === "DSF" || c === "DFF" || sampleRate >= 1_000_000) {
    return `${c} · ${formatKhz(sampleRate)}`;
  }
  return `${c} · ${bitDepth}-BIT / ${formatKhz(sampleRate)}`;
}

export function formatUpsamplingLabel(mode: UpsamplingMode): string {
  if (mode === "Off") return "Off (Bit-Perfect)";
  if (mode === "Integer2x") return "2× Integer";
  if (mode === "Integer4x") return "4× Integer";
  return `Fixed ${formatKhzShort(mode.FixedRate)}Hz`;
}

export function isHiRes(bitDepth: number, sampleRate: number): boolean {
  return bitDepth > 16 || sampleRate > 48_000;
}

export function pluralize(count: number, singular: string): string {
  return `${count} ${count === 1 ? singular : `${singular}s`}`;
}

const ARTIST_SPLIT_RE =
  /\s+(?:featuring|feat\.?|ft\.?|with|vs\.?|×|x|&|\+|\/)\s+|[;,]/i;

/**
 * Matches a track's artist / albumArtist tag against a consolidated Artist row
 * so solo and featured tracks (e.g. `"Wren Evans"` & `"Wren Evans; itsnk"`) all appear.
 */
export function matchesArtistName(raw: string, selectedArtist: string): boolean {
  const target = selectedArtist.trim().toLowerCase();
  if (!target) return false;
  const trimmed = raw.trim().toLowerCase();
  if (trimmed === target) return true;
  const tokens = raw
    .split(ARTIST_SPLIT_RE)
    .map((p) => p.trim().replace(/^[\[(]+|[\])]+$/g, "").trim().toLowerCase())
    .filter(Boolean);
  return tokens.includes(target);
}
