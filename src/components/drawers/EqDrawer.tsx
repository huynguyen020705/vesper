import { open, save } from "@tauri-apps/plugin-dialog";
import { Drawer } from "vaul";
import { AudioLines, Download, RotateCcw, ShieldAlert, Upload, X } from "lucide-react";
import { toast } from "sonner";
import type { ReplayGainMode } from "@/lib/types";
import { useAudioConfigStore } from "@/stores/useAudioConfigStore";
import { useUiStore } from "@/stores/useUiStore";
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

export function EqDrawer() {
  const isOpen = useUiStore((s) => s.activeDrawer === "eq");
  const openDrawer = useUiStore((s) => s.openDrawer);

  const config = useAudioConfigStore((s) => s.config);
  const updateEq = useAudioConfigStore((s) => s.updateEq);
  const setReplayGainMode = useAudioConfigStore((s) => s.setReplayGainMode);
  const setDspBypass = useAudioConfigStore((s) => s.setDspBypass);
  const importAutoEq = useAudioConfigStore((s) => s.importAutoEq);
  const exportAutoEq = useAudioConfigStore((s) => s.exportAutoEq);

  if (!config) return null;
  const eq = config.dsp.eq;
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

  const handleBandGain = (index: number, gainDb: number) => {
    const bands = eq.bands.map((b, i) =>
      i === index ? { ...b, gain_db: gainDb } : b,
    );
    void updateEq({ ...eq, bands });
  };

  const handleResetEq = () => {
    const bands = eq.bands.map((b) => ({ ...b, gain_db: 0 }));
    void updateEq({ ...eq, preamp_db: 0, bands });
    toast.success("EQ reset to flat");
  };

  return (
    <Drawer.Root
      open={isOpen}
      onOpenChange={(next) => openDrawer(next ? "eq" : null)}
    >
      <Drawer.Portal>
        <Drawer.Overlay className="fixed inset-0 z-[55] bg-black/60 backdrop-blur-[2px]" />
        <Drawer.Content className="fixed inset-x-0 bottom-0 z-[60] mx-auto max-w-[840px] rounded-t-2xl border border-b-0 border-white/[0.1] bg-[#111317] text-[#F3F4F6] shadow-2xl outline-none">
          <div className="mx-auto mt-3 h-1 w-10 rounded-full bg-white/[0.18]" />

          <div className="flex items-center justify-between px-6 pt-4 pb-3">
            <div className="flex items-center gap-2.5">
              <AudioLines className="h-4 w-4 text-[#818CF8]" strokeWidth={1.5} />
              <Drawer.Title className="text-[15px] font-semibold">
                Parametric EQ & ReplayGain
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

          <div className="px-6 pb-7 space-y-4">
            {bypassed && (
              <div className="flex items-center justify-between rounded-xl border border-[#34D399]/30 bg-[#34D399]/[0.08] px-4 py-2.5">
                <div className="flex items-center gap-2 text-xs text-[#34D399]">
                  <ShieldAlert className="h-4 w-4 shrink-0" strokeWidth={1.5} />
                  <span>
                    Hard Bit-Perfect Bypass is active — EQ and ReplayGain are skipped.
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

            {/* Preamp + 10-Band Slider Console with dB gridlines */}
            <div className="relative flex items-end gap-4 overflow-x-auto rounded-xl border border-white/[0.07] bg-[#0A0B0D] px-5 py-6">
              {/* Preamp */}
              <div className="flex flex-col items-center gap-2 pr-4 border-r border-white/[0.08]">
                <span className="text-[10.5px] tabular-mono text-[#818CF8]">
                  {eq.preamp_db >= 0 ? "+" : ""}
                  {eq.preamp_db.toFixed(1)}
                </span>
                <div className="h-40">
                  <Slider
                    disabled={bypassed}
                    orientation="vertical"
                    min={-12}
                    max={6}
                    step={0.5}
                    value={[eq.preamp_db]}
                    onValueChange={(v) => {
                      if (typeof v[0] === "number") {
                        void updateEq({ ...eq, preamp_db: v[0] });
                      }
                    }}
                  />
                </div>
                <span className="text-[10px] font-medium uppercase tracking-[0.06em] text-[#8A8F98]">
                  Pre
                </span>
              </div>

              {/* Scale labels */}
              <div className="hidden sm:flex h-40 mb-6 flex-col justify-between text-[9.5px] tabular-mono text-[#5B6069] select-none pr-1">
                <span>+12</span>
                <span>0 dB</span>
                <span>-12</span>
              </div>

              {/* Bands */}
              <div className="flex flex-1 justify-between gap-2 min-w-[460px]">
                {eq.bands.map((band, idx) => (
                  <div key={idx} className="flex flex-col items-center gap-2">
                    <span className="text-[10.5px] tabular-mono text-[#F3F4F6]">
                      {band.gain_db >= 0 ? "+" : ""}
                      {band.gain_db.toFixed(1)}
                    </span>
                    <div className="h-40">
                      <Slider
                        disabled={bypassed}
                        orientation="vertical"
                        min={-12}
                        max={12}
                        step={0.5}
                        value={[band.gain_db]}
                        onValueChange={(v) => {
                          if (typeof v[0] === "number") {
                            handleBandGain(idx, v[0]);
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
          </div>
        </Drawer.Content>
      </Drawer.Portal>
    </Drawer.Root>
  );
}
