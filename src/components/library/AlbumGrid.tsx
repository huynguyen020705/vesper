import { useCallback, useLayoutEffect, useMemo, useRef, useState } from "react";
import { Disc3, Play } from "lucide-react";
import { getSavedScroll, saveScroll } from "@/lib/scrollMemory";
import { api, coverUrl } from "@/lib/tauri";
import { formatKhzShort, isHiRes } from "@/lib/format";
import type { AlbumSummary } from "@/lib/types";
import { usePlayerStore } from "@/stores/usePlayerStore";
import { AlphabetRail, getIndexLetter } from "@/components/library/AlphabetRail";
import { useScrollRailVisibility } from "@/lib/useScrollRailVisibility";
import { Badge } from "@/components/ui/badge";

interface AlbumGridProps {
  albums: AlbumSummary[];
  scrollKey?: string;
  onSelect: (album: AlbumSummary) => void;
}

export function AlbumGrid({ albums, scrollKey, onSelect }: AlbumGridProps) {
  const playTracks = usePlayerStore((s) => s.playTracks);
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const [activeLetter, setActiveLetter] = useState<string | null>(null);
  const { visible: railVisible, triggerScroll, setHovering } =
    useScrollRailVisibility();

  const { sortedAlbums, availableLetters, firstIndexByLetter } = useMemo(() => {
    const sorted = [...albums].sort((a, b) =>
      a.album.localeCompare(b.album, undefined, { sensitivity: "base" }),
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

  const handleQuickPlay = async (e: React.MouseEvent, album: AlbumSummary) => {
    e.stopPropagation();
    const tracks = await api.getAlbumTracks(album.album, album.albumArtist);
    if (tracks.length > 0) {
      void playTracks(tracks, 0);
    }
  };

  const handleSelectLetter = useCallback((letter: string) => {
    const container = scrollRef.current;
    if (!container) return;
    const anchor = container.querySelector<HTMLElement>(
      `[data-alpha-anchor="${letter}"]`,
    );
    if (anchor) {
      anchor.scrollIntoView({ behavior: "auto", block: "start" });
      setActiveLetter(letter);
    }
  }, []);

  const syncActiveLetter = useCallback(() => {
    const container = scrollRef.current;
    if (!container) return;
    const top = container.getBoundingClientRect().top + 32;
    const anchors = container.querySelectorAll<HTMLElement>("[data-alpha-anchor]");
    let current: string | null = null;
    for (const el of anchors) {
      if (el.getBoundingClientRect().top <= top) {
        current = el.dataset.alphaAnchor ?? null;
      } else {
        break;
      }
    }
    if (current) setActiveLetter(current);
  }, []);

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
        className="flex-1 overflow-y-auto p-6 pb-32"
      >
        <div className="grid grid-cols-[repeat(auto-fill,minmax(176px,1fr))] gap-5">
          {sortedAlbums.map((album, idx) => {
            const art = coverUrl(album.coverPath);
            const hiRes = isHiRes(album.maxBitDepth, album.maxSampleRate);
            const letter = getIndexLetter(album.album);
            const isAnchor = firstIndexByLetter.get(letter) === idx;

            return (
              <div
                key={`${album.albumArtist}::${album.album}`}
                data-alpha-anchor={isAnchor ? letter : undefined}
                onClick={() => {
                  if (scrollKey && scrollRef.current) {
                    saveScroll(scrollKey, scrollRef.current.scrollTop);
                  }
                  onSelect(album);
                }}
                className="group cursor-pointer scroll-mt-4 select-none"
              >
                <div className="relative aspect-square w-full overflow-hidden rounded-xl border border-white/[0.08] bg-[#111317] transition-colors group-hover:border-white/[0.16]">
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

                  <button
                    type="button"
                    onClick={(e) => void handleQuickPlay(e, album)}
                    className="absolute bottom-2.5 right-2.5 flex h-9 w-9 translate-y-1 items-center justify-center rounded-full bg-[#F3F4F6] text-[#0A0B0D] opacity-0 shadow-lg transition-all duration-150 group-hover:translate-y-0 group-hover:opacity-100 hover:scale-105"
                    title="Play Album"
                  >
                    <Play className="h-4 w-4 fill-current ml-0.5" strokeWidth={1.5} />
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
