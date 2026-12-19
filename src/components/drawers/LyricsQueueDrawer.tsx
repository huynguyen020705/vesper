import { useEffect, useMemo, useRef, useState } from "react";
import { Drawer } from "vaul";
import { ListMusic, X } from "lucide-react";
import { api } from "@/lib/tauri";
import { formatDurationMs } from "@/lib/format";
import type { LyricLine, LyricsPayload, LyricsQueueTab } from "@/lib/types";
import { cn } from "@/lib/utils";
import { usePlayerStore } from "@/stores/usePlayerStore";
import { useProgressStore } from "@/stores/useProgressStore";
import { useUiStore } from "@/stores/useUiStore";
import { Button } from "@/components/ui/button";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";

interface WordWindow {
  text: string;
  startMs: number;
  endMs: number;
}

/**
 * Builds per-word playback windows for smooth word-by-word karaoke sweep:
 * - Uses exact Enhanced LRC `<mm:ss.xx>` timestamps when available.
 * - Otherwise interpolates across `[lineStart, lineEnd]` weighted by character length.
 */
function buildWordWindows(line: LyricLine, nextLineTimeMs: number | null): WordWindow[] {
  const lineStart = line.timeMs ?? 0;
  const fallbackEnd = lineStart + Math.max(2200, line.text.length * 95);
  const lineEnd =
    nextLineTimeMs !== null && nextLineTimeMs > lineStart + 300
      ? Math.min(nextLineTimeMs, lineStart + 12_000)
      : fallbackEnd;

  if (line.words && line.words.length > 0) {
    return line.words.map((w, i) => {
      const startMs = w.timeMs;
      const nextWordStart = line.words?.[i + 1]?.timeMs ?? lineEnd;
      return {
        text: w.text,
        startMs,
        endMs: Math.max(startMs + 80, nextWordStart),
      };
    });
  }

  const tokens = line.text.split(/\s+/).filter(Boolean);
  if (tokens.length === 0) return [];

  const weights = tokens.map((tok) => {
    const base = Math.max(1.5, tok.replace(/[.,!?;:"'()]/g, "").length);
    const pause = /[,;]$/.test(tok) ? 1.4 : /[.!?]$/.test(tok) ? 2.0 : 0;
    return base + pause;
  });
  const totalWeight = weights.reduce((a, b) => a + b, 0);
  const span = Math.max(300, (lineEnd - lineStart) * 0.92);

  let cursor = lineStart;
  return tokens.map((text, i) => {
    const dur = (weights[i] / totalWeight) * span;
    const win = { text, startMs: cursor, endMs: cursor + Math.max(80, dur) };
    cursor += dur;
    return win;
  });
}

/** Smoothly sweeps luminance left-to-right across each word of the active lyric line. */
function WordSweepLine({
  line,
  nextLineTimeMs,
  clockMs,
  variant,
}: {
  line: LyricLine;
  nextLineTimeMs: number | null;
  clockMs: number;
  variant: "drawer" | "immersive" | "fullscreen";
}) {
  const words = useMemo(
    () => buildWordWindows(line, nextLineTimeMs),
    [line, nextLineTimeMs],
  );

  if (words.length === 0) {
    return <span>{line.text || "·"}</span>;
  }

  const lift = variant !== "drawer";
  const glowEnabled = variant === "immersive" || variant === "fullscreen";

  return (
    <span className="inline-flex flex-wrap gap-x-[0.26em] gap-y-1">
      {words.map((w, i) => {
        const pct = Math.max(
          0,
          Math.min(100, ((clockMs - w.startMs) / (w.endMs - w.startMs)) * 100),
        );
        if (pct <= 0) {
          return (
            <span
              key={`${i}-${w.startMs}`}
              style={{
                color: "rgba(138, 143, 152, 0.42)",
                transform: "translateY(0)",
              }}
              className="inline-block will-change-transform transition-transform duration-100"
            >
              {w.text}
            </span>
          );
        }
        if (pct >= 100) {
          return (
            <span
              key={`${i}-${w.startMs}`}
              style={{
                color: "#F3F4F6",
                transform: "translateY(0)",
              }}
              className="inline-block will-change-transform transition-transform duration-100"
            >
              {w.text}
            </span>
          );
        }

        const fadeIn = Math.min(1, pct / 14);
        const fadeOut = Math.min(1, (100 - pct) / 18);
        const edgeStrength = fadeIn * fadeOut;

        const feather = 12;
        const lead = pct * (1 + feather / 100) - feather;
        const trail = lead - 12;
        const edgePos = lead + feather * 0.5;
        const dimStart = lead + feather;

        const rHot = Math.round(243 + (255 - 243) * edgeStrength);
        const gHot = Math.round(244 + (255 - 244) * edgeStrength);
        const bHot = Math.round(246 + (255 - 246) * edgeStrength);
        const rTint = Math.round(243 + (199 - 243) * edgeStrength);
        const gTint = Math.round(244 + (210 - 244) * edgeStrength);
        const bTint = Math.round(246 + (254 - 246) * edgeStrength);

        const baseStyle: React.CSSProperties = {
          backgroundImage: `linear-gradient(90deg, #F3F4F6 ${trail.toFixed(2)}%, rgb(${rHot},${gHot},${bHot}) ${lead.toFixed(2)}%, rgb(${rTint},${gTint},${bTint}) ${(lead + 4.5).toFixed(2)}%, rgba(138, 143, 152, 0.42) ${dimStart.toFixed(2)}%)`,
          WebkitBackgroundClip: "text",
          backgroundClip: "text",
          color: "transparent",
        };

        return (
          <span
            key={`${i}-${w.startMs}`}
            style={{
              transform: lift ? "translateY(-1px)" : "translateY(0)",
            }}
            className="relative inline-block will-change-transform transition-transform duration-100"
          >
            <span className="block" style={baseStyle}>
              {w.text}
            </span>
            {glowEnabled && edgeStrength > 0.01 && (
              <span
                aria-hidden="true"
                className="pointer-events-none absolute inset-0 block select-none will-change-[opacity]"
                style={{
                  backgroundImage: `linear-gradient(90deg, transparent ${(edgePos - 24).toFixed(2)}%, rgba(199, 210, 254, 0.85) ${(edgePos - 9).toFixed(2)}%, rgba(255, 255, 255, 1) ${edgePos.toFixed(2)}%, rgba(165, 180, 252, 0.75) ${(edgePos + 4).toFixed(2)}%, transparent ${(edgePos + 9).toFixed(2)}%)`,
                  WebkitBackgroundClip: "text",
                  backgroundClip: "text",
                  color: "transparent",
                  opacity: edgeStrength,
                  mixBlendMode: "screen",
                  filter:
                    variant === "fullscreen"
                      ? "drop-shadow(0 0 4px rgba(255, 255, 255, 1)) drop-shadow(0 0 12px rgba(255, 255, 255, 0.92)) drop-shadow(0 0 28px rgba(165, 180, 252, 1))"
                      : "drop-shadow(0 0 3px rgba(255, 255, 255, 1)) drop-shadow(0 0 9px rgba(255, 255, 255, 0.85)) drop-shadow(0 0 20px rgba(165, 180, 252, 0.95))",
                }}
              >
                {w.text}
              </span>
            )}
          </span>
        );
      })}
    </span>
  );
}

/**
 * 60fps interpolated playback clock driven from `useProgressStore` (10 Hz)
 * + `performance.now()` while playing so word-by-word lyrics glide smoothly.
 */
function useSmoothClockMs(enabled: boolean, trackId: number | null): number {
  const rawPos = useProgressStore((s) => s.positionMs);
  const playing = usePlayerStore((s) => s.state === "Playing");
  const anchorRef = useRef({ pos: rawPos, ts: performance.now() });
  const [clockMs, setClockMs] = useState(rawPos);

  useEffect(() => {
    anchorRef.current = { pos: 0, ts: performance.now() };
    setClockMs(0);
  }, [trackId]);

  useEffect(() => {
    anchorRef.current = { pos: rawPos, ts: performance.now() };
    setClockMs(rawPos);
  }, [rawPos, trackId]);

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

export function SyncedLyricsPanel({
  trackId,
  variant = "drawer",
  preloadedLyrics,
}: {
  trackId: number | null;
  variant?: "drawer" | "immersive" | "fullscreen";
  preloadedLyrics?: LyricsPayload | null;
}) {
  const [fetchedLyrics, setFetchedLyrics] = useState<LyricsPayload | null>(null);
  const lyrics = preloadedLyrics !== undefined ? preloadedLyrics : fetchedLyrics;
  const seek = usePlayerStore((s) => s.seek);
  const containerRef = useRef<HTMLDivElement | null>(null);
  const activeRef = useRef<HTMLButtonElement | null>(null);
  const clockMs = useSmoothClockMs(Boolean(lyrics?.synced), trackId);

  useEffect(() => {
    if (preloadedLyrics !== undefined) return;
    if (trackId === null) {
      setFetchedLyrics(null);
      return;
    }
    let cancelled = false;
    setFetchedLyrics(null);
    void api
      .getLyrics(trackId)
      .then((res) => {
        if (!cancelled) setFetchedLyrics(res);
      })
      .catch(() => {
        if (!cancelled) setFetchedLyrics(null);
      });
    return () => {
      cancelled = true;
    };
  }, [trackId, preloadedLyrics]);

  useEffect(() => {
    containerRef.current?.scrollTo({ top: 0, behavior: "auto" });
  }, [trackId]);

  const activeIdx =
    lyrics?.synced
      ? lyrics.lines.reduce((best, line, i) => {
          if (line.timeMs !== null && line.timeMs <= clockMs) return i;
          return best;
        }, -1)
      : -1;

  useEffect(() => {
    const container = containerRef.current;
    const el = activeRef.current;
    if (!container || !el) return;
    const cRect = container.getBoundingClientRect();
    const eRect = el.getBoundingClientRect();
    const delta = eRect.top - cRect.top - cRect.height / 2 + eRect.height / 2;
    const maxScroll = Math.max(0, container.scrollHeight - container.clientHeight);
    const targetTop = Math.max(0, Math.min(maxScroll, container.scrollTop + delta));
    container.scrollTo({ top: targetTop, behavior: "smooth" });
  }, [activeIdx]);

  const immersive = variant === "immersive" || variant === "fullscreen";
  const fullscreen = variant === "fullscreen";

  if (!lyrics || lyrics.lines.length === 0) {
    return (
      <div
        className={cn(
          "flex items-center justify-center text-center text-[#5B6069]",
          immersive ? "h-full text-sm px-6" : "py-16 text-[13px]",
        )}
      >
        No `.lrc` sidecar or embedded lyrics found for this track.
      </div>
    );
  }

  return (
    <div
      ref={containerRef}
      className={cn(
        "overflow-y-auto overscroll-contain no-scrollbar px-3",
        fullscreen
          ? "h-full py-[28vh] space-y-6 text-left"
          : immersive
            ? "h-full py-[20vh] space-y-4 text-left"
            : "max-h-[54vh] py-4 space-y-2.5 text-center",
      )}
    >
      {lyrics.lines.map((line, idx) => {
        const active = idx === activeIdx;
        const past = activeIdx >= 0 && idx < activeIdx;
        const nextTimeMs =
          lyrics.lines.slice(idx + 1).find((l) => l.timeMs !== null)?.timeMs ?? null;

        return (
          <button
            key={`${idx}-${line.timeMs ?? "u"}`}
            ref={active ? activeRef : undefined}
            type="button"
            onClick={() => {
              if (line.timeMs !== null) void seek(line.timeMs);
            }}
            className={cn(
              "block w-full rounded-lg transition-all duration-200 focus:outline-none focus-visible:ring-1 focus-visible:ring-[#818CF8]/60",
              fullscreen
                ? cn(
                    "px-4 py-1 text-left leading-tight tracking-[-0.02em]",
                    active
                      ? "text-[34px] font-semibold"
                      : past
                        ? "text-[24px] font-medium text-[#8A8F98]/38 hover:text-[#F3F4F6]/80"
                        : "text-[24px] font-medium text-[#8A8F98]/58 hover:text-[#F3F4F6]/88",
                  )
                : immersive
                  ? cn(
                      "px-3 py-1 text-left leading-snug tracking-[-0.015em]",
                      active
                        ? "text-[26px] font-semibold"
                        : past
                          ? "text-[19px] font-medium text-[#8A8F98]/42 hover:text-[#F3F4F6]/85"
                          : "text-[19px] font-medium text-[#8A8F98]/62 hover:text-[#F3F4F6]/90",
                    )
                  : cn(
                      "px-3 py-1 text-center",
                      active
                        ? "text-[16.5px] font-semibold"
                        : "text-[13.5px] text-[#8A8F98]/70 hover:text-[#F3F4F6]",
                    ),
            )}
          >
            {active && lyrics.synced ? (
              <WordSweepLine
                line={line}
                nextLineTimeMs={nextTimeMs}
                clockMs={clockMs}
                variant={variant}
              />
            ) : (
              line.text || "·"
            )}
          </button>
        );
      })}
    </div>
  );
}

export function LyricsQueueDrawer() {
  const isOpen = useUiStore((s) => s.activeDrawer === "lyrics-queue");
  const openDrawer = useUiStore((s) => s.openDrawer);
  const tab = useUiStore((s) => s.lyricsQueueTab);
  const openLyricsQueueTab = useUiStore((s) => s.openLyricsQueueTab);

  const currentTrack = usePlayerStore((s) => s.currentTrack);
  const queue = usePlayerStore((s) => s.queue);
  const currentIndex = usePlayerStore((s) => s.currentIndex);
  const playTracks = usePlayerStore((s) => s.playTracks);

  return (
    <Drawer.Root
      open={isOpen}
      onOpenChange={(next) => openDrawer(next ? "lyrics-queue" : null)}
    >
      <Drawer.Portal>
        <Drawer.Overlay className="fixed inset-0 z-[55] bg-black/60 backdrop-blur-[2px]" />
        <Drawer.Content className="fixed inset-x-0 bottom-0 z-[60] mx-auto max-w-[760px] rounded-t-2xl border border-b-0 border-white/[0.1] bg-[#111317] text-[#F3F4F6] shadow-2xl outline-none">
          <div className="mx-auto mt-3 h-1 w-10 rounded-full bg-white/[0.18]" />

          <div className="flex items-center justify-between px-6 pt-4 pb-2">
            <div className="flex items-center gap-2.5">
              <ListMusic className="h-4 w-4 text-[#818CF8]" strokeWidth={1.5} />
              <Drawer.Title className="text-[15px] font-semibold">
                Lyrics & Queue
              </Drawer.Title>
            </div>
            <Button
              variant="ghost"
              size="icon-sm"
              onClick={() => openDrawer(null)}
            >
              <X className="h-4 w-4" strokeWidth={1.5} />
            </Button>
          </div>

          <div className="px-6 pb-7">
            <Tabs
              value={tab}
              onValueChange={(v) => openLyricsQueueTab(v as LyricsQueueTab)}
            >
              <TabsList>
                <TabsTrigger value="lyrics">Synced Lyrics</TabsTrigger>
                <TabsTrigger value="queue">Queue ({queue.length})</TabsTrigger>
              </TabsList>

              <TabsContent value="lyrics">
                <SyncedLyricsPanel trackId={currentTrack?.id ?? null} variant="drawer" />
              </TabsContent>

              <TabsContent value="queue">
                <div className="max-h-[54vh] overflow-y-auto divide-y divide-white/[0.04]">
                  {queue.length === 0 ? (
                    <div className="py-12 text-center text-[13px] text-[#5B6069]">
                      Queue is empty
                    </div>
                  ) : (
                    queue.map((t, i) => (
                      <button
                        key={`${t.id}-${i}`}
                        type="button"
                        onClick={() => void playTracks(queue, i)}
                        className={cn(
                          "flex w-full items-center justify-between px-3 py-2 text-left text-[13px] hover:bg-white/[0.04]",
                          i === currentIndex
                            ? "bg-[#818CF8]/10 text-[#C7D2FE]"
                            : "text-[#D1D5DB]",
                        )}
                      >
                        <div className="min-w-0 pr-3">
                          <div className="truncate font-medium">{t.title}</div>
                          <div className="truncate text-[11.5px] text-[#8A8F98]">
                            {t.artist} · {t.album}
                          </div>
                        </div>
                        <span className="shrink-0 text-[11px] tabular-mono text-[#8A8F98]">
                          {formatDurationMs(t.durationMs)}
                        </span>
                      </button>
                    ))
                  )}
                </div>
              </TabsContent>
            </Tabs>
          </div>
        </Drawer.Content>
      </Drawer.Portal>
    </Drawer.Root>
  );
}
