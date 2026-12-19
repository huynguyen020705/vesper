import { Drawer } from "vaul";
import { RefreshCw, ShieldCheck, SlidersHorizontal, X } from "lucide-react";
import { toast } from "sonner";
import type {
  DitherMode,
  DsdMode,
  FilterPhase,
  FilterRollOff,
  UpsamplingMode,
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
  const config = useAudioConfigStore((s) => s.config);
  const devices = useAudioConfigStore((s) => s.devices);
  const refreshDevices = useAudioConfigStore((s) => s.refreshDevices);
  const setOutputDevice = useAudioConfigStore((s) => s.setOutputDevice);
  const setOutputMode = useAudioConfigStore((s) => s.setOutputMode);
  const setBufferMs = useAudioConfigStore((s) => s.setBufferMs);
  const setDsdMode = useAudioConfigStore((s) => s.setDsdMode);
  const setUpsampling = useAudioConfigStore((s) => s.setUpsampling);
  const setDspBypass = useAudioConfigStore((s) => s.setDspBypass);

  if (!config) return null;

  const isExclusive = config.output_mode === "WasapiExclusive";
  const selectedDevice =
    devices.find((d) => d.id === config.device_id) ??
    devices.find((d) => d.isDefault) ??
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

          <div className="flex items-center justify-between px-6 pt-4 pb-3">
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

          <div className="max-h-[70vh] overflow-y-auto px-6 pb-7 space-y-5">
            {/* Output Device */}
            <div className="space-y-2">
              <div className="flex items-center justify-between">
                <label className="text-xs font-medium uppercase tracking-[0.06em] text-[#8A8F98]">
                  Output Device (DAC / Endpoint)
                </label>
                <button
                  type="button"
                  onClick={() => void refreshDevices()}
                  className="inline-flex items-center gap-1 text-[11px] text-[#8A8F98] hover:text-[#F3F4F6]"
                >
                  <RefreshCw className="h-3 w-3" strokeWidth={1.5} />
                  <span>Refresh</span>
                </button>
              </div>
              <Select
                value={config.device_id ?? "__default__"}
                onValueChange={(val) => {
                  const id = val === "__default__" ? null : val;
                  void setOutputDevice(id).then(() =>
                    toast.success("Output device switched"),
                  );
                }}
              >
                <SelectTrigger>
                  <SelectValue placeholder="System Default Device" />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="__default__">System Default Device</SelectItem>
                  {devices.map((d) => (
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
            </div>

            <Separator />

            {/* Exclusive Mode + Hard Bit-Perfect Bypass */}
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
              <div className="flex items-center justify-between rounded-xl border border-white/[0.07] bg-[#0A0B0D] px-4 py-3">
                <div>
                  <div className="text-[13px] font-medium text-[#F3F4F6]">
                    WASAPI Exclusive
                  </div>
                  <div className="text-[11px] text-[#8A8F98]">
                    Event-driven · bypasses Windows mixer
                  </div>
                </div>
                <Switch
                  checked={isExclusive}
                  onCheckedChange={(checked) => {
                    const next = checked ? "WasapiExclusive" : "WasapiShared";
                    void setOutputMode(next).then(() =>
                      toast.success(
                        checked
                          ? "Vesper · WASAPI Exclusive active"
                          : "Vesper · WASAPI Shared fallback",
                      ),
                    );
                  }}
                />
              </div>

              <div className="flex items-center justify-between rounded-xl border border-white/[0.07] bg-[#0A0B0D] px-4 py-3">
                <div>
                  <div className="flex items-center gap-1.5 text-[13px] font-medium text-[#F3F4F6]">
                    <ShieldCheck className="h-3.5 w-3.5 text-[#34D399]" strokeWidth={1.5} />
                    <span>Bit-Perfect Bypass</span>
                  </div>
                  <div className="text-[11px] text-[#8A8F98]">
                    Hard-bypass EQ, ReplayGain & Resampler
                  </div>
                </div>
                <Switch
                  checked={config.dsp.hard_bypass}
                  onCheckedChange={(checked) => void setDspBypass(checked)}
                />
              </div>
            </div>

            {/* Buffer Size & DSD Mode */}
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
                  DSD Transport (.dsf / .dff)
                </label>
                <Select
                  value={config.dsd_mode}
                  onValueChange={(v) => void setDsdMode(v as DsdMode)}
                >
                  <SelectTrigger>
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value="DoP">DoP v1.1 (Native DSD over PCM)</SelectItem>
                    <SelectItem value="Pcm">FIR DSD-to-PCM (88.2 / 176.4 kHz)</SelectItem>
                  </SelectContent>
                </Select>
              </div>
            </div>

            <Separator />

            {/* Upscaling Engine */}
            <div className="space-y-4">
              <div className="flex items-center justify-between">
                <div className="text-xs font-medium uppercase tracking-[0.06em] text-[#8A8F98]">
                  Rubato Windowed-Sinc Upscaling Engine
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
                      <SelectItem value="Steep">Steep (256-tap Blackman-Harris)</SelectItem>
                      <SelectItem value="Gentle">Gentle (64-tap Hann)</SelectItem>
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
            </div>
          </div>
        </Drawer.Content>
      </Drawer.Portal>
    </Drawer.Root>
  );
}
