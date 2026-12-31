import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Ban, Disc3, Pencil, Play } from "lucide-react";
import { toast } from "sonner";
import { getSavedScroll, saveScroll } from "@/lib/scrollMemory";
import { api, coverUrl } from "@/lib/tauri";
import { formatKhzShort, isHiRes } from "@/lib/format";
import type { AlbumSummary } from "@/lib/types";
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
  ContextMenuTrigger,
} from "@/components/ui/context-menu";

const BASE_COLLATOR = new Intl.Collator(undefined, { sensitivity: "base" });

const GRID_PADDING_X = 48; // p-6 left + right
const GRID_GAP = 20; // gap-5
const MIN_CARD_WIDTH = 176;
const CARD_META_HEIGHT = 96; // title + artist + badge + row breathing room

interface AlbumGridProps {
  albums: AlbumSummary[];
  scrollKey?: string;
  onSelect: (album: AlbumSummary) => void;
}

export function AlbumGrid({ albums, scrollKey, onSelect }: AlbumGridProps) {
  const playTracks = usePlayerStore((s) => s.playTracks);
  const openAlbumTagEditor = useUiStore((s) => s.openAlbumTagEditor);
  const refreshAll = useLibraryStore((s) => s.refreshAll);
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const [containerWidth, setContainerWidth] = useState(1024);
  const [activeLetter, setActiveLetter] = useState<string | null>(null);
  const { visible: railVisible, triggerScroll, setHovering } =
    useScrollRailVisibility();

  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const measure = () => {
      if (el.clientWidth > 0) setContainerWidth(el.clientWidth);
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [albums.length]);

  const { sortedAlbums, availableLetters, firstIndexByLetter } = useMemo(() => {
    const sorted = [...albums].sort((a, b) =>
      BASE_COLLATOR.compare(a.album, b.album),
    );
    const letters = new Set<string>();
    const firstMap = new Map<string, number>();
    sorted.forEach((item, idx) => {
      const l = getIndexLetter(item.album);
      if (!firstMap.has(l)) {
        firstMap.set(l, idx);
        letters.add(l);
      }
    });
    return {
      sortedAlbums: sorted,
      availableLetters: letters,
      firstIndexByLetter: firstMap,
    };
  }, [albums]);

  const { cols, cardWidth, rowHeight } = useMemo(() => {
    const inner = Math.max(MIN_CARD_WIDTH, containerWidth - GRID_PADDING_X);
    const computedCols = Math.max(
      1,
      Math.floor((inner + GRID_GAP) / (MIN_CARD_WIDTH + GRID_GAP)),
    );
    const computedCardW = (inner - GRID_GAP * (computedCols - 1)) / computedCols;
    return {
      cols: computedCols,
      cardWidth: computedCardW,
      rowHeight: Math.ceil(computedCardW + CARD_META_HEIGHT),
    };
  }, [containerWidth]);

  const rowCount = Math.ceil(sortedAlbums.length / cols);

  const firstRowByLetter = useMemo(() => {
    const map = new Map<string, number>();
    firstIndexByLetter.forEach((albumIdx, letter) => {
      map.set(letter, Math.floor(albumIdx / cols));
    });
    return map;
  }, [firstIndexByLetter, cols]);

  const virtualizer = useVirtualizer({
    count: rowCount,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => rowHeight,
    overscan: 4,
    paddingStart: 24,
    paddingEnd: 128,
  });

  // Keep row measurements aligned when container resizes across column breakpoints.
  useEffect(() => {
    virtualizer.measure();
  }, [rowHeight, virtualizer]);

  const virtualRows = virtualizer.getVirtualItems();

  const handleQuickPlay = useCallback(
    async (e: React.MouseEvent, album: AlbumSummary) => {
      e.stopPropagation();
      const tracks = await api.getAlbumTracks(album.album, album.albumArtist);
      if (tracks.length > 0) {
        void playTracks(tracks, 0);
      }
    },
    [playTracks],
  );

  const handleSelectLetter = useCallback(
    (letter: string) => {
      const rowIdx = firstRowByLetter.get(letter);
      if (rowIdx !== undefined) {
        virtualizer.scrollToIndex(rowIdx, { align: "start" });
        setActiveLetter(letter);
      }
    },
    [firstRowByLetter, virtualizer],
  );

  const syncActiveLetter = useCallback(() => {
    const items = virtualizer.getVirtualItems();
    const firstRow = items[0];
    if (!firstRow) return;
    const firstAlbum = sortedAlbums[firstRow.index * cols];
    if (firstAlbum) {
      setActiveLetter(getIndexLetter(firstAlbum.album));
    }
  }, [virtualizer, sortedAlbums, cols]);

  useLayoutEffect(() => {
    if (!scrollKey || !scrollRef.current) return;
    const saved = getSavedScroll(scrollKey);
    scrollRef.current.scrollTop = saved;
    if (saved > 0) {
      syncActiveLetter();
    }
  }, [scrollKey, sortedAlbums.length, syncActiveLetter]);

  const handleScroll = useCallback(() => {
    triggerScroll();
    const container = scrollRef.current;
    if (!container) return;
    if (scrollKey) saveScroll(scrollKey, container.scrollTop);
    syncActiveLetter();
  }, [triggerScroll, scrollKey, syncActiveLetter]);

  // All hooks must remain strictly above this early return.
  if (sortedAlbums.length === 0) {
    return (
      <div className="flex h-48 items-center justify-center text-[13px] text-[#5B6069]">
        No albums indexed yet
      </div>
    );
  }

  return (
    <div className="relative flex h-full overflow-hidden">
      <div
        ref={scrollRef}
        onScroll={handleScroll}
        className="flex-1 overflow-y-auto px-6"
      >
        <div
          style={{
            height: `${virtualizer.getTotalSize()}px`,
            width: "100%",
            position: "relative",
          }}
        >
          {virtualRows.map((vRow) => {
            const startIdx = vRow.index * cols;
            const rowAlbums = sortedAlbums.slice(startIdx, startIdx + cols);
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
                  display: "grid",
                  gridTemplateColumns: `repeat(${cols}, minmax(0, 1fr))`,
                  gap: `${GRID_GAP}px`,
                  alignContent: "start",
                }}
              >
                {rowAlbums.map((album) => {
                  const art = coverUrl(album.coverPath);
                  const hiRes = isHiRes(album.maxBitDepth, album.maxSampleRate);
                  const allExcluded = Boolean(album.allExcludedFromAutoDj);
                  return (
                    <ContextMenu key={`${album.albumArtist}::${album.album}`}>
                      <ContextMenuTrigger asChild>
                        <div
                          onClick={() => {
                            if (scrollKey && scrollRef.current) {
                              saveScroll(scrollKey, scrollRef.current.scrollTop);
                            }
                            onSelect(album);
                          }}
                          className="group cursor-pointer select-none"
                        >
                          <div
                            className="relative w-full overflow-hidden rounded-xl border border-white/[0.08] bg-[#111317] transition-colors group-hover:border-white/[0.16]"
                            style={{ height: `${Math.floor(cardWidth)}px` }}
                          >
                            {art ? (
                              <img
                                src={art}
                                alt={album.album}
                                loading="lazy"
                                className="h-full w-full object-cover transition-transform duration-300 group-hover:scale-[1.03]"
                              />
                            ) : (
                              <div className="flex h-full w-full items-center justify-center text-[#3A3E47]">
                                <Disc3 className="h-12 w-12" strokeWidth={1.25} />
                              </div>
                            )}

                            {allExcluded && (
                              <div
                                title="Excluded from Auto-DJ"
                                className="absolute top-2.5 left-2.5 flex h-6 w-6 items-center justify-center rounded-full border border-white/[0.12] bg-[#0A0B0D]/80 text-[#8A8F98] backdrop-blur-sm"
                              >
                                <Ban className="h-3.5 w-3.5" strokeWidth={1.5} />
                              </div>
                            )}

                            <button
                              type="button"
                              onClick={(e) => void handleQuickPlay(e, album)}
                              className="absolute bottom-2.5 right-2.5 flex h-9 w-9 translate-y-1 items-center justify-center rounded-full bg-[#F3F4F6] text-[#0A0B0D] opacity-0 shadow-lg transition-all duration-150 group-hover:translate-y-0 group-hover:opacity-100 hover:scale-105"
                              title="Play Album"
                            >
                              <Play
                                className="h-4 w-4 fill-current ml-0.5"
                                strokeWidth={1.5}
                              />
                            </button>
                          </div>

                          <div className="mt-2.5 space-y-0.5">
                            <div className="truncate text-[13px] font-medium text-[#F3F4F6]">
                              {album.album}
                            </div>
                            <div className="truncate text-[12px] text-[#8A8F98]">
                              {album.albumArtist}
                              {album.year ? ` · ${album.year}` : ""}
                            </div>
                            <div className="pt-1">
                              <Badge variant={hiRes ? "hires" : "default"}>
                                {album.primaryCodec} ·{" "}
                                {album.maxBitDepth > 1 ? `${album.maxBitDepth}/` : ""}
                                {formatKhzShort(album.maxSampleRate)}
                              </Badge>
                            </div>
                          </div>
                        </div>
                      </ContextMenuTrigger>
                      <ContextMenuContent>
                        <ContextMenuItem
                          onSelect={() => {
                            void api.getAlbumTracks(album.album, album.albumArtist).then((tr) => {
                              if (tr.length > 0) void playTracks(tr, 0);
                            });
                          }}
                        >
                          <Play className="h-3.5 w-3.5" strokeWidth={1.5} />
                          <span>Play Album</span>
                        </ContextMenuItem>
                        <ContextMenuItem
                          onSelect={() => {
                            void api.getAlbumTracks(album.album, album.albumArtist).then((tr) => {
                              if (tr.length > 0) {
                                openAlbumTagEditor({
                                  album: album.album,
                                  albumArtist: album.albumArtist,
                                  coverPath: album.coverPath,
                                  tracks: tr,
                                });
                              }
                            });
                          }}
                        >
                          <Pencil className="h-3.5 w-3.5" strokeWidth={1.5} />
                          <span>Edit Album Tags</span>
                        </ContextMenuItem>
                        <ContextMenuSeparator />
                        <ContextMenuItem
                          onSelect={() => {
                            const nextExcluded = !allExcluded;
                            void api
                              .setAlbumExcludeFromAutoDj(
                                album.album,
                                album.albumArtist,
                                nextExcluded,
                              )
                              .then(async () => {
                                await refreshAll();
                                toast.success(
                                  nextExcluded
                                    ? `Excluded "${album.album}" from Auto-DJ`
                                    : `Included "${album.album}" in Auto-DJ`,
                                );
                              })
                              .catch((err) => toast.error(String(err)));
                          }}
                        >
                          <Ban className="h-3.5 w-3.5 text-[#8A8F98]" strokeWidth={1.5} />
                          <span>
                            {allExcluded
                              ? "Include Album in Auto-DJ"
                              : "Exclude Album from Auto-DJ"}
                          </span>
                        </ContextMenuItem>
                      </ContextMenuContent>
                    </ContextMenu>
                  );
                })}
              </div>
            );
          })}
        </div>
      </div>

      <AlphabetRail
        availableLetters={availableLetters}
        activeLetter={activeLetter}
        visible={railVisible}
        onHoverChange={setHovering}
        onSelectLetter={handleSelectLetter}
      />
    </div>
  );
}
