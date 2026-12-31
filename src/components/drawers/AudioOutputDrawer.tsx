import { useState } from "react";
import { Drawer } from "vaul";
import {
  Cpu,
  Monitor,
  RefreshCw,
  RotateCcw,
  ShieldCheck,
  SlidersHorizontal,
  X,
} from "lucide-react";
import { toast } from "sonner";
import type {
  CloseBehavior,
  DitherMode,
  DsdMode,
  FilterPhase,
  FilterRollOff,
  IslandDisplayMode,
  IslandVisibilityMode,
  OutputDrawerTab,
  OutputMode,
  PcmToDsdOrder,
  PcmToDsdRate,
  TaskbarIslandConfig,
  UpsamplingMode,
  VolumeMode,
} from "@/lib/types";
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
import { Separator } from "@/components/ui/separator";
import { Slider } from "@/components/ui/slider";
import { Switch } from "@/components/ui/switch";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";

function upsamplingToKey(u: UpsamplingMode): string {
  if (u === "Off" || u === "Integer2x" || u === "Integer4x") return u;
  return `Fixed_${u.FixedRate}`;
}

function keyToUpsampling(k: string): UpsamplingMode {
  if (k === "Off" || k === "Integer2x" || k === "Integer4x") return k;
  const hz = Number(k.replace("Fixed_", ""));
  return { FixedRate: Number.isFinite(hz) ? hz : 192_000 };
}

