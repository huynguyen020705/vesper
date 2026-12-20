import { api } from "@/lib/tauri";

type FftListener = (bins: Uint8Array) => void;

const listeners = new Set<FftListener>();
let activeGen = 0;
let subscribed = false;
let unsubTimer: number | null = null;

/**
 * Ref-counted pub/sub fan-out over Vesper's single backend FFT IPC Channel.
 *
 * Uses both a short unsubscribe debounce (eliminating IPC churn when
 * `MiniSpectrumCanvas` unmounts and `WideSpectrumCanvas` mounts in the same
 * React commit) and a monotonic `generation` counter so a late `unsubscribe_fft`
 * can never wipe out a newer subscription. Zero React state updates per frame.
 */
export function subscribeFftFrames(listener: FftListener): () => void {
  listeners.add(listener);
  if (unsubTimer !== null) {
    window.clearTimeout(unsubTimer);
    unsubTimer = null;
  }
  if (!subscribed) {
    subscribed = true;
    const gen = ++activeGen;
    void api
      .subscribeFft(gen, (bins) => {
        if (gen !== activeGen) return;
        for (const cb of listeners) {
          cb(bins);
        }
      })
      .catch(() => {
        if (gen === activeGen) {
          subscribed = false;
        }
      });
  }

  return () => {
    listeners.delete(listener);
    if (listeners.size === 0 && subscribed && unsubTimer === null) {
      const gen = activeGen;
      unsubTimer = window.setTimeout(() => {
        unsubTimer = null;
        if (listeners.size === 0 && subscribed && activeGen === gen) {
          subscribed = false;
          void api.unsubscribeFft(gen);
        }
      }, 200);
    }
  };
}
