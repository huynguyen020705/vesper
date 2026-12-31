import { memo, useCallback, useEffect, useRef, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  Activity,
  ArrowDown,
  AudioLines,
  ChevronDown,
  Disc3,
  Heart,
  ListMusic,
  Lock,
  Maximize,
  Minimize,
  Pause,
  Play,
  Repeat,
  Repeat1,
  Shuffle,
  SkipBack,
  SkipForward,
  SlidersHorizontal,
  Sparkles,
  Volume2,
  VolumeX,
  X,
} from "lucide-react";
import { toast } from "sonner";
import { subscribeFftFrames } from "@/lib/fftHub";
import { api, coverUrl } from "@/lib/tauri";
import { formatDurationMs, formatKhzShort, formatTrackBadge, isHiRes } from "@/lib/format";
import type { LyricsPayload } from "@/lib/types";
import { cn } from "@/lib/utils";
import { useAudioConfigStore } from "@/stores/useAudioConfigStore";
import { useLibraryStore } from "@/stores/useLibraryStore";
import { usePlayerStore } from "@/stores/usePlayerStore";
import { useProgressStore } from "@/stores/useProgressStore";
import { useUiStore } from "@/stores/useUiStore";
import { SyncedLyricsPanel } from "@/components/drawers/LyricsQueueDrawer";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Slider } from "@/components/ui/slider";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";

const WIDE_BARS = 48;

/** Wide 48-bar real-time FFT spectrum using the shared ref-counted `fftHub`. */
const WideSpectrumCanvas = memo(function WideSpectrumCanvas({
  active,
}: {
  active: boolean;
}) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const latestBinsRef = useRef<Uint8Array>(new Uint8Array(64));
  const lastFrameAtRef = useRef<number>(0);
  const displayRef = useRef<Float32Array>(new Float32Array(WIDE_BARS));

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

      const rect = canvas.getBoundingClientRect();
      const w = Math.max(160, Math.round(rect.width));
      const h = 44;
      const dpr = window.devicePixelRatio || 1;
      if (canvas.width !== w * dpr || canvas.height !== h * dpr) {
        canvas.width = w * dpr;
        canvas.height = h * dpr;
        ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      }

      ctx.clearRect(0, 0, w, h);
      const bins = latestBinsRef.current;
      const disp = displayRef.current;
      const fresh = active && performance.now() - lastFrameAtRef.current < 450;
      const gap = 2;
      const barW = (w - gap * (WIDE_BARS - 1)) / WIDE_BARS;
      let maxEnergy = 0;

      for (let i = 0; i < WIDE_BARS; i++) {
        const srcIdx = Math.min(
          bins.length - 1,
          Math.floor((i / WIDE_BARS) * bins.length),
        );
        const target = fresh ? (bins[srcIdx] ?? 0) / 255 : 0;
        disp[i] = target > disp[i] ? target : disp[i] * 0.85 + target * 0.15;
        if (disp[i] > maxEnergy) maxEnergy = disp[i];
        const barH = Math.max(2, disp[i] * (h - 4));
        const x = i * (barW + gap);
        const y = h - barH;
        ctx.fillStyle =
          disp[i] > 0.65
            ? "#818CF8"
            : disp[i] > 0.3
              ? "rgba(129, 140, 248, 0.55)"
              : "rgba(243, 244, 246, 0.18)";
        ctx.fillRect(x, y, barW, barH);
      }

      return active || maxEnergy > 0.004;
    };

    const tick = () => {
      if (document.visibilityState === "hidden") {
        running = false;
        return;
      }
      if (drawFrame()) {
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
      if (document.visibilityState === "visible") start();
      else if (running) {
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
    <canvas
      ref={canvasRef}
      className="h-[44px] w-full max-w-[360px] block opacity-90"
    />
  );
});

const ImmersiveSeekBar = memo(function ImmersiveSeekBar() {
  const currentTrackId = usePlayerStore((s) => s.currentTrack?.id ?? null);
  const positionMs = useProgressStore((s) => s.positionMs);
  const durationMs = useProgressStore((s) => s.durationMs);
  const seek = usePlayerStore((s) => s.seek);
  const [draggingMs, setDraggingMs] = useState<number | null>(null);
  const max = Math.max(1, durationMs);
  const displayMs = draggingMs ?? positionMs;

  useEffect(() => {
    setDraggingMs(null);
  }, [currentTrackId]);

  return (
    <div className="flex w-full items-center gap-3">
      <span className="w-11 text-right text-[11px] tabular-mono text-[#8A8F98]">
        {formatDurationMs(displayMs)}
      </span>
      <Slider
        value={[Math.min(displayMs, max)]}
        max={max}
        step={250}
        onValueChange={(v) => {
          if (typeof v[0] === "number") setDraggingMs(v[0]);
        }}
        onValueCommit={(v) => {
          if (typeof v[0] === "number") {
            const target = v[0];
            setDraggingMs(null);
            void seek(target);
          }
        }}
        rangeClassName="bg-[#818CF8]"
      />
      <span className="w-11 text-right text-[11px] tabular-mono text-[#8A8F98]">
        {formatDurationMs(durationMs)}
      </span>
    </div>
  );
});

