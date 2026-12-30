import { create } from "zustand";
import { toast } from "sonner";
import { api } from "@/lib/tauri";
import type {
  AutoDjConfig,
  PlaybackState,
  QueueEntry,
  QueueSnapshot,
  RepeatMode,
  TrackRecord,
} from "@/lib/types";
import { useProgressStore } from "./useProgressStore";

interface PlayerState {
  state: PlaybackState;
  currentTrack: TrackRecord | null;
  queue: TrackRecord[];
  queueEntries: QueueEntry[];
  currentIndex: number | null;
  shuffle: boolean;
  repeat: RepeatMode;
  autoDjEnabled: boolean;
  autoDjConfig: AutoDjConfig | null;
  hydrate: () => Promise<void>;
  applyQueueSnapshot: (snap: QueueSnapshot) => void;
  playTracks: (tracks: TrackRecord[], startIndex: number) => Promise<void>;
  playNextInQueue: (track: TrackRecord) => Promise<void>;
  queueLastInQueue: (track: TrackRecord) => Promise<void>;
  removeFromQueue: (index: number) => Promise<void>;
  togglePlay: () => Promise<void>;
  seek: (ms: number) => Promise<void>;
  next: () => Promise<void>;
  prev: () => Promise<void>;
  toggleShuffle: () => Promise<void>;
  cycleShuffleMode: () => Promise<void>;
  cycleRepeat: () => Promise<void>;
  toggleAutoDj: (enabled?: boolean) => Promise<void>;
  updateAutoDjConfig: (config: AutoDjConfig) => Promise<void>;
  regenerateAutoDjUpcoming: () => Promise<void>;
  seedAutoDjFromTrack: (track: TrackRecord) => Promise<void>;
  setPlaybackState: (state: PlaybackState) => void;
  setCurrentTrack: (track: TrackRecord) => void;
  updateCurrentTrackMetadata: (track: TrackRecord) => void;
}

