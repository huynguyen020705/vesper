import { useEffect, useState } from "react";
import { Ban, BarChart3, BookOpen, Disc3, Pencil, Play } from "lucide-react";
import { toast } from "sonner";
import {
  formatDurationMs,
  formatKhzShort,
  isHiRes,
  pluralize,
} from "@/lib/format";
import { api, coverUrl } from "@/lib/tauri";
import type { AlbumSummary, BookletInfo, TrackRecord } from "@/lib/types";
import { useLibraryStore } from "@/stores/useLibraryStore";
import { BookletViewerModal } from "@/components/library/BookletViewerModal";
import { TrackListVirtual } from "@/components/library/TrackListVirtual";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";

export interface DiscGroup {
  discNumber: number;
  tracks: TrackRecord[];
  totalDurationMs: number;
}

interface AlbumDetailViewProps {
  selectedAlbum: { album: string; albumArtist: string };
  albumMeta: AlbumSummary | null | undefined;
  detailTracks: TrackRecord[];
  visibleAlbumTracks: TrackRecord[];
  discGroups: DiscGroup[];
  selectedDisc: number | null;
  onSelectDisc: (disc: number | null) => void;
  editions: AlbumSummary[];
  onSelectEdition: (album: { album: string; albumArtist: string }) => void;
  onPlayTracks: (tracks: TrackRecord[], startIndex: number) => void;
  onEditAlbumTags: () => void;
}

