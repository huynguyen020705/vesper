import { create } from "zustand";
import type {
  DrawerKind,
  LyricsQueueTab,
  NavView,
  TrackRecord,
  TrackSortField,
} from "@/lib/types";

interface SelectedAlbum {
  album: string;
  albumArtist: string;
}

interface UiState {
  activeNav: NavView;
  selectedAlbum: SelectedAlbum | null;
  selectedArtist: string | null;
  selectedFolder: string | null;
  selectedPlaylistId: number | null;
  selectedSmartPlaylistId: number | null;
  searchQuery: string;
  trackSort: TrackSortField;
  activeDrawer: DrawerKind;
  lyricsQueueTab: LyricsQueueTab;
  signalTab: "path" | "spectrogram";
  inspectTrackId: number | null;
  tagEditorTrack: TrackRecord | null;
  nowPlayingOpen: boolean;
  cmdkOpen: boolean;
  aboutOpen: boolean;
  setNav: (nav: NavView) => void;
  selectAlbum: (album: SelectedAlbum | null) => void;
  selectArtist: (artist: string | null) => void;
  selectFolder: (folder: string | null) => void;
  selectPlaylist: (id: number | null) => void;
  selectSmartPlaylist: (id: number | null) => void;
  setSearchQuery: (q: string) => void;
  setTrackSort: (field: TrackSortField) => void;
  openDrawer: (drawer: DrawerKind) => void;
  toggleDrawer: (drawer: Exclude<DrawerKind, null>) => void;
  openLyricsQueueTab: (tab: LyricsQueueTab) => void;
  openSpectrogram: (trackId: number) => void;
  openTagEditor: (track: TrackRecord | null) => void;
  setSignalTab: (tab: "path" | "spectrogram") => void;
  setNowPlayingOpen: (open: boolean) => void;
  toggleNowPlaying: () => void;
  setCmdkOpen: (open: boolean) => void;
  toggleCmdk: () => void;
  setAboutOpen: (open: boolean) => void;
}

export const useUiStore = create<UiState>((set) => ({
  activeNav: "albums",
  selectedAlbum: null,
  selectedArtist: null,
  selectedFolder: null,
  selectedPlaylistId: null,
  selectedSmartPlaylistId: null,
  searchQuery: "",
  trackSort: "title",
  activeDrawer: null,
  lyricsQueueTab: "lyrics",
  signalTab: "path",
  inspectTrackId: null,
  tagEditorTrack: null,
  nowPlayingOpen: false,
  cmdkOpen: false,
  aboutOpen: false,

  setNav: (activeNav) =>
    set({
      activeNav,
      selectedAlbum: null,
      selectedArtist: null,
      selectedFolder: null,
      selectedPlaylistId: null,
      selectedSmartPlaylistId: null,
    }),
  selectAlbum: (selectedAlbum) => set({ selectedAlbum }),
  selectArtist: (selectedArtist) => set({ selectedArtist }),
  selectFolder: (selectedFolder) => set({ selectedFolder }),
  selectPlaylist: (selectedPlaylistId) =>
    set({ selectedPlaylistId, selectedSmartPlaylistId: null }),
  selectSmartPlaylist: (selectedSmartPlaylistId) =>
    set({ selectedSmartPlaylistId, selectedPlaylistId: null }),
  setSearchQuery: (searchQuery) => set({ searchQuery }),
  setTrackSort: (trackSort) => set({ trackSort }),
  openDrawer: (activeDrawer) => set({ activeDrawer }),
  toggleDrawer: (drawer) =>
    set((s) => ({ activeDrawer: s.activeDrawer === drawer ? null : drawer })),
  openLyricsQueueTab: (lyricsQueueTab) =>
    set({ activeDrawer: "lyrics-queue", lyricsQueueTab }),
  openSpectrogram: (inspectTrackId) =>
    set({ activeDrawer: "signal", signalTab: "spectrogram", inspectTrackId }),
  openTagEditor: (tagEditorTrack) => set({ tagEditorTrack }),
  setSignalTab: (signalTab) => set({ signalTab }),
  setNowPlayingOpen: (nowPlayingOpen) => set({ nowPlayingOpen }),
  toggleNowPlaying: () => set((s) => ({ nowPlayingOpen: !s.nowPlayingOpen })),
  setCmdkOpen: (cmdkOpen) => set({ cmdkOpen }),
  toggleCmdk: () => set((s) => ({ cmdkOpen: !s.cmdkOpen })),
  setAboutOpen: (aboutOpen) => set({ aboutOpen }),
}));
