import { memo, useEffect, useState } from "react";
import {
  Activity,
  AudioLines,
  Disc3,
  ListMusic,
  Lock,
  Maximize2,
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
} from "lucide-react";
import { coverUrl } from "@/lib/tauri";
import { formatDurationMs, formatKhzShort } from "@/lib/format";
import { cn } from "@/lib/utils";
import { useAudioConfigStore } from "@/stores/useAudioConfigStore";
import { usePlayerStore } from "@/stores/usePlayerStore";
import { useProgressStore } from "@/stores/useProgressStore";
import { useUiStore } from "@/stores/useUiStore";
import { MiniSpectrumCanvas } from "@/components/visualizer/MiniSpectrumCanvas";
import { Button } from "@/components/ui/button";
import { Slider } from "@/components/ui/slider";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";

/** Isolated memoized SeekBar with drag lock so 10 Hz ticks never fight user scrubbing. */
const SeekBar = memo(function SeekBar() {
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
    <div
      className="flex w-full max-w-[420px] items-center gap-2.5"
      onClick={(e) => e.stopPropagation()}
    >
      <span className="w-10 text-right text-[10.5px] tabular-mono text-[#8A8F98]">
        {formatDurationMs(displayMs)}
      </span>
      <Slider
        value={[Math.min(displayMs, max)]}
        max={max}
        step={250}
        onValueChange={(v) => {
          if (typeof v[0] === "number") {
            setDraggingMs(v[0]);
          }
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
      <span className="w-10 text-[10.5px] tabular-mono text-[#8A8F98]">
        {formatDurationMs(durationMs)}
      </span>
    </div>
  );
});

export function PlayerBar() {
  const nowPlayingOpen = useUiStore((s) => s.nowPlayingOpen);
  const setNowPlayingOpen = useUiStore((s) => s.setNowPlayingOpen);
  const activeDrawer = useUiStore((s) => s.activeDrawer);
  const toggleDrawer = useUiStore((s) => s.toggleDrawer);
  const openLyricsQueueTab = useUiStore((s) => s.openLyricsQueueTab);
  const mainVisible = useUiStore((s) => s.mainVisible);

  const currentTrack = usePlayerStore((s) => s.currentTrack);
  const state = usePlayerStore((s) => s.state);
  const shuffle = usePlayerStore((s) => s.shuffle);
  const autoDjEnabled = usePlayerStore((s) => s.autoDjEnabled);
  const repeat = usePlayerStore((s) => s.repeat);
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

  if (nowPlayingOpen) return null;

  const isExclusive =
    config?.output_mode === "WasapiExclusive" || config?.output_mode === "Asio";
  const isPlaying = state === "Playing";
  const art = coverUrl(currentTrack?.coverPath ?? null);
  const volumeLocked =
    signalPath?.volumeControllable !== undefined
      ? !signalPath.volumeControllable
      : isExclusive && config?.volume_mode === "FixedFullScale";
  const volume = isExclusive
    ? (config?.exclusive_volume_linear ?? 1)
    : (config?.shared_volume_linear ?? 1);

  const quality = signalPath?.classification;
  const pillColor =
    quality === "BitPerfect"
      ? "border-[#34D399]/35 bg-[#34D399]/10 text-[#34D399]"
      : quality === "Enhanced"
        ? "border-[#60A5FA]/35 bg-[#60A5FA]/10 text-[#60A5FA]"
        : quality === "Shared"
          ? "border-[#FBBF24]/35 bg-[#FBBF24]/10 text-[#FBBF24]"
          : "border-white/[0.08] bg-white/[0.03] text-[#8A8F98]";

  const dotColor =
    quality === "BitPerfect"
      ? "bg-[#34D399]"
      : quality === "Enhanced"
        ? "bg-[#60A5FA]"
        : quality === "Shared"
          ? "bg-[#FBBF24]"
          : "bg-[#5B6069]";

  const pillLabel =
    quality === "BitPerfect"
      ? "BIT-PERFECT"
      : quality === "Enhanced"
        ? "ENHANCED"
        : quality === "Shared"
          ? "SHARED"
          : isExclusive
            ? "EXCLUSIVE"
            : "SHARED";

  const openNowPlaying = () => {
    setNowPlayingOpen(true);
  };

  return (
    <div className="pointer-events-none fixed left-[224px] right-0 bottom-4 z-30 flex justify-center px-4">
      <div
        onClick={openNowPlaying}
        role="button"
        tabIndex={0}
        onKeyDown={(e) => {
          if (e.key === "Enter") openNowPlaying();
        }}
        title="Click to open Now Playing view (N)"
        className="pointer-events-auto flex h-[74px] w-full max-w-[1160px] items-center justify-between gap-4 rounded-2xl border border-white/[0.08] bg-[#111317]/95 px-4 shadow-[0_18px_50px_rgba(0,0,0,0.65)] backdrop-blur-xl transition-colors hover:border-white/[0.15] cursor-pointer"
      >
        {/* Left: Track info + expand hover hint + Signal Path Pill */}
        <div className="group flex min-w-0 w-[290px] items-center gap-3">
          <div className="relative h-11 w-11 shrink-0 overflow-hidden rounded-lg border border-white/[0.08] bg-[#161920]">
            {art ? (
              <img src={art} alt="" className="h-full w-full object-cover" />
            ) : (
              <div className="flex h-full w-full items-center justify-center text-[#5B6069]">
                <Disc3 className="h-5 w-5" strokeWidth={1.5} />
              </div>
            )}
            <div className="absolute inset-0 flex items-center justify-center bg-black/55 opacity-0 transition-opacity group-hover:opacity-100">
              <Maximize2 className="h-3.5 w-3.5 text-[#F3F4F6]" strokeWidth={1.5} />
            </div>
          </div>
          <div className="min-w-0 flex-1">
            <div className="truncate text-[13px] font-medium text-[#F3F4F6] group-hover:text-white">
              {currentTrack ? currentTrack.title : "Not Playing"}
            </div>
            <div className="flex items-center gap-2 mt-0.5">
              <span className="truncate text-[11.5px] text-[#8A8F98]">
                {currentTrack ? currentTrack.artist : "Select a track to begin"}
              </span>
              <button
                type="button"
                onClick={(e) => {
                  e.stopPropagation();
                  toggleDrawer("signal");
                }}
                className={cn(
                  "inline-flex shrink-0 items-center gap-1 rounded border px-1.5 py-[1px] text-[9.5px] font-medium tracking-[0.04em] tabular-mono transition-opacity hover:opacity-85",
                  pillColor,
                )}
                title="Inspect Signal Path (S)"
              >
                <span className={cn("h-1.5 w-1.5 rounded-full", dotColor)} />
                <span>
                  {pillLabel}
                  {currentTrack
                    ? ` · ${currentTrack.bitDepth > 1 ? `${currentTrack.bitDepth}/` : ""}${formatKhzShort(currentTrack.sampleRate)}`
                    : ""}
                </span>
              </button>
            </div>
          </div>
        </div>

        {/* Center: Transport + Isolated SeekBar */}
        <div
          className="flex flex-1 flex-col items-center gap-1"
          onClick={(e) => e.stopPropagation()}
        >
          <div className="flex items-center gap-1.5">
            <Button
              variant="ghost"
              size="icon-sm"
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
                  <Sparkles className="h-3.5 w-3.5" strokeWidth={1.5} />
                  <span className="absolute right-1 top-1 h-1.5 w-1.5 rounded-full bg-[#34D399]" />
                </>
              ) : (
                <Shuffle className="h-3.5 w-3.5" strokeWidth={1.5} />
              )}
            </Button>
            <Button
              variant="ghost"
              size="icon-sm"
              onClick={() => void prev()}
              title="Previous (Shift+Left)"
            >
              <SkipBack className="h-4 w-4" strokeWidth={1.5} />
            </Button>
            <button
              type="button"
              onClick={() => void togglePlay()}
              className="flex h-8 w-8 items-center justify-center rounded-full bg-[#F3F4F6] text-[#0A0B0D] transition-transform hover:scale-105 active:scale-95"
              title="Play / Pause (Space)"
            >
              {isPlaying ? (
                <Pause className="h-4 w-4 fill-current" strokeWidth={1.5} />
              ) : (
                <Play className="h-4 w-4 fill-current ml-0.5" strokeWidth={1.5} />
              )}
            </button>
            <Button
              variant="ghost"
              size="icon-sm"
              onClick={() => void next()}
              title="Next (Shift+Right)"
            >
              <SkipForward className="h-4 w-4" strokeWidth={1.5} />
            </Button>
            <Button
              variant="ghost"
              size="icon-sm"
              onClick={() => void cycleRepeat()}
              className={repeat !== "off" ? "text-[#818CF8]" : undefined}
              title={`Repeat: ${repeat}`}
            >
              {repeat === "one" ? (
                <Repeat1 className="h-3.5 w-3.5" strokeWidth={1.5} />
              ) : (
                <Repeat className="h-3.5 w-3.5" strokeWidth={1.5} />
              )}
            </Button>
          </div>
          <SeekBar />
        </div>

        {/* Right: FFT Canvas + Volume + 4 separated vaul Drawer Triggers */}
        <div
          className="flex w-[312px] shrink-0 items-center justify-end gap-1.5"
          onClick={(e) => e.stopPropagation()}
        >
          <MiniSpectrumCanvas
            active={isPlaying && mainVisible}
            onClick={() => toggleDrawer("signal")}
          />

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

          <Tooltip>
            <TooltipTrigger asChild>
              <div className="flex items-center gap-1.5 w-[82px]">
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

          <div className="ml-1 flex items-center gap-0.5 border-l border-white/[0.08] pl-1.5">
            <Button
              variant="ghost"
              size="icon-sm"
              className={
                activeDrawer === "output"
                  ? "text-[#818CF8] bg-white/[0.06]"
                  : undefined
              }
              onClick={() => toggleDrawer("output")}
              title="Audio Output & Upscaling (O)"
            >
              <SlidersHorizontal className="h-4 w-4" strokeWidth={1.5} />
            </Button>
            <Button
              variant="ghost"
              size="icon-sm"
              className={
                activeDrawer === "eq"
                  ? "text-[#818CF8] bg-white/[0.06]"
                  : undefined
              }
              onClick={() => toggleDrawer("eq")}
              title="Parametric EQ (G)"
            >
              <AudioLines className="h-4 w-4" strokeWidth={1.5} />
            </Button>
            <Button
              variant="ghost"
              size="icon-sm"
              className={
                activeDrawer === "signal"
                  ? "text-[#818CF8] bg-white/[0.06]"
                  : undefined
              }
              onClick={() => toggleDrawer("signal")}
              title="Signal Path & Spectrogram (S)"
            >
              <Activity className="h-4 w-4" strokeWidth={1.5} />
            </Button>
            <Button
              variant="ghost"
              size="icon-sm"
              className={
                activeDrawer === "lyrics-queue"
                  ? "text-[#818CF8] bg-white/[0.06]"
                  : undefined
              }
              onClick={() => toggleDrawer("lyrics-queue")}
              title="Lyrics & Queue (L / Q)"
            >
              <ListMusic className="h-4 w-4" strokeWidth={1.5} />
            </Button>
          </div>
        </div>
      </div>
    </div>
  );
}
