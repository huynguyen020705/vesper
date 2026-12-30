import { create } from "zustand";
import { api } from "@/lib/tauri";
import type {
  AudioConfig,
  AudioDeviceInfo,
  ClipTelemetry,
  CrossfeedConfig,
  DitherMode,
  DsdMode,
  DsdPcmConfig,
  EqConfig,
  FilterPhase,
  FilterRollOff,
  MemoryPlayConfig,
  OutputMode,
  PcmToDsdConfig,
  ReplayGainMode,
  SignalPath,
  TaskbarIslandConfig,
  UpsamplingMode,
  VolumeMode,
} from "@/lib/types";

interface AudioConfigState {
  config: AudioConfig | null;
  devices: AudioDeviceInfo[];
  signalPath: SignalPath | null;
  clipTelemetry: ClipTelemetry;
  taskbarIslandConfig: TaskbarIslandConfig | null;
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
  openAsioControlPanel: (deviceId: string | null) => Promise<void>;
  setMemoryPlay: (memoryPlay: MemoryPlayConfig) => Promise<void>;
  setVolumeMode: (mode: VolumeMode) => Promise<void>;
  setExclusiveVolume: (linear: number, persist?: boolean) => Promise<void>;
  setHeadroomDb: (headroomDb: number, persist?: boolean) => Promise<void>;
  resetClipCounter: () => Promise<void>;
  setClipTelemetry: (telemetry: ClipTelemetry) => void;
  setDspBypass: (bypass: boolean) => Promise<void>;
  updateEq: (eq: EqConfig, persist?: boolean) => Promise<void>;
  setReplayGainMode: (mode: ReplayGainMode) => Promise<void>;
  setDsdPcmConfig: (dsdPcm: DsdPcmConfig) => Promise<void>;
  setPcmToDsd: (pcmToDsd: PcmToDsdConfig) => Promise<void>;
  loadConvolutionIr: (path: string) => Promise<void>;
  setConvolutionConfig: (enabled: boolean, gainDb: number, persist?: boolean) => Promise<void>;
  clearConvolutionIr: () => Promise<void>;
  setCrossfeedConfig: (crossfeed: CrossfeedConfig, persist?: boolean) => Promise<void>;
  setSharedVolume: (linear: number, persist?: boolean) => Promise<void>;
  importAutoEq: (path: string) => Promise<void>;
  exportAutoEq: (path: string) => Promise<void>;
  setSignalPath: (sp: SignalPath | null) => void;
  setTaskbarIslandConfig: (cfg: TaskbarIslandConfig) => void;
  updateTaskbarIslandConfig: (cfg: TaskbarIslandConfig) => Promise<void>;
  resetTaskbarIslandPosition: () => Promise<void>;
}

export const useAudioConfigStore = create<AudioConfigState>((set) => ({
  config: null,
  devices: [],
  signalPath: null,
  clipTelemetry: { clipCount: 0, peakDbfs: -120 },
  taskbarIslandConfig: null,

  hydrate: async () => {
    const [config, devices, signalPath, clipTelemetry, taskbarIslandConfig] =
      await Promise.all([
        api.getAudioConfig(),
        api.listAudioDevices().catch(() => [] as AudioDeviceInfo[]),
        api.getSignalPath(),
        api.getClipTelemetry().catch(() => ({ clipCount: 0, peakDbfs: -120 })),
        api.getTaskbarIslandConfig().catch(() => null),
      ]);
    set({ config, devices, signalPath, clipTelemetry, taskbarIslandConfig });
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

  openAsioControlPanel: async (deviceId) => {
    await api.openAsioControlPanel(deviceId);
  },

  setMemoryPlay: async (memoryPlay) => {
    const config = await api.setMemoryPlay(memoryPlay);
    set({ config });
  },

  setVolumeMode: async (mode) => {
    const config = await api.setVolumeMode(mode);
    set({ config });
  },

  setExclusiveVolume: async (linear, persist = true) => {
    set((prev) =>
      prev.config
        ? { config: { ...prev.config, exclusive_volume_linear: linear } }
        : prev,
    );
    const config = await api.setExclusiveVolume(linear, persist);
    set({ config });
  },

  setHeadroomDb: async (headroomDb, persist = true) => {
    set((prev) =>
      prev.config
        ? {
            config: {
              ...prev.config,
              dsp: { ...prev.config.dsp, headroom_db: headroomDb },
            },
          }
        : prev,
    );
    const config = await api.setHeadroomDb(headroomDb, persist);
    set({ config });
  },

  resetClipCounter: async () => {
    const clipTelemetry = await api.resetClipCounter();
    set({ clipTelemetry });
  },

  setClipTelemetry: (clipTelemetry) => set({ clipTelemetry }),

  setDspBypass: async (bypass) => {
    const config = await api.setDspBypass(bypass);
    set({ config });
  },

  updateEq: async (eq, persist = true) => {
    set((prev) =>
      prev.config
        ? { config: { ...prev.config, dsp: { ...prev.config.dsp, eq } } }
        : prev,
    );
    const config = await api.updateEq(eq, persist);
    set({ config });
  },

  setReplayGainMode: async (mode) => {
    const config = await api.setReplayGainMode(mode);
    set({ config });
  },

  setDsdPcmConfig: async (dsdPcm) => {
    const config = await api.setDsdPcmConfig(dsdPcm);
    set({ config });
  },

  setPcmToDsd: async (pcmToDsd) => {
    const config = await api.setPcmToDsd(pcmToDsd);
    set({ config });
  },

  loadConvolutionIr: async (path) => {
    const config = await api.loadConvolutionIr(path);
    set({ config });
  },

  setConvolutionConfig: async (enabled, gainDb, persist = true) => {
    set((prev) =>
      prev.config
        ? {
            config: {
              ...prev.config,
              dsp: {
                ...prev.config.dsp,
                convolution: { ...prev.config.dsp.convolution, enabled, gain_db: gainDb },
              },
            },
          }
        : prev,
    );
    const config = await api.setConvolutionConfig(enabled, gainDb, persist);
    set({ config });
  },

  clearConvolutionIr: async () => {
    const config = await api.clearConvolutionIr();
    set({ config });
  },

  setCrossfeedConfig: async (crossfeed, persist = true) => {
    set((prev) =>
      prev.config
        ? { config: { ...prev.config, dsp: { ...prev.config.dsp, crossfeed } } }
        : prev,
    );
    const config = await api.setCrossfeedConfig(crossfeed, persist);
    set({ config });
  },

  setSharedVolume: async (linear, persist = true) => {
    set((prev) =>
      prev.config
        ? { config: { ...prev.config, shared_volume_linear: linear } }
        : prev,
    );
    await api.setSharedVolume(linear, persist);
  },

  importAutoEq: async (path) => {
    const config = await api.importAutoEq(path);
    set({ config });
  },

  exportAutoEq: async (path) => {
    await api.exportAutoEq(path);
  },

  setSignalPath: (signalPath) => set({ signalPath }),
  setTaskbarIslandConfig: (taskbarIslandConfig) => set({ taskbarIslandConfig }),
  updateTaskbarIslandConfig: async (cfg) => {
    const saved = await api.updateTaskbarIslandConfig(cfg);
    set({ taskbarIslandConfig: saved });
  },
  resetTaskbarIslandPosition: async () => {
    const saved = await api.setTaskbarIslandOffsetX(null, true);
    set({ taskbarIslandConfig: saved });
  },
}));
