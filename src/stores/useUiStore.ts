import { create } from "zustand";
import type {
  DrawerKind,
  LyricsQueueTab,
  NavView,
  OutputDrawerTab,
  TrackRecord,
  TrackSortField,
} from "@/lib/types";

interface SelectedAlbum {
  album: string;
  albumArtist: string;
}

export interface AlbumTagEditorTarget {
  album: string;
  albumArtist: string;
  tracks: TrackRecord[];
  coverPath: string | null;
}

const VALID_NAV_VIEWS: readonly NavView[] = [
  "albums",
  "artists",
  "folders",
  "playlists",
  "favorites",
  "tracks",
  "history",
];

const VALID_TRACK_SORTS: readonly TrackSortField[] = ["title", "artist", "album"];

const STORAGE_KEY_NAV = "vesper.ui.activeNav";
const STORAGE_KEY_SORT = "vesper.ui.trackSort";

function loadPersistedNav(): NavView {
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY_NAV);
    if (raw && (VALID_NAV_VIEWS as readonly string[]).includes(raw)) {
      return raw as NavView;
    }
  } catch {
    // Ignore storage access errors in restricted environments.
  }
  return "albums";
}

function loadPersistedSort(): TrackSortField {
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY_SORT);
    if (raw && (VALID_TRACK_SORTS as readonly string[]).includes(raw)) {
      return raw as TrackSortField;
    }
  } catch {
    // Ignore storage access errors in restricted environments.
  }
  return "title";
}

function persistValue(key: string, value: string): void {
  try {
    window.localStorage.setItem(key, value);
  } catch {
    // Ignore storage access errors in restricted environments.
  }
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
  outputTab: OutputDrawerTab;
  lyricsQueueTab: LyricsQueueTab;
  signalTab: "path" | "spectrogram";
  inspectTrackId: number | null;
  tagEditorTrack: TrackRecord | null;
  albumTagEditor: AlbumTagEditorTarget | null;
  nowPlayingOpen: boolean;
  bookletModalOpen: boolean;
  mainVisible: boolean;
  cmdkOpen: boolean;
  aboutOpen: boolean;
  setNav: (nav: NavView) => void;
  goBack: () => void;
  selectAlbum: (album: SelectedAlbum | null) => void;
  selectArtist: (artist: string | null) => void;
  selectFolder: (folder: string | null) => void;
  selectPlaylist: (id: number | null) => void;
  selectSmartPlaylist: (id: number | null) => void;
  setSearchQuery: (q: string) => void;
  setTrackSort: (field: TrackSortField) => void;
  openDrawer: (drawer: DrawerKind) => void;
  toggleDrawer: (drawer: Exclude<DrawerKind, null>) => void;
  setOutputTab: (tab: OutputDrawerTab) => void;
  openOutputTab: (tab: OutputDrawerTab) => void;
  openLyricsQueueTab: (tab: LyricsQueueTab) => void;
  openSpectrogram: (trackId: number) => void;
  openTagEditor: (track: TrackRecord | null) => void;
  openAlbumTagEditor: (target: AlbumTagEditorTarget | null) => void;
  setSignalTab: (tab: "path" | "spectrogram") => void;
  setNowPlayingOpen: (open: boolean) => void;
  toggleNowPlaying: () => void;
  setBookletModalOpen: (open: boolean) => void;
  setMainVisible: (visible: boolean) => void;
  setCmdkOpen: (open: boolean) => void;
  toggleCmdk: () => void;
  setAboutOpen: (open: boolean) => void;
}

export const useUiStore = create<UiState>((set) => ({
  activeNav: loadPersistedNav(),
  selectedAlbum: null,
  selectedArtist: null,
  selectedFolder: null,
  selectedPlaylistId: null,
  selectedSmartPlaylistId: null,
  searchQuery: "",
  trackSort: loadPersistedSort(),
  activeDrawer: null,
  outputTab: "output",
  lyricsQueueTab: "lyrics",
  signalTab: "path",
  inspectTrackId: null,
  tagEditorTrack: null,
  albumTagEditor: null,
  nowPlayingOpen: false,
  bookletModalOpen: false,
  mainVisible: true,
  cmdkOpen: false,
  aboutOpen: false,

  setNav: (activeNav) => {
    persistValue(STORAGE_KEY_NAV, activeNav);
    set({
      activeNav,
      selectedAlbum: null,
      selectedArtist: null,
      selectedFolder: null,
      selectedPlaylistId: null,
      selectedSmartPlaylistId: null,
    });
  },
  goBack: () =>
    set({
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
  setTrackSort: (trackSort) => {
    persistValue(STORAGE_KEY_SORT, trackSort);
    set({ trackSort });
  },
  openDrawer: (activeDrawer) => set({ activeDrawer }),
  toggleDrawer: (drawer) =>
    set((s) => ({ activeDrawer: s.activeDrawer === drawer ? null : drawer })),
  setOutputTab: (outputTab) => set({ outputTab }),
  openOutputTab: (outputTab) => set({ activeDrawer: "output", outputTab }),
  openLyricsQueueTab: (lyricsQueueTab) =>
    set({ activeDrawer: "lyrics-queue", lyricsQueueTab }),
  openSpectrogram: (inspectTrackId) =>
    set({ activeDrawer: "signal", signalTab: "spectrogram", inspectTrackId }),
  openTagEditor: (tagEditorTrack) => set({ tagEditorTrack }),
  openAlbumTagEditor: (albumTagEditor) => set({ albumTagEditor }),
  setSignalTab: (signalTab) => set({ signalTab }),
  setNowPlayingOpen: (nowPlayingOpen) => set({ nowPlayingOpen }),
  toggleNowPlaying: () => set((s) => ({ nowPlayingOpen: !s.nowPlayingOpen })),
  setBookletModalOpen: (bookletModalOpen) => set({ bookletModalOpen }),
  setMainVisible: (mainVisible) => set({ mainVisible }),
  setCmdkOpen: (cmdkOpen) => set({ cmdkOpen }),
  toggleCmdk: () => set((s) => ({ cmdkOpen: !s.cmdkOpen })),
  setAboutOpen: (aboutOpen) => set({ aboutOpen }),
}));
