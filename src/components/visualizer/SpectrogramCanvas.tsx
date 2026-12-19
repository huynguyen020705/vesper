import { useEffect, useRef } from "react";
import type { SpectrogramData } from "@/lib/types";
import { formatDurationMs } from "@/lib/format";

interface SpectrogramCanvasProps {
  data: SpectrogramData;
}

/** Maps normalized dB intensity [0..255] onto an obsidian → indigo → emerald → silver palette. */
function colorForIntensity(v: number): [number, number, number] {
  const t = v / 255;
  if (t < 0.25) {
    const k = t / 0.25;
    return [10 + k * 25, 11 + k * 20, 13 + k * 60];
  }
  if (t < 0.55) {
    const k = (t - 0.25) / 0.3;
    return [35 + k * 94, 31 + k * 109, 73 + k * 175];
  }
  if (t < 0.82) {
    const k = (t - 0.55) / 0.27;
    return [129 - k * 77, 140 + k * 71, 248 - k * 95];
  }
  const k = (t - 0.82) / 0.18;
  return [52 + k * 191, 211 + k * 33, 153 + k * 93];
}

export function SpectrogramCanvas({ data }: SpectrogramCanvasProps) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    canvas.width = data.width;
    canvas.height = data.height;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    const img = ctx.createImageData(data.width, data.height);
    for (let col = 0; col < data.width; col++) {
      for (let row = 0; row < data.height; row++) {
        // Flip vertically so 0 Hz is at the bottom and Nyquist at the top.
        const val = data.bins[col * data.height + row] ?? 0;
        const [r, g, b] = colorForIntensity(val);
        const y = data.height - 1 - row;
        const idx = (y * data.width + col) * 4;
        img.data[idx] = r;
        img.data[idx + 1] = g;
        img.data[idx + 2] = b;
        img.data[idx + 3] = 255;
      }
    }
    ctx.putImageData(img, 0, 0);
  }, [data]);

  const nyquistKhz = data.sampleRate / 2000;
  const isLikelyLossless = data.cutoffHz >= Math.min(20_000, data.sampleRate * 0.43);

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
        <div className="flex items-center gap-3 tabular-mono text-[#8A8F98]">
          <span>SR: {(data.sampleRate / 1000).toFixed(1)} kHz</span>
          <span>Nyquist: {nyquistKhz.toFixed(1)} kHz</span>
          <span>Len: {formatDurationMs(data.durationMs)}</span>
        </div>
        <span
          className={
            isLikelyLossless
              ? "inline-flex items-center gap-1.5 rounded-md border border-[#34D399]/30 bg-[#34D399]/10 px-2 py-0.5 text-[11px] font-medium text-[#34D399] tabular-mono"
              : "inline-flex items-center gap-1.5 rounded-md border border-[#FBBF24]/30 bg-[#FBBF24]/10 px-2 py-0.5 text-[11px] font-medium text-[#FBBF24] tabular-mono"
          }
        >
          Cutoff ~{(data.cutoffHz / 1000).toFixed(1)} kHz ·{" "}
          {isLikelyLossless ? "True Full-Band" : "Possible Shelf/Lossy"}
        </span>
      </div>

      <div className="relative rounded-xl border border-white/[0.08] bg-[#0A0B0D] overflow-hidden">
        <canvas
          ref={canvasRef}
          className="w-full h-[220px] block"
          style={{ imageRendering: "auto" }}
        />
        <div className="pointer-events-none absolute inset-y-2 left-2 flex flex-col justify-between text-[10px] tabular-mono text-[#F3F4F6]/70 drop-shadow">
          <span>{nyquistKhz.toFixed(0)} kHz</span>
          <span>{(nyquistKhz * 0.5).toFixed(0)} kHz</span>
          <span>0 Hz</span>
        </div>
      </div>
    </div>
  );
}
