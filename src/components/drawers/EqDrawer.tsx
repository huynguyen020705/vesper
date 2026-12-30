import { open, save } from "@tauri-apps/plugin-dialog";
import { Drawer } from "vaul";
import {
  AudioLines,
  Download,
  FolderOpen,
  Headphones,
  RotateCcw,
  ShieldAlert,
  Trash2,
  Upload,
  Waves,
  X,
} from "lucide-react";
import { toast } from "sonner";
import type { CrossfeedPreset, ReplayGainMode } from "@/lib/types";
import { useAudioConfigStore } from "@/stores/useAudioConfigStore";
import { useUiStore } from "@/stores/useUiStore";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Slider } from "@/components/ui/slider";
import { Switch } from "@/components/ui/switch";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";

export function EqDrawer() {
  const isOpen = useUiStore((s) => s.activeDrawer === "eq");
  const openDrawer = useUiStore((s) => s.openDrawer);

  const config = useAudioConfigStore((s) => s.config);
  const updateEq = useAudioConfigStore((s) => s.updateEq);
  const setReplayGainMode = useAudioConfigStore((s) => s.setReplayGainMode);
  const setHeadroomDb = useAudioConfigStore((s) => s.setHeadroomDb);
  const setDspBypass = useAudioConfigStore((s) => s.setDspBypass);
  const importAutoEq = useAudioConfigStore((s) => s.importAutoEq);
  const exportAutoEq = useAudioConfigStore((s) => s.exportAutoEq);
  const loadConvolutionIr = useAudioConfigStore((s) => s.loadConvolutionIr);
  const setConvolutionConfig = useAudioConfigStore((s) => s.setConvolutionConfig);
  const clearConvolutionIr = useAudioConfigStore((s) => s.clearConvolutionIr);
  const setCrossfeedConfig = useAudioConfigStore((s) => s.setCrossfeedConfig);

  if (!config) return null;
  const eq = config.dsp.eq;
  const conv = config.dsp.convolution;
  const xf = config.dsp.crossfeed;
  const bypassed = config.dsp.hard_bypass;

  const handleImport = async () => {
    const file = await open({
      filters: [{ name: "AutoEQ Profile", extensions: ["txt"] }],
      multiple: false,
    });
    if (typeof file === "string") {
      try {
        await importAutoEq(file);
        toast.success("Imported AutoEQ profile");
      } catch (e) {
        toast.error(String(e));
      }
    }
  };

  const handleExport = async () => {
    const file = await save({
      filters: [{ name: "AutoEQ Profile", extensions: ["txt"] }],
      defaultPath: "vesper-eq.txt",
    });
    if (typeof file === "string") {
      try {
        await exportAutoEq(file);
        toast.success("Exported AutoEQ profile");
      } catch (e) {
        toast.error(String(e));
      }
    }
  };

  const handleLoadIr = async () => {
    const file = await open({
      filters: [{ name: "Impulse Response WAV", extensions: ["wav"] }],
      multiple: false,
    });
    if (typeof file === "string") {
      try {
        await loadConvolutionIr(file);
        toast.success("Loaded Convolution Impulse Response");
      } catch (e) {
        toast.error(String(e));
      }
    }
  };

  const handleBandGain = (index: number, gainDb: number, persist = true) => {
    const bands = eq.bands.map((b, i) =>
      i === index ? { ...b, gain_db: gainDb } : b,
    );
    void updateEq({ ...eq, bands }, persist);
  };

  const handleResetEq = () => {
    const bands = eq.bands.map((b) => ({ ...b, gain_db: 0 }));
    void updateEq({ ...eq, preamp_db: 0, bands });
    toast.success("EQ reset to flat");
  };

  const irFilename = conv.ir_path?.split(/[/\\]/).pop() ?? null;

  return (
    <Drawer.Root
      open={isOpen}
      onOpenChange={(next) => openDrawer(next ? "eq" : null)}
    >
      <Drawer.Portal>
        <Drawer.Overlay className="fixed inset-0 z-[55] bg-black/60 backdrop-blur-[2px]" />
        <Drawer.Content className="fixed inset-x-0 bottom-0 z-[60] mx-auto max-w-[840px] rounded-t-2xl border border-b-0 border-white/[0.1] bg-[#111317] text-[#F3F4F6] shadow-2xl outline-none">
          <div className="mx-auto mt-3 h-1 w-10 rounded-full bg-white/[0.18]" />

          <div className="flex items-center justify-between px-6 pt-4 pb-2">
            <div className="flex items-center gap-2.5">
              <AudioLines className="h-4 w-4 text-[#818CF8]" strokeWidth={1.5} />
              <Drawer.Title className="text-[15px] font-semibold">
                DSP Studio
              </Drawer.Title>
            </div>
            <Button
              variant="ghost"
              size="icon-sm"
              onClick={() => openDrawer(null)}
            >
              <X className="h-4 w-4" strokeWidth={1.5} />
            </Button>
          </div>

          <div className="px-6 pb-7 space-y-3">
            {bypassed && (
              <div className="flex items-center justify-between rounded-xl border border-[#34D399]/30 bg-[#34D399]/[0.08] px-4 py-2.5">
                <div className="flex items-center gap-2 text-xs text-[#34D399]">
                  <ShieldAlert className="h-4 w-4 shrink-0" strokeWidth={1.5} />
                  <span>
                    Hard Bit-Perfect Bypass is active — all DSP Studio modules are skipped.
                  </span>
                </div>
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={() => {
                    void setDspBypass(false).then(() =>
                      toast.success("Bit-Perfect Bypass disabled"),
                    );
                  }}
                >
                  Enable DSP
                </Button>
              </div>
            )}

            <Tabs defaultValue="eq">
              <TabsList className="mb-3">
                <TabsTrigger value="eq">EQ & Headroom</TabsTrigger>
                <TabsTrigger value="convolution">Convolution IR</TabsTrigger>
                <TabsTrigger value="crossfeed">Crossfeed (BS2B)</TabsTrigger>
              </TabsList>

              <TabsContent value="eq" className="space-y-4">
                <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-white/[0.07] bg-[#0A0B0D] px-4 py-2.5">
                  <div className="flex items-center gap-3">
                    <Switch
                      disabled={bypassed}
                      checked={eq.enabled}
                      onCheckedChange={(enabled) => void updateEq({ ...eq, enabled })}
                    />
                    <span className="text-[13px] font-medium">
                      10-Band Biquad EQ (f64)
                    </span>
                  </div>

                  <div className="flex items-center gap-1.5">
                    <Select
                      disabled={bypassed}
                      value={config.dsp.replay_gain}
                      onValueChange={(m) => void setReplayGainMode(m as ReplayGainMode)}
                    >
                      <SelectTrigger className="h-7 w-[140px] text-xs">
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        <SelectItem value="Off">RG: Off</SelectItem>
                        <SelectItem value="Track">RG: Track</SelectItem>
                        <SelectItem value="Album">RG: Album</SelectItem>
                      </SelectContent>
                    </Select>
                    <Button
                      variant="secondary"
                      size="sm"
                      onClick={() => void handleImport()}
                    >
                      <Upload className="h-3 w-3" strokeWidth={1.5} />
                      <span>Import AutoEQ</span>
                    </Button>
                    <Button
                      variant="secondary"
                      size="sm"
                      onClick={() => void handleExport()}
                    >
                      <Download className="h-3 w-3" strokeWidth={1.5} />
                      <span>Export</span>
                    </Button>
                    <Button
                      variant="ghost"
                      size="icon-sm"
                      onClick={handleResetEq}
                      title="Reset Flat"
                    >
                      <RotateCcw className="h-3.5 w-3.5" strokeWidth={1.5} />
                    </Button>
                  </div>
                </div>

                {/* Preamp + 10-Band Slider Console */}
                <div className="relative flex items-end gap-4 overflow-x-auto rounded-xl border border-white/[0.07] bg-[#0A0B0D] px-5 py-5">
                  <div className="flex flex-col items-center gap-2 pr-4 border-r border-white/[0.08]">
                    <span className="text-[10.5px] tabular-mono text-[#818CF8]">
                      {eq.preamp_db >= 0 ? "+" : ""}
                      {eq.preamp_db.toFixed(1)}
                    </span>
                    <div className="h-36">
                      <Slider
                        disabled={bypassed}
                        orientation="vertical"
                        min={-12}
                        max={6}
                        step={0.5}
                        value={[eq.preamp_db]}
                        onValueChange={(v) => {
                          if (typeof v[0] === "number") {
                            void updateEq({ ...eq, preamp_db: v[0] }, false);
                          }
                        }}
                        onValueCommit={(v) => {
                          if (typeof v[0] === "number") {
                            void updateEq({ ...eq, preamp_db: v[0] }, true);
                          }
                        }}
                      />
                    </div>
                    <span className="text-[10px] font-medium uppercase tracking-[0.06em] text-[#8A8F98]">
                      Pre
                    </span>
                  </div>

                  <div className="hidden sm:flex h-36 mb-6 flex-col justify-between text-[9.5px] tabular-mono text-[#5B6069] select-none pr-1">
                    <span>+12</span>
                    <span>0 dB</span>
                    <span>-12</span>
                  </div>

                  <div className="flex flex-1 justify-between gap-2 min-w-[460px]">
                    {eq.bands.map((band, idx) => (
                      <div key={idx} className="flex flex-col items-center gap-2">
                        <span className="text-[10.5px] tabular-mono text-[#F3F4F6]">
                          {band.gain_db >= 0 ? "+" : ""}
                          {band.gain_db.toFixed(1)}
                        </span>
                        <div className="h-36">
                          <Slider
                            disabled={bypassed}
                            orientation="vertical"
                            min={-12}
                            max={12}
                            step={0.5}
                            value={[band.gain_db]}
                            onValueChange={(v) => {
                              if (typeof v[0] === "number") {
                                handleBandGain(idx, v[0], false);
                              }
                            }}
                            onValueCommit={(v) => {
                              if (typeof v[0] === "number") {
                                handleBandGain(idx, v[0], true);
                              }
                            }}
                          />
                        </div>
                        <span className="text-[10px] tabular-mono text-[#8A8F98]">
                          {band.freq_hz >= 1000
                            ? `${(band.freq_hz / 1000).toFixed(band.freq_hz % 1000 === 0 ? 0 : 1)}k`
                            : Math.round(band.freq_hz)}
                        </span>
                      </div>
                    ))}
                  </div>
                </div>

                {/* Digital Headroom (ISP Guard) */}
                <div className="flex items-center justify-between gap-4 rounded-xl border border-white/[0.07] bg-[#0A0B0D] px-4 py-3">
                  <div className="shrink-0">
                    <div className="text-[12.5px] font-medium text-[#F3F4F6]">
                      Digital Headroom (ISP Guard)
                    </div>
                    <div className="text-[11px] text-[#8A8F98]">
                      Prevents inter-sample peak clipping when EQ, Convolution, or Upscaling is active
                    </div>
                  </div>
                  <div className="flex items-center gap-3 w-[220px] shrink-0">
                    <Slider
                      disabled={bypassed}
                      min={-6}
                      max={0}
                      step={0.5}
                      value={[config.dsp.headroom_db]}
                      onValueChange={(v) => {
                        if (typeof v[0] === "number") void setHeadroomDb(v[0], false);
                      }}
                      onValueCommit={(v) => {
                        if (typeof v[0] === "number") void setHeadroomDb(v[0], true);
                      }}
                    />
                    <span className="w-14 text-right text-xs tabular-mono text-[#818CF8]">
                      {config.dsp.headroom_db.toFixed(1)} dB
                    </span>
                  </div>
                </div>
              </TabsContent>

              <TabsContent value="convolution" className="space-y-4">
                <div className="rounded-xl border border-white/[0.07] bg-[#0A0B0D] p-5 space-y-4">
                  <div className="flex items-center justify-between">
                    <div className="flex items-center gap-2.5">
                      <Waves className="h-4 w-4 text-[#818CF8]" strokeWidth={1.5} />
                      <div>
                        <div className="text-[13px] font-medium text-[#F3F4F6]">
                          Partitioned FFT Overlap-Save Convolution (f64)
                        </div>
                        <div className="text-[11px] text-[#8A8F98]">
                          Supports mono, stereo, and 4-ch true-stereo WAV impulse responses (auto-resampled)
                        </div>
                      </div>
                    </div>
                    <Switch
                      disabled={bypassed || !conv.ir_path}
                      checked={conv.enabled}
                      onCheckedChange={(enabled) =>
                        void setConvolutionConfig(enabled, conv.gain_db)
                      }
                    />
                  </div>

                  <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-white/[0.06] bg-[#111317] px-4 py-3">
                    <div className="min-w-0">
                      {irFilename ? (
                        <div className="space-y-1">
                          <div className="truncate text-[13px] font-medium text-[#F3F4F6]">
                            {irFilename}
                          </div>
                          <div className="flex flex-wrap items-center gap-1.5">
                            <Badge variant="default">
                              {conv.ir_channels === 4
                                ? "True-Stereo 4ch"
                                : conv.ir_channels === 2
                                  ? "Stereo 2ch"
                                  : "Mono 1ch"}
                            </Badge>
                            <Badge variant="default">
                              {(conv.ir_sample_rate / 1000).toFixed(1)} kHz
                            </Badge>
                            <Badge variant="default">
                              {conv.ir_frames.toLocaleString()} taps
                            </Badge>
                          </div>
                        </div>
                      ) : (
                        <span className="text-xs text-[#5B6069]">
                          No impulse response `.wav` loaded
                        </span>
                      )}
                    </div>
                    <div className="flex items-center gap-2 shrink-0">
                      <Button
                        variant="secondary"
                        size="sm"
                        onClick={() => void handleLoadIr()}
                      >
                        <FolderOpen className="h-3.5 w-3.5" strokeWidth={1.5} />
                        <span>Load IR .wav</span>
                      </Button>
                      {conv.ir_path && (
                        <Button
                          variant="ghost"
                          size="icon-sm"
                          onClick={() => {
                            void clearConvolutionIr().then(() =>
                              toast.success("Convolution IR cleared"),
                            );
                          }}
                          title="Remove IR"
                        >
                          <Trash2 className="h-3.5 w-3.5 text-[#F87171]" strokeWidth={1.5} />
                        </Button>
                      )}
                    </div>
                  </div>

                  <div className="flex items-center justify-between gap-4 pt-1">
                    <span className="text-xs text-[#8A8F98]">IR Compensation Gain</span>
                    <div className="flex items-center gap-3 w-[240px]">
                      <Slider
                        disabled={bypassed || !conv.ir_path}
                        min={-12}
                        max={6}
                        step={0.5}
                        value={[conv.gain_db]}
                        onValueChange={(v) => {
                          if (typeof v[0] === "number") {
                            void setConvolutionConfig(conv.enabled, v[0], false);
                          }
                        }}
                        onValueCommit={(v) => {
                          if (typeof v[0] === "number") {
                            void setConvolutionConfig(conv.enabled, v[0], true);
                          }
                        }}
                      />
                      <span className="w-14 text-right text-xs tabular-mono text-[#F3F4F6]">
                        {conv.gain_db >= 0 ? "+" : ""}
                        {conv.gain_db.toFixed(1)} dB
                      </span>
                    </div>
                  </div>
                </div>
              </TabsContent>

              <TabsContent value="crossfeed" className="space-y-4">
                <div className="rounded-xl border border-white/[0.07] bg-[#0A0B0D] p-5 space-y-5">
                  <div className="flex items-center justify-between">
                    <div className="flex items-center gap-2.5">
                      <Headphones className="h-4 w-4 text-[#818CF8]" strokeWidth={1.5} />
                      <div>
                        <div className="text-[13px] font-medium text-[#F3F4F6]">
                          BS2B Headphone Crossfeed (f64)
                        </div>
                        <div className="text-[11px] text-[#8A8F98]">
                          Bauer stereophonic-to-binaural filter for natural speaker-like imaging on headphones
                        </div>
                      </div>
                    </div>
                    <Select
                      disabled={bypassed}
                      value={xf.preset}
                      onValueChange={(v) =>
                        void setCrossfeedConfig({
                          ...xf,
                          preset: v as CrossfeedPreset,
                        })
                      }
                    >
                      <SelectTrigger className="w-[210px]">
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        <SelectItem value="Off">Off (Bypass)</SelectItem>
                        <SelectItem value="Default">Default (700 Hz / 4.5 dB)</SelectItem>
                        <SelectItem value="ChuMoy">Chu Moy (700 Hz / 6.0 dB)</SelectItem>
                        <SelectItem value="JanMeier">Jan Meier (650 Hz / 9.5 dB)</SelectItem>
                        <SelectItem value="Custom">Custom</SelectItem>
                      </SelectContent>
                    </Select>
                  </div>

                  {xf.preset === "Custom" && (
                    <div className="grid grid-cols-1 sm:grid-cols-2 gap-5 pt-1">
                      <div className="space-y-2">
                        <div className="flex items-center justify-between text-xs">
                          <span className="text-[#8A8F98]">Cutoff Frequency</span>
                          <span className="tabular-mono text-[#F3F4F6]">{xf.fcut_hz} Hz</span>
                        </div>
                        <Slider
                          disabled={bypassed}
                          min={300}
                          max={2000}
                          step={10}
                          value={[xf.fcut_hz]}
                          onValueChange={(v) => {
                            if (typeof v[0] === "number") {
                              void setCrossfeedConfig({ ...xf, fcut_hz: v[0] }, false);
                            }
                          }}
                          onValueCommit={(v) => {
                            if (typeof v[0] === "number") {
                              void setCrossfeedConfig({ ...xf, fcut_hz: v[0] }, true);
                            }
                          }}
                        />
                      </div>

                      <div className="space-y-2">
                        <div className="flex items-center justify-between text-xs">
                          <span className="text-[#8A8F98]">Crossfeed Level</span>
                          <span className="tabular-mono text-[#F3F4F6]">
                            {xf.feed_db.toFixed(1)} dB
                          </span>
                        </div>
                        <Slider
                          disabled={bypassed}
                          min={1}
                          max={15}
                          step={0.5}
                          value={[xf.feed_db]}
                          onValueChange={(v) => {
                            if (typeof v[0] === "number") {
                              void setCrossfeedConfig({ ...xf, feed_db: v[0] }, false);
                            }
                          }}
                          onValueCommit={(v) => {
                            if (typeof v[0] === "number") {
                              void setCrossfeedConfig({ ...xf, feed_db: v[0] }, true);
                            }
                          }}
                        />
                      </div>
                    </div>
                  )}
                </div>
              </TabsContent>
            </Tabs>
          </div>
        </Drawer.Content>
      </Drawer.Portal>
    </Drawer.Root>
  );
}
