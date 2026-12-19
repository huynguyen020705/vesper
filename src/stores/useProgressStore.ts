import { create } from "zustand";

interface ProgressState {
  positionMs: number;
  durationMs: number;
  setPositionMs: (ms: number) => void;
  setDurationMs: (ms: number) => void;
  reset: () => void;
}

/**
 * Isolated store for high-frequency (~10 Hz) playback progress updates.
 * Only Seekbar and Synced Lyrics subscribe to this store so track lists never re-render.
 */
export const useProgressStore = create<ProgressState>((set) => ({
  positionMs: 0,
  durationMs: 0,
  setPositionMs: (positionMs) => set({ positionMs }),
  setDurationMs: (durationMs) => set({ durationMs }),
  reset: () => set({ positionMs: 0, durationMs: 0 }),
}));
