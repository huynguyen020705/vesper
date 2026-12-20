import { create } from "zustand";
import { toast } from "sonner";
import { api } from "@/lib/tauri";
import type { PlaybackState, RepeatMode, TrackRecord } from "@/lib/types";
import { useProgressStore } from "./useProgressStore";

interface PlayerState {
  state: PlaybackState;
  currentTrack: TrackRecord | null;
  queue: TrackRecord[];
  currentIndex: number | null;
  shuffle: boolean;
  repeat: RepeatMode;
  hydrate: () => Promise<void>;
  playTracks: (tracks: TrackRecord[], startIndex: number) => Promise<void>;
  playNextInQueue: (track: TrackRecord) => Promise<void>;
  togglePlay: () => Promise<void>;
  seek: (ms: number) => Promise<void>;
  next: () => Promise<void>;
  prev: () => Promise<void>;
  toggleShuffle: () => Promise<void>;
  cycleRepeat: () => Promise<void>;
  setPlaybackState: (state: PlaybackState) => void;
  setCurrentTrack: (track: TrackRecord) => void;
}

export const usePlayerStore = create<PlayerState>((set, get) => ({
  state: "Stopped",
  currentTrack: null,
  queue: [],
  currentIndex: null,
  shuffle: false,
  repeat: "off",

  hydrate: async () => {
    const snap = await api.getPlayerSnapshot();
    set({
      state: snap.state,
      currentTrack: snap.currentTrack,
      queue: snap.queue,
      currentIndex: snap.currentIndex,
      shuffle: snap.shuffle,
      repeat: snap.repeat,
    });
    if (snap.currentTrack) {
      useProgressStore.getState().setDurationMs(snap.currentTrack.durationMs);
      useProgressStore.getState().setPositionMs(snap.positionMs);
    }
  },

  playTracks: async (tracks, startIndex) => {
    if (tracks.length === 0) return;
    const clamped = Math.max(0, Math.min(startIndex, tracks.length - 1));
    const track = tracks[clamped];
    set({
      queue: tracks,
      currentIndex: clamped,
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
    const { queue, currentIndex } = get();
    const nextQueue = [...queue];
    if (currentIndex !== null && currentIndex + 1 <= nextQueue.length) {
      nextQueue.splice(currentIndex + 1, 0, track);
    } else {
      nextQueue.push(track);
    }
    set({ queue: nextQueue });
    await api.playNextInQueue(track.id);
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

  cycleRepeat: async () => {
    const order: RepeatMode[] = ["off", "all", "one"];
    const next = order[(order.indexOf(get().repeat) + 1) % order.length];
    set({ repeat: next });
    await api.setRepeat(next);
  },

  setPlaybackState: (state) => set({ state }),
  setCurrentTrack: (track) => {
    const { queue } = get();
    const idx = queue.findIndex((t) => t.id === track.id);
    set({
      currentTrack: track,
      currentIndex: idx >= 0 ? idx : get().currentIndex,
    });
    useProgressStore.getState().setDurationMs(track.durationMs);
    useProgressStore.getState().setPositionMs(0);
  },
}));
