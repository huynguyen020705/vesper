import { api } from "@/lib/tauri";

type FftListener = (bins: Uint8Array) => void;

const listeners = new Set<FftListener>();
let subscribed = false;

/**
 * Ref-counted pub/sub fan-out over Vesper's single backend FFT IPC Channel.
 * Allows `MiniSpectrumCanvas` and `NowPlayingView` to coexist without
 * overwriting each other's Rust channel subscription. Zero React state updates.
 */
export function subscribeFftFrames(listener: FftListener): () => void {
  listeners.add(listener);
  if (!subscribed) {
    subscribed = true;
    void api.subscribeFft((bins) => {
      for (const cb of listeners) {
        cb(bins);
      }
    });
  }

  return () => {
    listeners.delete(listener);
    if (listeners.size === 0 && subscribed) {
      subscribed = false;
      void api.unsubscribeFft();
    }
  };
}
