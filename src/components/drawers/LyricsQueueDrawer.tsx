import { useEffect, useMemo, useRef, useState } from "react";
import { Drawer } from "vaul";
import { Ban, ChevronDown, ListMusic, RefreshCw, Sparkles, Undo2, X } from "lucide-react";
import { api } from "@/lib/tauri";
import { formatDurationMs } from "@/lib/format";
import type {
  AutoDjConfig,
  AutoDjSelectionMode,
  AutoDjSource,
  AutoDjUnit,
  FocusFilter,
  FolderNode,
  LyricLine,
  LyricsPayload,
  LyricsQueueTab,
  QueueEntry,
  TrackRecord,
} from "@/lib/types";
import { cn } from "@/lib/utils";
import { useLibraryStore } from "@/stores/useLibraryStore";
import { usePlayerStore } from "@/stores/usePlayerStore";
import { useProgressStore } from "@/stores/useProgressStore";
import { useUiStore } from "@/stores/useUiStore";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Separator } from "@/components/ui/separator";
import { Slider } from "@/components/ui/slider";
import { Switch } from "@/components/ui/switch";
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
  onLyricsUpdated,
}: {
  trackId: number | null;
  variant?: "drawer" | "immersive" | "fullscreen";
  preloadedLyrics?: LyricsPayload | null;
  onLyricsUpdated?: (next: LyricsPayload) => void;
}) {
  const [fetchedLyrics, setFetchedLyrics] = useState<LyricsPayload | null>(null);
  const [sessionOffsetMs, setSessionOffsetMs] = useState(0);
  const lyrics = preloadedLyrics !== undefined ? preloadedLyrics : fetchedLyrics;
  const currentTrackPath = usePlayerStore((s) =>
    s.currentTrack && s.currentTrack.id === trackId ? s.currentTrack.path : null,
  );
  const seek = usePlayerStore((s) => s.seek);
  const containerRef = useRef<HTMLDivElement | null>(null);
  const activeRef = useRef<HTMLButtonElement | null>(null);
  const rawClockMs = useSmoothClockMs(Boolean(lyrics?.synced), trackId);
  const clockMs = Math.max(0, rawClockMs - sessionOffsetMs);

  useEffect(() => {
    setSessionOffsetMs(0);
  }, [trackId]);

  useEffect(() => {
    if (preloadedLyrics !== undefined) return;
    if (trackId === null) {
      setFetchedLyrics(null);
      return;
    }
    let cancelled = false;
    setFetchedLyrics(null);
    void api
      .getLyrics(trackId, currentTrackPath)
      .then((res) => {
        if (!cancelled) setFetchedLyrics(res);
      })
      .catch(() => {
        if (!cancelled) setFetchedLyrics(null);
      });
    return () => {
      cancelled = true;
    };
  }, [trackId, currentTrackPath, preloadedLyrics]);

  useEffect(() => {
    containerRef.current?.scrollTo({ top: 0, behavior: "auto" });
  }, [trackId]);

  const activeOffsetMs =
    lyrics?.source === "lrc" ? (lyrics.offsetMs ?? 0) : sessionOffsetMs;

  const adjustOffset = async (nextOffsetMs: number) => {
    if (!lyrics || trackId === null) return;
    const clamped = Math.max(-60_000, Math.min(60_000, Math.round(nextOffsetMs)));
    if (lyrics.source === "lrc") {
      try {
        const updated = await api.setLyricsOffset(trackId, clamped, currentTrackPath);
        if (updated) {
          if (preloadedLyrics === undefined) {
            setFetchedLyrics(updated);
          }
          onLyricsUpdated?.(updated);
        }
      } catch {
        setSessionOffsetMs(clamped - (lyrics.offsetMs ?? 0));
      }
    } else {
      setSessionOffsetMs(clamped);
    }
  };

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
    <div className={cn("relative flex flex-col", immersive ? "h-full min-h-0" : "")}>
      {lyrics.synced && (
        <div
          className={cn(
            "flex items-center gap-1 text-[10.5px] tabular-mono text-[#8A8F98] select-none",
            immersive ? "justify-end px-3 pb-1 shrink-0" : "justify-center pb-1.5",
          )}
        >
          <button
            type="button"
            onClick={() => void adjustOffset(activeOffsetMs - 250)}
            className="rounded border border-white/[0.08] bg-white/[0.03] px-1.5 py-0.5 hover:bg-white/[0.08] hover:text-[#F3F4F6] transition-colors"
            title={
              lyrics.source === "lrc"
                ? "Shift .lrc earlier by 250 ms (saved to file)"
                : "Shift lyrics earlier by 250 ms (session only)"
            }
          >
            -0.25s
          </button>
          <button
            type="button"
            onClick={() => void adjustOffset(0)}
            className={cn(
              "min-w-[52px] rounded px-1.5 py-0.5 text-center transition-colors",
              activeOffsetMs !== 0
                ? "border border-[#818CF8]/40 bg-[#818CF8]/12 text-[#C7D2FE] hover:bg-[#818CF8]/20"
                : "text-[#5B6069] hover:text-[#8A8F98]",
            )}
            title="Reset lyric timing offset to 0 ms"
          >
            {activeOffsetMs === 0
              ? "0.00s"
              : `${activeOffsetMs > 0 ? "+" : ""}${(activeOffsetMs / 1000).toFixed(2)}s`}
          </button>
          <button
            type="button"
            onClick={() => void adjustOffset(activeOffsetMs + 250)}
            className="rounded border border-white/[0.08] bg-white/[0.03] px-1.5 py-0.5 hover:bg-white/[0.08] hover:text-[#F3F4F6] transition-colors"
            title={
              lyrics.source === "lrc"
                ? "Shift .lrc later by 250 ms (saved to file)"
                : "Shift lyrics later by 250 ms (session only)"
            }
          >
            +0.25s
          </button>
        </div>
      )}

      <div
        ref={containerRef}
        className={cn(
          "overflow-y-auto overscroll-contain no-scrollbar px-3",
          fullscreen
            ? "flex-1 min-h-0 py-[28vh] space-y-6 text-left"
            : immersive
              ? "flex-1 min-h-0 py-[20vh] space-y-4 text-left"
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
                if (line.timeMs !== null) {
                  void seek(Math.max(0, line.timeMs + (lyrics.source === "lrc" ? 0 : sessionOffsetMs)));
                }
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
    </div>
  );
}

const DEFAULT_FOCUS_FILTER: FocusFilter = {
  codecs: [],
  genres: [],
  onlyFavorites: false,
  onlyHires: false,
  onlyDsd: false,
  minDr: null,
};

function flattenFolders(nodes: FolderNode[]): Array<{ path: string; label: string }> {
  const out: Array<{ path: string; label: string }> = [];
  for (const root of nodes) {
    out.push({ path: root.path, label: root.name });
    for (const child of root.children) {
      out.push({ path: child.path, label: `${root.name} / ${child.name}` });
    }
  }
  return out;
}

function QueueRow({
  entry,
  index,
  isCurrent,
  onPlay,
  onRemove,
}: {
  entry: QueueEntry;
  index: number;
  isCurrent: boolean;
  onPlay: (index: number) => void;
  onRemove?: (index: number) => void;
}) {
  const t = entry.track;
  return (
    <div
      className={cn(
        "group flex w-full items-center justify-between rounded-lg px-3 py-2 text-left text-[13px] transition-colors hover:bg-white/[0.04]",
        isCurrent ? "bg-[#818CF8]/12 text-[#C7D2FE]" : "text-[#D1D5DB]",
      )}
    >
      <button
        type="button"
        onClick={() => onPlay(index)}
        className="min-w-0 flex-1 pr-3 text-left"
      >
        <div className="flex items-center gap-1.5">
          <span className="truncate font-medium">{t.title}</span>
          {entry.origin === "autoDj" && (
            <span className="shrink-0 rounded border border-[#818CF8]/35 bg-[#818CF8]/12 px-1 py-[1px] text-[9px] font-semibold tracking-[0.04em] text-[#A5B4FC]">
              AUTO
            </span>
          )}
        </div>
        <div className="truncate text-[11.5px] text-[#8A8F98]">
          {t.artist} · {t.album}
        </div>
      </button>
      <div className="flex shrink-0 items-center gap-1.5">
        <span className="text-[11px] tabular-mono text-[#8A8F98]">
          {formatDurationMs(t.durationMs)}
        </span>
        {onRemove && !isCurrent && (
          <button
            type="button"
            onClick={() => onRemove(index)}
            className="rounded p-0.5 text-[#5B6069] opacity-0 transition-opacity hover:bg-white/[0.08] hover:text-[#F3F4F6] group-hover:opacity-100"
            title="Remove from queue"
          >
            <X className="h-3.5 w-3.5" strokeWidth={1.5} />
          </button>
        )}
      </div>
    </div>
  );
}

function AutoDjSettingsPanel() {
  const autoDjConfig = usePlayerStore((s) => s.autoDjConfig);
  const autoDjEnabled = usePlayerStore((s) => s.autoDjEnabled);
  const toggleAutoDj = usePlayerStore((s) => s.toggleAutoDj);
  const updateAutoDjConfig = usePlayerStore((s) => s.updateAutoDjConfig);
  const regenerateAutoDjUpcoming = usePlayerStore((s) => s.regenerateAutoDjUpcoming);

  const playlists = useLibraryStore((s) => s.playlists);
  const smartPlaylists = useLibraryStore((s) => s.smartPlaylists);
  const folderTree = useLibraryStore((s) => s.folderTree);

  const flatFolders = useMemo(() => flattenFolders(folderTree), [folderTree]);

  if (!autoDjConfig) {
    return (
      <div className="py-12 text-center text-[13px] text-[#5B6069]">
        Loading Auto-DJ configuration...
      </div>
    );
  }

  const patch = (partial: Partial<AutoDjConfig>) => {
    void updateAutoDjConfig({ ...autoDjConfig, ...partial });
  };

  const patchFilter = (partial: Partial<FocusFilter>) => {
    const next: FocusFilter = {
      ...DEFAULT_FOCUS_FILTER,
      ...(autoDjConfig.customFilter ?? {}),
      ...partial,
    };
    const isEmpty =
      next.codecs.length === 0 &&
      next.genres.length === 0 &&
      !next.onlyFavorites &&
      !next.onlyHires &&
      !next.onlyDsd &&
      (next.minDr === null || next.minDr === undefined);
    patch({ customFilter: isEmpty ? null : next });
  };

  const handleSourceKindChange = (kind: AutoDjSource["kind"]) => {
    let source: AutoDjSource = { kind: "allLibrary" };
    if (kind === "favorites") {
      source = { kind: "favorites" };
    } else if (kind === "playlist") {
      source = { kind: "playlist", id: playlists[0]?.id ?? 0 };
    } else if (kind === "smartPlaylist") {
      source = { kind: "smartPlaylist", id: smartPlaylists[0]?.id ?? 0 };
    } else if (kind === "folder") {
      source = { kind: "folder", path: flatFolders[0]?.path ?? "" };
    }
    patch({ source });
  };

  const filter = autoDjConfig.customFilter ?? DEFAULT_FOCUS_FILTER;

  return (
    <div className="max-h-[54vh] space-y-5 overflow-y-auto px-1 -mx-1 pt-2 pb-2 text-[12.5px]">
      {/* Master Enable + Regenerate */}
      <div className="flex items-center justify-between rounded-xl border border-white/[0.08] bg-[#0A0B0D]/60 px-4 py-3">
        <div className="space-y-0.5">
          <div className="flex items-center gap-2">
            <Sparkles
              className={cn(
                "h-3.5 w-3.5",
                autoDjEnabled ? "text-[#34D399]" : "text-[#8A8F98]",
              )}
              strokeWidth={1.5}
            />
            <span className="font-medium text-[#F3F4F6]">Local Auto-DJ</span>
            {autoDjEnabled && <Badge variant="bitperfect">ACTIVE</Badge>}
          </div>
          <p className="text-[11.5px] text-[#8A8F98]">
            100% offline queue curation using SQLite metadata & gapless preload.
          </p>
        </div>
        <div className="flex items-center gap-2.5">
          {autoDjEnabled && (
            <Button
              variant="secondary"
              size="sm"
              onClick={() => void regenerateAutoDjUpcoming()}
              title="Regenerate upcoming Auto-DJ tracks (keeps your manual queue)"
            >
              <RefreshCw className="h-3.5 w-3.5 text-[#818CF8]" strokeWidth={1.5} />
              <span>Regenerate</span>
            </Button>
          )}
          <Switch
            checked={autoDjEnabled}
            onCheckedChange={(checked) => void toggleAutoDj(checked)}
          />
        </div>
      </div>

      {/* Source & Selection Strategy */}
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <div className="space-y-1.5">
          <label className="text-[11px] font-medium uppercase tracking-[0.06em] text-[#8A8F98]">
            Source Pool
          </label>
          <Select
            value={autoDjConfig.source.kind}
            onValueChange={(v) => handleSourceKindChange(v as AutoDjSource["kind"])}
          >
            <SelectTrigger>
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="allLibrary">All Library</SelectItem>
              <SelectItem value="favorites">Favorites</SelectItem>
              <SelectItem value="smartPlaylist" disabled={smartPlaylists.length === 0}>
                Smart Playlist
              </SelectItem>
              <SelectItem value="playlist" disabled={playlists.length === 0}>
                Playlist
              </SelectItem>
              <SelectItem value="folder" disabled={flatFolders.length === 0}>
                Folder
              </SelectItem>
            </SelectContent>
          </Select>
        </div>

        <div className="space-y-1.5">
          <label className="text-[11px] font-medium uppercase tracking-[0.06em] text-[#8A8F98]">
            Selection Mode
          </label>
          <Select
            value={autoDjConfig.selectionMode}
            onValueChange={(v) =>
              patch({ selectionMode: v as AutoDjSelectionMode })
            }
          >
            <SelectTrigger>
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="balanced">Balanced</SelectItem>
              <SelectItem value="preferFavorites">Prefer Favorites</SelectItem>
              <SelectItem value="rediscover">Rediscover (Low Plays)</SelectItem>
              <SelectItem value="recentlyAdded">Recently Added</SelectItem>
              <SelectItem value="highDynamicRange">High Dynamic Range (DR ≥ 10)</SelectItem>
            </SelectContent>
          </Select>
        </div>
      </div>

      {/* Conditional Secondary Source Picker */}
      {autoDjConfig.source.kind === "playlist" && playlists.length > 0 && (
        <div className="space-y-1.5">
          <label className="text-[11px] font-medium uppercase tracking-[0.06em] text-[#8A8F98]">
            Playlist
          </label>
          <Select
            value={String(autoDjConfig.source.id)}
            onValueChange={(v) => patch({ source: { kind: "playlist", id: Number(v) } })}
          >
            <SelectTrigger>
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {playlists.map((pl) => (
                <SelectItem key={pl.id} value={String(pl.id)}>
                  {pl.name} ({pl.trackCount})
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
      )}

      {autoDjConfig.source.kind === "smartPlaylist" && smartPlaylists.length > 0 && (
        <div className="space-y-1.5">
          <label className="text-[11px] font-medium uppercase tracking-[0.06em] text-[#8A8F98]">
            Smart Playlist
          </label>
          <Select
            value={String(autoDjConfig.source.id)}
            onValueChange={(v) =>
              patch({ source: { kind: "smartPlaylist", id: Number(v) } })
            }
          >
            <SelectTrigger>
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {smartPlaylists.map((sp) => (
                <SelectItem key={sp.id} value={String(sp.id)}>
                  {sp.name}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
      )}

      {autoDjConfig.source.kind === "folder" && flatFolders.length > 0 && (
        <div className="space-y-1.5">
          <label className="text-[11px] font-medium uppercase tracking-[0.06em] text-[#8A8F98]">
            Folder
          </label>
          <Select
            value={autoDjConfig.source.path}
            onValueChange={(v) => patch({ source: { kind: "folder", path: v } })}
          >
            <SelectTrigger>
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {flatFolders.map((f) => (
                <SelectItem key={f.path} value={f.path}>
                  {f.label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
      )}

      {/* Unit & Quick Custom Filters */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-1.5">
          <span className="mr-1 text-[11px] uppercase tracking-[0.06em] text-[#8A8F98]">
            Unit
          </span>
          {(["track", "album"] as AutoDjUnit[]).map((u) => (
            <button
              key={u}
              type="button"
              onClick={() => patch({ unit: u })}
              className={cn(
                "rounded-md border px-2.5 py-1 text-[11.5px] font-medium capitalize transition-colors",
                autoDjConfig.unit === u
                  ? "border-[#818CF8]/50 bg-[#818CF8]/15 text-[#C7D2FE]"
                  : "border-white/[0.08] bg-white/[0.02] text-[#8A8F98] hover:text-[#F3F4F6]",
              )}
            >
              {u}
            </button>
          ))}
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          <button
            type="button"
            onClick={() => patchFilter({ onlyHires: !filter.onlyHires })}
            className={cn(
              "rounded-md border px-2 py-1 text-[11px] font-medium transition-colors",
              filter.onlyHires
                ? "border-[#60A5FA]/45 bg-[#60A5FA]/15 text-[#60A5FA]"
                : "border-white/[0.08] text-[#8A8F98] hover:text-[#F3F4F6]",
            )}
          >
            Hi-Res
          </button>
          <button
            type="button"
            onClick={() => patchFilter({ onlyDsd: !filter.onlyDsd })}
            className={cn(
              "rounded-md border px-2 py-1 text-[11px] font-medium transition-colors",
              filter.onlyDsd
                ? "border-[#818CF8]/45 bg-[#818CF8]/15 text-[#C7D2FE]"
                : "border-white/[0.08] text-[#8A8F98] hover:text-[#F3F4F6]",
            )}
          >
            DSD
          </button>
          <button
            type="button"
            onClick={() =>
              patchFilter({ minDr: filter.minDr && filter.minDr >= 10 ? null : 10 })
            }
            className={cn(
              "rounded-md border px-2 py-1 text-[11px] font-medium transition-colors",
              filter.minDr && filter.minDr >= 10
                ? "border-[#34D399]/45 bg-[#34D399]/15 text-[#34D399]"
                : "border-white/[0.08] text-[#8A8F98] hover:text-[#F3F4F6]",
            )}
          >
            DR ≥ 10
          </button>
        </div>
      </div>

      <Separator />

      {/* Rolling Buffer & Anti-Repeat */}
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
        <div className="space-y-3">
          <div className="text-[11px] font-medium uppercase tracking-[0.06em] text-[#8A8F98]">
            Rolling Queue Buffer
          </div>
          <SettingSlider
            label="Initial Size"
            value={autoDjConfig.initialSize}
            min={1}
            max={40}
            step={1}
            display={`${autoDjConfig.initialSize}`}
            onCommit={(v) => patch({ initialSize: v })}
          />
          <SettingSlider
            label="Maintain Upcoming"
            value={autoDjConfig.maintainUpcoming}
            min={1}
            max={20}
            step={1}
            display={`${autoDjConfig.maintainUpcoming}`}
            onCommit={(v) => patch({ maintainUpcoming: v })}
          />
          <SettingSlider
            label="Retain History"
            value={autoDjConfig.retainHistory}
            min={0}
            max={60}
            step={1}
            display={`${autoDjConfig.retainHistory}`}
            onCommit={(v) => patch({ retainHistory: v })}
          />
        </div>

        <div className="space-y-3">
          <div className="text-[11px] font-medium uppercase tracking-[0.06em] text-[#8A8F98]">
            Anti-Repeat Rules
          </div>
          <SettingSlider
            label="Min Artist Gap"
            value={autoDjConfig.minArtistGap}
            min={0}
            max={15}
            step={1}
            display={`${autoDjConfig.minArtistGap} tracks`}
            onCommit={(v) => patch({ minArtistGap: v })}
          />
          <SettingSlider
            label="Min Album Gap"
            value={autoDjConfig.minAlbumGap}
            min={0}
            max={20}
            step={1}
            display={`${autoDjConfig.minAlbumGap} tracks`}
            onCommit={(v) => patch({ minAlbumGap: v })}
          />
          <SettingSlider
            label="No Repeat Window"
            value={autoDjConfig.noRepeatTrackHours}
            min={0}
            max={168}
            step={1}
            display={`${autoDjConfig.noRepeatTrackHours} h`}
            onCommit={(v) => patch({ noRepeatTrackHours: v })}
          />
        </div>
      </div>

      <Separator />

      {/* Local Similarity & DAC Sample Rate Family */}
      <div className="space-y-3">
        <div className="flex items-center justify-between">
          <div>
            <div className="text-[11px] font-medium uppercase tracking-[0.06em] text-[#8A8F98]">
              Local Similarity Scoring
            </div>
            <div className="text-[11px] text-[#5B6069]">
              Matches genre tags, release era, and Dynamic Range locally.
            </div>
          </div>
          <Switch
            checked={autoDjConfig.similarityEnabled}
            onCheckedChange={(checked) => patch({ similarityEnabled: checked })}
          />
        </div>

        <div
          className={cn(
            "grid grid-cols-1 gap-3 sm:grid-cols-2 transition-opacity",
            !autoDjConfig.similarityEnabled && "opacity-45 pointer-events-none",
          )}
        >
          <SettingSlider
            label="Genre Weight"
            value={Math.round(autoDjConfig.sameGenreWeight * 100)}
            min={0}
            max={100}
            step={5}
            display={`${Math.round(autoDjConfig.sameGenreWeight * 100)}%`}
            onCommit={(v) => patch({ sameGenreWeight: v / 100 })}
          />
          <SettingSlider
            label="Era Proximity"
            value={Math.round(autoDjConfig.eraProximityWeight * 100)}
            min={0}
            max={100}
            step={5}
            display={`${Math.round(autoDjConfig.eraProximityWeight * 100)}%`}
            onCommit={(v) => patch({ eraProximityWeight: v / 100 })}
          />
          <SettingSlider
            label="DR Proximity"
            value={Math.round(autoDjConfig.drProximityWeight * 100)}
            min={0}
            max={100}
            step={5}
            display={`${Math.round(autoDjConfig.drProximityWeight * 100)}%`}
            onCommit={(v) => patch({ drProximityWeight: v / 100 })}
          />
          <SettingSlider
            label="Artist Bias"
            value={Math.round(autoDjConfig.artistBias * 100)}
            min={-100}
            max={100}
            step={5}
            display={`${autoDjConfig.artistBias >= 0 ? "+" : ""}${Math.round(autoDjConfig.artistBias * 100)}%`}
            onCommit={(v) => patch({ artistBias: v / 100 })}
          />
        </div>

        <div className="flex items-center justify-between rounded-xl border border-white/[0.08] bg-[#0A0B0D]/50 px-3.5 py-2.5">
          <div>
            <div className="text-[12.5px] font-medium text-[#F3F4F6]">
              Same Sample Rate Family (44.1k / 48k)
            </div>
            <div className="text-[11px] text-[#8A8F98]">
              Prefers matching clock families to minimize DAC relay clicks in Exclusive / ASIO.
            </div>
          </div>
          <Switch
            checked={autoDjConfig.sameSampleRateFamily}
            onCheckedChange={(checked) => patch({ sameSampleRateFamily: checked })}
          />
        </div>
      </div>

      <ExcludedTracksSection />
    </div>
  );
}

function ExcludedTracksSection() {
  const libraryVersion = useLibraryStore((s) => s.libraryVersion);
  const patchTrack = useLibraryStore((s) => s.patchTrack);
  const [open, setOpen] = useState(false);
  const [items, setItems] = useState<TrackRecord[]>([]);

  useEffect(() => {
    let cancelled = false;
    void api
      .getExcludedAutoDjTracks()
      .then((res) => {
        if (!cancelled) setItems(res);
      })
      .catch(() => {
        if (!cancelled) setItems([]);
      });
    return () => {
      cancelled = true;
    };
  }, [libraryVersion]);

  const handleRestore = (track: TrackRecord) => {
    void api
      .setTrackExcludeFromAutoDj(track.id, false)
      .then((updated) => {
        patchTrack(updated);
        setItems((prev) => prev.filter((t) => t.id !== track.id));
      })
      .catch(() => undefined);
  };

  return (
    <div className="rounded-xl border border-white/[0.08] bg-[#0A0B0D]/40">
      <button
        type="button"
        onClick={() => setOpen((v) => !v)}
        className="flex w-full items-center justify-between px-3.5 py-2.5 text-left text-[12px] font-medium text-[#D1D5DB] hover:bg-white/[0.03]"
      >
        <span className="inline-flex items-center gap-2">
          <Ban className="h-3.5 w-3.5 text-[#8A8F98]" strokeWidth={1.5} />
          <span>Excluded Tracks ({items.length})</span>
        </span>
        <ChevronDown
          className={cn(
            "h-3.5 w-3.5 text-[#8A8F98] transition-transform",
            open && "rotate-180",
          )}
          strokeWidth={1.5}
        />
      </button>

      {open && (
        <div className="border-t border-white/[0.06] px-2.5 py-2">
          {items.length === 0 ? (
            <div className="py-3 text-center text-[11px] text-[#5B6069]">
              No excluded tracks. Right-click any track or album to exclude it from Auto-DJ.
            </div>
          ) : (
            <div className="max-h-44 space-y-1 overflow-y-auto">
              {items.map((t) => (
                <div
                  key={t.id}
                  className="flex items-center justify-between gap-2 rounded-lg px-2 py-1.5 hover:bg-white/[0.04]"
                >
                  <div className="min-w-0">
                    <div className="truncate text-[12px] text-[#F3F4F6]">{t.title}</div>
                    <div className="truncate text-[10.5px] text-[#8A8F98]">
                      {t.artist} · {t.album}
                    </div>
                  </div>
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={() => handleRestore(t)}
                    title="Include back in Auto-DJ"
                  >
                    <Undo2 className="h-3 w-3" strokeWidth={1.5} />
                    <span>Restore</span>
                  </Button>
                </div>
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  );
}

function SettingSlider({
  label,
  value,
  min,
  max,
  step,
  display,
  onCommit,
}: {
  label: string;
  value: number;
  min: number;
  max: number;
  step: number;
  display: string;
  onCommit: (value: number) => void;
}) {
  const [draft, setDraft] = useState<number | null>(null);
  const shown = draft ?? value;

  return (
    <div className="space-y-1">
      <div className="flex items-center justify-between text-[11.5px]">
        <span className="text-[#D1D5DB]">{label}</span>
        <span className="tabular-mono text-[#8A8F98]">
          {draft !== null ? String(draft) : display}
        </span>
      </div>
      <Slider
        value={[shown]}
        min={min}
        max={max}
        step={step}
        onValueChange={(v) => {
          if (typeof v[0] === "number") setDraft(v[0]);
        }}
        onValueCommit={(v) => {
          if (typeof v[0] === "number") {
            const next = v[0];
            setDraft(null);
            onCommit(next);
          }
        }}
        rangeClassName="bg-[#818CF8]"
      />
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
  const queueEntries = usePlayerStore((s) => s.queueEntries);
  const currentIndex = usePlayerStore((s) => s.currentIndex);
  const autoDjEnabled = usePlayerStore((s) => s.autoDjEnabled);
  const playTracks = usePlayerStore((s) => s.playTracks);
  const removeFromQueue = usePlayerStore((s) => s.removeFromQueue);
  const regenerateAutoDjUpcoming = usePlayerStore((s) => s.regenerateAutoDjUpcoming);

  const { historyItems, currentEntry, upNextUser, upNextAuto } = useMemo(() => {
    const history: Array<{ entry: QueueEntry; index: number }> = [];
    const user: Array<{ entry: QueueEntry; index: number }> = [];
    const auto: Array<{ entry: QueueEntry; index: number }> = [];
    let current: { entry: QueueEntry; index: number } | null = null;

    for (let i = 0; i < queueEntries.length; i++) {
      const entry = queueEntries[i];
      if (currentIndex !== null && i < currentIndex) {
        history.push({ entry, index: i });
      } else if (currentIndex !== null && i === currentIndex) {
        current = { entry, index: i };
      } else if (entry.origin === "autoDj") {
        auto.push({ entry, index: i });
      } else {
        user.push({ entry, index: i });
      }
    }

    return {
      historyItems: history,
      currentEntry: current,
      upNextUser: user,
      upNextAuto: auto,
    };
  }, [queueEntries, currentIndex]);

  const handlePlay = (idx: number) => {
    void playTracks(queue, idx);
  };

  const handleRemove = (idx: number) => {
    void removeFromQueue(idx);
  };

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
                Lyrics, Queue & Auto-DJ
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
                <TabsTrigger value="queue">Queue ({queueEntries.length})</TabsTrigger>
                <TabsTrigger value="auto-dj" className="flex items-center gap-1.5">
                  <Sparkles className="h-3 w-3 text-[#818CF8]" strokeWidth={1.5} />
                  <span>Auto-DJ</span>
                  {autoDjEnabled && (
                    <span className="h-1.5 w-1.5 rounded-full bg-[#34D399]" />
                  )}
                </TabsTrigger>
              </TabsList>

              <TabsContent value="lyrics">
                <SyncedLyricsPanel trackId={currentTrack?.id ?? null} variant="drawer" />
              </TabsContent>

              <TabsContent value="queue">
                <div className="max-h-[54vh] space-y-4 overflow-y-auto pt-2 px-1 -mx-1">
                  {queueEntries.length === 0 ? (
                    <div className="py-12 text-center text-[13px] text-[#5B6069]">
                      Queue is empty
                    </div>
                  ) : (
                    <>
                      {currentEntry && (
                        <div className="space-y-1">
                          <div className="px-3 text-[10.5px] font-medium uppercase tracking-[0.06em] text-[#8A8F98]">
                            Now Playing
                          </div>
                          <QueueRow
                            entry={currentEntry.entry}
                            index={currentEntry.index}
                            isCurrent
                            onPlay={handlePlay}
                          />
                        </div>
                      )}

                      {upNextUser.length > 0 && (
                        <div className="space-y-1">
                          <div className="flex items-center justify-between px-3">
                            <span className="text-[10.5px] font-medium uppercase tracking-[0.06em] text-[#8A8F98]">
                              Up Next ({upNextUser.length})
                            </span>
                          </div>
                          <div className="divide-y divide-white/[0.04]">
                            {upNextUser.map(({ entry, index }) => (
                              <QueueRow
                                key={`${entry.track.id}-${index}`}
                                entry={entry}
                                index={index}
                                isCurrent={false}
                                onPlay={handlePlay}
                                onRemove={handleRemove}
                              />
                            ))}
                          </div>
                        </div>
                      )}

                      {(upNextAuto.length > 0 || autoDjEnabled) && (
                        <div className="space-y-1">
                          <div className="flex items-center justify-between px-3">
                            <div className="flex items-center gap-1.5">
                              <Sparkles
                                className="h-3 w-3 text-[#818CF8]"
                                strokeWidth={1.5}
                              />
                              <span className="text-[10.5px] font-medium uppercase tracking-[0.06em] text-[#8A8F98]">
                                Auto-DJ ({upNextAuto.length})
                              </span>
                            </div>
                            {autoDjEnabled && (
                              <Button
                                variant="ghost"
                                size="sm"
                                className="h-6 px-2 text-[11px] text-[#8A8F98] hover:text-[#F3F4F6]"
                                onClick={() => void regenerateAutoDjUpcoming()}
                              >
                                <RefreshCw className="h-3 w-3" strokeWidth={1.5} />
                                <span>Regenerate</span>
                              </Button>
                            )}
                          </div>
                          {upNextAuto.length === 0 ? (
                            <div className="px-3 py-3 text-[12px] text-[#5B6069]">
                              Auto-DJ will replenish tracks automatically.
                            </div>
                          ) : (
                            <div className="divide-y divide-white/[0.04]">
                              {upNextAuto.map(({ entry, index }) => (
                                <QueueRow
                                  key={`${entry.track.id}-${index}`}
                                  entry={entry}
                                  index={index}
                                  isCurrent={false}
                                  onPlay={handlePlay}
                                  onRemove={handleRemove}
                                />
                              ))}
                            </div>
                          )}
                        </div>
                      )}

                      {historyItems.length > 0 && (
                        <div className="space-y-1 opacity-70">
                          <div className="px-3 text-[10.5px] font-medium uppercase tracking-[0.06em] text-[#5B6069]">
                            Recently Played ({historyItems.length})
                          </div>
                          <div className="divide-y divide-white/[0.03]">
                            {historyItems.map(({ entry, index }) => (
                              <QueueRow
                                key={`${entry.track.id}-${index}`}
                                entry={entry}
                                index={index}
                                isCurrent={false}
                                onPlay={handlePlay}
                                onRemove={handleRemove}
                              />
                            ))}
                          </div>
                        </div>
                      )}
                    </>
                  )}
                </div>
              </TabsContent>

              <TabsContent value="auto-dj">
                <AutoDjSettingsPanel />
              </TabsContent>
            </Tabs>
          </div>
        </Drawer.Content>
      </Drawer.Portal>
    </Drawer.Root>
  );
}
