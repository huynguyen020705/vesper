import { memo, useEffect, useRef } from "react";
import { subscribeFftFrames } from "@/lib/fftHub";

interface MiniSpectrumCanvasProps {
  active: boolean;
  onClick?: () => void;
}

const BARS = 24;

/**
 * Minimalist 24-bar FFT Canvas directly driven by binary Tauri IPC Channel frames.
 * - Zero React state updates per frame.
 * - Automatically halts rAF when idle & settled (0% idle GPU/CPU).
 * - Automatically pauses when window is hidden/minimized to tray.
 */
export const MiniSpectrumCanvas = memo(function MiniSpectrumCanvas({
  active,
  onClick,
}: MiniSpectrumCanvasProps) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const latestBinsRef = useRef<Uint8Array>(new Uint8Array(64));
  const lastFrameAtRef = useRef<number>(0);
  const displayRef = useRef<Float32Array>(new Float32Array(BARS));

  useEffect(() => {
    if (!active) {
      latestBinsRef.current.fill(0);
      lastFrameAtRef.current = 0;
      return;
    }
    return subscribeFftFrames((bins) => {
      latestBinsRef.current = bins;
      lastFrameAtRef.current = performance.now();
    });
  }, [active]);

  useEffect(() => {
    let rafId = 0;
    let running = false;

    const drawFrame = (): boolean => {
      const canvas = canvasRef.current;
      if (!canvas) return false;
      const ctx = canvas.getContext("2d");
      if (!ctx) return false;

      const dpr = window.devicePixelRatio || 1;
      const w = 72;
      const h = 22;
      if (canvas.width !== w * dpr || canvas.height !== h * dpr) {
        canvas.width = w * dpr;
        canvas.height = h * dpr;
        ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      }

      ctx.clearRect(0, 0, w, h);
      const bins = latestBinsRef.current;
      const disp = displayRef.current;
      const fresh = active && performance.now() - lastFrameAtRef.current < 450;
      const stride = Math.max(1, Math.floor(bins.length / BARS));
      const gap = 1;
      const barW = (w - gap * (BARS - 1)) / BARS;
      let maxEnergy = 0;

      for (let i = 0; i < BARS; i++) {
        let maxVal = 0;
        for (let j = 0; j < stride; j++) {
          const v = bins[i * stride + j] ?? 0;
          if (v > maxVal) maxVal = v;
        }
        const target = fresh ? maxVal / 255 : 0;
        disp[i] = target > disp[i] ? target : disp[i] * 0.84 + target * 0.16;
        if (disp[i] > maxEnergy) maxEnergy = disp[i];
        const barH = Math.max(2, disp[i] * (h - 2));
        const x = i * (barW + gap);
        const y = h - barH;
        ctx.fillStyle =
          disp[i] > 0.65
            ? "#818CF8"
            : disp[i] > 0.25
              ? "rgba(129, 140, 248, 0.6)"
              : "rgba(243, 244, 246, 0.22)";
        ctx.fillRect(x, y, barW, barH);
      }

      return active || maxEnergy > 0.004;
    };

    const tick = () => {
      if (document.visibilityState === "hidden") {
        running = false;
        return;
      }
      const keepGoing = drawFrame();
      if (keepGoing) {
        rafId = requestAnimationFrame(tick);
      } else {
        running = false;
      }
    };

    const start = () => {
      if (!running && document.visibilityState !== "hidden") {
        running = true;
        rafId = requestAnimationFrame(tick);
      }
    };

    const onVisibility = () => {
      if (document.visibilityState === "visible") {
        start();
      } else if (running) {
        cancelAnimationFrame(rafId);
        running = false;
      }
    };

    document.addEventListener("visibilitychange", onVisibility);
    start();

    return () => {
      document.removeEventListener("visibilitychange", onVisibility);
      if (running) cancelAnimationFrame(rafId);
    };
  }, [active]);

  return (
    <button
      type="button"
      onClick={onClick}
      title="Open Signal Path & Spectrogram (S)"
      className="flex items-center rounded-md px-1.5 py-1 hover:bg-white/[0.05] transition-colors"
    >
      <canvas ref={canvasRef} className="w-[72px] h-[22px] block" />
    </button>
  );
});