export function AudioOutputDrawer() {
  const open = useUiStore((s) => s.activeDrawer === "output");
  const openDrawer = useUiStore((s) => s.openDrawer);
  const outputTab = useUiStore((s) => s.outputTab);
  const setOutputTab = useUiStore((s) => s.setOutputTab);
  const config = useAudioConfigStore((s) => s.config);
  const taskbarIslandConfig = useAudioConfigStore((s) => s.taskbarIslandConfig);
  const updateTaskbarIslandConfig = useAudioConfigStore(
    (s) => s.updateTaskbarIslandConfig,
  );
  const resetTaskbarIslandPosition = useAudioConfigStore(
    (s) => s.resetTaskbarIslandPosition,
  );
  const devices = useAudioConfigStore((s) => s.devices);
  const refreshDevices = useAudioConfigStore((s) => s.refreshDevices);
  const setOutputDevice = useAudioConfigStore((s) => s.setOutputDevice);
  const setOutputMode = useAudioConfigStore((s) => s.setOutputMode);
  const setBufferMs = useAudioConfigStore((s) => s.setBufferMs);
  const setDsdMode = useAudioConfigStore((s) => s.setDsdMode);
  const setDsdPcmConfig = useAudioConfigStore((s) => s.setDsdPcmConfig);
  const setPcmToDsd = useAudioConfigStore((s) => s.setPcmToDsd);
  const setUpsampling = useAudioConfigStore((s) => s.setUpsampling);
  const setDspBypass = useAudioConfigStore((s) => s.setDspBypass);
  const openAsioControlPanel = useAudioConfigStore((s) => s.openAsioControlPanel);
  const setMemoryPlay = useAudioConfigStore((s) => s.setMemoryPlay);
  const setVolumeMode = useAudioConfigStore((s) => s.setVolumeMode);

  if (!config) return null;

  const isAsio = config.output_mode === "Asio";
  const wasapiDevices = devices.filter((d) => d.backend === "Wasapi");
  const asioDevices = devices.filter((d) => d.backend === "Asio");
  const shownDevices = isAsio ? asioDevices : wasapiDevices;
  const activeDeviceId = isAsio ? config.asio_device_id : config.device_id;

  const selectedDevice =
    shownDevices.find((d) => d.id === activeDeviceId) ??
    shownDevices.find((d) => d.isDefault) ??
    shownDevices[0] ??
    null;

  return (
    <Drawer.Root
      open={open}
      onOpenChange={(next) => openDrawer(next ? "output" : null)}
    >
      <Drawer.Portal>
        <Drawer.Overlay className="fixed inset-0 z-[55] bg-black/60 backdrop-blur-[2px]" />
        <Drawer.Content className="fixed inset-x-0 bottom-0 z-[60] mx-auto max-w-[780px] rounded-t-2xl border border-b-0 border-white/[0.1] bg-[#111317] text-[#F3F4F6] shadow-2xl outline-none">
          <div className="mx-auto mt-3 h-1 w-10 rounded-full bg-white/[0.18]" />

          <div className="flex items-center justify-between px-6 pt-4 pb-2">
            <div className="flex items-center gap-2.5">
              <SlidersHorizontal className="h-4 w-4 text-[#818CF8]" strokeWidth={1.5} />
              <Drawer.Title className="text-[15px] font-semibold">
                Audio Output & Upscaling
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

          <div className="px-6 pb-7">
            <Tabs
              value={outputTab}
              onValueChange={(v) => setOutputTab(v as OutputDrawerTab)}
            >
              <TabsList className="mb-3">
                <TabsTrigger value="output">Output & Memory</TabsTrigger>
                <TabsTrigger value="upscaling">Upscaling & DSD</TabsTrigger>
                <TabsTrigger value="island">Tray & Island</TabsTrigger>
              </TabsList>

              <TabsContent value="output" className="max-h-[60vh] overflow-y-auto space-y-4 px-1 -mx-1">
                {/* Output Mode Selector */}
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                  <div className="space-y-1.5">
                    <label className="text-xs font-medium uppercase tracking-[0.06em] text-[#8A8F98]">
                      Output Backend
                    </label>
                    <Select
                      value={config.output_mode}
                      onValueChange={(v) => {
                        const next = v as OutputMode;
                        void setOutputMode(next).then(() => {
                          const label =
                            next === "Asio"
                              ? "ASIO Direct (Beta)"
                              : next === "WasapiExclusive"
                                ? "WASAPI Exclusive"
                                : "WASAPI Shared";
                          toast.success(`Vesper · Switched to ${label}`);
                        });
                      }}
                    >
                      <SelectTrigger>
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        <SelectItem value="WasapiExclusive">
                          WASAPI Exclusive (Event-Driven)
                        </SelectItem>
                        <SelectItem value="Asio">
                          ASIO Direct (Beta · Native DSD512 / 768 kHz)
                        </SelectItem>
                        <SelectItem value="WasapiShared">
                          WASAPI Shared (System Mixer)
                        </SelectItem>
                      </SelectContent>
                    </Select>
                  </div>

                  <div className="flex items-center justify-between rounded-xl border border-white/[0.07] bg-[#0A0B0D] px-4 py-2.5">
                    <div>
                      <div className="flex items-center gap-1.5 text-[13px] font-medium text-[#F3F4F6]">
                        <ShieldCheck className="h-3.5 w-3.5 text-[#34D399]" strokeWidth={1.5} />
                        <span>Bit-Perfect Bypass</span>
                      </div>
                      <div className="text-[11px] text-[#8A8F98]">
                        Hard-bypass EQ, Headroom & Resampler
                      </div>
                    </div>
                    <Switch
                      checked={config.dsp.hard_bypass}
                      onCheckedChange={(checked) => void setDspBypass(checked)}
                    />
                  </div>
                </div>

                {/* Output Device */}
                <div className="space-y-2">
                  <div className="flex items-center justify-between">
                    <label className="inline-flex items-center gap-1.5 text-xs font-medium uppercase tracking-[0.06em] text-[#8A8F98]">
                      <span>{isAsio ? "ASIO Driver" : "Output Device (DAC / Endpoint)"}</span>
                      {isAsio && <Badge variant="default">Beta</Badge>}
                    </label>
                    <div className="flex items-center gap-2">
                      {isAsio && (
                        <button
                          type="button"
                          onClick={() => {
                            void openAsioControlPanel(activeDeviceId).catch((e) =>
                              toast.error(String(e)),
                            );
                          }}
                          className="inline-flex items-center gap-1 text-[11px] text-[#818CF8] hover:text-[#A5B4FC]"
                        >
                          <span>ASIO Control Panel</span>
                        </button>
                      )}
                      <button
                        type="button"
                        onClick={() => void refreshDevices()}
                        className="inline-flex items-center gap-1 text-[11px] text-[#8A8F98] hover:text-[#F3F4F6]"
                      >
                        <RefreshCw className="h-3 w-3" strokeWidth={1.5} />
                        <span>Refresh</span>
                      </button>
                    </div>
                  </div>
                  <Select
                    value={activeDeviceId ?? "__default__"}
                    onValueChange={(val) => {
                      const id = val === "__default__" ? null : val;
                      void setOutputDevice(id).then(() =>
                        toast.success("Output device switched"),
                      );
                    }}
                  >
                    <SelectTrigger>
                      <SelectValue
                        placeholder={
                          isAsio ? "No ASIO drivers detected" : "System Default Device"
                        }
                      />
                    </SelectTrigger>
                    <SelectContent>
                      {!isAsio && (
                        <SelectItem value="__default__">System Default Device</SelectItem>
                      )}
                      {shownDevices.map((d) => (
                        <SelectItem key={d.id} value={d.id}>
                          {d.name}
                          {d.supportedExclusiveRates.length > 0
                            ? ` · max ${(Math.max(...d.supportedExclusiveRates) / 1000).toFixed(d.supportedExclusiveRates.some((r) => r % 1000 !== 0) ? 1 : 0)} kHz`
                            : ""}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                  {selectedDevice && selectedDevice.supportedExclusiveRates.length > 0 && (
                    <div className="flex flex-wrap gap-1 pt-0.5">
                      {selectedDevice.supportedExclusiveRates.map((rate) => (
                        <Badge key={rate} variant="default">
                          {rate % 1000 === 0 ? `${rate / 1000}` : (rate / 1000).toFixed(1)} kHz
                        </Badge>
                      ))}
                    </div>
                  )}
                  {isAsio && (
                    <p className="text-[11px] text-[#8A8F98]">
                      ASIO Direct is in Beta — prefer WASAPI Exclusive unless verified with your DAC driver.
                    </p>
                  )}
                  {isAsio && asioDevices.length === 0 && (
                    <p className="text-[11px] text-[#FBBF24]">
                      No registered ASIO drivers found under HKLM\SOFTWARE\ASIO. Install your DAC vendor driver to enable Native DSD512.
                    </p>
                  )}
                </div>

                <Separator />

                {/* Buffer Size & Exclusive Volume Mode */}
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-5">
                  <div className="space-y-2.5">
                    <div className="flex items-center justify-between">
                      <label className="text-xs font-medium text-[#8A8F98]">
                        Hardware Buffer Size
                      </label>
                      <span className="text-xs tabular-mono text-[#F3F4F6]">
                        {config.buffer_ms} ms
                      </span>
                    </div>
                    <Slider
                      min={10}
                      max={100}
                      step={5}
                      value={[config.buffer_ms]}
                      onValueCommit={(v) => {
                        if (typeof v[0] === "number") void setBufferMs(v[0]);
                      }}
                    />
                  </div>

                  <div className="space-y-2">
                    <label className="text-xs font-medium text-[#8A8F98]">
                      Exclusive / ASIO Volume Control
                    </label>
                    <Select
                      value={config.volume_mode}
                      onValueChange={(v) =>
                        void setVolumeMode(v as VolumeMode).then(() =>
                          toast.success("Volume mode updated"),
                        )
                      }
                    >
                      <SelectTrigger>
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        <SelectItem value="FixedFullScale">
                          Fixed 0 dB (Bit-Perfect)
                        </SelectItem>
                        <SelectItem value="HardwareEndpoint">
                          Device Hardware Volume (DAC circuit-dependent)
                        </SelectItem>
                        <SelectItem value="Software64BitDithered">
                          64-bit Float Dithered (Enhanced &lt; 0 dB)
                        </SelectItem>
                      </SelectContent>
                    </Select>
                  </div>
                </div>

                <Separator />

                {/* Memory Play (RAM Preloading) */}
                <div className="flex flex-wrap items-center justify-between gap-4 rounded-xl border border-white/[0.07] bg-[#0A0B0D] px-4 py-3">
                  <div className="flex items-start gap-3">
                    <Cpu className="mt-0.5 h-4 w-4 text-[#818CF8]" strokeWidth={1.5} />
                    <div>
                      <div className="text-[13px] font-medium text-[#F3F4F6]">
                        Memory Play (RAM Preloading)
                      </div>
                      <div className="text-[11px] text-[#8A8F98]">
                        Decode full tracks + gapless next track into RAM for zero disk I/O jitter
                      </div>
                    </div>
                  </div>
                  <div className="flex items-center gap-3">
                    <Select
                      disabled={!config.memory_play.enabled}
                      value={String(config.memory_play.max_budget_mb)}
                      onValueChange={(v) =>
                        void setMemoryPlay({
                          enabled: config.memory_play.enabled,
                          max_budget_mb: Number(v),
                        })
                      }
                    >
                      <SelectTrigger className="h-8 w-[108px] text-xs">
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        <SelectItem value="512">512 MB</SelectItem>
                        <SelectItem value="1024">1 GB</SelectItem>
                        <SelectItem value="2048">2 GB</SelectItem>
                      </SelectContent>
                    </Select>
                    <Switch
                      checked={config.memory_play.enabled}
                      onCheckedChange={(enabled) =>
                        void setMemoryPlay({
                          enabled,
                          max_budget_mb: config.memory_play.max_budget_mb,
                        }).then(() =>
                          toast.success(
                            enabled
                              ? `Memory Play enabled (${config.memory_play.max_budget_mb} MB limit)`
                              : "Memory Play disabled",
                          ),
                        )
                      }
                    />
                  </div>
                </div>
              </TabsContent>

              <TabsContent value="upscaling" className="max-h-[60vh] overflow-y-auto space-y-4 px-1 -mx-1">
                <div className="space-y-3">
                  <div className="space-y-1.5">
                    <label className="text-xs font-medium text-[#8A8F98]">
                      DSD Transport (.dsf / .dff / .wv / .iso)
                    </label>
                    <Select
                      value={config.dsd_mode}
                      onValueChange={(v) => void setDsdMode(v as DsdMode)}
                    >
                      <SelectTrigger>
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        <SelectItem value="DoP">DoP v1.1 (DSD over PCM)</SelectItem>
                        <SelectItem value="NativeDsd">
                          Native DSD Direct (ASIO Beta · DSD64–512)
                        </SelectItem>
                        <SelectItem value="Pcm">
                          Multi-Stage FIR DSD-to-PCM
                        </SelectItem>
                      </SelectContent>
                    </Select>
                  </div>

                  {config.dsd_mode === "Pcm" && (
                    <div className="grid grid-cols-3 gap-3 rounded-xl border border-white/[0.07] bg-[#0A0B0D] p-3">
                      <div className="space-y-1">
                        <label className="text-[11px] text-[#8A8F98]">PCM Target</label>
                        <Select
                          value={String(config.dsp.dsd_pcm.target_rate_hz)}
                          onValueChange={(v) =>
                            void setDsdPcmConfig({
                              ...config.dsp.dsd_pcm,
                              target_rate_hz: Number(v),
                            })
                          }
                        >
                          <SelectTrigger className="h-8 text-xs">
                            <SelectValue />
                          </SelectTrigger>
                          <SelectContent>
                            <SelectItem value="88200">88.2 kHz</SelectItem>
                            <SelectItem value="176400">176.4 kHz</SelectItem>
                            <SelectItem value="352800">352.8 kHz</SelectItem>
                          </SelectContent>
                        </Select>
                      </div>
                      <div className="space-y-1">
                        <label className="text-[11px] text-[#8A8F98]">Low-Pass</label>
                        <Select
                          value={String(config.dsp.dsd_pcm.lowpass_hz)}
                          onValueChange={(v) =>
                            void setDsdPcmConfig({
                              ...config.dsp.dsd_pcm,
                              lowpass_hz: Number(v),
                            })
                          }
                        >
                          <SelectTrigger className="h-8 text-xs">
                            <SelectValue />
                          </SelectTrigger>
                          <SelectContent>
                            <SelectItem value="24000">24 kHz</SelectItem>
                            <SelectItem value="30000">30 kHz</SelectItem>
                            <SelectItem value="50000">50 kHz</SelectItem>
                          </SelectContent>
                        </Select>
                      </div>
                      <div className="space-y-1">
                        <label className="text-[11px] text-[#8A8F98]">Gain Comp</label>
                        <Select
                          value={String(config.dsp.dsd_pcm.gain_db)}
                          onValueChange={(v) =>
                            void setDsdPcmConfig({
                              ...config.dsp.dsd_pcm,
                              gain_db: Number(v),
                            })
                          }
                        >
                          <SelectTrigger className="h-8 text-xs">
                            <SelectValue />
                          </SelectTrigger>
                          <SelectContent>
                            <SelectItem value="0">+0 dB</SelectItem>
                            <SelectItem value="6">+6 dB</SelectItem>
                          </SelectContent>
                        </Select>
                      </div>
                    </div>
                  )}

                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-3 rounded-xl border border-white/[0.07] bg-[#0A0B0D] p-3">
                    <div className="space-y-1">
                      <label className="text-[11px] text-[#8A8F98]">
                        PCM → DSD Sigma-Delta Modulator
                      </label>
                      <Select
                        disabled={config.dsp.hard_bypass}
                        value={config.dsp.pcm_to_dsd.rate}
                        onValueChange={(v) =>
                          void setPcmToDsd({
                            ...config.dsp.pcm_to_dsd,
                            rate: v as PcmToDsdRate,
                          })
                        }
                      >
                        <SelectTrigger className="h-8 text-xs">
                          <SelectValue />
                        </SelectTrigger>
                        <SelectContent>
                          <SelectItem value="Off">Off (PCM Output)</SelectItem>
                          <SelectItem value="Dsd64">DSD64 (2.82 MHz)</SelectItem>
                          <SelectItem value="Dsd128">DSD128 (5.64 MHz)</SelectItem>
                          <SelectItem value="Dsd256">DSD256 (11.29 MHz)</SelectItem>
                        </SelectContent>
                      </Select>
                    </div>
                    <div className="space-y-1">
                      <label className="text-[11px] text-[#8A8F98]">
                        Modulator Order
                      </label>
                      <Select
                        disabled={config.dsp.hard_bypass || config.dsp.pcm_to_dsd.rate === "Off"}
                        value={config.dsp.pcm_to_dsd.order}
                        onValueChange={(v) =>
                          void setPcmToDsd({
                            ...config.dsp.pcm_to_dsd,
                            order: v as PcmToDsdOrder,
                          })
                        }
                      >
                        <SelectTrigger className="h-8 text-xs">
                          <SelectValue />
                        </SelectTrigger>
                        <SelectContent>
                          <SelectItem value="Order5">5th-Order CRFB (Light CPU)</SelectItem>
                          <SelectItem value="Order7">7th-Order CRFB (Audiophile)</SelectItem>
                        </SelectContent>
                      </Select>
                    </div>
                  </div>
                </div>

                <Separator />

                <div className="flex items-center justify-between">
                  <div className="text-xs font-medium uppercase tracking-[0.06em] text-[#8A8F98]">
                    Rubato FFT Windowed-Sinc Upscaling Engine
                  </div>
                  {config.dsp.hard_bypass && (
                    <Badge variant="bitperfect">Bypassed</Badge>
                  )}
                </div>

                <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                  <div className="space-y-1.5">
                    <label className="text-xs text-[#8A8F98]">Target Rate Policy</label>
                    <Select
                      disabled={config.dsp.hard_bypass}
                      value={upsamplingToKey(config.dsp.upsampling)}
                      onValueChange={(k) =>
                        void setUpsampling(
                          keyToUpsampling(k),
                          config.dsp.filter_phase,
                          config.dsp.filter_roll_off,
                          config.dsp.dither,
                        )
                      }
                    >
                      <SelectTrigger>
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        <SelectItem value="Off">Off (Native Bit-Perfect)</SelectItem>
                        <SelectItem value="Integer2x">Integer 2× (44.1→88.2 / 48→96)</SelectItem>
                        <SelectItem value="Integer4x">Integer 4× (44.1→176.4 / 48→192)</SelectItem>
                        <SelectItem value="Fixed_96000">Fixed 96 kHz</SelectItem>
                        <SelectItem value="Fixed_192000">Fixed 192 kHz</SelectItem>
                        <SelectItem value="Fixed_384000">Fixed 384 kHz</SelectItem>
                        <SelectItem value="Fixed_705600">Fixed 705.6 kHz</SelectItem>
                        <SelectItem value="Fixed_768000">Fixed 768 kHz</SelectItem>
                      </SelectContent>
                    </Select>
                  </div>

                  <div className="space-y-1.5">
                    <label className="text-xs text-[#8A8F98]">Filter Phase</label>
                    <Select
                      disabled={config.dsp.hard_bypass}
                      value={config.dsp.filter_phase}
                      onValueChange={(v) =>
                        void setUpsampling(
                          config.dsp.upsampling,
                          v as FilterPhase,
                          config.dsp.filter_roll_off,
                          config.dsp.dither,
                        )
                      }
                    >
                      <SelectTrigger>
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        <SelectItem value="LinearPhase">Linear Phase</SelectItem>
                        <SelectItem value="MinimumPhase">Minimum Phase</SelectItem>
                      </SelectContent>
                    </Select>
                  </div>

                  <div className="space-y-1.5">
                    <label className="text-xs text-[#8A8F98]">Roll-off Slope</label>
                    <Select
                      disabled={config.dsp.hard_bypass}
                      value={config.dsp.filter_roll_off}
                      onValueChange={(v) =>
                        void setUpsampling(
                          config.dsp.upsampling,
                          config.dsp.filter_phase,
                          v as FilterRollOff,
                          config.dsp.dither,
                        )
                      }
                    >
                      <SelectTrigger>
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        <SelectItem value="Steep">Steep (Blackman-Harris)</SelectItem>
                        <SelectItem value="Gentle">Gentle (Hann)</SelectItem>
                      </SelectContent>
                    </Select>
                  </div>

                  <div className="space-y-1.5">
                    <label className="text-xs text-[#8A8F98]">Quantization Dither</label>
                    <Select
                      disabled={config.dsp.hard_bypass}
                      value={config.dsp.dither}
                      onValueChange={(v) =>
                        void setUpsampling(
                          config.dsp.upsampling,
                          config.dsp.filter_phase,
                          config.dsp.filter_roll_off,
                          v as DitherMode,
                        )
                      }
                    >
                      <SelectTrigger>
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        <SelectItem value="Tpdf">TPDF Dither (±1 LSB)</SelectItem>
                        <SelectItem value="Off">Off (Truncate)</SelectItem>
                      </SelectContent>
                    </Select>
                  </div>
                </div>
              </TabsContent>

              <TabsContent
                value="island"
                className="max-h-[60vh] overflow-y-auto space-y-4 px-1 -mx-1"
              >
                {!taskbarIslandConfig ? (
                  <div className="py-12 text-center text-xs text-[#5B6069]">
                    Loading Tray & Taskbar Island settings...
                  </div>
                ) : (
                  <IslandSettingsContent
                    cfg={taskbarIslandConfig}
                    onPatch={(partial) =>
                      void updateTaskbarIslandConfig({
                        ...taskbarIslandConfig,
                        ...partial,
                      })
                    }
                    onResetPos={() => {
                      void resetTaskbarIslandPosition().then(() =>
                        toast.success("Taskbar Island position reset"),
                      );
                    }}
                  />
                )}
              </TabsContent>
            </Tabs>
          </div>
        </Drawer.Content>
      </Drawer.Portal>
    </Drawer.Root>
  );
}

function IslandSettingsContent({
  cfg,
  onPatch,
  onResetPos,
}: {
  cfg: TaskbarIslandConfig;
  onPatch: (partial: Partial<TaskbarIslandConfig>) => void;
  onResetPos: () => void;
}) {
  const [draftWidth, setDraftWidth] = useState<number | null>(null);
  const displayedWidth = draftWidth ?? cfg.widthPx;

  return (
    <div className="space-y-4">
      <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
        <div className="space-y-1.5">
          <label className="text-xs font-medium uppercase tracking-[0.06em] text-[#8A8F98]">
            Close Button (X) Behavior
          </label>
          <Select
            value={cfg.closeBehavior}
            onValueChange={(v) => onPatch({ closeBehavior: v as CloseBehavior })}
          >
            <SelectTrigger>
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="whenPlaying">
                Hide to Tray When Playing
              </SelectItem>
              <SelectItem value="always">Always Hide to Tray</SelectItem>
              <SelectItem value="exit">Exit Vesper Immediately</SelectItem>
            </SelectContent>
          </Select>
        </div>

        <div className="space-y-1.5">
          <label className="text-xs font-medium uppercase tracking-[0.06em] text-[#8A8F98]">
            Taskbar Island Visibility
          </label>
          <Select
            value={cfg.visibilityMode}
            onValueChange={(v) =>
              onPatch({ visibilityMode: v as IslandVisibilityMode })
            }
          >
            <SelectTrigger>
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="whenMinimizedToTray">
                When Minimized to Tray
              </SelectItem>
              <SelectItem value="always">Always Visible</SelectItem>
              <SelectItem value="off">Off (Tray Icon Only)</SelectItem>
            </SelectContent>
          </Select>
        </div>
      </div>

      <div className="space-y-1.5">
        <label className="text-xs font-medium uppercase tracking-[0.06em] text-[#8A8F98]">
          Compact Pill Display Mode
        </label>
        <Select
          value={cfg.displayMode}
          onValueChange={(v) => onPatch({ displayMode: v as IslandDisplayMode })}
        >
          <SelectTrigger>
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="syncedLyrics">
              Synced Lyrics (auto-fallback to Track Info)
            </SelectItem>
            <SelectItem value="trackInfo">Track Title & Artist</SelectItem>
          </SelectContent>
        </Select>
      </div>

      <Separator />

      <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
        <div className="flex items-center justify-between rounded-xl border border-white/[0.07] bg-[#0A0B0D] px-4 py-3">
          <div>
            <div className="text-[13px] font-medium text-[#F3F4F6]">
              Hover Expand
            </div>
            <div className="text-[11px] text-[#8A8F98]">
              Expand upward for seekbar, badge & quick toggles
            </div>
          </div>
          <Switch
            checked={cfg.hoverExpandEnabled}
            onCheckedChange={(checked) =>
              onPatch({ hoverExpandEnabled: checked })
            }
          />
        </div>

        <div className="flex items-center justify-between rounded-xl border border-white/[0.07] bg-[#0A0B0D] px-4 py-3">
          <div>
            <div className="text-[13px] font-medium text-[#F3F4F6]">
              Mini FFT Bars
            </div>
            <div className="text-[11px] text-[#8A8F98]">
              Compact spectrum bars while playing
            </div>
          </div>
          <Switch
            checked={cfg.showMiniFft}
            onCheckedChange={(checked) => onPatch({ showMiniFft: checked })}
          />
        </div>
      </div>

      <div className="space-y-2.5 rounded-xl border border-white/[0.07] bg-[#0A0B0D] px-4 py-3">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2">
            <Monitor className="h-3.5 w-3.5 text-[#818CF8]" strokeWidth={1.5} />
            <label className="text-[12.5px] font-medium text-[#F3F4F6]">
              Pill Width
            </label>
          </div>
          <span className="text-xs tabular-mono text-[#8A8F98]">
            {displayedWidth} px
          </span>
        </div>
        <Slider
          min={280}
          max={560}
          step={10}
          value={[displayedWidth]}
          onValueChange={(v) => {
            if (typeof v[0] === "number") setDraftWidth(v[0]);
          }}
          onValueCommit={(v) => {
            if (typeof v[0] === "number") {
              const next = v[0];
              setDraftWidth(null);
              onPatch({ widthPx: next });
            }
          }}
          rangeClassName="bg-[#818CF8]"
        />
      </div>

      <div className="flex items-center justify-between rounded-xl border border-white/[0.07] bg-[#0A0B0D] px-4 py-3">
        <div>
          <div className="text-[13px] font-medium text-[#F3F4F6]">
            Horizontal Position
          </div>
          <div className="text-[11px] tabular-mono text-[#8A8F98]">
            {cfg.offsetXPx === null
              ? "Auto (left taskbar area)"
              : `${cfg.offsetXPx} px from left edge`}
          </div>
        </div>
        <Button variant="secondary" size="sm" onClick={onResetPos}>
          <RotateCcw className="h-3.5 w-3.5 text-[#818CF8]" strokeWidth={1.5} />
          <span>Reset Position</span>
        </Button>
      </div>
    </div>
  );
}
