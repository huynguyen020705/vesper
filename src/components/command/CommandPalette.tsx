import { Command } from "cmdk";
import {
  Activity,
  AudioLines,
  Disc3,
  Headphones,
  ListMusic,
  Maximize2,
  MicVocal,
  Music2,
  RefreshCw,
  ShieldCheck,
  SlidersHorizontal,
  Sparkles,
} from "lucide-react";
import { toast } from "sonner";
import { formatKhzShort } from "@/lib/format";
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

  const config = useAudioConfigStore((s) => s.config);
  const devices = useAudioConfigStore((s) => s.devices);
  const setOutputDevice = useAudioConfigStore((s) => s.setOutputDevice);
  const setOutputMode = useAudioConfigStore((s) => s.setOutputMode);
  const setUpsampling = useAudioConfigStore((s) => s.setUpsampling);
  const setDspBypass = useAudioConfigStore((s) => s.setDspBypass);

  if (!open) return null;

  const close = () => setOpen(false);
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
                  void rescan();
                  toast.info("Rescanning library...");
                  close();
                }}
              >
                <RefreshCw className="h-4 w-4" strokeWidth={1.5} />
                <span>Rescan Music Library</span>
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

            {albums.length > 0 && (
              <Command.Group heading="Albums">
                {albums.slice(0, 12).map((a) => (
                  <Command.Item
                    key={`${a.albumArtist}-${a.album}`}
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

            {tracks.length > 0 && (
              <Command.Group heading="Tracks">
                {tracks.slice(0, 20).map((t, idx) => (
                  <Command.Item
                    key={t.id}
                    onSelect={() => {
                      void playTracks(tracks, idx);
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
