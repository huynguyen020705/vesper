import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ArrowLeft, Filter, Search } from "lucide-react";
import { toast } from "sonner";
import { clearSavedScroll, getSavedScroll, saveScroll } from "@/lib/scrollMemory";
import { api } from "@/lib/tauri";
import { matchesArtistName, resolveTrackDiscNumber } from "@/lib/format";
import type {
  AlbumSummary,
  FocusFilter,
  TrackRecord,
  TrackSortField,
} from "@/lib/types";
import { useLibraryStore } from "@/stores/useLibraryStore";
import { usePlayerStore } from "@/stores/usePlayerStore";
import { useUiStore } from "@/stores/useUiStore";
import { EmptyState } from "@/components/layout/EmptyState";
import { AlbumDetailView } from "@/components/library/AlbumDetailView";
import { AlbumGrid } from "@/components/library/AlbumGrid";
import {
  EMPTY_FOCUS,
  FocusFilterBar,
  hasActiveFocus,
} from "@/components/library/FocusFilterBar";
import { HistoryStatsView } from "@/components/library/HistoryStatsView";
import { ArtistList, FolderTree, PlaylistsView } from "@/components/library/LibraryViews";
import { TrackListVirtual } from "@/components/library/TrackListVirtual";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";

const BASE_COLLATOR = new Intl.Collator(undefined, { sensitivity: "base" });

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
  const foldersScrollRef = useRef<HTMLDivElement | null>(null);
  const playlistsScrollRef = useRef<HTMLDivElement | null>(null);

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
    let cancelled = false;
    if (selectedAlbum) {
      void api
        .getAlbumTracks(selectedAlbum.album, selectedAlbum.albumArtist)
        .then((res) => {
          if (!cancelled) setDetailTracks(res);
        });
      if (albumMeta?.canonicalAlbumKey) {
        void api
          .getAlbumEditions(albumMeta.canonicalAlbumKey)
          .then((res) => {
            if (!cancelled) setEditions(res);
          })
          .catch(() => {
            if (!cancelled) setEditions([]);
          });
      } else {
        setEditions([]);
      }
    } else if (selectedFolder) {
      void api.getTracksInFolder(selectedFolder).then((res) => {
        if (!cancelled) setDetailTracks(res);
      });
      setEditions([]);
    } else if (selectedPlaylistId !== null) {
      void api.getPlaylistTracks(selectedPlaylistId).then((res) => {
        if (!cancelled) setDetailTracks(res);
      });
      setEditions([]);
    } else if (selectedSmartPlaylistId !== null) {
      void api
        .getSmartPlaylistTracks(selectedSmartPlaylistId)
        .then((res) => {
          if (!cancelled) setDetailTracks(res);
        })
        .catch(() => {
          if (!cancelled) setDetailTracks([]);
        });
      setEditions([]);
    } else {
      setDetailTracks([]);
      setEditions([]);
    }
    return () => {
      cancelled = true;
    };
  }, [
    selectedAlbum,
    selectedFolder,
    selectedPlaylistId,
    selectedSmartPlaylistId,
    albumMeta?.canonicalAlbumKey,
    libraryVersion,
  ]);

  useEffect(() => {
    let cancelled = false;
    if (!hasActiveFocus(focus)) {
      setFocusedTracks(null);
      return;
    }
    void api
      .queryFocusTracks(focus)
      .then((res) => {
        if (!cancelled) setFocusedTracks(res);
      })
      .catch(() => {
        if (!cancelled) setFocusedTracks(null);
      });
    return () => {
      cancelled = true;
    };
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
      BASE_COLLATOR.compare(a[trackSort], b[trackSort]),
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
    }
  }, [
    showBack,
    activeNav,
    watchedFolders.length,
    tracks.length,
    folderTree.length,
    playlists.length,
  ]);

  // All hooks must remain strictly above this empty-library early return.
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
            <Button variant="ghost" size="icon-sm" onClick={goBack}>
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
        <FocusFilterBar
          focus={focus}
          onChange={setFocus}
          onSaveSmartPlaylist={() => void handleSaveSmartPlaylist()}
        />
      )}

      {/* Detail Views */}
      {selectedAlbum && (
        <AlbumDetailView
          selectedAlbum={selectedAlbum}
          albumMeta={albumMeta}
          detailTracks={detailTracks}
          visibleAlbumTracks={visibleAlbumTracks}
          discGroups={discGroups}
          selectedDisc={selectedDisc}
          onSelectDisc={setSelectedDisc}
          editions={editions}
          onSelectEdition={(ed) => selectAlbum(ed)}
          onPlayTracks={(list, idx) => void playTracks(list, idx)}
          onEditAlbumTags={() =>
            openAlbumTagEditor({
              album: selectedAlbum.album,
              albumArtist: selectedAlbum.albumArtist,
              tracks: detailTracks,
              coverPath: albumMeta?.coverPath ?? null,
            })
          }
        />
      )}

      {!selectedAlbum && selectedArtist && (
        <div className="flex-1 overflow-hidden">
          <TrackListVirtual tracks={artistTracks} />
        </div>
      )}

      {!selectedAlbum && !selectedArtist && selectedFolder && (
        <div className="flex-1 overflow-hidden">
          <TrackListVirtual tracks={detailTracks} showTrackNumber={false} />
        </div>
      )}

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

      {!showBack && activeNav === "history" && (
        <HistoryStatsView trackCount={tracks.length} libraryVersion={libraryVersion} />
      )}
    </main>
  );
}
