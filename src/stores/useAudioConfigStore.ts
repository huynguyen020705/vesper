import { create } from "zustand";
import { api } from "@/lib/tauri";
import type {
  AudioConfig,
  AudioDeviceInfo,
  DitherMode,
  DsdMode,
  EqConfig,
  FilterPhase,
  FilterRollOff,
  OutputMode,
  ReplayGainMode,
  SignalPath,
  UpsamplingMode,
} from "@/lib/types";

interface AudioConfigState {
  config: AudioConfig | null;
  devices: AudioDeviceInfo[];
  signalPath: SignalPath | null;
  hydrate: () => Promise<void>;
  refreshDevices: () => Promise<void>;
  setOutputDevice: (deviceId: string | null) => Promise<void>;
  setOutputMode: (mode: OutputMode) => Promise<void>;
  setBufferMs: (ms: number) => Promise<void>;
  setDsdMode: (mode: DsdMode) => Promise<void>;
  setUpsampling: (
    upsampling: UpsamplingMode,
    phase: FilterPhase,
    rollOff: FilterRollOff,
    dither: DitherMode,
  ) => Promise<void>;
  setDspBypass: (bypass: boolean) => Promise<void>;
  updateEq: (eq: EqConfig) => Promise<void>;
  setReplayGainMode: (mode: ReplayGainMode) => Promise<void>;
  setSharedVolume: (linear: number) => Promise<void>;
  importAutoEq: (path: string) => Promise<void>;
  exportAutoEq: (path: string) => Promise<void>;
  setSignalPath: (sp: SignalPath | null) => void;
}

export const useAudioConfigStore = create<AudioConfigState>((set) => ({
  config: null,
  devices: [],
  signalPath: null,

  hydrate: async () => {
    const [config, devices, signalPath] = await Promise.all([
      api.getAudioConfig(),
      api.listAudioDevices().catch(() => [] as AudioDeviceInfo[]),
      api.getSignalPath(),
    ]);
    set({ config, devices, signalPath });
  },

  refreshDevices: async () => {
    const devices = await api.listAudioDevices().catch(() => [] as AudioDeviceInfo[]);
    set({ devices });
  },

  setOutputDevice: async (deviceId) => {
    const config = await api.setOutputDevice(deviceId);
    set({ config });
  },

  setOutputMode: async (mode) => {
    const config = await api.setOutputMode(mode);
    set({ config });
  },

  setBufferMs: async (ms) => {
    const config = await api.setBufferMs(ms);
    set({ config });
  },

  setDsdMode: async (mode) => {
    const config = await api.setDsdMode(mode);
    set({ config });
  },

  setUpsampling: async (upsampling, phase, rollOff, dither) => {
    const config = await api.setUpsampling(upsampling, phase, rollOff, dither);
    set({ config });
  },

  setDspBypass: async (bypass) => {
    const config = await api.setDspBypass(bypass);
    set({ config });
  },

  updateEq: async (eq) => {
    const config = await api.updateEq(eq);
    set({ config });
  },

  setReplayGainMode: async (mode) => {
    const config = await api.setReplayGainMode(mode);
    set({ config });
  },

  setSharedVolume: async (linear) => {
    set((prev) =>
      prev.config
        ? { config: { ...prev.config, shared_volume_linear: linear } }
        : prev,
    );
    await api.setSharedVolume(linear);
  },

  importAutoEq: async (path) => {
    const config = await api.importAutoEq(path);
    set({ config });
  },

  exportAutoEq: async (path) => {
    await api.exportAutoEq(path);
  },

  setSignalPath: (signalPath) => set({ signalPath }),
}));