async function setOsFullscreen(target: boolean): Promise<void> {
  try {
    await getCurrentWindow().setFullscreen(target);
  } catch {
    if (target && !document.fullscreenElement) {
      await document.documentElement.requestFullscreen?.().catch(() => undefined);
    } else if (!target && document.fullscreenElement) {
      await document.exitFullscreen?.().catch(() => undefined);
    }
  }
}

export function NowPlayingView() {
  const open = useUiStore((s) => s.nowPlayingOpen);
  const setOpen = useUiStore((s) => s.setNowPlayingOpen);
  const activeDrawer = useUiStore((s) => s.activeDrawer);
  const toggleDrawer = useUiStore((s) => s.toggleDrawer);
  const openLyricsQueueTab = useUiStore((s) => s.openLyricsQueueTab);
  const mainVisible = useUiStore((s) => s.mainVisible);

  const currentTrack = usePlayerStore((s) => s.currentTrack);
  const state = usePlayerStore((s) => s.state);
  const queue = usePlayerStore((s) => s.queue);
  const queueEntries = usePlayerStore((s) => s.queueEntries);
  const currentIndex = usePlayerStore((s) => s.currentIndex);
  const shuffle = usePlayerStore((s) => s.shuffle);
  const autoDjEnabled = usePlayerStore((s) => s.autoDjEnabled);
  const repeat = usePlayerStore((s) => s.repeat);
  const playTracks = usePlayerStore((s) => s.playTracks);
  const removeFromQueue = usePlayerStore((s) => s.removeFromQueue);
  const togglePlay = usePlayerStore((s) => s.togglePlay);
  const next = usePlayerStore((s) => s.next);
  const prev = usePlayerStore((s) => s.prev);
  const cycleShuffleMode = usePlayerStore((s) => s.cycleShuffleMode);
  const cycleRepeat = usePlayerStore((s) => s.cycleRepeat);

  const config = useAudioConfigStore((s) => s.config);
  const signalPath = useAudioConfigStore((s) => s.signalPath);
  const clipTelemetry = useAudioConfigStore((s) => s.clipTelemetry);
  const resetClipCounter = useAudioConfigStore((s) => s.resetClipCounter);
  const setSharedVolume = useAudioConfigStore((s) => s.setSharedVolume);
  const setExclusiveVolume = useAudioConfigStore((s) => s.setExclusiveVolume);
  const toggleFavorite = useLibraryStore((s) => s.toggleFavorite);
  const trackInLib = useLibraryStore((s) =>
    currentTrack ? s.tracks.find((t) => t.id === currentTrack.id) : undefined,
  );

  const [panelTab, setPanelTab] = useState<"lyrics" | "queue" | "signal">("lyrics");
  const [lyricsState, setLyricsState] = useState<{
    trackId: number;
    payload: LyricsPayload | null;
  } | null>(null);
  const [isFullscreen, setIsFullscreen] = useState(false);
  const [chromeIdle, setChromeIdle] = useState(false);
  const idleTimerRef = useRef<number | null>(null);

  const trackId = currentTrack?.id ?? null;
  const trackPath = currentTrack?.path ?? null;

  useEffect(() => {
    if (!open || trackId === null) {
      setLyricsState(null);
      return;
    }
    let cancelled = false;
    void api
      .getLyrics(trackId, trackPath)
      .then((res) => {
        if (!cancelled) setLyricsState({ trackId, payload: res });
      })
      .catch(() => {
        if (!cancelled) setLyricsState({ trackId, payload: null });
      });
    return () => {
      cancelled = true;
    };
  }, [open, trackId, trackPath]);

  const isLyricsForCurrent = lyricsState !== null && lyricsState.trackId === trackId;
  const currentLyrics = isLyricsForCurrent ? lyricsState.payload : null;
  const hasLyrics = Boolean(currentLyrics && currentLyrics.lines.length > 0);
  const showRightPanel =
    panelTab !== "lyrics" ||
    hasLyrics ||
    (!isLyricsForCurrent && Boolean(lyricsState?.payload?.lines.length));

  const toggleFullscreen = useCallback(async () => {
    const nextState = !isFullscreen;
    setIsFullscreen(nextState);
    if (nextState) setPanelTab("lyrics");
    await setOsFullscreen(nextState);
  }, [isFullscreen]);

  const handleClose = useCallback(() => {
    if (isFullscreen) {
      setIsFullscreen(false);
      void setOsFullscreen(false);
    }
    setOpen(false);
  }, [isFullscreen, setOpen]);

  // Reset idle auto-hide timer on mouse movement while in fullscreen mode.
  const wakeChrome = useCallback(() => {
    setChromeIdle(false);
    if (idleTimerRef.current !== null) {
      window.clearTimeout(idleTimerRef.current);
      idleTimerRef.current = null;
    }
    if (isFullscreen) {
      idleTimerRef.current = window.setTimeout(() => {
        setChromeIdle(true);
      }, 3500);
    }
  }, [isFullscreen]);

  useEffect(() => {
    if (!isFullscreen) {
      setChromeIdle(false);
      if (idleTimerRef.current !== null) {
        window.clearTimeout(idleTimerRef.current);
        idleTimerRef.current = null;
      }
      return;
    }
    wakeChrome();
  }, [isFullscreen, wakeChrome]);

  // Keyboard `F` toggles fullscreen and `Esc` exits fullscreen before closing Now Playing.
  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      const tag = (e.target as HTMLElement | null)?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA") return;
      if (e.key === "f" || e.key === "F") {
        e.preventDefault();
        void toggleFullscreen();
      } else if (e.key === "Escape" && isFullscreen) {
        e.preventDefault();
        e.stopPropagation();
        setIsFullscreen(false);
        void setOsFullscreen(false);
      }
    };
    window.addEventListener("keydown", onKey, { capture: true });
    return () => window.removeEventListener("keydown", onKey, { capture: true });
  }, [open, isFullscreen, toggleFullscreen]);

  // Exit OS fullscreen safely if component closes.
  useEffect(() => {
    if (!open && isFullscreen) {
      setIsFullscreen(false);
      void setOsFullscreen(false);
    }
  }, [open, isFullscreen]);

  if (!open) return null;

  const isPlaying = state === "Playing";
  const isExclusive =
    config?.output_mode === "WasapiExclusive" || config?.output_mode === "Asio";
  const volumeLocked =
    signalPath?.volumeControllable !== undefined
      ? !signalPath.volumeControllable
      : isExclusive && config?.volume_mode === "FixedFullScale";
  const volume = isExclusive
    ? (config?.exclusive_volume_linear ?? 1)
    : (config?.shared_volume_linear ?? 1);
  const art = coverUrl(currentTrack?.coverPath ?? null);
  const isFav = trackInLib?.isFavorite ?? currentTrack?.isFavorite ?? false;

  const quality = signalPath?.classification;
  const badgeVariant =
    quality === "BitPerfect"
      ? "bitperfect"
      : quality === "Enhanced"
        ? "enhanced"
        : quality === "Shared"
          ? "shared"
          : "default";

  return (
    <div
      onMouseMove={wakeChrome}
      className="fixed inset-0 z-40 flex flex-col overflow-hidden bg-[#0A0B0D] text-[#F3F4F6]"
    >
      {/* Atmospheric blurred cover-art backdrop */}
      {art ? (
        <img
          src={art}
          alt=""
          aria-hidden
          className="pointer-events-none absolute inset-0 h-full w-full scale-125 object-cover opacity-[0.2] blur-[120px] transition-opacity duration-500"
        />
      ) : (
        <div
          aria-hidden
          className="pointer-events-none absolute inset-0 bg-[radial-gradient(circle_at_28%_40%,rgba(129,140,248,0.18),transparent_60%)]"
        />
      )}
      <div
        aria-hidden
        className="pointer-events-none absolute inset-0 bg-gradient-to-b from-[#0A0B0D]/60 via-[#0A0B0D]/78 to-[#0A0B0D]"
      />

      {/* Top Bar (auto-dims in fullscreen after 3.5s idle) */}
      <header
        className={cn(
          "relative z-10 flex h-14 shrink-0 items-center justify-between border-b border-white/[0.06] px-6 transition-opacity duration-500",
          isFullscreen && chromeIdle ? "opacity-15" : "opacity-100",
        )}
      >
        <div className="flex items-center gap-3 min-w-0">
          <Button
            variant="ghost"
            size="sm"
            onClick={handleClose}
            className="text-[#D1D5DB] hover:text-white"
            title="Back to Library (Esc / N)"
          >
            <ChevronDown className="h-4 w-4" strokeWidth={1.5} />
            <span>Library</span>
          </Button>
          {currentTrack && (
            <span className="hidden sm:inline truncate text-[11px] font-medium uppercase tracking-[0.08em] text-[#8A8F98]">
              {isFullscreen ? "Fullscreen · " : "Now Playing · "}
              {currentTrack.album}
            </span>
          )}
        </div>

        <div className="flex items-center gap-2">
          {signalPath && (
            <button
              type="button"
              onClick={() => toggleDrawer("signal")}
              className="hidden sm:inline-flex"
            >
              <Badge variant={badgeVariant}>
                {quality === "BitPerfect"
                  ? signalPath.classificationDetail
                    ? `BIT-PERFECT (${signalPath.classificationDetail})`
                    : "BIT-PERFECT"
                  : quality === "Enhanced"
                    ? signalPath.classificationDetail
                      ? `ENHANCED (${signalPath.classificationDetail})`
                      : "ENHANCED"
                    : "SHARED"}
                {currentTrack
                  ? ` · ${currentTrack.bitDepth > 1 ? `${currentTrack.bitDepth}/` : ""}${formatKhzShort(currentTrack.sampleRate)}`
                  : ""}
              </Badge>
            </button>
          )}
          <div className="flex items-center gap-0.5 border-l border-white/[0.08] pl-2">
            <Button
              variant="ghost"
              size="icon-sm"
              className={activeDrawer === "output" ? "text-[#818CF8] bg-white/[0.08]" : undefined}
              onClick={() => toggleDrawer("output")}
              title="Audio Output & Upscaling (O)"
            >
              <SlidersHorizontal className="h-4 w-4" strokeWidth={1.5} />
            </Button>
            <Button
              variant="ghost"
              size="icon-sm"
              className={activeDrawer === "eq" ? "text-[#818CF8] bg-white/[0.08]" : undefined}
              onClick={() => toggleDrawer("eq")}
              title="Parametric EQ (G)"
            >
              <AudioLines className="h-4 w-4" strokeWidth={1.5} />
            </Button>
            <Button
              variant="ghost"
              size="icon-sm"
              className={activeDrawer === "signal" ? "text-[#818CF8] bg-white/[0.08]" : undefined}
              onClick={() => toggleDrawer("signal")}
              title="Signal Path & Spectrogram (S)"
            >
              <Activity className="h-4 w-4" strokeWidth={1.5} />
            </Button>
            <Button
              variant="ghost"
              size="icon-sm"
              className={activeDrawer === "lyrics-queue" ? "text-[#818CF8] bg-white/[0.08]" : undefined}
              onClick={() => toggleDrawer("lyrics-queue")}
              title="Lyrics & Queue Drawer (L / Q)"
            >
              <ListMusic className="h-4 w-4" strokeWidth={1.5} />
            </Button>
            <Button
              variant="ghost"
              size="icon-sm"
              className={isFullscreen ? "text-[#818CF8] bg-white/[0.08]" : undefined}
              onClick={() => void toggleFullscreen()}
              title={isFullscreen ? "Exit Fullscreen (F / Esc)" : "Fullscreen Lyrics Mode (F)"}
            >
              {isFullscreen ? (
                <Minimize className="h-4 w-4" strokeWidth={1.5} />
              ) : (
                <Maximize className="h-4 w-4" strokeWidth={1.5} />
              )}
            </Button>
          </div>
        </div>
      </header>

      {/* Main Stage: Centered single-column hero when no lyrics, 2-column otherwise */}
      <div
        className={cn(
          "relative z-10 mx-auto min-h-0 w-full flex-1 px-8 py-6",
          showRightPanel
            ? cn(
                "grid grid-cols-1 gap-8",
                isFullscreen
                  ? "max-w-[1440px] lg:grid-cols-[minmax(360px,460px)_1fr] lg:gap-12"
                  : "max-w-[1220px] lg:grid-cols-[minmax(320px,430px)_1fr]",
              )
            : "flex flex-col items-center justify-center",
        )}
      >
        {/* Hero Art + Metadata + Wide Spectrum */}
        <div
          className={cn(
            "flex flex-col items-center justify-center text-center",
            showRightPanel && "lg:items-start lg:text-left",
          )}
        >
          <div
            className={cn(
              "relative overflow-hidden rounded-2xl border border-white/[0.12] bg-[#111317] shadow-[0_32px_90px_rgba(0,0,0,0.75)] transition-all duration-300",
              showRightPanel
                ? isFullscreen
                  ? "h-[min(420px,46vh)] w-[min(420px,46vh)]"
                  : "h-[min(340px,38vh)] w-[min(340px,38vh)]"
                : isFullscreen
                  ? "h-[min(460px,50vh)] w-[min(460px,50vh)]"
                  : "h-[min(380px,42vh)] w-[min(380px,42vh)]",
            )}
          >
            {art ? (
              <img src={art} alt="" className="h-full w-full object-cover" />
            ) : (
              <div className="flex h-full w-full items-center justify-center text-[#3A3E47]">
                <Disc3 className="h-20 w-20" strokeWidth={1.1} />
              </div>
            )}
          </div>

          <div
            className={cn(
              "mt-6 w-full space-y-2",
              showRightPanel ? "max-w-[380px]" : "max-w-[460px]",
            )}
          >
            <div
              className={cn(
                "flex items-start gap-3",
                showRightPanel ? "justify-between" : "justify-center",
              )}
            >
              <div className="min-w-0">
                <h1
                  className={cn(
                    "truncate font-semibold tracking-[-0.02em] text-[#F3F4F6]",
                    isFullscreen ? "text-[28px]" : "text-[24px]",
                  )}
                >
                  {currentTrack ? currentTrack.title : "Nothing Playing"}
                </h1>
                <p className="mt-0.5 truncate text-[14.5px] text-[#8A8F98]">
                  {currentTrack
                    ? `${currentTrack.artist} · ${currentTrack.album}`
                    : "Choose a track from your library"}
                </p>
              </div>
              {currentTrack && (
                <button
                  type="button"
                  onClick={() => void toggleFavorite(currentTrack.id)}
                  className={cn(
                    "mt-1 flex h-8 w-8 shrink-0 items-center justify-center rounded-full transition-colors hover:bg-white/[0.06]",
                    isFav ? "text-[#818CF8]" : "text-[#8A8F98]",
                  )}
                  title="Toggle Favorite"
                >
                  <Heart
                    className={cn("h-4 w-4", isFav && "fill-current")}
                    strokeWidth={1.5}
                  />
                </button>
              )}
            </div>

            {currentTrack && (
              <div
                className={cn(
                  "flex flex-wrap items-center justify-center gap-2 pt-1",
                  showRightPanel && "lg:justify-start",
                )}
              >
                <Badge
                  variant={
                    isHiRes(currentTrack.bitDepth, currentTrack.sampleRate)
                      ? "hires"
                      : "default"
                  }
                >
                  {formatTrackBadge(
                    currentTrack.codec,
                    currentTrack.bitDepth,
                    currentTrack.sampleRate,
                  )}
                </Badge>
                {currentTrack.year && (
                  <span className="text-[11px] tabular-mono text-[#5B6069]">
                    {currentTrack.year}
                  </span>
                )}
                {typeof (trackInLib?.drScore ?? currentTrack.drScore) === "number" && (
                  <Badge variant="bitperfect">
                    DR{trackInLib?.drScore ?? currentTrack.drScore}
                  </Badge>
                )}
                {!hasLyrics && (
                  <button
                    type="button"
                    onClick={() => {
                      toast.info("Searching LRCLIB for synced lyrics...");
                      void api
                        .fetchAndSaveLyrics(currentTrack.id, true)
                        .then((res) => {
                          const targetId = currentTrack.id;
                          const targetPath = currentTrack.path;
                          if (res.savedPath) {
                            void api.getLyrics(targetId, targetPath).then((reloaded) => {
                              setLyricsState({ trackId: targetId, payload: reloaded });
                            });
                            toast.success("Saved local lyrics (.lrc)");
                          } else if (res.payload) {
                            setLyricsState({ trackId: targetId, payload: res.payload });
                            if (res.warning) {
                              toast.info(res.warning);
                            } else {
                              toast.success("Loaded lyrics");
                            }
                          } else {
                            toast.success("Loaded lyrics");
                          }
                        })
                        .catch((e) => toast.error(String(e)));
                    }}
                    className="rounded-md border border-white/[0.1] bg-white/[0.04] px-2 py-0.5 text-[10.5px] font-medium text-[#8A8F98] hover:border-[#818CF8]/40 hover:text-[#F3F4F6] transition-colors"
                  >
                    Fetch .lrc
                  </button>
                )}
              </div>
            )}

            <div
              className={cn(
                "flex pt-3",
                showRightPanel ? "justify-center lg:justify-start" : "justify-center",
              )}
            >
              <WideSpectrumCanvas active={isPlaying && mainVisible} />
            </div>

            {/* Subtle companion toggles when centered (no lyrics) */}
            {!showRightPanel && (
              <div
                className={cn(
                  "flex items-center justify-center gap-1.5 pt-2 transition-opacity duration-500",
                  isFullscreen && chromeIdle ? "opacity-0" : "opacity-100",
                )}
              >
                <button
                  type="button"
                  onClick={() => setPanelTab("queue")}
                  className="rounded-lg px-2.5 py-1 text-[11.5px] font-medium text-[#8A8F98] hover:bg-white/[0.06] hover:text-[#F3F4F6] transition-colors"
                >
                  Up Next ({queue.length})
                </button>
                <span className="text-[#3A3E47]">·</span>
                <button
                  type="button"
                  onClick={() => setPanelTab("signal")}
                  className="rounded-lg px-2.5 py-1 text-[11.5px] font-medium text-[#8A8F98] hover:bg-white/[0.06] hover:text-[#F3F4F6] transition-colors"
                >
                  Signal Path
                </button>
              </div>
            )}
          </div>
        </div>

        {/* Right: Companion Panel (only shown when lyrics exist or user selects Queue / Signal Path) */}
        {showRightPanel && (
        <div
          className={cn(
            "flex min-h-0 flex-col overflow-hidden rounded-2xl transition-colors duration-300",
            isFullscreen
              ? "border border-transparent bg-transparent"
              : "border border-white/[0.07] bg-[#111317]/45 backdrop-blur-md",
          )}
        >
          <div
            className={cn(
              "flex items-center gap-1 border-b border-white/[0.06] px-4 py-2.5 transition-opacity duration-500",
              isFullscreen && chromeIdle ? "opacity-0" : "opacity-100",
            )}
          >
            {(
              [
                { id: "lyrics", label: "Lyrics" },
                { id: "queue", label: `Up Next (${queue.length})` },
                { id: "signal", label: "Signal Path" },
              ] as const
            ).map((tab) => (
              <button
                key={tab.id}
                type="button"
                onClick={() => setPanelTab(tab.id)}
                className={cn(
                  "rounded-lg px-3 py-1 text-xs font-medium transition-colors",
                  panelTab === tab.id
                    ? "bg-white/[0.08] text-[#F3F4F6]"
                    : "text-[#8A8F98] hover:text-[#F3F4F6]",
                )}
              >
                {tab.label}
              </button>
            ))}
          </div>

          <div className="min-h-0 flex-1 overflow-hidden px-4">
            {panelTab === "lyrics" && (
              <SyncedLyricsPanel
                trackId={currentTrack?.id ?? null}
                variant={isFullscreen ? "fullscreen" : "immersive"}
                preloadedLyrics={currentLyrics}
                onLyricsUpdated={(next) => {
                  if (currentTrack) {
                    setLyricsState({ trackId: currentTrack.id, payload: next });
                  }
                }}
              />
            )}

            {panelTab === "queue" && (
              <div className="h-full overflow-y-auto py-2 divide-y divide-white/[0.04]">
                {queueEntries.length === 0 ? (
                  <div className="flex h-full items-center justify-center text-sm text-[#5B6069]">
                    Queue is empty
                  </div>
                ) : (
                  queueEntries.map((entry, i) => {
                    const t = entry.track;
                    const isCurrent = i === currentIndex;
                    return (
                      <div
                        key={`${t.id}-${i}`}
                        className={cn(
                          "group flex w-full items-center justify-between rounded-lg px-3 py-2 text-left transition-colors hover:bg-white/[0.04]",
                          isCurrent
                            ? "bg-[#818CF8]/12 text-[#C7D2FE]"
                            : "text-[#D1D5DB]",
                        )}
                      >
                        <button
                          type="button"
                          onClick={() => void playTracks(queue, i)}
                          className="min-w-0 flex-1 pr-3 text-left"
                        >
                          <div className="flex items-center gap-1.5">
                            <span className="truncate text-[13.5px] font-medium">
                              {t.title}
                            </span>
                            {entry.origin === "autoDj" && (
                              <span className="shrink-0 rounded border border-[#818CF8]/35 bg-[#818CF8]/12 px-1 py-[1px] text-[9px] font-semibold tracking-[0.04em] text-[#A5B4FC]">
                                AUTO
                              </span>
                            )}
                          </div>
                          <div className="truncate text-[12px] text-[#8A8F98]">
                            {t.artist} · {t.album}
                          </div>
                        </button>
                        <div className="flex shrink-0 items-center gap-1.5">
                          <span className="text-[11px] tabular-mono text-[#8A8F98]">
                            {formatDurationMs(t.durationMs)}
                          </span>
                          {!isCurrent && (
                            <button
                              type="button"
                              onClick={() => void removeFromQueue(i)}
                              className="rounded p-0.5 text-[#5B6069] opacity-0 transition-opacity hover:bg-white/[0.08] hover:text-[#F3F4F6] group-hover:opacity-100"
                              title="Remove from queue"
                            >
                              <X className="h-3.5 w-3.5" strokeWidth={1.5} />
                            </button>
                          )}
                        </div>
                      </div>
                    );
                  })
                )}
              </div>
            )}

            {panelTab === "signal" && (
              <div className="h-full overflow-y-auto py-4 space-y-1.5">
                {!signalPath ? (
                  <div className="flex h-full items-center justify-center text-sm text-[#5B6069]">
                    Play a track to inspect the live native Rust signal path.
                  </div>
                ) : (
                  signalPath.nodes.map((node, i) => {
                    const dot =
                      node.status === "bitperfect"
                        ? "bg-[#34D399]"
                        : node.status === "enhanced"
                          ? "bg-[#60A5FA]"
                          : node.status === "shared"
                            ? "bg-[#FBBF24]"
                            : "bg-[#5B6069]";
                    return (
                      <div key={`${node.stage}-${i}`}>
                        <div className="flex items-center gap-3 rounded-xl border border-white/[0.07] bg-[#0A0B0D]/75 px-4 py-2.5">
                          <span className={cn("h-2 w-2 rounded-full", dot)} />
                          <div className="min-w-0">
                            <div className="flex items-center gap-2">
                              <span className="text-[10px] uppercase tracking-[0.06em] text-[#5B6069]">
                                {node.stage}
                              </span>
                              <span className="text-[13px] font-medium text-[#F3F4F6]">
                                {node.label}
                              </span>
                            </div>
                            <div className="text-[11.5px] tabular-mono text-[#8A8F98]">
                              {node.detail}
                            </div>
                          </div>
                        </div>
                        {i < signalPath.nodes.length - 1 && (
                          <div className="flex justify-center py-0.5 text-[#3A3E47]">
                            <ArrowDown className="h-3 w-3" strokeWidth={1.5} />
                          </div>
                        )}
                      </div>
                    );
                  })
                )}
              </div>
            )}
          </div>
        </div>
        )}
      </div>

      {/* Bottom Transport Console (auto-dims in fullscreen after 3.5s idle) */}
      <footer
        className={cn(
          "relative z-10 mx-auto w-full max-w-[920px] shrink-0 px-8 pb-7 pt-2 space-y-3 transition-opacity duration-500",
          isFullscreen && chromeIdle ? "opacity-15" : "opacity-100",
        )}
      >
        <ImmersiveSeekBar />

        <div className="flex items-center justify-between">
          <div className="hidden sm:flex w-32 items-center gap-2 text-[11px] tabular-mono text-[#8A8F98]">
            {config?.dsp.hard_bypass && (
              <Badge variant="bitperfect">Bypass</Badge>
            )}
            {clipTelemetry.clipCount > 0 && (
              <button
                type="button"
                onClick={() => void resetClipCounter()}
                title={`${clipTelemetry.clipCount} clipped samples (Peak ${clipTelemetry.peakDbfs.toFixed(1)} dBFS) — click to reset`}
                className="rounded border border-[#F87171]/40 bg-[#F87171]/15 px-1.5 py-0.5 text-[9.5px] font-semibold tabular-mono text-[#F87171] hover:bg-[#F87171]/25 transition-colors"
              >
                CLIP
              </button>
            )}
          </div>

          <div className="mx-auto flex items-center gap-3">
            <Button
              variant="ghost"
              size="icon"
              onClick={() => void cycleShuffleMode()}
              onContextMenu={(e) => {
                e.preventDefault();
                openLyricsQueueTab("auto-dj");
              }}
              className={cn(
                "relative",
                autoDjEnabled || shuffle ? "text-[#818CF8]" : undefined,
              )}
              title={
                autoDjEnabled
                  ? "Auto-DJ active — click to turn off, right-click for settings (Ctrl+B)"
                  : shuffle
                    ? "Shuffle active — click for Auto-DJ, right-click for Auto-DJ settings"
                    : "Off — click for Shuffle, right-click for Auto-DJ settings"
              }
            >
              {autoDjEnabled ? (
                <>
                  <Sparkles className="h-4 w-4" strokeWidth={1.5} />
                  <span className="absolute right-1.5 top-1.5 h-1.5 w-1.5 rounded-full bg-[#34D399]" />
                </>
              ) : (
                <Shuffle className="h-4 w-4" strokeWidth={1.5} />
              )}
            </Button>
            <Button
              variant="ghost"
              size="icon"
              onClick={() => void prev()}
              title="Previous (Shift+Left)"
            >
              <SkipBack className="h-5 w-5" strokeWidth={1.5} />
            </Button>
            <button
              type="button"
              onClick={() => void togglePlay()}
              className="flex h-12 w-12 items-center justify-center rounded-full bg-[#F3F4F6] text-[#0A0B0D] shadow-lg transition-transform hover:scale-105 active:scale-95"
              title="Play / Pause (Space)"
            >
              {isPlaying ? (
                <Pause className="h-5 w-5 fill-current" strokeWidth={1.5} />
              ) : (
                <Play className="h-5 w-5 fill-current ml-0.5" strokeWidth={1.5} />
              )}
            </button>
            <Button
              variant="ghost"
              size="icon"
              onClick={() => void next()}
              title="Next (Shift+Right)"
            >
              <SkipForward className="h-5 w-5" strokeWidth={1.5} />
            </Button>
            <Button
              variant="ghost"
              size="icon"
              onClick={() => void cycleRepeat()}
              className={repeat !== "off" ? "text-[#818CF8]" : undefined}
              title={`Repeat: ${repeat}`}
            >
              {repeat === "one" ? (
                <Repeat1 className="h-4 w-4" strokeWidth={1.5} />
              ) : (
                <Repeat className="h-4 w-4" strokeWidth={1.5} />
              )}
            </Button>
          </div>

          <Tooltip>
            <TooltipTrigger asChild>
              <div className="hidden sm:flex w-32 items-center justify-end gap-2">
                {volumeLocked ? (
                  <Lock className="h-3.5 w-3.5 shrink-0 text-[#34D399]" strokeWidth={1.5} />
                ) : volume < 0.01 ? (
                  <VolumeX className="h-3.5 w-3.5 shrink-0 text-[#8A8F98]" strokeWidth={1.5} />
                ) : (
                  <Volume2
                    className={cn(
                      "h-3.5 w-3.5 shrink-0",
                      isExclusive && config?.volume_mode === "Software64BitDithered"
                        ? "text-[#60A5FA]"
                        : isExclusive
                          ? "text-[#34D399]"
                          : "text-[#8A8F98]",
                    )}
                    strokeWidth={1.5}
                  />
                )}
                <Slider
                  disabled={volumeLocked}
                  value={[volumeLocked ? 100 : Math.round(volume * 100)]}
                  max={100}
                  step={1}
                  onValueChange={(v) => {
                    if (!volumeLocked && typeof v[0] === "number") {
                      if (isExclusive) {
                        void setExclusiveVolume(v[0] / 100, false);
                      } else {
                        void setSharedVolume(v[0] / 100, false);
                      }
                    }
                  }}
                  onValueCommit={(v) => {
                    if (!volumeLocked && typeof v[0] === "number") {
                      if (isExclusive) {
                        void setExclusiveVolume(v[0] / 100, true);
                      } else {
                        void setSharedVolume(v[0] / 100, true);
                      }
                    }
                  }}
                />
              </div>
            </TooltipTrigger>
            <TooltipContent>
              {volumeLocked
                ? config?.volume_mode === "Software64BitDithered"
                  ? "DSD DoP / Native stream locked — software volume disabled to preserve 1-bit stream"
                  : "Fixed 0 dB Bit-Perfect output — control volume on your DAC/amp"
                : isExclusive && config?.volume_mode === "HardwareEndpoint"
                  ? `DAC Hardware Volume (bit-exactness depends on DAC circuit): ${Math.round(volume * 100)}%`
                  : isExclusive && config?.volume_mode === "Software64BitDithered"
                    ? `64-bit Float Dithered Volume (Enhanced): ${Math.round(volume * 100)}%`
                    : `Shared volume: ${Math.round(volume * 100)}%`}
            </TooltipContent>
          </Tooltip>
        </div>
      </footer>
    </div>
  );
}
