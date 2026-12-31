import { memo, useCallback, useLayoutEffect, useMemo, useRef } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import {
  Activity,
  Ban,
  BarChart3,
  Disc3,
  FolderOpen,
  Heart,
  ListEnd,
  ListPlus,
  Pause,
  Pencil,
  Play,
  Plus,
  Sparkles,
} from "lucide-react";
import { toast } from "sonner";
import { getSavedScroll, saveScroll } from "@/lib/scrollMemory";
import { api } from "@/lib/tauri";
import {
  formatDurationMs,
  formatTrackBadge,
  isHiRes,
  resolveTrackDiscNumber,
} from "@/lib/format";
import type { TrackRecord } from "@/lib/types";
import { cn } from "@/lib/utils";
import { useLibraryStore } from "@/stores/useLibraryStore";
import { usePlayerStore } from "@/stores/usePlayerStore";
import { useUiStore } from "@/stores/useUiStore";
import { AlphabetRail, getIndexLetter } from "@/components/library/AlphabetRail";
import { useScrollRailVisibility } from "@/lib/useScrollRailVisibility";
import { Badge } from "@/components/ui/badge";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuSub,
  ContextMenuSubContent,
  ContextMenuSubTrigger,
  ContextMenuTrigger,
} from "@/components/ui/context-menu";

interface TrackListVirtualProps {
  tracks: TrackRecord[];
  showAlbumColumn?: boolean;
  showTrackNumber?: boolean;
  enableAlphabetRail?: boolean;
  alphabetKey?: (track: TrackRecord) => string;
  scrollKey?: string;
  groupByDisc?: boolean;
}

type VirtualRowItem =
  | {
      kind: "disc-header";
      discNumber: number;
      trackCount: number;
      totalDurationMs: number;
      firstTrackIndex: number;
      discTracks: TrackRecord[];
    }
  | {
      kind: "track";
      track: TrackRecord;
      trackIndex: number;
    };

const ROW_HEIGHT = 44;
const DISC_HEADER_HEIGHT = 40;

