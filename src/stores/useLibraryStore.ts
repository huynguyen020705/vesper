import { create } from "zustand";
import { api } from "@/lib/tauri";
import type {
  AlbumSummary,
  AnalysisProgress,
  ArtistSummary,
  FocusFilter,
  FolderNode,
  PlaylistSummary,
  ScanProgress,
  SmartPlaylist,
  TrackRecord,
} from "@/lib/types";

interface LibraryState {
  watchedFolders: string[];
  albums: AlbumSummary[];
  artists: ArtistSummary[];
  tracks: TrackRecord[];
  favorites: TrackRecord[];
  favoriteIds: ReadonlySet<number>;
  favoritesLoaded: boolean;
  libraryVersion: number;
  folderTree: FolderNode[];
  playlists: PlaylistSummary[];
  smartPlaylists: SmartPlaylist[];
  scanning: boolean;
  scanProgress: ScanProgress | null;
  analysisProgress: AnalysisProgress | null;
  hydrate: () => Promise<void>;
  refreshAll: () => Promise<void>;
  patchTrack: (updated: TrackRecord) => void;
  addFolder: (path: string) => Promise<void>;
  removeFolder: (path: string) => Promise<void>;
  rescan: (force?: boolean) => Promise<void>;
  toggleFavorite: (trackId: number) => Promise<boolean>;
  createPlaylist: (name: string) => Promise<PlaylistSummary>;
  deletePlaylist: (id: number) => Promise<void>;
  addTrackToPlaylist: (playlistId: number, trackId: number) => Promise<void>;
  createSmartPlaylist: (name: string, filter: FocusFilter) => Promise<SmartPlaylist>;
  deleteSmartPlaylist: (id: number) => Promise<void>;
  setScanProgress: (progress: ScanProgress | null) => void;
  setAnalysisProgress: (progress: AnalysisProgress | null) => void;
}

export const useLibraryStore = create<LibraryState>((set, get) => ({
  watchedFolders: [],
  albums: [],
  artists: [],
  tracks: [],
  favorites: [],
  favoriteIds: new Set<number>(),
  favoritesLoaded: false,
  libraryVersion: 0,
  folderTree: [],
  playlists: [],
  smartPlaylists: [],
  scanning: false,
  scanProgress: null,
  analysisProgress: null,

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
      smartPlaylists,
    ] = await Promise.all([
      api.getWatchedFolders(),
      api.getAlbums(),
      api.getArtists(),
      api.getAllTracks(),
      api.getFavoriteTracks(),
      api.getFolderTree(),
      api.getPlaylists(),
      api.getSmartPlaylists().catch(() => [] as SmartPlaylist[]),
    ]);
    set((s) => ({
      watchedFolders,
      albums,
      artists,
      tracks,
      favorites,
      favoriteIds: new Set(favorites.map((t) => t.id)),
      favoritesLoaded: true,
      libraryVersion: s.libraryVersion + 1,
      folderTree,
      playlists,
      smartPlaylists,
      scanning: false,
      scanProgress: null,
    }));
  },

  patchTrack: (updated) =>
    set((s) => {
      const tracks = s.tracks.map((t) => (t.id === updated.id ? updated : t));
      const favorites = tracks.filter((t) => t.isFavorite);
      const favoriteIds = new Set(s.favoriteIds);
      if (updated.isFavorite) {
        favoriteIds.add(updated.id);
      } else {
        favoriteIds.delete(updated.id);
      }
      return {
        tracks,
        favorites,
        favoriteIds,
        libraryVersion: s.libraryVersion + 1,
      };
    }),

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

  rescan: async (force = false) => {
    set({ scanning: true });
    await api.rescanLibrary(force);
  },

  toggleFavorite: async (trackId) => {
    const fav = await api.toggleFavorite(trackId);
    set((s) => {
      const tracks = s.tracks.map((t) =>
        t.id === trackId ? { ...t, isFavorite: fav } : t,
      );
      const favorites = tracks.filter((t) => t.isFavorite);
      const favoriteIds = new Set(s.favoriteIds);
      if (fav) {
        favoriteIds.add(trackId);
      } else {
        favoriteIds.delete(trackId);
      }
      return {
        tracks,
        favorites,
        favoriteIds,
        favoritesLoaded: s.favoritesLoaded || s.tracks.length > 0,
      };
    });
    return fav;
  },

  createPlaylist: async (name) => {
    const created = await api.createPlaylist(name);
    const playlists = await api.getPlaylists();
    set((s) => ({ playlists, libraryVersion: s.libraryVersion + 1 }));
    return created;
  },

  deletePlaylist: async (id) => {
    await api.deletePlaylist(id);
    const playlists = await api.getPlaylists();
    set((s) => ({ playlists, libraryVersion: s.libraryVersion + 1 }));
  },

  addTrackToPlaylist: async (playlistId, trackId) => {
    await api.addTrackToPlaylist(playlistId, trackId);
    const playlists = await api.getPlaylists();
    set((s) => ({ playlists, libraryVersion: s.libraryVersion + 1 }));
  },

  createSmartPlaylist: async (name, filter) => {
    const created = await api.createSmartPlaylist(name, filter);
    const smartPlaylists = await api.getSmartPlaylists();
    set((s) => ({ smartPlaylists, libraryVersion: s.libraryVersion + 1 }));
    return created;
  },

  deleteSmartPlaylist: async (id) => {
    await api.deleteSmartPlaylist(id);
    const smartPlaylists = await api.getSmartPlaylists();
    set((s) => ({ smartPlaylists, libraryVersion: s.libraryVersion + 1 }));
  },

  setScanProgress: (scanProgress) =>
    set({
      scanProgress,
      scanning: scanProgress ? scanProgress.scanned < scanProgress.total : false,
    }),

  setAnalysisProgress: (analysisProgress) =>
    set({
      analysisProgress: analysisProgress?.running ? analysisProgress : null,
    }),
}));
