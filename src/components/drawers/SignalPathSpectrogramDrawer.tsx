import { useEffect, useState } from "react";
import { Drawer } from "vaul";
import { Activity, ArrowDown, Loader2, X } from "lucide-react";
import { api } from "@/lib/tauri";
import type { SpectrogramData } from "@/lib/types";
import { cn } from "@/lib/utils";
import { useAudioConfigStore } from "@/stores/useAudioConfigStore";
import { usePlayerStore } from "@/stores/usePlayerStore";
import { useUiStore } from "@/stores/useUiStore";
import { SpectrogramCanvas } from "@/components/visualizer/SpectrogramCanvas";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";

export function SignalPathSpectrogramDrawer() {
  const open = useUiStore((s) => s.activeDrawer === "signal");
  const openDrawer = useUiStore((s) => s.openDrawer);
  const signalTab = useUiStore((s) => s.signalTab);
  const setSignalTab = useUiStore((s) => s.setSignalTab);
  const inspectTrackId = useUiStore((s) => s.inspectTrackId);
  const currentTrack = usePlayerStore((s) => s.currentTrack);
  const signalPath = useAudioConfigStore((s) => s.signalPath);
  const clipTelemetry = useAudioConfigStore((s) => s.clipTelemetry);
  const resetClipCounter = useAudioConfigStore((s) => s.resetClipCounter);

  const [specData, setSpecData] = useState<SpectrogramData | null>(null);
  const [loadingSpec, setLoadingSpec] = useState(false);
  const [specError, setSpecError] = useState<string | null>(null);

  const targetId = inspectTrackId ?? currentTrack?.id ?? null;
  const targetPath =
    currentTrack && currentTrack.id === targetId ? currentTrack.path : null;

  useEffect(() => {
    if (!open || signalTab !== "spectrogram" || targetId === null) return;
    let cancelled = false;
    setLoadingSpec(true);
    setSpecError(null);
    api
      .inspectSpectrogram(targetId, targetPath)
      .then((res) => {
        if (!cancelled) setSpecData(res);
      })
      .catch((err) => {
        if (!cancelled) setSpecError(String(err));
      })
      .finally(() => {
        if (!cancelled) setLoadingSpec(false);
      });
    return () => {
      cancelled = true;
    };
  }, [open, signalTab, targetId, targetPath]);

  const badgeVariant =
    signalPath?.classification === "BitPerfect"
      ? "bitperfect"
      : signalPath?.classification === "Enhanced"
        ? "enhanced"
        : "shared";

  return (
    <Drawer.Root
      open={open}
      onOpenChange={(next) => openDrawer(next ? "signal" : null)}
    >
      <Drawer.Portal>
        <Drawer.Overlay className="fixed inset-0 z-[55] bg-black/60 backdrop-blur-[2px]" />
        <Drawer.Content className="fixed inset-x-0 bottom-0 z-[60] mx-auto max-w-[780px] rounded-t-2xl border border-b-0 border-white/[0.1] bg-[#111317] text-[#F3F4F6] shadow-2xl outline-none">
          <div className="mx-auto mt-3 h-1 w-10 rounded-full bg-white/[0.18]" />

          <div className="flex items-center justify-between px-6 pt-4 pb-2">
            <div className="flex items-center gap-2.5">
              <Activity className="h-4 w-4 text-[#818CF8]" strokeWidth={1.5} />
              <Drawer.Title className="text-[15px] font-semibold">
                Signal Path & Spectrogram Inspector
              </Drawer.Title>
              {signalPath && (
                <Badge variant={badgeVariant}>
                  {signalPath.classification === "BitPerfect"
                    ? signalPath.classificationDetail
                      ? `Bit-Perfect (${signalPath.classificationDetail})`
                      : "Bit-Perfect"
                    : signalPath.classificationDetail
                      ? `${signalPath.classification} (${signalPath.classificationDetail})`
                      : signalPath.classification}
                </Badge>
              )}
            </div>
            <Button variant="ghost" size="icon-sm" onClick={() => openDrawer(null)}>
              <X className="h-4 w-4" strokeWidth={1.5} />
            </Button>
          </div>

          <div className="px-6 pb-7">
            <Tabs
              value={signalTab}
              onValueChange={(v) => setSignalTab(v as "path" | "spectrogram")}
            >
              <TabsList>
                <TabsTrigger value="path">Signal Path</TabsTrigger>
                <TabsTrigger value="spectrogram">Inspect Spectrogram</TabsTrigger>
              </TabsList>

              <TabsContent value="path" className="max-h-[58vh] overflow-y-auto px-1 -mx-1">
                {/* Real-time Peak & Clip Telemetry Strip */}
                <div className="mb-2.5 flex items-center justify-between rounded-xl border border-white/[0.07] bg-[#0A0B0D] px-4 py-2 text-xs">
                  <div className="flex items-center gap-4">
                    <span className="text-[#8A8F98]">
                      Peak:{" "}
                      <span
                        className={cn(
                          "tabular-mono font-medium",
                          clipTelemetry.peakDbfs > 0
                            ? "text-[#F87171]"
                            : "text-[#F3F4F6]",
                        )}
                      >
                        {clipTelemetry.peakDbfs <= -119
                          ? "-∞"
                          : `${clipTelemetry.peakDbfs >= 0 ? "+" : ""}${clipTelemetry.peakDbfs.toFixed(1)}`}{" "}
                        dBFS
                      </span>
                    </span>
                    <span className="text-[#8A8F98]">
                      Clips:{" "}
                      <span
                        className={cn(
                          "tabular-mono font-medium",
                          clipTelemetry.clipCount > 0
                            ? "text-[#F87171]"
                            : "text-[#34D399]",
                        )}
                      >
                        {clipTelemetry.clipCount}
                      </span>
                    </span>
                  </div>
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={() => void resetClipCounter()}
                    className="h-6 px-2 text-[11px]"
                  >
                    Reset Clip
                  </Button>
                </div>

                {signalPath?.classificationDetail === "DAC Hardware Vol" && (
                  <div className="mb-2 rounded-xl border border-[#34D399]/20 bg-[#34D399]/[0.06] px-4 py-2 text-[11px] text-[#A7F3D0]">
                    Hardware Endpoint Volume forwards gain to the DAC/endpoint — bit-exact preservation depends on your DAC&apos;s volume circuit.
                  </div>
                )}

                {!signalPath ? (
                  <div className="py-12 text-center text-[13px] text-[#8A8F98]">
                    Start playing a track to inspect the live native Rust signal path.
                  </div>
                ) : (
                  <div className="space-y-1.5 pt-2">
                    {signalPath.nodes.map((node, i) => {
                      const dot =
                        node.status === "bitperfect"
                          ? "bg-[#34D399]"
                          : node.status === "enhanced"
                            ? "bg-[#60A5FA]"
                            : node.status === "shared"
                              ? "bg-[#FBBF24]"
                              : "bg-[#5B6069]";
                      return (
                        <div key={`${node.stage}-${i}`}>
                          <div className="flex items-center justify-between rounded-xl border border-white/[0.07] bg-[#0A0B0D] px-4 py-2.5">
                            <div className="flex items-center gap-3">
                              <span className={cn("h-2 w-2 rounded-full", dot)} />
                              <div>
                                <div className="flex items-center gap-2">
                                  <span className="text-[10.5px] uppercase tracking-[0.06em] text-[#5B6069]">
                                    {node.stage}
                                  </span>
                                  <span className="text-[13px] font-medium text-[#F3F4F6]">
                                    {node.label}
                                  </span>
                                </div>
                                <div className="text-[11.5px] tabular-mono text-[#8A8F98]">
                                  {node.detail}
                                </div>
                              </div>
                            </div>
                          </div>
                          {i < signalPath.nodes.length - 1 && (
                            <div className="flex justify-center py-0.5 text-[#3A3E47]">
                              <ArrowDown className="h-3 w-3" strokeWidth={1.5} />
                            </div>
                          )}
                        </div>
                      );
                    })}
                  </div>
                )}
              </TabsContent>

              <TabsContent value="spectrogram">
                {loadingSpec ? (
                  <div className="flex h-[240px] flex-col items-center justify-center gap-2 text-[#8A8F98]">
                    <Loader2 className="h-5 w-5 animate-spin text-[#818CF8]" strokeWidth={1.5} />
                    <span className="text-xs">Analyzing full-track frequency spectrum...</span>
                  </div>
                ) : specError ? (
                  <div className="py-12 text-center text-xs text-[#F87171]">
                    {specError}
                  </div>
                ) : specData ? (
                  <SpectrogramCanvas data={specData} />
                ) : (
                  <div className="py-12 text-center text-[13px] text-[#8A8F98]">
                    Play a track or right-click any track → &ldquo;Inspect Spectrogram&rdquo;.
                  </div>
                )}
              </TabsContent>
            </Tabs>
          </div>
        </Drawer.Content>
      </Drawer.Portal>
    </Drawer.Root>
  );
}