export const usePlayerStore = create<PlayerState>((set, get) => ({
  state: "Stopped",
  currentTrack: null,
  queue: [],
  queueEntries: [],
  currentIndex: null,
  shuffle: false,
  repeat: "off",
  autoDjEnabled: false,
  autoDjConfig: null,

  hydrate: async () => {
    const [snap, autoDjConfig] = await Promise.all([
      api.getPlayerSnapshot(),
      api.getAutoDjConfig().catch(() => null),
    ]);
    const queueEntries: QueueEntry[] =
      snap.queueEntries ?? snap.queue.map((track) => ({ track, origin: "user" as const }));
    set({
      state: snap.state,
      currentTrack: snap.currentTrack,
      queue: queueEntries.map((e) => e.track),
      queueEntries,
      currentIndex: snap.currentIndex,
      shuffle: snap.shuffle,
      repeat: snap.repeat,
      autoDjEnabled: snap.autoDjEnabled ?? autoDjConfig?.enabled ?? false,
      autoDjConfig,
    });
    if (snap.currentTrack) {
      useProgressStore.getState().setDurationMs(snap.currentTrack.durationMs);
      useProgressStore.getState().setPositionMs(snap.positionMs);
    }
  },

  applyQueueSnapshot: (snap) => {
    const queue = snap.entries.map((e) => e.track);
    const currentFromIdx =
      snap.currentIndex !== null && snap.currentIndex >= 0 && snap.currentIndex < queue.length
        ? queue[snap.currentIndex]
        : null;
    const prevCfg = get().autoDjConfig;
    set({
      queueEntries: snap.entries,
      queue,
      currentIndex: snap.currentIndex,
      autoDjEnabled: snap.autoDjEnabled,
      shuffle: snap.shuffle,
      currentTrack: currentFromIdx ?? get().currentTrack,
      autoDjConfig: prevCfg ? { ...prevCfg, enabled: snap.autoDjEnabled } : prevCfg,
    });
  },

  playTracks: async (tracks, startIndex) => {
    if (tracks.length === 0) return;
    const clamped = Math.max(0, Math.min(startIndex, tracks.length - 1));
    const track = tracks[clamped];
    set({
      currentTrack: track,
      state: "Playing",
    });
    useProgressStore.getState().setDurationMs(track.durationMs);
    useProgressStore.getState().setPositionMs(0);
    try {
      await api.playQueue(
        tracks.map((t) => t.id),
        clamped,
      );
    } catch (e) {
      toast.error(String(e));
    }
  },

  playNextInQueue: async (track) => {
    try {
      await api.playNextInQueue(track.id);
    } catch (e) {
      toast.error(String(e));
    }
  },

  queueLastInQueue: async (track) => {
    try {
      await api.queueLastInQueue(track.id);
    } catch (e) {
      toast.error(String(e));
    }
  },

  removeFromQueue: async (index) => {
    try {
      const snap = await api.removeFromQueue(index);
      get().applyQueueSnapshot(snap);
    } catch (e) {
      toast.error(String(e));
    }
  },

  togglePlay: async () => {
    await api.togglePlay();
  },

  seek: async (ms) => {
    useProgressStore.getState().setPositionMs(ms);
    await api.seekTrack(ms);
  },

  next: async () => {
    try {
      await api.nextTrack();
    } catch (e) {
      toast.error(String(e));
    }
  },

  prev: async () => {
    try {
      await api.prevTrack();
    } catch (e) {
      toast.error(String(e));
    }
  },

  toggleShuffle: async () => {
    const next = !get().shuffle;
    set({ shuffle: next });
    await api.setShuffle(next);
  },

  cycleShuffleMode: async () => {
    const { shuffle, autoDjEnabled } = get();
    try {
      if (!shuffle && !autoDjEnabled) {
        // Off -> Shuffle
        await api.setShuffle(true);
        toast.info("Shuffle enabled");
      } else if (shuffle && !autoDjEnabled) {
        // Shuffle -> Auto-DJ
        const cfg = await api.toggleAutoDj(true);
        set({ autoDjConfig: cfg, autoDjEnabled: cfg.enabled, shuffle: false });
        toast.success("Vesper · Auto-DJ enabled");
      } else {
        // Auto-DJ -> Off
        const cfg = await api.toggleAutoDj(false);
        set({ autoDjConfig: cfg, autoDjEnabled: cfg.enabled });
        toast.info("Auto-DJ disabled");
      }
    } catch (e) {
      toast.error(String(e));
    }
  },

  cycleRepeat: async () => {
    const order: RepeatMode[] = ["off", "all", "one"];
    const next = order[(order.indexOf(get().repeat) + 1) % order.length];
    set({ repeat: next });
    await api.setRepeat(next);
  },

  toggleAutoDj: async (enabled) => {
    const target = enabled ?? !get().autoDjEnabled;
    try {
      const cfg = await api.toggleAutoDj(target);
      set({ autoDjConfig: cfg, autoDjEnabled: cfg.enabled });
      if (target) {
        toast.success("Vesper · Auto-DJ enabled");
      } else {
        toast.info("Auto-DJ disabled");
      }
    } catch (e) {
      toast.error(String(e));
    }
  },

  updateAutoDjConfig: async (config) => {
    try {
      const saved = await api.updateAutoDjConfig(config);
      set({ autoDjConfig: saved, autoDjEnabled: saved.enabled });
    } catch (e) {
      toast.error(String(e));
    }
  },

  regenerateAutoDjUpcoming: async () => {
    try {
      const snap = await api.regenerateAutoDjUpcoming();
      get().applyQueueSnapshot(snap);
      toast.success("Refreshed Auto-DJ upcoming queue");
    } catch (e) {
      toast.error(String(e));
    }
  },

  seedAutoDjFromTrack: async (track) => {
    try {
      const snap = await api.seedAutoDjFromTrack(track.id);
      get().applyQueueSnapshot(snap);
      toast.success(`Auto-DJ started from "${track.title}"`);
    } catch (e) {
      toast.error(String(e));
    }
  },

  setPlaybackState: (state) => set({ state }),
  setCurrentTrack: (track) => {
    // Authoritative `currentIndex` arrives via `player://queue-updated`.
    set({ currentTrack: track });
    useProgressStore.getState().setDurationMs(track.durationMs);
    useProgressStore.getState().setPositionMs(0);
  },
  updateCurrentTrackMetadata: (track) => {
    // Preserve live/paused `positionMs` when editing tags or cover art of the active track.
    set({ currentTrack: track });
    useProgressStore.getState().setDurationMs(track.durationMs);
  },
}));