export function AlbumDetailView({
  selectedAlbum,
  albumMeta,
  detailTracks,
  visibleAlbumTracks,
  discGroups,
  selectedDisc,
  onSelectDisc,
  editions,
  onSelectEdition,
  onPlayTracks,
  onEditAlbumTags,
}: AlbumDetailViewProps) {
  const coverSrc = coverUrl(albumMeta?.coverPath ?? null);
  const bookletPath =
    albumMeta?.bookletPath ??
    detailTracks.find((t) => t.bookletPath)?.bookletPath ??
    null;
  const [activeBooklet, setActiveBooklet] = useState<BookletInfo | null>(null);
  const [openingBooklet, setOpeningBooklet] = useState(false);
  const [togglingExclude, setTogglingExclude] = useState(false);
  const refreshAll = useLibraryStore((s) => s.refreshAll);
  const allExcluded =
    detailTracks.length > 0
      ? detailTracks.every((t) => Boolean(t.excludeFromAutoDj))
      : Boolean(albumMeta?.allExcludedFromAutoDj);

  const handleToggleAlbumExclude = () => {
    if (togglingExclude || detailTracks.length === 0) return;
    const nextExcluded = !allExcluded;
    setTogglingExclude(true);
    void api
      .setAlbumExcludeFromAutoDj(selectedAlbum.album, selectedAlbum.albumArtist, nextExcluded)
      .then(async () => {
        await refreshAll();
        toast.success(
          nextExcluded
            ? `Excluded "${selectedAlbum.album}" from Auto-DJ`
            : `Included "${selectedAlbum.album}" in Auto-DJ`,
        );
      })
      .catch((e) => toast.error(String(e)))
      .finally(() => setTogglingExclude(false));
  };

  useEffect(() => {
    setActiveBooklet(null);
  }, [selectedAlbum.album, selectedAlbum.albumArtist]);

  const handleOpenBooklet = () => {
    if (!bookletPath || openingBooklet) return;
    setOpeningBooklet(true);
    void api
      .getBookletInfo(bookletPath)
      .then((info) => {
        if (info.kind === "pdf") {
          void api
            .openBookletExternal(info.path)
            .catch((e) => toast.error(String(e)));
        } else {
          setActiveBooklet(info);
        }
      })
      .catch((e) => toast.error(String(e)))
      .finally(() => setOpeningBooklet(false));
  };

  return (
    <div className="flex flex-1 flex-col overflow-hidden">
      <div className="flex items-end gap-5 border-b border-white/[0.06] bg-[#111317]/40 px-6 py-5">
        <div className="h-28 w-28 shrink-0 overflow-hidden rounded-xl border border-white/[0.1] bg-[#161920] shadow-xl">
          {coverSrc ? (
            <img src={coverSrc} alt="" className="h-full w-full object-cover" />
          ) : (
            <div className="flex h-full w-full items-center justify-center text-[#3A3E47]">
              <Disc3 className="h-10 w-10" strokeWidth={1.25} />
            </div>
          )}
        </div>

        <div className="space-y-2 min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-2">
            {albumMeta && (
              <Badge
                variant={
                  isHiRes(albumMeta.maxBitDepth, albumMeta.maxSampleRate)
                    ? "hires"
                    : "default"
                }
              >
                {albumMeta.primaryCodec} ·{" "}
                {albumMeta.maxBitDepth > 1 ? `${albumMeta.maxBitDepth}-BIT / ` : ""}
                {formatKhzShort(albumMeta.maxSampleRate)}Hz
              </Badge>
            )}
            {typeof albumMeta?.albumDrScore === "number" && (
              <Badge variant="bitperfect">DR{albumMeta.albumDrScore}</Badge>
            )}
            {allExcluded && (
              <Badge variant="default" className="gap-1 text-[#8A8F98]">
                <Ban className="h-3 w-3" strokeWidth={1.5} />
                <span>Excluded from Auto-DJ</span>
              </Badge>
            )}
          </div>

          <h2 className="truncate text-2xl font-semibold tracking-[-0.02em] text-[#F3F4F6]">
            {selectedAlbum.album}
          </h2>
          <p className="text-[13px] text-[#8A8F98]">
            {selectedAlbum.albumArtist}
            {albumMeta?.year ? ` · ${albumMeta.year}` : ""}
            {discGroups.length > 1 ? ` · ${discGroups.length} CDs` : ""}
            {albumMeta
              ? ` · ${pluralize(albumMeta.trackCount, "track")} · ${formatDurationMs(albumMeta.totalDurationMs)}`
              : ""}
          </p>

          {/* Multi-Disc CD Switcher */}
          {discGroups.length > 1 && (
            <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
              <button
                type="button"
                onClick={() => onSelectDisc(null)}
                className={cn(
                  "rounded-md border px-2 py-0.5 text-[11px] font-medium transition-colors",
                  selectedDisc === null
                    ? "border-[#818CF8]/60 bg-[#818CF8]/15 text-[#C7D2FE]"
                    : "border-white/[0.08] bg-white/[0.03] text-[#8A8F98] hover:text-[#F3F4F6]",
                )}
              >
                All ({discGroups.length} CDs)
              </button>
              {discGroups.map((g) => {
                const active = selectedDisc === g.discNumber;
                return (
                  <button
                    key={g.discNumber}
                    type="button"
                    onClick={() => onSelectDisc(g.discNumber)}
                    className={cn(
                      "inline-flex items-center gap-1.5 rounded-md border px-2 py-0.5 text-[11px] font-medium transition-colors",
                      active
                        ? "border-[#818CF8]/60 bg-[#818CF8]/15 text-[#C7D2FE]"
                        : "border-white/[0.08] bg-white/[0.03] text-[#8A8F98] hover:text-[#F3F4F6]",
                    )}
                  >
                    <span>CD {g.discNumber}</span>
                    <span className="tabular-mono text-[10px] opacity-75">
                      {g.tracks.length}
                    </span>
                  </button>
                );
              })}
            </div>
          )}

          {/* Multi-Version Album Edition Switcher */}
          {editions.length > 1 && (
            <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
              {editions.map((ed) => {
                const active =
                  ed.album === selectedAlbum.album &&
                  ed.albumArtist === selectedAlbum.albumArtist;
                return (
                  <button
                    key={`${ed.albumArtist}::${ed.album}`}
                    type="button"
                    onClick={() =>
                      onSelectEdition({ album: ed.album, albumArtist: ed.albumArtist })
                    }
                    className={cn(
                      "rounded-md border px-2 py-0.5 text-[11px] font-medium transition-colors",
                      active
                        ? "border-[#818CF8]/60 bg-[#818CF8]/15 text-[#C7D2FE]"
                        : "border-white/[0.08] bg-white/[0.03] text-[#8A8F98] hover:text-[#F3F4F6]",
                    )}
                  >
                    {ed.editionLabel || ed.album}
                    {typeof ed.albumDrScore === "number" ? ` · DR${ed.albumDrScore}` : ""}
                  </button>
                );
              })}
            </div>
          )}

          <div className="flex flex-wrap items-center gap-2 pt-1">
            <Button
              variant="default"
              size="sm"
              onClick={() => onPlayTracks(visibleAlbumTracks, 0)}
              disabled={visibleAlbumTracks.length === 0}
            >
              <Play className="h-3.5 w-3.5 fill-current" strokeWidth={1.5} />
              <span>
                {selectedDisc !== null ? `Play CD ${selectedDisc}` : "Play Album"}
              </span>
            </Button>
            {bookletPath && (
              <Button
                variant="secondary"
                size="sm"
                disabled={openingBooklet}
                onClick={handleOpenBooklet}
              >
                <BookOpen className="h-3.5 w-3.5 text-[#818CF8]" strokeWidth={1.5} />
                <span>Booklet</span>
              </Button>
            )}
            <Button
              variant="ghost"
              size="sm"
              onClick={() => {
                toast.info("Running background EBU R128 / DR analysis...");
                void api.startLoudnessScan(false);
              }}
            >
              <BarChart3 className="h-3.5 w-3.5 text-[#34D399]" strokeWidth={1.5} />
              <span>Analyze DR</span>
            </Button>
            <Button
              variant="ghost"
              size="sm"
              disabled={detailTracks.length === 0}
              onClick={onEditAlbumTags}
            >
              <Pencil className="h-3.5 w-3.5 text-[#8A8F98]" strokeWidth={1.5} />
              <span>Edit Album Tags</span>
            </Button>
            <Button
              variant="ghost"
              size="sm"
              disabled={detailTracks.length === 0 || togglingExclude}
              onClick={handleToggleAlbumExclude}
              className={allExcluded ? "text-[#C7D2FE]" : undefined}
            >
              <Ban className="h-3.5 w-3.5 text-[#8A8F98]" strokeWidth={1.5} />
              <span>{allExcluded ? "Include in Auto-DJ" : "Exclude from Auto-DJ"}</span>
            </Button>
          </div>
        </div>
      </div>

      <div className="flex-1 overflow-hidden">
        <TrackListVirtual
          tracks={visibleAlbumTracks}
          showAlbumColumn={false}
          groupByDisc={selectedDisc === null}
        />
      </div>

      {activeBooklet && (
        <BookletViewerModal
          info={activeBooklet}
          albumTitle={selectedAlbum.album}
          onClose={() => setActiveBooklet(null)}
        />
      )}
    </div>
  );
}