export const TrackListVirtual = memo(function TrackListVirtual({
  tracks,
  showAlbumColumn = true,
  showTrackNumber = true,
  enableAlphabetRail = false,
  alphabetKey,
  scrollKey,
  groupByDisc = false,
}: TrackListVirtualProps) {
  const parentRef = useRef<HTMLDivElement | null>(null);
  const currentTrackId = usePlayerStore((s) => s.currentTrack?.id ?? null);
  const playbackState = usePlayerStore((s) => s.state);
  const playTracks = usePlayerStore((s) => s.playTracks);
  const playNextInQueue = usePlayerStore((s) => s.playNextInQueue);
  const queueLastInQueue = usePlayerStore((s) => s.queueLastInQueue);
  const seedAutoDjFromTrack = usePlayerStore((s) => s.seedAutoDjFromTrack);
  const togglePlay = usePlayerStore((s) => s.togglePlay);
  const toggleFavorite = useLibraryStore((s) => s.toggleFavorite);
  const favoriteIds = useLibraryStore((s) => s.favoriteIds);
  const favoritesLoaded = useLibraryStore((s) => s.favoritesLoaded);
  const playlists = useLibraryStore((s) => s.playlists);
  const addTrackToPlaylist = useLibraryStore((s) => s.addTrackToPlaylist);
  const openSpectrogram = useUiStore((s) => s.openSpectrogram);
  const openTagEditor = useUiStore((s) => s.openTagEditor);
  const refreshAll = useLibraryStore((s) => s.refreshAll);

  const rows = useMemo<VirtualRowItem[]>(() => {
    if (!groupByDisc || tracks.length === 0) {
      return tracks.map((track, trackIndex) => ({ kind: "track", track, trackIndex }));
    }
    const discNumbers = tracks.map(resolveTrackDiscNumber);
    const distinctCount = new Set(discNumbers).size;
    if (distinctCount < 2) {
      return tracks.map((track, trackIndex) => ({ kind: "track", track, trackIndex }));
    }

    const out: VirtualRowItem[] = [];
    let i = 0;
    while (i < tracks.length) {
      const discNumber = discNumbers[i];
      let j = i;
      let totalDurationMs = 0;
      const discTracks: TrackRecord[] = [];
      while (j < tracks.length && discNumbers[j] === discNumber) {
        totalDurationMs += tracks[j].durationMs;
        discTracks.push(tracks[j]);
        j += 1;
      }
      out.push({
        kind: "disc-header",
        discNumber,
        trackCount: discTracks.length,
        totalDurationMs,
        firstTrackIndex: i,
        discTracks,
      });
      for (let k = i; k < j; k++) {
        out.push({ kind: "track", track: tracks[k], trackIndex: k });
      }
      i = j;
    }
    return out;
  }, [tracks, groupByDisc]);

  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => parentRef.current,
    estimateSize: (index) =>
      rows[index]?.kind === "disc-header" ? DISC_HEADER_HEIGHT : ROW_HEIGHT,
    getItemKey: (index) => {
      const item = rows[index];
      if (!item) return index;
      return item.kind === "disc-header"
        ? `disc-${item.discNumber}-${item.firstTrackIndex}`
        : `track-${item.track.id}-${item.trackIndex}`;
    },
    overscan: 14,
  });

  useLayoutEffect(() => {
    virtualizer.measure();
  }, [rows, virtualizer]);

  useLayoutEffect(() => {
    if (!scrollKey || !parentRef.current) return;
    const top = getSavedScroll(scrollKey);
    parentRef.current.scrollTop = top;
    if (top > 0) {
      virtualizer.scrollToOffset(top);
    }
  }, [scrollKey, rows.length, virtualizer]);

  const { visible: railVisible, triggerScroll, setHovering } =
    useScrollRailVisibility();

  const { letterMap, availableLetters } = useMemo(() => {
    const map = new Map<string, number>();
    const set = new Set<string>();
    if (!enableAlphabetRail) return { letterMap: map, availableLetters: set };
    const getKey = alphabetKey ?? ((t: TrackRecord) => t.title);
    for (let i = 0; i < rows.length; i++) {
      const item = rows[i];
      if (item.kind !== "track") continue;
      const letter = getIndexLetter(getKey(item.track));
      if (!map.has(letter)) {
        map.set(letter, i);
        set.add(letter);
      }
    }
    return { letterMap: map, availableLetters: set };
  }, [rows, enableAlphabetRail, alphabetKey]);

  const virtualItems = virtualizer.getVirtualItems();
  const activeLetter = useMemo(() => {
    if (!enableAlphabetRail || virtualItems.length === 0) return null;
    const getKey = alphabetKey ?? ((t: TrackRecord) => t.title);
    for (const vRow of virtualItems) {
      const item = rows[vRow.index];
      if (item?.kind === "track") {
        return getIndexLetter(getKey(item.track));
      }
    }
    return null;
  }, [enableAlphabetRail, virtualItems, rows, alphabetKey]);

  const handleSelectLetter = useCallback(
    (letter: string) => {
      const idx = letterMap.get(letter);
      if (idx !== undefined) {
        virtualizer.scrollToIndex(idx, { align: "start" });
      }
    },
    [letterMap, virtualizer],
  );

  if (tracks.length === 0) {
    return (
      <div className="flex h-40 items-center justify-center text-[13px] text-[#5B6069]">
        No tracks found
      </div>
    );
  }

  return (
    <div className="flex h-full flex-col">
      {/* Header */}
      <div className="grid grid-cols-[44px_minmax(180px,2fr)_minmax(120px,1.2fr)_minmax(120px,1.2fr)_150px_36px_58px] items-center gap-3 border-b border-white/[0.08] px-4 py-2 text-[10.5px] font-medium uppercase tracking-[0.06em] text-[#5B6069] select-none">
        <span className="text-center">{showTrackNumber ? "#" : ""}</span>
        <span>Title</span>
        <span>Artist</span>
        <span>{showAlbumColumn ? "Album" : ""}</span>
        <span>Format</span>
        <span />
        <span className="text-right">Time</span>
      </div>

      {/* Virtualized Body + Floating Auto-Hide Alphabet Index Rail */}
      <div className="relative flex min-h-0 flex-1 overflow-hidden">
        <div
          ref={parentRef}
          onScroll={() => {
            if (enableAlphabetRail) triggerScroll();
            if (scrollKey && parentRef.current) {
              saveScroll(scrollKey, parentRef.current.scrollTop);
            }
          }}
          className="flex-1 overflow-y-auto pb-28"
        >
          <div
            style={{
              height: `${virtualizer.getTotalSize()}px`,
              width: "100%",
              position: "relative",
            }}
          >
            {virtualItems.map((vRow) => {
            const item = rows[vRow.index];
            if (!item) return null;

            if (item.kind === "disc-header") {
              return (
                <div
                  key={vRow.key}
                  style={{
                    position: "absolute",
                    top: 0,
                    left: 0,
                    width: "100%",
                    height: `${vRow.size}px`,
                    transform: `translateY(${vRow.start}px)`,
                  }}
                  className={cn(
                    "flex items-center justify-between border-b border-white/[0.06] bg-[#111317]/85 px-4 select-none",
                    vRow.index > 0 && "border-t border-white/[0.06]",
                  )}
                >
                  <div className="flex min-w-0 items-center gap-2">
                    <Disc3 className="h-3.5 w-3.5 shrink-0 text-[#818CF8]" strokeWidth={1.5} />
                    <span className="text-[12px] font-semibold tracking-[0.04em] text-[#F3F4F6]">
                      CD {item.discNumber}
                    </span>
                    <span className="truncate text-[11px] tabular-mono text-[#8A8F98]">
                      {item.trackCount} {item.trackCount === 1 ? "track" : "tracks"} ·{" "}
                      {formatDurationMs(item.totalDurationMs)}
                    </span>
                  </div>
                  <button
                    type="button"
                    onClick={() => void playTracks(item.discTracks, 0)}
                    className="inline-flex h-6 shrink-0 items-center gap-1 rounded-md px-2 text-[11px] font-medium text-[#8A8F98] transition-colors hover:bg-white/[0.06] hover:text-[#F3F4F6]"
                  >
                    <Play className="h-3 w-3 fill-current" strokeWidth={1.5} />
                    <span>Play CD {item.discNumber}</span>
                  </button>
                </div>
              );
            }

            const { track, trackIndex } = item;
            const isActive = currentTrackId === track.id;
            const isPlaying = isActive && playbackState === "Playing";
            const isFav = favoritesLoaded ? favoriteIds.has(track.id) : track.isFavorite;
            const hiRes = isHiRes(track.bitDepth, track.sampleRate);

            return (
              <ContextMenu key={vRow.key}>
                <ContextMenuTrigger asChild>
                  <div
                    role="row"
                    style={{
                      position: "absolute",
                      top: 0,
                      left: 0,
                      width: "100%",
                      height: `${vRow.size}px`,
                      transform: `translateY(${vRow.start}px)`,
                    }}
                    onDoubleClick={() => void playTracks(tracks, trackIndex)}
                    className={cn(
                      "group grid grid-cols-[44px_minmax(180px,2fr)_minmax(120px,1.2fr)_minmax(120px,1.2fr)_150px_36px_58px] items-center gap-3 border-b border-white/[0.04] px-4 text-[13px] transition-colors cursor-default select-none",
                      isActive
                        ? "bg-[#818CF8]/[0.08] text-[#F3F4F6]"
                        : "text-[#D1D5DB] hover:bg-white/[0.035]",
                    )}
                  >
                    <button
                      type="button"
                      onClick={() => {
                        if (isActive) {
                          void togglePlay();
                        } else {
                          void playTracks(tracks, trackIndex);
                        }
                      }}
                      className="flex h-7 w-7 items-center justify-center justify-self-center rounded-md text-[#8A8F98] hover:text-[#F3F4F6]"
                    >
                      {isPlaying ? (
                        <Pause
                          className="h-3.5 w-3.5 text-[#818CF8] fill-current"
                          strokeWidth={1.5}
                        />
                      ) : (
                        <>
                          <span className="group-hover:hidden text-[11.5px] tabular-mono">
                            {showTrackNumber ? (track.trackNumber ?? trackIndex + 1) : ""}
                          </span>
                          <Play
                            className="hidden group-hover:block h-3.5 w-3.5 fill-current"
                            strokeWidth={1.5}
                          />
                        </>
                      )}
                    </button>

                    <span
                      className={cn(
                        "flex min-w-0 items-center gap-1.5 font-medium",
                        isActive ? "text-[#C7D2FE]" : "text-[#F3F4F6]",
                      )}
                    >
                      <span className="truncate">{track.title}</span>
                      {track.excludeFromAutoDj && (
                        <span
                          title="Excluded from Auto-DJ"
                          className="shrink-0 text-[#8A8F98]/80"
                        >
                          <Ban className="h-3 w-3" strokeWidth={1.5} />
                        </span>
                      )}
                    </span>

                    <span className="truncate text-[12.5px] text-[#8A8F98]">
                      {track.artist}
                    </span>

                    <span className="truncate text-[12.5px] text-[#8A8F98]">
                      {showAlbumColumn ? track.album : ""}
                    </span>

                    <div className="flex items-center gap-1.5">
                      <Badge variant={hiRes ? "hires" : "default"}>
                        {formatTrackBadge(track.codec, track.bitDepth, track.sampleRate)}
                      </Badge>
                      {typeof track.drScore === "number" && (
                        <span
                          className={cn(
                            "rounded border px-1 py-0.5 text-[9.5px] font-semibold tabular-mono",
                            track.drScore >= 10
                              ? "border-[#34D399]/30 bg-[#34D399]/10 text-[#34D399]"
                              : track.drScore >= 7
                                ? "border-white/[0.1] bg-white/[0.04] text-[#8A8F98]"
                                : "border-[#FBBF24]/30 bg-[#FBBF24]/10 text-[#FBBF24]",
                          )}
                          title={`Dynamic Range DR${track.drScore}${track.truePeakDbtp !== null && track.truePeakDbtp !== undefined ? ` · Peak ${track.truePeakDbtp.toFixed(1)} dBTP` : ""}`}
                        >
                          DR{track.drScore}
                        </span>
                      )}
                    </div>

                    <button
                      type="button"
                      onClick={() => void toggleFavorite(track.id)}
                      onDoubleClick={(e) => e.stopPropagation()}
                      className={cn(
                        "flex h-7 w-7 items-center justify-center rounded-md transition-opacity",
                        isFav
                          ? "text-[#818CF8] opacity-100"
                          : "text-[#5B6069] opacity-0 group-hover:opacity-100 hover:text-[#F3F4F6]",
                      )}
                      title="Toggle Favorite"
                    >
                      <Heart
                        className={cn("h-3.5 w-3.5", isFav && "fill-current")}
                        strokeWidth={1.5}
                      />
                    </button>

                    <span className="text-right text-[12px] tabular-mono text-[#8A8F98]">
                      {formatDurationMs(track.durationMs)}
                    </span>
                  </div>
                </ContextMenuTrigger>

                <ContextMenuContent>
                  <ContextMenuItem onSelect={() => void playTracks(tracks, trackIndex)}>
                    <Play className="h-3.5 w-3.5" strokeWidth={1.5} />
                    <span>Play Now</span>
                  </ContextMenuItem>
                  <ContextMenuItem
                    onSelect={() => {
                      void playNextInQueue(track);
                      toast.success(`Queued next: ${track.title}`);
                    }}
                  >
                    <ListPlus className="h-3.5 w-3.5" strokeWidth={1.5} />
                    <span>Play Next</span>
                  </ContextMenuItem>
                  <ContextMenuItem
                    onSelect={() => {
                      void queueLastInQueue(track);
                      toast.success(`Queued last: ${track.title}`);
                    }}
                  >
                    <ListEnd className="h-3.5 w-3.5" strokeWidth={1.5} />
                    <span>Queue Last</span>
                  </ContextMenuItem>
                  <ContextMenuItem
                    onSelect={() => {
                      void seedAutoDjFromTrack(track);
                    }}
                  >
                    <Sparkles className="h-3.5 w-3.5 text-[#818CF8]" strokeWidth={1.5} />
                    <span>Start Auto-DJ from this track</span>
                  </ContextMenuItem>
                  {track.id > 0 && (
                    <ContextMenuItem
                      onSelect={() => {
                        const nextExcluded = !Boolean(track.excludeFromAutoDj);
                        void api
                          .setTrackExcludeFromAutoDj(track.id, nextExcluded)
                          .then((updated) => {
                            useLibraryStore.getState().patchTrack(updated);
                            toast.success(
                              nextExcluded
                                ? "Excluded from Auto-DJ"
                                : "Included back in Auto-DJ",
                            );
                          })
                          .catch((err) => toast.error(String(err)));
                      }}
                    >
                      <Ban className="h-3.5 w-3.5 text-[#8A8F98]" strokeWidth={1.5} />
                      <span>
                        {track.excludeFromAutoDj
                          ? "Include in Auto-DJ"
                          : "Exclude from Auto-DJ"}
                      </span>
                    </ContextMenuItem>
                  )}
                  <ContextMenuItem onSelect={() => void toggleFavorite(track.id)}>
                    <Heart className="h-3.5 w-3.5" strokeWidth={1.5} />
                    <span>{isFav ? "Remove Favorite" : "Add to Favorites"}</span>
                  </ContextMenuItem>
                  {playlists.length > 0 && (
                    <>
                      <ContextMenuSeparator />
                      <ContextMenuSub>
                        <ContextMenuSubTrigger>
                          <Plus className="h-3.5 w-3.5" strokeWidth={1.5} />
                          <span>Add to Playlist</span>
                        </ContextMenuSubTrigger>
                        <ContextMenuSubContent className="max-h-60 overflow-y-auto">
                          {playlists.map((pl) => (
                            <ContextMenuItem
                              key={pl.id}
                              onSelect={() => {
                                void addTrackToPlaylist(pl.id, track.id);
                                toast.success(`Added to "${pl.name}"`);
                              }}
                            >
                              <span className="truncate">{pl.name}</span>
                            </ContextMenuItem>
                          ))}
                        </ContextMenuSubContent>
                      </ContextMenuSub>
                    </>
                  )}
                  <ContextMenuSeparator />
                  <ContextMenuItem onSelect={() => openSpectrogram(track.id)}>
                    <Activity className="h-3.5 w-3.5 text-[#818CF8]" strokeWidth={1.5} />
                    <span>Inspect Spectrogram</span>
                  </ContextMenuItem>
                  <ContextMenuItem onSelect={() => openTagEditor(track)}>
                    <Pencil className="h-3.5 w-3.5" strokeWidth={1.5} />
                    <span>Edit Tags & Cover Art</span>
                  </ContextMenuItem>
                  <ContextMenuItem
                    onSelect={() => {
                      toast.info(`Analyzing DR & EBU R128 for "${track.title}"...`);
                      void api
                        .analyzeSingleTrack(track.id)
                        .then(async (updated) => {
                          await refreshAll();
                          toast.success(
                            `${updated.title}: DR${updated.drScore ?? "?"} (${updated.replayGainTrackDb?.toFixed(1) ?? "0.0"} dB RG)`,
                          );
                        })
                        .catch((e) => toast.error(String(e)));
                    }}
                  >
                    <BarChart3 className="h-3.5 w-3.5 text-[#34D399]" strokeWidth={1.5} />
                    <span>Analyze Loudness & DR</span>
                  </ContextMenuItem>
                  <ContextMenuItem
                    onSelect={() => {
                      void revealItemInDir(track.path);
                    }}
                  >
                    <FolderOpen className="h-3.5 w-3.5" strokeWidth={1.5} />
                    <span>Reveal in Explorer</span>
                  </ContextMenuItem>
                </ContextMenuContent>
              </ContextMenu>
            );
          })}
          </div>
        </div>
        {enableAlphabetRail && (
          <AlphabetRail
            availableLetters={availableLetters}
            activeLetter={activeLetter}
            visible={railVisible}
            onHoverChange={setHovering}
            onSelectLetter={handleSelectLetter}
          />
        )}
      </div>
    </div>
  );
});
