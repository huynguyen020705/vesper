import type { UpsamplingMode } from "./types";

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
