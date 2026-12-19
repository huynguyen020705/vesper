import { useCallback, useEffect, useMemo, useState } from "react";
import { ArrowLeft, Disc3, Play, Search } from "lucide-react";
import { api, coverUrl } from "@/lib/tauri";
import { formatDurationMs, formatKhzShort, isHiRes } from "@/lib/format";
import type { TrackRecord, TrackSortField } from "@/lib/types";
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

export function MainView() {
  const activeNav = useUiStore((s) => s.activeNav);
  const selectedAlbum = useUiStore((s) => s.selectedAlbum);
  const selectedArtist = useUiStore((s) => s.selectedArtist);
  const selectedFolder = useUiStore((s) => s.selectedFolder);
  const selectedPlaylistId = useUiStore((s) => s.selectedPlaylistId);
  const searchQuery = useUiStore((s) => s.searchQuery);
  const trackSort = useUiStore((s) => s.trackSort);
  const selectAlbum = useUiStore((s) => s.selectAlbum);
  const selectArtist = useUiStore((s) => s.selectArtist);
  const selectFolder = useUiStore((s) => s.selectFolder);
  const selectPlaylist = useUiStore((s) => s.selectPlaylist);
  const setSearchQuery = useUiStore((s) => s.setSearchQuery);
  const setTrackSort = useUiStore((s) => s.setTrackSort);

  const watchedFolders = useLibraryStore((s) => s.watchedFolders);
  const albums = useLibraryStore((s) => s.albums);
  const artists = useLibraryStore((s) => s.artists);
  const tracks = useLibraryStore((s) => s.tracks);
  const favorites = useLibraryStore((s) => s.favorites);
  const folderTree = useLibraryStore((s) => s.folderTree);
  const playlists = useLibraryStore((s) => s.playlists);
  const createPlaylist = useLibraryStore((s) => s.createPlaylist);
  const deletePlaylist = useLibraryStore((s) => s.deletePlaylist);
  const playTracks = usePlayerStore((s) => s.playTracks);

  const [detailTracks, setDetailTracks] = useState<TrackRecord[]>([]);

  useEffect(() => {
    if (selectedAlbum) {
      void api
        .getAlbumTracks(selectedAlbum.album, selectedAlbum.albumArtist)
        .then(setDetailTracks);
    } else if (selectedFolder) {
      void api.getTracksInFolder(selectedFolder).then(setDetailTracks);
    } else if (selectedPlaylistId !== null) {
      void api.getPlaylistTracks(selectedPlaylistId).then(setDetailTracks);
    } else {
      setDetailTracks([]);
    }
  }, [selectedAlbum, selectedFolder, selectedPlaylistId]);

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
    const source = activeNav === "favorites" ? favorites : tracks;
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
  }, [activeNav, favorites, tracks, searchQuery, trackSort]);

  const alphabetKeyFn = useCallback(
    (t: TrackRecord) => t[trackSort],
    [trackSort],
  );

  const artistTracks = useMemo(() => {
    if (!selectedArtist) return [];
    return tracks.filter(
      (t) => t.albumArtist === selectedArtist || t.artist === selectedArtist,
    );
  }, [selectedArtist, tracks]);

  if (watchedFolders.length === 0 && tracks.length === 0) {
    return (
      <main className="flex-1 bg-[#0A0B0D] overflow-hidden">
        <EmptyState />
      </main>
    );
  }

  const albumMeta = selectedAlbum
    ? albums.find(
        (a) =>
          a.album === selectedAlbum.album &&
          a.albumArtist === selectedAlbum.albumArtist,
      )
    : null;

  const heading = selectedAlbum
    ? selectedAlbum.album
    : selectedArtist
      ? selectedArtist
      : selectedFolder
        ? selectedFolder.split(/[/\\]/).filter(Boolean).pop() ?? selectedFolder
        : selectedPlaylistId !== null
          ? playlists.find((p) => p.id === selectedPlaylistId)?.name ?? "Playlist"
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
                    : "All Tracks";

  const showBack =
    selectedAlbum !== null ||
    selectedArtist !== null ||
    selectedFolder !== null ||
    selectedPlaylistId !== null;

  const handleBack = () => {
    selectAlbum(null);
    selectArtist(null);
    selectFolder(null);
    selectPlaylist(null);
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

        {!showBack && (
          <div className="flex items-center gap-3">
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
            <div className="relative w-56">
              <Search
                className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-[#5B6069]"
                strokeWidth={1.5}
              />
              <input
                value={searchQuery}
                onChange={(e) => setSearchQuery(e.target.value)}
                placeholder="Filter view..."
                className="h-8 w-full rounded-lg border border-white/[0.08] bg-[#111317] pl-8 pr-3 text-[12.5px] text-[#F3F4F6] placeholder:text-[#5B6069] focus:border-[#818CF8] focus:outline-none"
              />
            </div>
          </div>
        )}
      </header>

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
            <div className="space-y-2 min-w-0">
              <div className="flex items-center gap-2">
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
              </div>
              <h2 className="truncate text-2xl font-semibold tracking-[-0.02em] text-[#F3F4F6]">
                {selectedAlbum.album}
              </h2>
              <p className="text-[13px] text-[#8A8F98]">
                {selectedAlbum.albumArtist}
                {albumMeta?.year ? ` · ${albumMeta.year}` : ""}
                {albumMeta
                  ? ` · ${albumMeta.trackCount} tracks · ${formatDurationMs(albumMeta.totalDurationMs)}`
                  : ""}
              </p>
              <Button
                variant="default"
                size="sm"
                className="mt-1"
                onClick={() => void playTracks(detailTracks, 0)}
                disabled={detailTracks.length === 0}
              >
                <Play className="h-3.5 w-3.5 fill-current" strokeWidth={1.5} />
                <span>Play Album</span>
              </Button>
            </div>
          </div>
          <div className="flex-1 overflow-hidden">
            <TrackListVirtual tracks={detailTracks} showAlbumColumn={false} />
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

      {/* Playlist Detail */}
      {!selectedAlbum && !selectedArtist && !selectedFolder && selectedPlaylistId !== null && (
        <div className="flex-1 overflow-hidden">
          <TrackListVirtual tracks={detailTracks} showTrackNumber={false} />
        </div>
      )}

      {/* Primary Views */}
      {!showBack && activeNav === "albums" && (
        <div className="flex-1 overflow-hidden">
          <AlbumGrid
            albums={filteredAlbums}
            onSelect={(a) =>
              selectAlbum({ album: a.album, albumArtist: a.albumArtist })
            }
          />
        </div>
      )}

      {!showBack && activeNav === "artists" && (
        <div className="flex-1 overflow-hidden">
          <ArtistList artists={artists} onSelect={(a) => selectArtist(a)} />
        </div>
      )}

      {!showBack && activeNav === "folders" && (
        <div className="flex-1 overflow-y-auto">
          <FolderTree
            nodes={folderTree}
            selectedFolder={selectedFolder}
            onSelect={(p) => selectFolder(p)}
          />
        </div>
      )}

      {!showBack && activeNav === "playlists" && (
        <div className="flex-1 overflow-y-auto">
          <PlaylistsView
            playlists={playlists}
            onSelect={(id) => selectPlaylist(id)}
            onCreate={async (n) => {
              await createPlaylist(n);
            }}
            onDelete={async (id) => {
              await deletePlaylist(id);
            }}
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
          />
        </div>
      )}
    </main>
  );
}
