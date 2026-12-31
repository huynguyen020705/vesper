import {
  memo,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type PointerEvent as ReactPointerEvent,
} from "react";
import { listen } from "@tauri-apps/api/event";
import {
  Disc3,
  GripVertical,
  Maximize2,
  MicVocal,
  Music2,
  Pause,
  Play,
  Settings2,
  Shuffle,
  SkipBack,
  SkipForward,
  Sparkles,
} from "lucide-react";
import {
  DEFAULT_ISLAND_PALETTE,
  extractInverseAlbumPalette,
  type IslandThemePalette,
} from "@/lib/albumColor";
import { subscribeFftFrames } from "@/lib/fftHub";
import { formatDurationMs, formatKhzShort } from "@/lib/format";
import { api, coverUrl } from "@/lib/tauri";
import type {
  LyricsPayload,
  PlaybackState,
  QueueSnapshot,
  SignalPath,
  TaskbarIslandConfig,
  TrackRecord,
} from "@/lib/types";
import { cn } from "@/lib/utils";
import { Slider } from "@/components/ui/slider";

const ISLAND_FFT_BARS = 10;

const DEFAULT_ISLAND_CONFIG: TaskbarIslandConfig = {
  closeBehavior: "whenPlaying",
  visibilityMode: "whenMinimizedToTray",
  displayMode: "syncedLyrics",
  hoverExpandEnabled: true,
  showMiniFft: true,
  widthPx: 380,
  offsetXPx: null,
};

/** Compact 10-bar FFT spectrum for the Taskbar Island (zero React re-renders per frame). */
const IslandMiniSpectrum = memo(function IslandMiniSpectrum({
  active,
  accentHex,
  accentBrightHex,
  isLightSurface,
}: {
  active: boolean;
  accentHex: string;
  accentBrightHex: string;
  isLightSurface: boolean;
}) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const latestBinsRef = useRef<Uint8Array>(new Uint8Array(64));
  const lastFrameAtRef = useRef<number>(0);
  const displayRef = useRef<Float32Array>(new Float32Array(ISLAND_FFT_BARS));
  const themeRef = useRef({ accentHex, accentBrightHex, isLightSurface });
  themeRef.current = { accentHex, accentBrightHex, isLightSurface };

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
      const w = 28;
      const h = 18;
      if (canvas.width !== w * dpr || canvas.height !== h * dpr) {
        canvas.width = w * dpr;
        canvas.height = h * dpr;
        ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      }

      ctx.clearRect(0, 0, w, h);
      const bins = latestBinsRef.current;
      const disp = displayRef.current;
      const fresh = active && performance.now() - lastFrameAtRef.current < 450;
      const stride = Math.max(1, Math.floor(bins.length / ISLAND_FFT_BARS));
      const gap = 1;
      const barW = (w - gap * (ISLAND_FFT_BARS - 1)) / ISLAND_FFT_BARS;
      let maxEnergy = 0;

      for (let i = 0; i < ISLAND_FFT_BARS; i++) {
        let peak = 0;
        for (let j = 0; j < stride; j++) {
          const v = bins[i * stride + j] ?? 0;
          if (v > peak) peak = v;
        }
        const target = fresh ? peak / 255 : 0;
        disp[i] = target > disp[i] ? target : disp[i] * 0.8 + target * 0.2;
        if (disp[i] > maxEnergy) maxEnergy = disp[i];
        const barH = Math.max(2, disp[i] * (h - 2));
        const x = i * (barW + gap);
        const y = h - barH;
        const theme = themeRef.current;
        ctx.fillStyle =
          disp[i] > 0.65
            ? theme.accentBrightHex
            : disp[i] > 0.25
              ? theme.accentHex
              : theme.isLightSurface
                ? "rgba(15, 23, 42, 0.25)"
                : "rgba(243, 244, 246, 0.32)";
        ctx.fillRect(x, y, barW, barH);
      }

      return active || maxEnergy > 0.005;
    };

    const tick = () => {
      if (drawFrame()) {
        rafId = requestAnimationFrame(tick);
      } else {
        running = false;
      }
    };

    if (!running) {
      running = true;
      rafId = requestAnimationFrame(tick);
    }

    return () => {
      if (running) cancelAnimationFrame(rafId);
    };
  }, [active]);

  return <canvas ref={canvasRef} className="block h-[18px] w-[28px] shrink-0" />;
});

