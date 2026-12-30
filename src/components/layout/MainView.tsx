import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { openPath } from "@tauri-apps/plugin-opener";
import {
  ArrowLeft,
  BarChart3,
  BookOpen,
  Clock,
  Disc3,
  Filter,
  Pencil,
  Play,
  Save,
  Search,
  X,
} from "lucide-react";
import { toast } from "sonner";
import { clearSavedScroll, getSavedScroll, saveScroll } from "@/lib/scrollMemory";
import { api, coverUrl } from "@/lib/tauri";
import {
  formatDurationMs,
  formatKhzShort,
  isHiRes,
  matchesArtistName,
  pluralize,
  resolveTrackDiscNumber,
} from "@/lib/format";
import type {
  AlbumSummary,
  FocusFilter,
  ListeningStats,
  PlayHistoryEntry,
  TrackRecord,
  TrackSortField,
} from "@/lib/types";
import { useLibraryStore } from "@/stores/useLibraryStore";
import { usePlayerStore } from "@/stores/usePlayerStore";
import { useUiStore } from "@/stores/useUiStore";
import { EmptyState } from "@/components/layout/EmptyState";
import { AlbumGrid } from "@/components/library/AlbumGrid";
import { ArtistList, FolderTree, PlaylistsView } from "@/components/library/LibraryViews";
import { TrackListVirtual } from "@/components/library/TrackListVirtual";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";

const EMPTY_FOCUS: FocusFilter = {
  codecs: [],
  minBitDepth: null,
  minSampleRate: null,
  minDr: null,
  maxDr: null,
  minYear: null,
  maxYear: null,
  genres: [],
  onlyFavorites: false,
  onlyHires: false,
  onlyDsd: false,
  minPlayCount: null,
};

function hasActiveFocus(f: FocusFilter): boolean {
  return (
    f.codecs.length > 0 ||
    f.onlyFavorites ||
    f.onlyHires ||
    f.onlyDsd ||
    f.minDr !== null ||
    f.minYear !== null ||
    f.maxYear !== null
  );
}

