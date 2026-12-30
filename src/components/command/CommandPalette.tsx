import { useMemo, useState } from "react";
import { Command } from "cmdk";
import {
  Activity,
  AudioLines,
  BarChart3,
  Clock,
  Cpu,
  Disc3,
  DownloadCloud,
  Headphones,
  ListMusic,
  Maximize2,
  MicVocal,
  Music2,
  RefreshCw,
  RotateCcw,
  ShieldCheck,
  SlidersHorizontal,
  Sparkles,
  Volume2,
} from "lucide-react";
import { toast } from "sonner";
import { formatKhzShort } from "@/lib/format";
import { api } from "@/lib/tauri";
import { runUpdateCheck } from "@/lib/updater";
import { useAudioConfigStore } from "@/stores/useAudioConfigStore";
import { useLibraryStore } from "@/stores/useLibraryStore";
import { usePlayerStore } from "@/stores/usePlayerStore";
import { useUiStore } from "@/stores/useUiStore";

export function CommandPalette() {
  const open = useUiStore((s) => s.cmdkOpen);
  const setOpen = useUiStore((s) => s.setCmdkOpen);
  const selectAlbum = useUiStore((s) => s.selectAlbum);
  const setNav = useUiStore((s) => s.setNav);
  const openDrawer = useUiStore((s) => s.openDrawer);
  const openLyricsQueueTab = useUiStore((s) => s.openLyricsQueueTab);
  const toggleNowPlaying = useUiStore((s) => s.toggleNowPlaying);

  const tracks = useLibraryStore((s) => s.tracks);
  const albums = useLibraryStore((s) => s.albums);
  const rescan = useLibraryStore((s) => s.rescan);
  const playTracks = usePlayerStore((s) => s.playTracks);
  const currentTrack = usePlayerStore((s) => s.currentTrack);
  const autoDjEnabled = usePlayerStore((s) => s.autoDjEnabled);
  const toggleAutoDj = usePlayerStore((s) => s.toggleAutoDj);
  const regenerateAutoDjUpcoming = usePlayerStore((s) => s.regenerateAutoDjUpcoming);
  const seedAutoDjFromTrack = usePlayerStore((s) => s.seedAutoDjFromTrack);

  const config = useAudioConfigStore((s) => s.config);
  const devices = useAudioConfigStore((s) => s.devices);
  const setOutputDevice = useAudioConfigStore((s) => s.setOutputDevice);
  const setOutputMode = useAudioConfigStore((s) => s.setOutputMode);
  const setUpsampling = useAudioConfigStore((s) => s.setUpsampling);
  const setDspBypass = useAudioConfigStore((s) => s.setDspBypass);
  const setMemoryPlay = useAudioConfigStore((s) => s.setMemoryPlay);
  const setVolumeMode = useAudioConfigStore((s) => s.setVolumeMode);
  const setCrossfeedConfig = useAudioConfigStore((s) => s.setCrossfeedConfig);
  const setConvolutionConfig = useAudioConfigStore((s) => s.setConvolutionConfig);
  const resetClipCounter = useAudioConfigStore((s) => s.resetClipCounter);
  const taskbarIslandConfig = useAudioConfigStore((s) => s.taskbarIslandConfig);
  const updateTaskbarIslandConfig = useAudioConfigStore(
    (s) => s.updateTaskbarIslandConfig,
  );
  const resetTaskbarIslandPosition = useAudioConfigStore(
    (s) => s.resetTaskbarIslandPosition,
  );

  const [query, setQuery] = useState("");

  const { matchedAlbums, matchedTracks } = useMemo(() => {
    const q = query.trim().toLowerCase();
    const filteredAlbums = q
      ? albums.filter(
          (a) =>
            a.album.toLowerCase().includes(q) ||
            a.albumArtist.toLowerCase().includes(q),
        )
      : albums;
    const filteredTracks = q
      ? tracks.filter(
          (t) =>
            t.title.toLowerCase().includes(q) ||
            t.artist.toLowerCase().includes(q) ||
            t.album.toLowerCase().includes(q),
        )
      : tracks;
    return {
      matchedAlbums: filteredAlbums.slice(0, 24),
      matchedTracks: filteredTracks.slice(0, 32),
    };
  }, [albums, tracks, query]);

  // All hooks must remain strictly above this early return.
  if (!open) return null;

  const close = () => {
    setQuery("");
    setOpen(false);
  };
  const isExclusive = config?.output_mode === "WasapiExclusive";

  return (
    <div
      className="fixed inset-0 z-[100] flex items-start justify-center bg-black/65 pt-[14vh] backdrop-blur-[2px]"
      onClick={close}
    >
      <div
        onClick={(e) => e.stopPropagation()}
        className="w-full max-w-[560px] overflow-hidden rounded-2xl border border-white/[0.12] bg-[#111317] shadow-[0_24px_80px_rgba(0,0,0,0.85)]"
      >
        <Command label="Vesper Command Palette">
          <Command.Input
            autoFocus
            value={query}
            onValueChange={setQuery}
            placeholder="Search tracks, albums, switch DAC, toggle Exclusive..."
            className="w-full border-b border-white/[0.08] bg-transparent px-4 py-3.5 text-[13.5px] text-[#F3F4F6] placeholder:text-[#5B6069] focus:outline-none"
          />
          <Command.List className="max-h-[380px] overflow-y-auto p-2">
            <Command.Empty className="py-10 text-center text-xs text-[#5B6069]">
              No matching tracks or commands.
            </Command.Empty>

            <Command.Group heading="Audio Actions">
              <Command.Item
                onSelect={() => {
                  const next = isExclusive ? "WasapiShared" : "WasapiExclusive";
                  void setOutputMode(next).then(() =>
                    toast.success(
                      next === "WasapiExclusive"
                        ? "Vesper · WASAPI Exclusive active"
                        : "Vesper · WASAPI Shared active",
                    ),
                  );
                  close();
                }}
              >
                <ShieldCheck
                  className="h-4 w-4 text-[#34D399]"
                  strokeWidth={1.5}
                />
                <span>
                  {isExclusive
                    ? "Switch to WASAPI Shared Mode"
                    : "Enable WASAPI Exclusive Mode"}
                </span>
              </Command.Item>

              <Command.Item
                onSelect={() => {
                  void setOutputMode("Asio").then(() =>
                    toast.success("Vesper · Switched to ASIO Direct (Beta)"),
                  );
                  close();
                }}
              >
                <Headphones className="h-4 w-4 text-[#34D399]" strokeWidth={1.5} />
                <span>Switch to ASIO Direct Output (Beta · Native DSD)</span>
              </Command.Item>

              {config && (
                <>
                  <Command.Item
                    onSelect={() => {
                      const nextEnabled = !config.memory_play.enabled;
                      void setMemoryPlay({
                        enabled: nextEnabled,
                        max_budget_mb: config.memory_play.max_budget_mb,
                      }).then(() =>
                        toast.success(
                          nextEnabled
                            ? `Memory Play enabled (${config.memory_play.max_budget_mb} MB)`
                            : "Memory Play disabled",
                        ),
                      );
                      close();
                    }}
                  >
                    <Cpu className="h-4 w-4 text-[#818CF8]" strokeWidth={1.5} />
                    <span>
                      {config.memory_play.enabled
                        ? "Disable Memory Play (RAM Preloading)"
                        : "Enable Memory Play (RAM Preloading)"}
                    </span>
                  </Command.Item>

                  <Command.Item
                    onSelect={() => {
                      const order = [
                        "FixedFullScale",
                        "HardwareEndpoint",
                        "Software64BitDithered",
                      ] as const;
                      const next =
                        order[
                          (order.indexOf(config.volume_mode) + 1) % order.length
                        ];
                      void setVolumeMode(next).then(() =>
                        toast.success(`Volume Mode: ${next}`),
                      );
                      close();
                    }}
                  >
                    <Volume2 className="h-4 w-4 text-[#60A5FA]" strokeWidth={1.5} />
                    <span>Cycle Exclusive Volume Mode (Fixed / HW / 64-bit)</span>
                  </Command.Item>

                  <Command.Item
                    onSelect={() => {
                      const nextOrder = ["Off", "Default", "ChuMoy", "JanMeier"] as const;
                      const idx = nextOrder.indexOf(
                        config.dsp.crossfeed.preset === "Custom"
                          ? "Off"
                          : config.dsp.crossfeed.preset,
                      );
                      const next = nextOrder[(idx + 1) % nextOrder.length];
                      void setCrossfeedConfig({
                        ...config.dsp.crossfeed,
                        preset: next,
                      }).then(() => toast.success(`BS2B Crossfeed: ${next}`));
                      close();
                    }}
                  >
                    <Headphones className="h-4 w-4 text-[#818CF8]" strokeWidth={1.5} />
                    <span>Cycle BS2B Crossfeed Preset</span>
                  </Command.Item>

                  {config.dsp.convolution.ir_path && (
                    <Command.Item
                      onSelect={() => {
                        const next = !config.dsp.convolution.enabled;
                        void setConvolutionConfig(next, config.dsp.convolution.gain_db).then(() =>
                          toast.success(next ? "Convolution ON" : "Convolution OFF"),
                        );
                        close();
                      }}
                    >
                      <AudioLines className="h-4 w-4 text-[#60A5FA]" strokeWidth={1.5} />
                      <span>
                        {config.dsp.convolution.enabled
                          ? "Disable Convolution IR"
                          : "Enable Convolution IR"}
                      </span>
                    </Command.Item>
                  )}

                  <Command.Item
                    onSelect={() => {
                      void resetClipCounter().then(() =>
                        toast.success("Clip counter & peak hold reset"),
                      );
                      close();
                    }}
                  >
                    <RotateCcw className="h-4 w-4 text-[#F87171]" strokeWidth={1.5} />
                    <span>Reset Clip Counter & Peak Meter</span>
                  </Command.Item>

                  <Command.Item
                    onSelect={() => {
                      void api.startLoudnessScan(false);
                      toast.info("Started EBU R128 / DR background scan");
                      close();
                    }}
                  >
                    <BarChart3 className="h-4 w-4 text-[#34D399]" strokeWidth={1.5} />
                    <span>Analyze Library Loudness & DR (EBU R128)</span>
                  </Command.Item>

                  <Command.Item
                    onSelect={() => {
                      setNav("history");
                      close();
                    }}
                  >
                    <Clock className="h-4 w-4 text-[#818CF8]" strokeWidth={1.5} />
                    <span>Open Local Play History & Stats</span>
                  </Command.Item>

                  <Command.Item
                    onSelect={() => {
                      void runUpdateCheck();
                      close();
                    }}
                  >
                    <DownloadCloud className="h-4 w-4 text-[#60A5FA]" strokeWidth={1.5} />
                    <span>Check for Vesper Updates (GitHub)</span>
                  </Command.Item>
                </>
              )}

              <Command.Item
                onSelect={() => {
                  const next = !(config?.dsp.hard_bypass ?? false);
                  void setDspBypass(next).then(() =>
                    toast.success(
                      next ? "Bit-Perfect Bypass ON" : "Bit-Perfect Bypass OFF",
                    ),
                  );
                  close();
                }}
              >
                <Sparkles className="h-4 w-4 text-[#818CF8]" strokeWidth={1.5} />
                <span>
                  {config?.dsp.hard_bypass
                    ? "Disable Hard Bit-Perfect Bypass"
                    : "Enable Hard Bit-Perfect Bypass"}
                </span>
              </Command.Item>

              {config && (
                <>
                  <Command.Item
                    onSelect={() => {
                      void setUpsampling(
                        "Off",
                        config.dsp.filter_phase,
                        config.dsp.filter_roll_off,
                        config.dsp.dither,
                      );
                      toast.success("Upscaling: Off (Bit-Perfect)");
                      close();
                    }}
                  >
                    <SlidersHorizontal className="h-4 w-4" strokeWidth={1.5} />
                    <span>Upscaling: Off (Native Rate)</span>
                  </Command.Item>
                  <Command.Item
                    onSelect={() => {
                      void setUpsampling(
                        "Integer2x",
                        config.dsp.filter_phase,
                        config.dsp.filter_roll_off,
                        config.dsp.dither,
                      );
                      toast.success("Upscaling: 2× Integer Multiple");
                      close();
                    }}
                  >
                    <SlidersHorizontal className="h-4 w-4 text-[#60A5FA]" strokeWidth={1.5} />
                    <span>Upscaling: 2× Integer Multiple</span>
                  </Command.Item>
                  <Command.Item
                    onSelect={() => {
                      void setUpsampling(
                        { FixedRate: 192_000 },
                        config.dsp.filter_phase,
                        config.dsp.filter_roll_off,
                        config.dsp.dither,
                      );
                      toast.success("Upscaling: Fixed 192 kHz");
                      close();
                    }}
                  >
                    <SlidersHorizontal className="h-4 w-4 text-[#60A5FA]" strokeWidth={1.5} />
                    <span>Upscaling: Fixed 192 kHz</span>
                  </Command.Item>
                </>
              )}

              <Command.Item
                onSelect={() => {
                  toggleNowPlaying();
                  close();
                }}
              >
                <Maximize2 className="h-4 w-4 text-[#818CF8]" strokeWidth={1.5} />
                <span>Toggle Now Playing View (N)</span>
              </Command.Item>
              <Command.Item
                onSelect={() => {
                  openDrawer("output");
                  close();
                }}
              >
                <SlidersHorizontal className="h-4 w-4" strokeWidth={1.5} />
                <span>Open Audio Output & Upscaling Drawer (O)</span>
              </Command.Item>
              <Command.Item
                onSelect={() => {
                  openDrawer("eq");
                  close();
                }}
              >
                <AudioLines className="h-4 w-4" strokeWidth={1.5} />
                <span>Open 10-Band Parametric EQ (G)</span>
              </Command.Item>
              <Command.Item
                onSelect={() => {
                  openDrawer("signal");
                  close();
                }}
              >
                <Activity className="h-4 w-4" strokeWidth={1.5} />
                <span>Open Signal Path & Spectrogram (S)</span>
              </Command.Item>
              <Command.Item
                onSelect={() => {
                  openLyricsQueueTab("lyrics");
                  close();
                }}
              >
                <MicVocal className="h-4 w-4" strokeWidth={1.5} />
                <span>Open Synced Lyrics (L)</span>
              </Command.Item>
              <Command.Item
                onSelect={() => {
                  openLyricsQueueTab("queue");
                  close();
                }}
              >
                <ListMusic className="h-4 w-4" strokeWidth={1.5} />
                <span>Open Play Queue (Q)</span>
              </Command.Item>
              <Command.Item
                onSelect={() => {
                  void toggleAutoDj();
                  close();
                }}
              >
                <Sparkles className="h-4 w-4 text-[#34D399]" strokeWidth={1.5} />
                <span>
                  {autoDjEnabled
                    ? "Disable Local Auto-DJ (Ctrl+B)"
                    : "Enable Local Auto-DJ (Ctrl+B)"}
                </span>
              </Command.Item>
              <Command.Item
                onSelect={() => {
                  openLyricsQueueTab("auto-dj");
                  close();
                }}
              >
                <Sparkles className="h-4 w-4 text-[#818CF8]" strokeWidth={1.5} />
                <span>Open Auto-DJ Settings</span>
              </Command.Item>
              {autoDjEnabled && (
                <Command.Item
                  onSelect={() => {
                    void regenerateAutoDjUpcoming();
                    close();
                  }}
                >
                  <RefreshCw className="h-4 w-4 text-[#818CF8]" strokeWidth={1.5} />
                  <span>Regenerate Auto-DJ Upcoming Queue</span>
                </Command.Item>
              )}
              {currentTrack && (
                <Command.Item
                  onSelect={() => {
                    void seedAutoDjFromTrack(currentTrack);
                    close();
                  }}
                >
                  <Sparkles className="h-4 w-4 text-[#818CF8]" strokeWidth={1.5} />
                  <span>Start Auto-DJ from Current Track</span>
                </Command.Item>
              )}
              {taskbarIslandConfig && (
                <>
                  <Command.Item
                    onSelect={() => {
                      const nextMode =
                        taskbarIslandConfig.visibilityMode === "off"
                          ? "whenMinimizedToTray"
                          : "off";
                      void updateTaskbarIslandConfig({
                        ...taskbarIslandConfig,
                        visibilityMode: nextMode,
                      }).then(() =>
                        toast.success(
                          nextMode === "off"
                            ? "Taskbar Island turned off"
                            : "Taskbar Island enabled (when minimized to tray)",
                        ),
                      );
                      close();
                    }}
                  >
                    <Maximize2 className="h-4 w-4 text-[#818CF8]" strokeWidth={1.5} />
                    <span>
                      {taskbarIslandConfig.visibilityMode === "off"
                        ? "Enable Taskbar Island"
                        : "Disable Taskbar Island"}
                    </span>
                  </Command.Item>
                  <Command.Item
                    onSelect={() => {
                      const nextDisplay =
                        taskbarIslandConfig.displayMode === "syncedLyrics"
                          ? "trackInfo"
                          : "syncedLyrics";
                      void updateTaskbarIslandConfig({
                        ...taskbarIslandConfig,
                        displayMode: nextDisplay,
                      }).then(() =>
                        toast.success(
                          nextDisplay === "syncedLyrics"
                            ? "Taskbar Island: Synced Lyrics"
                            : "Taskbar Island: Track Info",
                        ),
                      );
                      close();
                    }}
                  >
                    <MicVocal className="h-4 w-4 text-[#60A5FA]" strokeWidth={1.5} />
                    <span>Switch Island Lyrics / Track Info</span>
                  </Command.Item>
                  <Command.Item
                    onSelect={() => {
                      void resetTaskbarIslandPosition().then(() =>
                        toast.success("Taskbar Island position reset"),
                      );
                      close();
                    }}
                  >
                    <RotateCcw className="h-4 w-4 text-[#8A8F98]" strokeWidth={1.5} />
                    <span>Reset Taskbar Island Position</span>
                  </Command.Item>
                </>
              )}
              <Command.Item
                onSelect={() => {
                  void rescan(false);
                  toast.info("Rescanning library...");
                  close();
                }}
              >
                <RefreshCw className="h-4 w-4" strokeWidth={1.5} />
                <span>Rescan Music Library</span>
              </Command.Item>
              <Command.Item
                onSelect={() => {
                  void rescan(true);
                  toast.info("Force full rescanning library...");
                  close();
                }}
              >
                <RefreshCw className="h-4 w-4 text-[#818CF8]" strokeWidth={1.5} />
                <span>Force Full Rescan Library</span>
              </Command.Item>
            </Command.Group>

            {devices.length > 0 && (
              <Command.Group heading="Switch Output Device (DAC)">
                {devices.map((d) => (
                  <Command.Item
                    key={d.id}
                    onSelect={() => {
                      void setOutputDevice(d.id).then(() =>
                        toast.success(`Switched output to ${d.name}`),
                      );
                      close();
                    }}
                  >
                    <Headphones className="h-4 w-4 text-[#8A8F98]" strokeWidth={1.5} />
                    <span className="truncate">{d.name}</span>
                  </Command.Item>
                ))}
              </Command.Group>
            )}

            {matchedAlbums.length > 0 && (
              <Command.Group heading="Albums">
                {matchedAlbums.map((a) => (
                  <Command.Item
                    key={`${a.albumArtist}-${a.album}`}
                    value={`${a.album} ${a.albumArtist}`}
                    onSelect={() => {
                      setNav("albums");
                      selectAlbum({ album: a.album, albumArtist: a.albumArtist });
                      close();
                    }}
                  >
                    <Disc3 className="h-4 w-4 text-[#8A8F98]" strokeWidth={1.5} />
                    <span className="truncate flex-1">{a.album}</span>
                    <span className="text-[11px] text-[#5B6069] truncate">
                      {a.albumArtist}
                    </span>
                  </Command.Item>
                ))}
              </Command.Group>
            )}

            {matchedTracks.length > 0 && (
              <Command.Group heading="Tracks">
                {matchedTracks.map((t) => (
                  <Command.Item
                    key={t.id}
                    value={`${t.title} ${t.artist} ${t.album}`}
                    onSelect={() => {
                      const realIdx = tracks.findIndex((item) => item.id === t.id);
                      if (realIdx >= 0) {
                        void playTracks(tracks, realIdx);
                      } else {
                        void playTracks([t], 0);
                      }
                      close();
                    }}
                  >
                    <Music2 className="h-4 w-4 text-[#8A8F98]" strokeWidth={1.5} />
                    <span className="truncate flex-1">{t.title}</span>
                    <span className="text-[10.5px] tabular-mono text-[#5B6069]">
                      {t.artist} · {formatKhzShort(t.sampleRate)}
                    </span>
                  </Command.Item>
                ))}
              </Command.Group>
            )}
          </Command.List>
        </Command>
      </div>
    </div>
  );
}
