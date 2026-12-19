import { create } from "zustand";
import { api } from "@/lib/tauri";
import type {
  AlbumSummary,
  ArtistSummary,
  FolderNode,
  PlaylistSummary,
  ScanProgress,
  TrackRecord,
} from "@/lib/types";

interface LibraryState {
  watchedFolders: string[];
  albums: AlbumSummary[];
  artists: ArtistSummary[];
  tracks: TrackRecord[];
  favorites: TrackRecord[];
  folderTree: FolderNode[];
  playlists: PlaylistSummary[];
  scanning: boolean;
  scanProgress: ScanProgress | null;
  hydrate: () => Promise<void>;
  refreshAll: () => Promise<void>;
  addFolder: (path: string) => Promise<void>;
  removeFolder: (path: string) => Promise<void>;
  rescan: () => Promise<void>;
  toggleFavorite: (trackId: number) => Promise<boolean>;
  createPlaylist: (name: string) => Promise<PlaylistSummary>;
  deletePlaylist: (id: number) => Promise<void>;
  addTrackToPlaylist: (playlistId: number, trackId: number) => Promise<void>;
  setScanProgress: (progress: ScanProgress | null) => void;
}

export const useLibraryStore = create<LibraryState>((set, get) => ({
  watchedFolders: [],
  albums: [],
  artists: [],
  tracks: [],
  favorites: [],
  folderTree: [],
  playlists: [],
  scanning: false,
  scanProgress: null,

  hydrate: async () => {
    await get().refreshAll();
  },

  refreshAll: async () => {
    const [
      watchedFolders,
      albums,
      artists,
      tracks,
      favorites,
      folderTree,
      playlists,
    ] = await Promise.all([
      api.getWatchedFolders(),
      api.getAlbums(),
      api.getArtists(),
      api.getAllTracks(),
      api.getFavoriteTracks(),
      api.getFolderTree(),
      api.getPlaylists(),
    ]);
    set({
      watchedFolders,
      albums,
      artists,
      tracks,
      favorites,
      folderTree,
      playlists,
      scanning: false,
      scanProgress: null,
    });
  },

  addFolder: async (path) => {
    set({ scanning: true });
    await api.addMusicFolder(path);
    const watchedFolders = await api.getWatchedFolders();
    set({ watchedFolders });
  },

  removeFolder: async (path) => {
    await api.removeMusicFolder(path);
    await get().refreshAll();
  },

  rescan: async () => {
    set({ scanning: true });
    await api.rescanLibrary();
  },

  toggleFavorite: async (trackId) => {
    const fav = await api.toggleFavorite(trackId);
    set((s) => {
      const tracks = s.tracks.map((t) =>
        t.id === trackId ? { ...t, isFavorite: fav } : t,
      );
      const favorites = tracks.filter((t) => t.isFavorite);
      return { tracks, favorites };
    });
    return fav;
  },

  createPlaylist: async (name) => {
    const created = await api.createPlaylist(name);
    const playlists = await api.getPlaylists();
    set({ playlists });
    return created;
  },

  deletePlaylist: async (id) => {
    await api.deletePlaylist(id);
    const playlists = await api.getPlaylists();
    set({ playlists });
  },

  addTrackToPlaylist: async (playlistId, trackId) => {
    await api.addTrackToPlaylist(playlistId, trackId);
    const playlists = await api.getPlaylists();
    set({ playlists });
  },

  setScanProgress: (scanProgress) =>
    set({
      scanProgress,
      scanning: scanProgress ? scanProgress.scanned < scanProgress.total : false,
    }),
}));