export function MainView() {
  const activeNav = useUiStore((s) => s.activeNav);
  const selectedAlbum = useUiStore((s) => s.selectedAlbum);
  const selectedArtist = useUiStore((s) => s.selectedArtist);
  const selectedFolder = useUiStore((s) => s.selectedFolder);
  const selectedPlaylistId = useUiStore((s) => s.selectedPlaylistId);
  const selectedSmartPlaylistId = useUiStore((s) => s.selectedSmartPlaylistId);
  const searchQuery = useUiStore((s) => s.searchQuery);
  const trackSort = useUiStore((s) => s.trackSort);
  const selectAlbum = useUiStore((s) => s.selectAlbum);
  const selectArtist = useUiStore((s) => s.selectArtist);
  const selectFolder = useUiStore((s) => s.selectFolder);
  const selectPlaylist = useUiStore((s) => s.selectPlaylist);
  const selectSmartPlaylist = useUiStore((s) => s.selectSmartPlaylist);
  const goBack = useUiStore((s) => s.goBack);
  const setSearchQuery = useUiStore((s) => s.setSearchQuery);
  const setTrackSort = useUiStore((s) => s.setTrackSort);
  const openAlbumTagEditor = useUiStore((s) => s.openAlbumTagEditor);

  const watchedFolders = useLibraryStore((s) => s.watchedFolders);
  const albums = useLibraryStore((s) => s.albums);
  const artists = useLibraryStore((s) => s.artists);
  const tracks = useLibraryStore((s) => s.tracks);
  const favorites = useLibraryStore((s) => s.favorites);
  const libraryVersion = useLibraryStore((s) => s.libraryVersion);
  const folderTree = useLibraryStore((s) => s.folderTree);
  const playlists = useLibraryStore((s) => s.playlists);
  const smartPlaylists = useLibraryStore((s) => s.smartPlaylists);
  const createPlaylist = useLibraryStore((s) => s.createPlaylist);
  const deletePlaylist = useLibraryStore((s) => s.deletePlaylist);
  const createSmartPlaylist = useLibraryStore((s) => s.createSmartPlaylist);
  const deleteSmartPlaylist = useLibraryStore((s) => s.deleteSmartPlaylist);
  const refreshAll = useLibraryStore((s) => s.refreshAll);
  const playTracks = usePlayerStore((s) => s.playTracks);

  const [detailTracks, setDetailTracks] = useState<TrackRecord[]>([]);
  const [editions, setEditions] = useState<AlbumSummary[]>([]);
  const [selectedDisc, setSelectedDisc] = useState<number | null>(null);
  const [showFocusBar, setShowFocusBar] = useState(false);
  const [focus, setFocus] = useState<FocusFilter>(EMPTY_FOCUS);
  const [focusedTracks, setFocusedTracks] = useState<TrackRecord[] | null>(null);
  const [historyEntries, setHistoryEntries] = useState<PlayHistoryEntry[]>([]);
  const [stats, setStats] = useState<ListeningStats | null>(null);
  const foldersScrollRef = useRef<HTMLDivElement | null>(null);
  const playlistsScrollRef = useRef<HTMLDivElement | null>(null);
  const historyScrollRef = useRef<HTMLDivElement | null>(null);

  const albumMeta = selectedAlbum
    ? albums.find(
        (a) =>
          a.album === selectedAlbum.album &&
          a.albumArtist === selectedAlbum.albumArtist,
      )
    : null;

  useEffect(() => {
    setSelectedDisc(null);
  }, [selectedAlbum]);

  useEffect(() => {
    if (selectedAlbum) {
      void api
        .getAlbumTracks(selectedAlbum.album, selectedAlbum.albumArtist)
        .then(setDetailTracks);
      if (albumMeta?.canonicalAlbumKey) {
        void api
          .getAlbumEditions(albumMeta.canonicalAlbumKey)
          .then(setEditions)
          .catch(() => setEditions([]));
      } else {
        setEditions([]);
      }
    } else if (selectedFolder) {
      void api.getTracksInFolder(selectedFolder).then(setDetailTracks);
      setEditions([]);
    } else if (selectedPlaylistId !== null) {
      void api.getPlaylistTracks(selectedPlaylistId).then(setDetailTracks);
      setEditions([]);
    } else if (selectedSmartPlaylistId !== null) {
      void api
        .getSmartPlaylistTracks(selectedSmartPlaylistId)
        .then(setDetailTracks)
        .catch(() => setDetailTracks([]));
      setEditions([]);
    } else {
      setDetailTracks([]);
      setEditions([]);
    }
  }, [
    selectedAlbum,
    selectedFolder,
    selectedPlaylistId,
    selectedSmartPlaylistId,
    albumMeta?.canonicalAlbumKey,
    libraryVersion,
  ]);

  useEffect(() => {
    if (activeNav === "history") {
      void api.getPlayHistory(100).then(setHistoryEntries).catch(() => {});
      void api.getListeningStats().then(setStats).catch(() => {});
    }
  }, [activeNav, tracks.length, libraryVersion]);

  useEffect(() => {
    if (!hasActiveFocus(focus)) {
      setFocusedTracks(null);
      return;
    }
    void api
      .queryFocusTracks(focus)
      .then(setFocusedTracks)
      .catch(() => setFocusedTracks(null));
  }, [focus, libraryVersion]);

  const filteredAlbums = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    if (!q) return albums;
    return albums.filter(
      (a) =>
        a.album.toLowerCase().includes(q) ||
        a.albumArtist.toLowerCase().includes(q),
    );
  }, [albums, searchQuery]);

  const filteredTracks = useMemo(() => {
    const source =
      activeNav === "favorites"
        ? favorites
        : focusedTracks !== null
          ? focusedTracks
          : tracks;
    const q = searchQuery.trim().toLowerCase();
    const list = q
      ? source.filter(
          (t) =>
            t.title.toLowerCase().includes(q) ||
            t.artist.toLowerCase().includes(q) ||
            t.album.toLowerCase().includes(q),
        )
      : source;
    return [...list].sort((a, b) =>
      a[trackSort].localeCompare(b[trackSort], undefined, { sensitivity: "base" }),
    );
  }, [activeNav, favorites, focusedTracks, tracks, searchQuery, trackSort]);

  const alphabetKeyFn = useCallback((t: TrackRecord) => t[trackSort], [trackSort]);

  const discGroups = useMemo(() => {
    if (!selectedAlbum || detailTracks.length === 0) return [];
    const byDisc = new Map<number, { tracks: TrackRecord[]; totalDurationMs: number }>();
    for (const track of detailTracks) {
      const disc = resolveTrackDiscNumber(track);
      const entry = byDisc.get(disc) ?? { tracks: [], totalDurationMs: 0 };
      entry.tracks.push(track);
      entry.totalDurationMs += track.durationMs;
      byDisc.set(disc, entry);
    }
    return Array.from(byDisc.entries())
      .sort(([a], [b]) => a - b)
      .map(([discNumber, info]) => ({
        discNumber,
        tracks: info.tracks,
        totalDurationMs: info.totalDurationMs,
      }));
  }, [selectedAlbum, detailTracks]);

  const visibleAlbumTracks = useMemo(() => {
    if (selectedDisc === null) return detailTracks;
    return discGroups.find((g) => g.discNumber === selectedDisc)?.tracks ?? detailTracks;
  }, [selectedDisc, discGroups, detailTracks]);

  const artistTracks = useMemo(() => {
    if (!selectedArtist) return [];
    return tracks.filter(
      (t) =>
        matchesArtistName(t.albumArtist, selectedArtist) ||
        matchesArtistName(t.artist, selectedArtist),
    );
  }, [selectedArtist, tracks]);

  const showBack =
    selectedAlbum !== null ||
    selectedArtist !== null ||
    selectedFolder !== null ||
    selectedPlaylistId !== null ||
    selectedSmartPlaylistId !== null;

  useLayoutEffect(() => {
    if (showBack || (watchedFolders.length === 0 && tracks.length === 0)) return;
    if (activeNav === "folders" && foldersScrollRef.current) {
      foldersScrollRef.current.scrollTop = getSavedScroll("folders");
    } else if (activeNav === "playlists" && playlistsScrollRef.current) {
      playlistsScrollRef.current.scrollTop = getSavedScroll("playlists");
    } else if (activeNav === "history" && historyScrollRef.current) {
      historyScrollRef.current.scrollTop = getSavedScroll("history");
    }
  }, [
    showBack,
    activeNav,
    watchedFolders.length,
    tracks.length,
    folderTree.length,
    playlists.length,
    historyEntries.length,
  ]);

  if (watchedFolders.length === 0 && tracks.length === 0) {
    return (
      <main className="flex-1 bg-[#0A0B0D] overflow-hidden">
        <EmptyState />
      </main>
    );
  }

  const heading = selectedAlbum
    ? selectedAlbum.album
    : selectedArtist
      ? selectedArtist
      : selectedFolder
        ? selectedFolder.split(/[/\\]/).filter(Boolean).pop() ?? selectedFolder
        : selectedPlaylistId !== null
          ? playlists.find((p) => p.id === selectedPlaylistId)?.name ?? "Playlist"
          : selectedSmartPlaylistId !== null
            ? smartPlaylists.find((p) => p.id === selectedSmartPlaylistId)?.name ??
              "Smart Playlist"
            : activeNav === "albums"
              ? "Albums"
              : activeNav === "artists"
                ? "Artists"
                : activeNav === "folders"
                  ? "Folders"
                  : activeNav === "playlists"
                    ? "Playlists"
                    : activeNav === "favorites"
                      ? "Favorites"
                      : activeNav === "history"
                        ? "History & Stats"
                        : "All Tracks";

  const handleBack = () => {
    goBack();
  };

  const handleSaveSmartPlaylist = async () => {
    const label = [
      focus.onlyHires ? "Hi-Res" : "",
      focus.onlyDsd ? "DSD" : "",
      focus.minDr ? `DR${focus.minDr}+` : "",
      focus.onlyFavorites ? "Favorites" : "",
      focus.codecs.join("/"),
    ]
      .filter(Boolean)
      .join(" · ");
    const name = label || "Audiophile Focus";
    try {
      await createSmartPlaylist(name, focus);
      toast.success(`Saved Smart Playlist "${name}"`);
    } catch (e) {
      toast.error(String(e));
    }
  };

  return (
    <main className="flex h-full flex-1 flex-col overflow-hidden bg-[#0A0B0D]">
      {/* Top Header */}
      <header className="flex h-14 shrink-0 items-center justify-between border-b border-white/[0.08] px-6">
        <div className="flex items-center gap-3 min-w-0">
          {showBack && (
            <Button variant="ghost" size="icon-sm" onClick={handleBack}>
              <ArrowLeft className="h-4 w-4" strokeWidth={1.5} />
            </Button>
          )}
          <h1 className="truncate text-[16px] font-semibold tracking-[-0.015em] text-[#F3F4F6]">
            {heading}
          </h1>
        </div>

        {!showBack && activeNav !== "history" && (
          <div className="flex items-center gap-2.5">
            {activeNav === "tracks" && (
              <Button
                variant={showFocusBar || hasActiveFocus(focus) ? "secondary" : "ghost"}
                size="sm"
                onClick={() => setShowFocusBar((v) => !v)}
              >
                <Filter className="h-3.5 w-3.5 text-[#818CF8]" strokeWidth={1.5} />
                <span>Focus</span>
              </Button>
            )}
            {(activeNav === "tracks" || activeNav === "favorites") && (
              <div className="hidden sm:flex items-center rounded-lg border border-white/[0.08] bg-[#111317] p-0.5 text-[11px]">
                {(["title", "artist", "album"] as TrackSortField[]).map((field) => (
                  <button
                    key={field}
                    type="button"
                    onClick={() => setTrackSort(field)}
                    className={cn(
                      "rounded-md px-2 py-0.5 font-medium capitalize transition-colors",
                      trackSort === field
                        ? "bg-white/[0.09] text-[#F3F4F6]"
                        : "text-[#8A8F98] hover:text-[#F3F4F6]",
                    )}
                  >
                    {field}
                  </button>
                ))}
              </div>
            )}
            <div className="relative w-52">
              <Search
                className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-[#5B6069]"
                strokeWidth={1.5}
              />
              <input
                value={searchQuery}
                onChange={(e) => {
                  clearSavedScroll(activeNav);
                  setSearchQuery(e.target.value);
                }}
                placeholder="Filter view..."
                className="h-8 w-full rounded-lg border border-white/[0.08] bg-[#111317] pl-8 pr-3 text-[12.5px] text-[#F3F4F6] placeholder:text-[#5B6069] focus:border-[#818CF8] focus:outline-none"
              />
            </div>
          </div>
        )}
      </header>

      {/* Collapsible Audiophile Focus Filter Bar */}
      {!showBack && activeNav === "tracks" && showFocusBar && (
        <div className="flex flex-wrap items-center gap-2 border-b border-white/[0.06] bg-[#111317]/60 px-6 py-2.5 text-xs">
          <FilterChip
            active={focus.onlyHires}
            label="Hi-Res"
            onClick={() => setFocus((f) => ({ ...f, onlyHires: !f.onlyHires }))}
          />
          <FilterChip
            active={focus.onlyDsd}
            label="DSD / SACD"
            onClick={() => setFocus((f) => ({ ...f, onlyDsd: !f.onlyDsd }))}
          />
          <FilterChip
            active={focus.onlyFavorites}
            label="Favorites"
            onClick={() => setFocus((f) => ({ ...f, onlyFavorites: !f.onlyFavorites }))}
          />
          <FilterChip
            active={focus.minDr === 10}
            label="DR10+"
            onClick={() =>
              setFocus((f) => ({ ...f, minDr: f.minDr === 10 ? null : 10 }))
            }
          />
          <FilterChip
            active={focus.minDr === 12}
            label="DR12+"
            onClick={() =>
              setFocus((f) => ({ ...f, minDr: f.minDr === 12 ? null : 12 }))
            }
          />
          {["FLAC", "WAV", "WV", "ALAC", "OPUS", "MP3", "AAC", "OGG"].map((codec) => {
            const on = focus.codecs.includes(codec);
            return (
              <FilterChip
                key={codec}
                active={on}
                label={codec}
                onClick={() =>
                  setFocus((f) => ({
                    ...f,
                    codecs: on
                      ? f.codecs.filter((c) => c !== codec)
                      : [...f.codecs, codec],
                  }))
                }
              />
            );
          })}
          <div className="ml-auto flex items-center gap-1.5">
            {hasActiveFocus(focus) && (
              <>
                <Button
                  variant="secondary"
                  size="sm"
                  className="h-7 text-[11px]"
                  onClick={() => void handleSaveSmartPlaylist()}
                >
                  <Save className="h-3 w-3" strokeWidth={1.5} />
                  <span>Save Smart Playlist</span>
                </Button>
                <Button
                  variant="ghost"
                  size="icon-sm"
                  onClick={() => setFocus(EMPTY_FOCUS)}
                  title="Clear filters"
                >
                  <X className="h-3.5 w-3.5" strokeWidth={1.5} />
                </Button>
              </>
            )}
          </div>
        </div>
      )}

      {/* Album Detail View */}
      {selectedAlbum && (
        <div className="flex flex-1 flex-col overflow-hidden">
          <div className="flex items-end gap-5 border-b border-white/[0.06] bg-[#111317]/40 px-6 py-5">
            <div className="h-28 w-28 shrink-0 overflow-hidden rounded-xl border border-white/[0.1] bg-[#161920] shadow-xl">
              {coverUrl(albumMeta?.coverPath ?? null) ? (
                <img
                  src={coverUrl(albumMeta?.coverPath ?? null) ?? undefined}
                  alt=""
                  className="h-full w-full object-cover"
                />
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
                    onClick={() => setSelectedDisc(null)}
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
                        onClick={() => setSelectedDisc(g.discNumber)}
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
                          selectAlbum({ album: ed.album, albumArtist: ed.albumArtist })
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
                  onClick={() => void playTracks(visibleAlbumTracks, 0)}
                  disabled={visibleAlbumTracks.length === 0}
                >
                  <Play className="h-3.5 w-3.5 fill-current" strokeWidth={1.5} />
                  <span>{selectedDisc !== null ? `Play CD ${selectedDisc}` : "Play Album"}</span>
                </Button>
                {albumMeta?.bookletPath && (
                  <Button
                    variant="secondary"
                    size="sm"
                    onClick={() => {
                      if (albumMeta.bookletPath) {
                        void openPath(albumMeta.bookletPath).catch((e) =>
                          toast.error(String(e)),
                        );
                      }
                    }}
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
                  onClick={() =>
                    openAlbumTagEditor({
                      album: selectedAlbum.album,
                      albumArtist: selectedAlbum.albumArtist,
                      tracks: detailTracks,
                      coverPath: albumMeta?.coverPath ?? null,
                    })
                  }
                >
                  <Pencil className="h-3.5 w-3.5 text-[#8A8F98]" strokeWidth={1.5} />
                  <span>Edit Album Tags</span>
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
        </div>
      )}

      {/* Artist Detail */}
      {!selectedAlbum && selectedArtist && (
        <div className="flex-1 overflow-hidden">
          <TrackListVirtual tracks={artistTracks} />
        </div>
      )}

      {/* Folder Detail */}
      {!selectedAlbum && !selectedArtist && selectedFolder && (
        <div className="flex-1 overflow-hidden">
          <TrackListVirtual tracks={detailTracks} showTrackNumber={false} />
        </div>
      )}

      {/* Playlist / Smart Playlist Detail */}
      {!selectedAlbum &&
        !selectedArtist &&
        !selectedFolder &&
        (selectedPlaylistId !== null || selectedSmartPlaylistId !== null) && (
          <div className="flex-1 overflow-hidden">
            <TrackListVirtual tracks={detailTracks} showTrackNumber={false} />
          </div>
        )}

      {/* Primary Views */}
      {!showBack && activeNav === "albums" && (
        <div className="flex-1 overflow-hidden">
          <AlbumGrid
            albums={filteredAlbums}
            scrollKey="albums"
            onSelect={(a) =>
              selectAlbum({ album: a.album, albumArtist: a.albumArtist })
            }
          />
        </div>
      )}

      {!showBack && activeNav === "artists" && (
        <div className="flex-1 overflow-hidden">
          <ArtistList
            artists={artists}
            scrollKey="artists"
            onSelect={(a) => selectArtist(a)}
          />
        </div>
      )}

      {!showBack && activeNav === "folders" && (
        <div
          ref={foldersScrollRef}
          onScroll={(e) => saveScroll("folders", e.currentTarget.scrollTop)}
          className="flex-1 overflow-y-auto"
        >
          <FolderTree
            nodes={folderTree}
            selectedFolder={selectedFolder}
            onSelect={(p) => selectFolder(p)}
          />
        </div>
      )}

      {!showBack && activeNav === "playlists" && (
        <div
          ref={playlistsScrollRef}
          onScroll={(e) => saveScroll("playlists", e.currentTarget.scrollTop)}
          className="flex-1 overflow-y-auto"
        >
          <PlaylistsView
            playlists={playlists}
            smartPlaylists={smartPlaylists}
            onSelect={(id) => selectPlaylist(id)}
            onSelectSmart={(id) => selectSmartPlaylist(id)}
            onCreate={async (n) => {
              await createPlaylist(n);
            }}
            onDelete={async (id) => {
              await deletePlaylist(id);
            }}
            onDeleteSmart={async (id) => {
              await deleteSmartPlaylist(id);
            }}
            onRefresh={refreshAll}
          />
        </div>
      )}

      {!showBack && (activeNav === "favorites" || activeNav === "tracks") && (
        <div className="flex-1 overflow-hidden">
          <TrackListVirtual
            tracks={filteredTracks}
            showTrackNumber={false}
            enableAlphabetRail
            alphabetKey={alphabetKeyFn}
            scrollKey={activeNav}
          />
        </div>
      )}

      {/* 100% Local Play History & Listening Stats */}
      {!showBack && activeNav === "history" && (
        <div
          ref={historyScrollRef}
          onScroll={(e) => saveScroll("history", e.currentTarget.scrollTop)}
          className="flex-1 overflow-y-auto p-6 pb-32 space-y-6"
        >
          <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
            <div className="rounded-xl border border-white/[0.07] bg-[#111317] p-4">
              <div className="text-[11px] uppercase tracking-[0.06em] text-[#5B6069]">
                Total Plays
              </div>
              <div className="mt-1 text-2xl font-semibold tabular-mono text-[#F3F4F6]">
                {stats?.totalPlays ?? 0}
              </div>
            </div>
            <div className="rounded-xl border border-white/[0.07] bg-[#111317] p-4">
              <div className="text-[11px] uppercase tracking-[0.06em] text-[#5B6069]">
                Listening Time
              </div>
              <div className="mt-1 text-2xl font-semibold tabular-mono text-[#818CF8]">
                {((stats?.totalDurationMs ?? 0) / 3_600_000).toFixed(1)} h
              </div>
            </div>
            <div className="rounded-xl border border-white/[0.07] bg-[#111317] p-4">
              <div className="text-[11px] uppercase tracking-[0.06em] text-[#5B6069]">
                Top Codec
              </div>
              <div className="mt-1 text-2xl font-semibold tabular-mono text-[#34D399]">
                {stats?.byCodec[0]?.codec ?? "—"}
              </div>
            </div>
          </div>

          {stats && stats.topArtists.length > 0 && (
            <div className="rounded-xl border border-white/[0.07] bg-[#111317] p-4 space-y-2">
              <div className="text-[11px] font-medium uppercase tracking-[0.06em] text-[#5B6069]">
                Top Artists (Local Only)
              </div>
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
                {stats.topArtists.map(([artist, cnt]) => (
                  <div
                    key={artist}
                    className="flex items-center justify-between rounded-lg bg-[#0A0B0D] px-3 py-2 text-xs"
                  >
                    <span className="truncate text-[#F3F4F6]">{artist}</span>
                    <span className="tabular-mono text-[#8A8F98]">{cnt} plays</span>
                  </div>
                ))}
              </div>
            </div>
          )}

          <div className="rounded-xl border border-white/[0.07] bg-[#111317] overflow-hidden">
            <div className="flex items-center gap-2 border-b border-white/[0.06] px-4 py-3 text-[11px] font-medium uppercase tracking-[0.06em] text-[#5B6069]">
              <Clock className="h-3.5 w-3.5 text-[#818CF8]" strokeWidth={1.5} />
              <span>Recent Play History</span>
            </div>
            {historyEntries.length === 0 ? (
              <div className="py-12 text-center text-xs text-[#5B6069]">
                No local listening history recorded yet.
              </div>
            ) : (
              <div className="divide-y divide-white/[0.04]">
                {historyEntries.map((h) => (
                  <div
                    key={h.id}
                    className="flex items-center justify-between px-4 py-2.5 text-xs"
                  >
                    <div className="min-w-0 pr-3">
                      <div className="truncate font-medium text-[#F3F4F6]">{h.title}</div>
                      <div className="truncate text-[#8A8F98]">
                        {h.artist} · {h.album}
                      </div>
                    </div>
                    <div className="flex items-center gap-3 shrink-0">
                      <Badge variant="default">{h.codec}</Badge>
                      <span className="tabular-mono text-[#5B6069]">
                        {new Date(h.playedAt * 1000).toLocaleDateString()}
                      </span>
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>
        </div>
      )}
    </main>
  );
}

function FilterChip({
  label,
  active,
  onClick,
}: {
  label: string;
  active: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      className={cn(
        "rounded-full border px-2.5 py-0.5 text-[11px] font-medium transition-colors",
        active
          ? "border-[#818CF8]/60 bg-[#818CF8]/18 text-[#C7D2FE]"
          : "border-white/[0.08] bg-white/[0.03] text-[#8A8F98] hover:text-[#F3F4F6]",
      )}
    >
      {label}
    </button>
  );
}