/** Auto-scrolling single-line marquee shown only when content exceeds its container width. */
function MarqueeText({
  text,
  className,
}: {
  text: string;
  className?: string;
}) {
  const outerRef = useRef<HTMLDivElement | null>(null);
  const innerRef = useRef<HTMLSpanElement | null>(null);
  const [shiftPx, setShiftPx] = useState(0);

  useEffect(() => {
    const outer = outerRef.current;
    const inner = innerRef.current;
    if (!outer || !inner) return;
    const measure = () => {
      const overflow = inner.scrollWidth - outer.clientWidth;
      setShiftPx(overflow > 4 ? overflow + 8 : 0);
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(outer);
    return () => ro.disconnect();
  }, [text]);

  const durationSec = Math.max(6, Math.min(18, shiftPx / 18 + 4));

  return (
    <div ref={outerRef} className="min-w-0 flex-1 overflow-hidden whitespace-nowrap">
      <span
        ref={innerRef}
        className={cn(
          "inline-block",
          shiftPx > 0 && "vesper-marquee-active",
          className,
        )}
        style={
          shiftPx > 0
            ? ({
                "--vesper-marquee-shift": `-${shiftPx}px`,
                "--vesper-marquee-duration": `${durationSec.toFixed(1)}s`,
              } as React.CSSProperties)
            : undefined
        }
      >
        {text}
      </span>
    </div>
  );
}

/** 60fps interpolated clock local to the Island window so lyrics stay smooth. */
function useIslandClockMs(
  rawPos: number,
  playing: boolean,
  enabled: boolean,
  trackId: number | null,
): number {
  const anchorRef = useRef({ pos: rawPos, ts: performance.now() });
  const [clockMs, setClockMs] = useState(rawPos);

  useEffect(() => {
    anchorRef.current = { pos: 0, ts: performance.now() };
    setClockMs(0);
  }, [trackId]);

  useEffect(() => {
    anchorRef.current = { pos: rawPos, ts: performance.now() };
    setClockMs(rawPos);
  }, [rawPos]);

  useEffect(() => {
    if (!enabled || !playing) return;
    let rafId = 0;
    const step = () => {
      const elapsed = performance.now() - anchorRef.current.ts;
      setClockMs(anchorRef.current.pos + Math.min(elapsed, 260));
      rafId = requestAnimationFrame(step);
    };
    rafId = requestAnimationFrame(step);
    return () => cancelAnimationFrame(rafId);
  }, [enabled, playing]);

  return clockMs;
}

export function TaskbarIslandView() {
  const [playbackState, setPlaybackState] = useState<PlaybackState>("Stopped");
  const [currentTrack, setCurrentTrack] = useState<TrackRecord | null>(null);
  const [positionMs, setPositionMs] = useState(0);
  const [durationMs, setDurationMs] = useState(0);
  const [signalPath, setSignalPath] = useState<SignalPath | null>(null);
  const [shuffle, setShuffle] = useState(false);
  const [autoDjEnabled, setAutoDjEnabled] = useState(false);
  const [config, setConfig] = useState<TaskbarIslandConfig>(DEFAULT_ISLAND_CONFIG);
  const [islandVisible, setIslandVisible] = useState(false);
  const [expanded, setExpanded] = useState(false);
  const [draggingSeekMs, setDraggingSeekMs] = useState<number | null>(null);
  const [lyricsState, setLyricsState] = useState<{
    trackId: number;
    payload: LyricsPayload | null;
  } | null>(null);
  const [palette, setPalette] = useState<IslandThemePalette>(DEFAULT_ISLAND_PALETTE);

  const pillRef = useRef<HTMLDivElement | null>(null);
  const progressLayerRef = useRef<HTMLDivElement | null>(null);
  const lightningEdgeRef = useRef<HTMLDivElement | null>(null);
  const progressAnchorRef = useRef<{ pos: number; ts: number }>({ pos: 0, ts: performance.now() });
  const renderedPosRef = useRef<number>(0);
  const durationMsRef = useRef<number>(0);
  durationMsRef.current = durationMs;
  const positionMsRef = useRef<number>(0);
  positionMsRef.current = positionMs;
  const draggingSeekMsRef = useRef<number | null>(null);
  draggingSeekMsRef.current = draggingSeekMs;
  const isPlayingRef = useRef<boolean>(false);
  const dragRef = useRef<{
    pointerId: number;
    startScreenX: number;
    startOffset: number;
    moved: boolean;
    lastOffset: number;
  } | null>(null);
  const dragRafRef = useRef<number | null>(null);
  const pendingOffsetRef = useRef<number | null>(null);
  const configRef = useRef<TaskbarIslandConfig>(DEFAULT_ISLAND_CONFIG);
  configRef.current = config;

  // Hydrate initial state and subscribe to live backend events.
  // Bind listeners BEFORE invoking `getTaskbarIslandConfig` so initial visibility is never missed.
  useEffect(() => {
    let cancelled = false;
    const unlisteners: Array<() => void> = [];
    const register = (unsub: () => void) => {
      if (cancelled) {
        unsub();
      } else {
        unlisteners.push(unsub);
      }
    };
    const bind = async () => {
      register(
        await listen<PlaybackState>("player://state-changed", (e) => {
          setPlaybackState(e.payload);
        }),
      );
      register(
        await listen<TrackRecord>("player://track-changed", (e) => {
          setCurrentTrack(e.payload);
          setPositionMs(0);
          setDurationMs(e.payload.durationMs);
          setDraggingSeekMs(null);
        }),
      );
      register(
        await listen<TrackRecord>("player://track-metadata-updated", (e) => {
          setCurrentTrack(e.payload);
          setDurationMs(e.payload.durationMs);
        }),
      );
      register(
        await listen<QueueSnapshot>("player://queue-updated", (e) => {
          setShuffle(e.payload.shuffle);
          setAutoDjEnabled(e.payload.autoDjEnabled);
        }),
      );
      register(
        await listen<number>("player://progress", (e) => {
          setPositionMs(e.payload);
        }),
      );
      register(
        await listen<SignalPath>("audio://signal-path", (e) => {
          setSignalPath(e.payload);
        }),
      );
      register(
        await listen<TaskbarIslandConfig>("ui://taskbar-island-config", (e) => {
          setConfig(e.payload);
          if (!e.payload.hoverExpandEnabled) {
            setExpanded(false);
          }
        }),
      );
      register(
        await listen<boolean>("ui://island-hover", (e) => {
          setExpanded(e.payload);
        }),
      );
      register(
        await listen<boolean>("ui://island-visibility", (e) => {
          setIslandVisible(e.payload);
          if (!e.payload) {
            setExpanded(false);
          }
        }),
      );
    };

    void bind().then(() => {
      if (cancelled) return;
      void Promise.all([
        api.getPlayerSnapshot().then((snap) => {
          if (cancelled) return;
          setPlaybackState(snap.state);
          setCurrentTrack(snap.currentTrack);
          setPositionMs(snap.positionMs);
          setDurationMs(snap.currentTrack?.durationMs ?? 0);
          setShuffle(snap.shuffle);
          setAutoDjEnabled(snap.autoDjEnabled ?? false);
        }),
        api.getSignalPath().then((sp) => {
          if (!cancelled) setSignalPath(sp);
        }).catch(() => undefined),
        api
          .getTaskbarIslandConfig()
          .then((cfg) => {
            if (!cancelled) setConfig(cfg);
          })
          .catch(() => undefined),
      ]);
    });
    return () => {
      cancelled = true;
      for (const unsub of unlisteners) unsub();
      if (dragRafRef.current !== null) cancelAnimationFrame(dragRafRef.current);
    };
  }, []);

  const trackId = currentTrack?.id ?? null;
  const isPlaying = playbackState === "Playing";
  isPlayingRef.current = isPlaying;
  const art = coverUrl(currentTrack?.coverPath ?? null);

  // Extract complementary (opposite-color) palette from active cover art.
  useEffect(() => {
    if (!art) {
      setPalette(DEFAULT_ISLAND_PALETTE);
      return;
    }
    let cancelled = false;
    void extractInverseAlbumPalette(art).then((next) => {
      if (!cancelled) setPalette(next);
    });
    return () => {
      cancelled = true;
    };
  }, [art]);

  // Reset smoothed progress playhead immediately on track change.
  useEffect(() => {
    renderedPosRef.current = 0;
    progressAnchorRef.current = { pos: 0, ts: performance.now() };
    const el = progressLayerRef.current;
    if (el) {
      el.style.transform = "translate3d(-100%, 0, 0)";
      el.style.opacity = "0";
    }
    if (lightningEdgeRef.current) {
      lightningEdgeRef.current.style.opacity = "0";
    }
  }, [trackId]);

  // Keep interpolation anchor synced with incoming 10 Hz progress ticks without restarting rAF.
  useEffect(() => {
    progressAnchorRef.current = { pos: positionMs, ts: performance.now() };
    if ((!isPlayingRef.current || !islandVisible) && draggingSeekMsRef.current === null) {
      renderedPosRef.current = positionMs;
      const el = progressLayerRef.current;
      const edge = lightningEdgeRef.current;
      const dur = durationMsRef.current;
      const ratio = dur > 0 ? Math.max(0, Math.min(1, positionMs / dur)) : 0;
      if (el) {
        el.style.transform = `translate3d(${((ratio - 1) * 100).toFixed(4)}%, 0, 0)`;
        el.style.opacity = ratio <= 0.0005 ? "0" : "";
      }
      if (edge) {
        const fadeIn = Math.min(1, ratio / 0.025);
        const fadeOut = Math.min(1, (1 - ratio) / 0.025);
        const edgeOpacity = ratio > 0.001 && ratio < 0.999 ? fadeIn * fadeOut : 0;
        edge.style.opacity = edgeOpacity.toFixed(3);
      }
    }
  }, [positionMs, islandVisible]);

  // 60fps GPU-composited progress sweep (monotonic PLL drift lock, zero React re-renders).
  useEffect(() => {
    const applyTransform = (ms: number) => {
      const el = progressLayerRef.current;
      if (!el) return;
      const dur = durationMsRef.current;
      const ratio = dur > 0 ? Math.max(0, Math.min(1, ms / dur)) : 0;
      el.style.transform = `translate3d(${((ratio - 1) * 100).toFixed(4)}%, 0, 0)`;
      el.style.opacity = ratio <= 0.0005 ? "0" : "";
      const edge = lightningEdgeRef.current;
      if (edge) {
        const fadeIn = Math.min(1, ratio / 0.025);
        const fadeOut = Math.min(1, (1 - ratio) / 0.025);
        const edgeOpacity = ratio > 0.001 && ratio < 0.999 ? fadeIn * fadeOut : 0;
        edge.style.opacity = edgeOpacity.toFixed(3);
      }
    };

    if (draggingSeekMs !== null) {
      renderedPosRef.current = draggingSeekMs;
      applyTransform(draggingSeekMs);
      return;
    }

    if (!isPlaying || !islandVisible) {
      renderedPosRef.current = positionMsRef.current;
      applyTransform(positionMsRef.current);
      return;
    }

    let rafId = 0;
    let lastTs = performance.now();

    const step = (now: number) => {
      const dt = Math.min(100, Math.max(0, now - lastTs));
      lastTs = now;
      const target =
        progressAnchorRef.current.pos + Math.min(260, now - progressAnchorRef.current.ts);
      const err = target - renderedPosRef.current;
      const dur = durationMsRef.current;

      if (Math.abs(err) > 350) {
        renderedPosRef.current = dur > 0 ? Math.min(dur, Math.max(0, target)) : 0;
      } else {
        const advance = Math.max(0, dt + err * Math.min(1, dt * 0.008));
        renderedPosRef.current =
          dur > 0 ? Math.min(dur, renderedPosRef.current + advance) : 0;
      }

      applyTransform(renderedPosRef.current);
      if (isPlayingRef.current) {
        rafId = requestAnimationFrame(step);
      }
    };

    applyTransform(renderedPosRef.current);
    rafId = requestAnimationFrame(step);
    return () => {
      cancelAnimationFrame(rafId);
    };
  }, [isPlaying, islandVisible, draggingSeekMs, durationMs]);

  const currentTrackPath = currentTrack?.path ?? null;

  // Fetch synced lyrics whenever track changes (if syncedLyrics mode is active).
  useEffect(() => {
    if (trackId === null) {
      setLyricsState(null);
      return;
    }
    let cancelled = false;
    void api
      .getLyrics(trackId, currentTrackPath)
      .then((payload) => {
        if (!cancelled) setLyricsState({ trackId, payload });
      })
      .catch(() => {
        if (!cancelled) setLyricsState({ trackId, payload: null });
      });
    return () => {
      cancelled = true;
    };
  }, [trackId, currentTrackPath]);

  const activeLyrics =
    lyricsState !== null && lyricsState.trackId === trackId
      ? lyricsState.payload
      : null;
  const clockMs = useIslandClockMs(
    positionMs,
    isPlaying,
    config.displayMode === "syncedLyrics" && Boolean(activeLyrics?.synced) && islandVisible,
    trackId,
  );

  // Compute current active lyric line; returns null to fall back cleanly to TrackInfo.
  const activeLyricLine = useMemo(() => {
    if (config.displayMode !== "syncedLyrics" || !activeLyrics?.synced) {
      return null;
    }
    const lines = activeLyrics.lines;
    if (lines.length === 0) return null;
    let bestIdx = -1;
    for (let i = 0; i < lines.length; i++) {
      const t = lines[i].timeMs;
      if (t !== null && t <= clockMs) {
        bestIdx = i;
      }
    }
    if (bestIdx < 0) return null; // Intro before first line -> fallback to TrackInfo
    const lineText = lines[bestIdx].text.trim();
    if (!lineText) return null;
    // Fallback to TrackInfo if the final lyric line ended more than 8 seconds ago.
    if (bestIdx === lines.length - 1) {
      const lastTs = lines[bestIdx].timeMs ?? 0;
      if (clockMs - lastTs > 8_000) return null;
    }
    return lineText;
  }, [config.displayMode, activeLyrics, clockMs]);

  // Horizontal drag along the taskbar (vertical axis locked by Rust `compute_island_rect`).
  const handleDragPointerDown = useCallback((e: ReactPointerEvent<HTMLElement>) => {
    if (e.button !== 0) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    const startOffset = configRef.current.offsetXPx ?? 12;
    dragRef.current = {
      pointerId: e.pointerId,
      startScreenX: e.screenX,
      startOffset,
      moved: false,
      lastOffset: startOffset,
    };
  }, []);

  const handleDragPointerMove = useCallback((e: ReactPointerEvent<HTMLElement>) => {
    const drag = dragRef.current;
    if (!drag || drag.pointerId !== e.pointerId) return;
    const dx = Math.round(e.screenX - drag.startScreenX);
    if (!drag.moved && Math.abs(dx) < 4) return;
    drag.moved = true;
    const nextOffset = Math.max(0, drag.startOffset + dx);
    drag.lastOffset = nextOffset;
    pendingOffsetRef.current = nextOffset;
    if (dragRafRef.current === null) {
      dragRafRef.current = requestAnimationFrame(() => {
        dragRafRef.current = null;
        const val = pendingOffsetRef.current;
        if (val !== null) {
          void api.setTaskbarIslandOffsetX(val, false);
        }
      });
    }
  }, []);

  const handleDragPointerUp = useCallback((e: ReactPointerEvent<HTMLElement>) => {
    const drag = dragRef.current;
    if (!drag || drag.pointerId !== e.pointerId) return;
    dragRef.current = null;
    if (dragRafRef.current !== null) {
      cancelAnimationFrame(dragRafRef.current);
      dragRafRef.current = null;
    }
    if (drag.moved) {
      void api.setTaskbarIslandOffsetX(drag.lastOffset, true).then((saved) => {
        setConfig(saved);
      });
    } else if (!configRef.current.hoverExpandEnabled && durationMsRef.current > 0 && pillRef.current) {
      const rect = pillRef.current.getBoundingClientRect();
      if (rect.width > 0) {
        const ratio = Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width));
        const target = ratio * durationMsRef.current;
        setPositionMs(target);
        void api.seekTrack(target);
      }
    }
  }, []);

  const handleToggleDisplayMode = useCallback(() => {
    const next: TaskbarIslandConfig = {
      ...configRef.current,
      displayMode:
        configRef.current.displayMode === "syncedLyrics"
          ? "trackInfo"
          : "syncedLyrics",
    };
    setConfig(next);
    void api.updateTaskbarIslandConfig(next);
  }, []);

  const handleCycleShuffleOrAutoDj = useCallback(async () => {
    if (!shuffle && !autoDjEnabled) {
      await api.setShuffle(true);
    } else if (shuffle && !autoDjEnabled) {
      await api.toggleAutoDj(true);
    } else {
      await api.toggleAutoDj(false);
    }
  }, [shuffle, autoDjEnabled]);

  const quality = signalPath?.classification;
  const dotColor =
    quality === "BitPerfect"
      ? "bg-[#34D399]"
      : quality === "Enhanced"
        ? "bg-[#60A5FA]"
        : quality === "Shared"
          ? "bg-[#FBBF24]"
          : "bg-[#5B6069]";

  const badgeText =
    quality === "BitPerfect"
      ? "BIT-PERFECT"
      : quality === "Enhanced"
        ? "ENHANCED"
        : quality === "Shared"
          ? "SHARED"
          : "IDLE";

  const maxSeek = Math.max(1, durationMs);
  const displaySeekMs = draggingSeekMs ?? positionMs;
  const showExpandedDeck = expanded && config.hoverExpandEnabled;
  const lightSurface = showExpandedDeck && palette.isLightSurface;

  const badgeClass = lightSurface
    ? quality === "BitPerfect"
      ? "border-emerald-700/35 bg-emerald-600/12 text-emerald-800"
      : quality === "Enhanced"
        ? "border-blue-700/35 bg-blue-600/12 text-blue-800"
        : quality === "Shared"
          ? "border-amber-700/35 bg-amber-600/12 text-amber-800"
          : "border-slate-900/15 bg-slate-900/5 text-slate-700"
    : quality === "BitPerfect"
      ? "border-[#34D399]/35 bg-[#34D399]/10 text-[#34D399]"
      : quality === "Enhanced"
        ? "border-[#60A5FA]/35 bg-[#60A5FA]/10 text-[#60A5FA]"
        : quality === "Shared"
          ? "border-[#FBBF24]/35 bg-[#FBBF24]/10 text-[#FBBF24]"
          : "border-white/[0.08] bg-white/[0.04] text-[#8A8F98]";

  const pillStyle = {
    background: showExpandedDeck ? palette.hoverBg : palette.compactBg,
    borderColor: showExpandedDeck ? palette.borderColor : "rgba(255, 255, 255, 0.10)",
    "--island-accent": palette.accentHex,
    "--island-bright": palette.accentBrightHex,
    "--island-glow": palette.glowRgba,
  } as React.CSSProperties;

  return (
    <div
      className="flex h-screen w-screen flex-col justify-end bg-transparent select-none"
      onContextMenu={(e) => {
        e.preventDefault();
        void api.showTaskbarIslandMenu();
      }}
    >
      <div
        ref={pillRef}
        style={pillStyle}
        className={cn(
          "relative flex w-full flex-col justify-end overflow-hidden border backdrop-blur-xl transition-[height,border-radius,background,border-color] duration-300 ease-[cubic-bezier(0.22,1,0.36,1)]",
          showExpandedDeck ? "h-[116px] rounded-[16px]" : "h-[38px] rounded-[19px]",
        )}
      >
        {/* Full-height battery-style GPU-composited background progress fill + lyrics-style lightning edge */}
        <div
          ref={progressLayerRef}
          aria-hidden="true"
          className={cn(
            "pointer-events-none absolute inset-0 z-0 will-change-transform transition-opacity duration-150",
            showExpandedDeck ? "opacity-80" : "opacity-100",
          )}
          style={{
            transform: "translate3d(-100%, 0, 0)",
            opacity: 0,
            background: palette.progressFill,
          }}
        >
          <div
            ref={lightningEdgeRef}
            aria-hidden="true"
            className="pointer-events-none absolute inset-y-0 right-0 w-32 will-change-[opacity]"
            style={{
              opacity: 0,
              mixBlendMode: lightSurface ? "normal" : "screen",
            }}
          >
            {/* Long velvety comet-like trailing wake */}
            <span
              className="absolute inset-0"
              style={{
                background: `linear-gradient(90deg, transparent 0%, ${palette.featherTailRgba} 34%, ${palette.featherMidRgba} 66%, ${palette.glowRgba} 88%, rgba(255, 255, 255, 0.94) 100%)`,
                maskImage:
                  "linear-gradient(180deg, rgba(0, 0, 0, 0.65) 0%, black 14%, black 86%, rgba(0, 0, 0, 0.65) 100%)",
                WebkitMaskImage:
                  "linear-gradient(180deg, rgba(0, 0, 0, 0.65) 0%, black 14%, black 86%, rgba(0, 0, 0, 0.65) 100%)",
              }}
            />
            {/* Bright soft hotspot straddling the leading edge */}
            <span className="absolute right-[-4px] top-1/2 h-[88%] w-[10px] -translate-y-1/2 rounded-full bg-white/90 blur-[4px]" />
            {/* Bright incandescent white leading edge + full bloom */}
            <span
              className="absolute inset-y-0 right-0 w-[2px] bg-white"
              style={{
                boxShadow: `0 0 4px rgba(255, 255, 255, 1), 0 0 10px rgba(255, 255, 255, 0.92), 0 0 22px ${palette.glowRgba}, 0 0 36px ${palette.glowRgba}`,
              }}
            />
          </div>
        </div>

        {/* Hover Expand Upper Deck (kept mounted for smooth opacity/translate reveal) */}
        <div
          aria-hidden={!showExpandedDeck}
          className={cn(
            "relative z-10 flex h-[78px] shrink-0 flex-col justify-between px-3 pt-2.5 pb-1 transition-[opacity,transform] duration-200 ease-out",
            showExpandedDeck
              ? "translate-y-0 opacity-100"
              : "pointer-events-none translate-y-1.5 opacity-0",
          )}
        >
            <div className="flex items-center justify-between gap-2">
              <div
                className={cn(
                  "inline-flex min-w-0 items-center gap-1.5 rounded border px-1.5 py-[2px] text-[9.5px] font-medium tracking-[0.04em] tabular-mono",
                  badgeClass,
                )}
              >
                <span className={cn("h-1.5 w-1.5 shrink-0 rounded-full", dotColor)} />
                <span className="truncate">
                  {badgeText}
                  {currentTrack
                    ? ` · ${currentTrack.codec} ${currentTrack.bitDepth > 1 ? `${currentTrack.bitDepth}/` : ""}${formatKhzShort(currentTrack.sampleRate)}`
                    : ""}
                </span>
              </div>

              <div className="flex shrink-0 items-center gap-0.5">
                <button
                  type="button"
                  onClick={handleToggleDisplayMode}
                  title={
                    config.displayMode === "syncedLyrics"
                      ? "Showing Synced Lyrics — click for Track Info"
                      : "Showing Track Info — click for Synced Lyrics"
                  }
                  className={cn(
                    "flex h-6 w-6 items-center justify-center rounded-md transition-colors",
                    lightSurface ? "hover:bg-slate-900/10" : "hover:bg-white/[0.08]",
                    config.displayMode === "syncedLyrics"
                      ? "text-[var(--island-accent)]"
                      : lightSurface
                        ? "text-slate-600"
                        : "text-[#8A8F98]",
                  )}
                >
                  {config.displayMode === "syncedLyrics" ? (
                    <MicVocal className="h-3.5 w-3.5" strokeWidth={1.5} />
                  ) : (
                    <Music2 className="h-3.5 w-3.5" strokeWidth={1.5} />
                  )}
                </button>

                <button
                  type="button"
                  onClick={() => void handleCycleShuffleOrAutoDj()}
                  title={
                    autoDjEnabled
                      ? "Auto-DJ active — click to turn off"
                      : shuffle
                        ? "Shuffle active — click for Auto-DJ"
                        : "Off — click for Shuffle"
                  }
                  className={cn(
                    "relative flex h-6 w-6 items-center justify-center rounded-md transition-colors",
                    lightSurface ? "hover:bg-slate-900/10" : "hover:bg-white/[0.08]",
                    autoDjEnabled || shuffle
                      ? "text-[var(--island-accent)]"
                      : lightSurface
                        ? "text-slate-600"
                        : "text-[#8A8F98]",
                  )}
                >
                  {autoDjEnabled ? (
                    <>
                      <Sparkles className="h-3.5 w-3.5" strokeWidth={1.5} />
                      <span className="absolute right-0.5 top-0.5 h-1.5 w-1.5 rounded-full bg-[#34D399]" />
                    </>
                  ) : (
                    <Shuffle className="h-3.5 w-3.5" strokeWidth={1.5} />
                  )}
                </button>

                <button
                  type="button"
                  onClick={() => void api.showMainWindow(true)}
                  title="Taskbar Island Settings"
                  className={cn(
                    "flex h-6 w-6 items-center justify-center rounded-md transition-colors",
                    lightSurface
                      ? "text-slate-600 hover:bg-slate-900/10 hover:text-slate-950"
                      : "text-[#8A8F98] hover:bg-white/[0.08] hover:text-[#F3F4F6]",
                  )}
                >
                  <Settings2 className="h-3.5 w-3.5" strokeWidth={1.5} />
                </button>

                <button
                  type="button"
                  onClick={() => void api.showMainWindow(false)}
                  title="Show Vesper"
                  className={cn(
                    "flex h-6 w-6 items-center justify-center rounded-md transition-colors",
                    lightSurface
                      ? "text-slate-600 hover:bg-slate-900/10 hover:text-slate-950"
                      : "text-[#8A8F98] hover:bg-white/[0.08] hover:text-[#F3F4F6]",
                  )}
                >
                  <Maximize2 className="h-3.5 w-3.5" strokeWidth={1.5} />
                </button>
              </div>
            </div>

            <div className="flex items-center gap-2 pt-1">
              <span
                className={cn(
                  "w-8 text-right text-[10px] tabular-mono",
                  lightSurface ? "text-slate-700" : "text-[#8A8F98]",
                )}
              >
                {formatDurationMs(displaySeekMs)}
              </span>
              <Slider
                value={[Math.min(displaySeekMs, maxSeek)]}
                max={maxSeek}
                step={250}
                onValueChange={(v) => {
                  if (typeof v[0] === "number") setDraggingSeekMs(v[0]);
                }}
                onValueCommit={(v) => {
                  if (typeof v[0] === "number") {
                    const target = v[0];
                    setDraggingSeekMs(null);
                    setPositionMs(target);
                    void api.seekTrack(target);
                  }
                }}
                rangeClassName="bg-[linear-gradient(90deg,var(--island-accent)_0%,#FFFFFF_100%)]"
                thumbClassName="h-3 w-3 bg-white shadow-[0_0_4px_rgba(255,255,255,1),0_0_10px_rgba(255,255,255,0.92),0_0_20px_var(--island-glow)]"
              />
              <span
                className={cn(
                  "w-8 text-[10px] tabular-mono",
                  lightSurface ? "text-slate-700" : "text-[#8A8F98]",
                )}
              >
                {formatDurationMs(durationMs)}
              </span>
            </div>
          </div>

        {/* Compact Row (36px + 2px border = 38px compact; + 78px upper deck = 116px expanded) */}
        <div className="group relative z-10 flex h-[36px] shrink-0 items-center gap-1.5 px-2">
          {/* Subtle Horizontal Drag Grip */}
          <div
            onPointerDown={handleDragPointerDown}
            onPointerMove={handleDragPointerMove}
            onPointerUp={handleDragPointerUp}
            onPointerCancel={handleDragPointerUp}
            title="Drag horizontally along Taskbar"
            className="flex h-6 w-3 shrink-0 cursor-ew-resize items-center justify-center text-[#5B6069] opacity-40 transition-opacity hover:opacity-100 group-hover:opacity-80"
          >
            <GripVertical className="h-3 w-3" strokeWidth={1.5} />
          </div>

          {/* Cover Art + Status Dot (Click restores main Vesper window) */}
          <button
            type="button"
            onClick={() => void api.showMainWindow(false)}
            title="Restore Vesper"
            className="relative h-[26px] w-[26px] shrink-0 overflow-hidden rounded-md border border-white/[0.10] bg-[#161920] transition-transform hover:scale-105"
          >
            {art ? (
              <img src={art} alt="" className="h-full w-full object-cover" />
            ) : (
              <div className="flex h-full w-full items-center justify-center text-[#5B6069]">
                <Disc3 className="h-3.5 w-3.5" strokeWidth={1.5} />
              </div>
            )}
            <span
              className={cn(
                "absolute bottom-[1px] right-[1px] h-[6px] w-[6px] rounded-full ring-1 ring-[#111317]",
                dotColor,
              )}
            />
          </button>

          {/* Primary Text Zone (also draggable along taskbar) */}
          <div
            onPointerDown={handleDragPointerDown}
            onPointerMove={handleDragPointerMove}
            onPointerUp={handleDragPointerUp}
            onPointerCancel={handleDragPointerUp}
            className="flex min-w-0 flex-1 cursor-ew-resize flex-col justify-center leading-tight"
          >
            {activeLyricLine ? (
              <MarqueeText
                text={activeLyricLine}
                className={cn(
                  "text-[11.5px] font-medium",
                  lightSurface ? "text-slate-950" : "text-[#F3F4F6]",
                )}
              />
            ) : currentTrack ? (
              <>
                <MarqueeText
                  text={currentTrack.title}
                  className={cn(
                    "text-[11.5px] font-medium",
                    lightSurface ? "text-slate-950" : "text-[#F3F4F6]",
                  )}
                />
                <span
                  className={cn(
                    "truncate text-[10px]",
                    lightSurface ? "text-slate-600" : "text-[#8A8F98]",
                  )}
                >
                  {currentTrack.artist}
                </span>
              </>
            ) : (
              <span
                className={cn(
                  "truncate text-[11.5px]",
                  lightSurface ? "text-slate-600" : "text-[#8A8F98]",
                )}
              >
                Vesper · Idle
              </span>
            )}
          </div>

          {/* Mini FFT Bars */}
          {config.showMiniFft && (
            <IslandMiniSpectrum
              active={islandVisible && isPlaying}
              accentHex={palette.accentHex}
              accentBrightHex={palette.accentBrightHex}
              isLightSurface={lightSurface}
            />
          )}

          {/* Compact Transport Controls */}
          <div className="flex shrink-0 items-center gap-0.5">
            <button
              type="button"
              onClick={() => void api.prevTrack()}
              title="Previous"
              className={cn(
                "flex h-6 w-6 items-center justify-center rounded-full transition-colors",
                lightSurface
                  ? "text-slate-700 hover:bg-slate-900/10 hover:text-slate-950"
                  : "text-[#D1D5DB] hover:bg-white/[0.08] hover:text-[#F3F4F6]",
              )}
            >
              <SkipBack className="h-3 w-3" strokeWidth={1.5} />
            </button>
            <button
              type="button"
              onClick={() => void api.togglePlay()}
              title={isPlaying ? "Pause" : "Play"}
              className={cn(
                "flex h-6 w-6 items-center justify-center rounded-full transition-transform hover:scale-105 active:scale-95",
                lightSurface
                  ? "bg-[#0A0B0D] text-[#F3F4F6]"
                  : "bg-[#F3F4F6] text-[#0A0B0D]",
              )}
            >
              {isPlaying ? (
                <Pause className="h-3 w-3 fill-current" strokeWidth={1.5} />
              ) : (
                <Play className="ml-[1px] h-3 w-3 fill-current" strokeWidth={1.5} />
              )}
            </button>
            <button
              type="button"
              onClick={() => void api.nextTrack()}
              title="Next"
              className={cn(
                "flex h-6 w-6 items-center justify-center rounded-full transition-colors",
                lightSurface
                  ? "text-slate-700 hover:bg-slate-900/10 hover:text-slate-950"
                  : "text-[#D1D5DB] hover:bg-white/[0.08] hover:text-[#F3F4F6]",
              )}
            >
              <SkipForward className="h-3 w-3" strokeWidth={1.5} />
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
