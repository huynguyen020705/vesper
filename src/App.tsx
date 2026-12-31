import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { BarChart3, DownloadCloud, UploadCloud } from "lucide-react";
import { Toaster, toast } from "sonner";
import vesperLogo from "@/assets/vesper-logo.png";
import { registerVesperShortcuts } from "@/lib/shortcuts";
import { api } from "@/lib/tauri";
import { runUpdateCheck } from "@/lib/updater";
import type {
  AnalysisProgress,
  ClipTelemetry,
  PlaybackState,
  QueueSnapshot,
  ScanProgress,
  SignalPath,
  TaskbarIslandConfig,
  TrackRecord,
} from "@/lib/types";
import { useAudioConfigStore } from "@/stores/useAudioConfigStore";
import { useLibraryStore } from "@/stores/useLibraryStore";
import { usePlayerStore } from "@/stores/usePlayerStore";
import { useProgressStore } from "@/stores/useProgressStore";
import { useUiStore } from "@/stores/useUiStore";
import { CommandPalette } from "@/components/command/CommandPalette";
import { AudioOutputDrawer } from "@/components/drawers/AudioOutputDrawer";
import { EqDrawer } from "@/components/drawers/EqDrawer";
import { LyricsQueueDrawer } from "@/components/drawers/LyricsQueueDrawer";
import { SignalPathSpectrogramDrawer } from "@/components/drawers/SignalPathSpectrogramDrawer";
import { AlbumTagEditorDrawer, TagEditorDrawer } from "@/components/drawers/TagEditorDrawer";
import { MainView } from "@/components/layout/MainView";
import { NowPlayingView } from "@/components/layout/NowPlayingView";
import { PlayerBar } from "@/components/layout/PlayerBar";
import { Sidebar } from "@/components/layout/Sidebar";
import { Button } from "@/components/ui/button";
import { TooltipProvider } from "@/components/ui/tooltip";

function AboutModal() {
  const open = useUiStore((s) => s.aboutOpen);
  const setOpen = useUiStore((s) => s.setAboutOpen);
  const analysisProgress = useLibraryStore((s) => s.analysisProgress);
  if (!open) return null;
  return (
    <div
      className="fixed inset-0 z-[100] flex items-center justify-center bg-black/65 backdrop-blur-[2px]"
      onClick={() => setOpen(false)}
    >
      <div
        onClick={(e) => e.stopPropagation()}
        className="w-full max-w-sm rounded-2xl border border-white/[0.1] bg-[#111317] p-6 text-center shadow-2xl"
      >
        <img
          src={vesperLogo}
          alt="Vesper"
          className="mx-auto h-16 w-16 rounded-2xl ring-1 ring-white/[0.1] shadow-xl"
        />
        <h2 className="mt-4 text-lg font-semibold tracking-[0.06em] text-[#F3F4F6]">
          Vesper
        </h2>
        <p className="mt-1 text-xs tabular-mono text-[#8A8F98]">
          v0.4.22 · com.vesper.audio
        </p>
        <p className="mt-3 text-[12.5px] leading-relaxed text-[#8A8F98]">
          100% local audiophile music player powered by native Rust Symphonia, WavPack,
          SACD ISO, multi-stage DSD, Partitioned FFT Convolution, BS2B Crossfeed,
          EBU R128/DR, and WASAPI / ASIO output.
        </p>

        <div className="mt-4 grid grid-cols-2 gap-2">
          <Button
            variant="secondary"
            size="sm"
            onClick={() => {
              if (analysisProgress?.running) {
                void api.cancelLoudnessScan();
                toast.info("Cancelled Loudness & DR scan");
              } else {
                void api.startLoudnessScan(false);
                toast.info("Started EBU R128 / DR background scan");
              }
            }}
          >
            <BarChart3 className="h-3.5 w-3.5 text-[#34D399]" strokeWidth={1.5} />
            <span>{analysisProgress?.running ? "Cancel DR" : "Scan DR / RG"}</span>
          </Button>
          <Button
            variant="secondary"
            size="sm"
            onClick={() => {
              void runUpdateCheck();
            }}
          >
            <DownloadCloud className="h-3.5 w-3.5 text-[#818CF8]" strokeWidth={1.5} />
            <span>Check Updates</span>
          </Button>
        </div>

        <Button
          variant="ghost"
          className="mt-3 w-full"
          onClick={() => setOpen(false)}
        >
          Close
        </Button>
      </div>
    </div>
  );
}

export function App() {
  const [draggingFiles, setDraggingFiles] = useState(false);

  useEffect(() => {
    void Promise.all([
      useAudioConfigStore.getState().hydrate(),
      useLibraryStore.getState().hydrate(),
      usePlayerStore.getState().hydrate(),
    ]);

    const unsubShortcuts = registerVesperShortcuts();
    const unlisteners: Array<() => void> = [];
    let cancelled = false;
    const register = (unsub: () => void) => {
      if (cancelled) {
        unsub();
      } else {
        unlisteners.push(unsub);
      }
    };

    const setupListeners = async () => {
      register(
        await listen<ClipTelemetry>("audio://clip-telemetry", (e) => {
          useAudioConfigStore.getState().setClipTelemetry(e.payload);
        }),
      );
      register(
        await getCurrentWebview().onDragDropEvent((event) => {
          if (event.payload.type === "over" || event.payload.type === "enter") {
            setDraggingFiles(true);
          } else if (event.payload.type === "leave") {
            setDraggingFiles(false);
          } else if (event.payload.type === "drop") {
            setDraggingFiles(false);
            const paths = event.payload.paths;
            if (paths.length > 0) {
              void api
                .openExternalPaths(paths)
                .then((count) => {
                  if (count > 0) {
                    toast.success(`Opened ${count} item(s)`);
                  } else {
                    toast.warning("No supported audio files or folders found");
                  }
                })
                .catch((err) => toast.error(String(err)));
            }
          }
        }),
      );
      register(
        await listen<PlaybackState>("player://state-changed", (e) => {
          usePlayerStore.getState().setPlaybackState(e.payload);
        }),
      );
      register(
        await listen<TrackRecord>("player://track-changed", (e) => {
          usePlayerStore.getState().setCurrentTrack(e.payload);
        }),
      );
      register(
        await listen<TrackRecord>("player://track-metadata-updated", (e) => {
          usePlayerStore.getState().updateCurrentTrackMetadata(e.payload);
        }),
      );
      register(
        await listen<QueueSnapshot>("player://queue-updated", (e) => {
          usePlayerStore.getState().applyQueueSnapshot(e.payload);
        }),
      );
      register(
        await listen<number>("player://progress", (e) => {
          useProgressStore.getState().setPositionMs(e.payload);
        }),
      );
      register(
        await listen<SignalPath>("audio://signal-path", (e) => {
          useAudioConfigStore.getState().setSignalPath(e.payload);
        }),
      );
      register(
        await listen<TaskbarIslandConfig>("ui://taskbar-island-config", (e) => {
          useAudioConfigStore.getState().setTaskbarIslandConfig(e.payload);
        }),
      );
      register(
        await listen<boolean>("ui://main-visibility", (e) => {
          useUiStore.getState().setMainVisible(e.payload);
        }),
      );
      register(
        await listen("ui://open-island-settings", () => {
          useUiStore.getState().openOutputTab("island");
        }),
      );
      register(
        await listen<{ deviceId: string; reason: string }>(
          "audio://device-lost",
          (e) => {
            toast.error(e.payload.reason || "DAC disconnected — playback paused");
            void useAudioConfigStore.getState().refreshDevices();
          },
        ),
      );
      register(
        await listen("audio://devices-changed", () => {
          void useAudioConfigStore.getState().refreshDevices();
        }),
      );
      register(
        await listen<{ level: string; message: string }>("audio://notice", (e) => {
          if (e.payload.level === "Warning") {
            toast.warning(e.payload.message);
          } else if (e.payload.level === "Error") {
            toast.error(e.payload.message);
          } else {
            toast.info(e.payload.message);
          }
        }),
      );
      register(
        await listen<string>("audio://error", (e) => {
          if (e.payload.includes("DST-compressed SACD")) {
            toast.error("DST-compressed SACD is not supported yet", {
              description:
                "Only uncompressed SACD ISO images are supported. Convert DST tracks to DSF/DFF or uncompressed ISO to play.",
            });
          } else {
            toast.error(e.payload);
          }
        }),
      );
      register(
        await listen<ScanProgress>("library://scan-progress", (e) => {
          useLibraryStore.getState().setScanProgress(e.payload);
        }),
      );
      register(
        await listen<AnalysisProgress>("library://analysis-progress", (e) => {
          useLibraryStore.getState().setAnalysisProgress(e.payload);
        }),
      );
      register(
        await listen<TrackRecord>("library://track-updated", (e) => {
          useLibraryStore.getState().patchTrack(e.payload);
        }),
      );
      register(
        await listen<number>("library://updated", (e) => {
          void useLibraryStore.getState().refreshAll();
          if (e.payload > 0) {
            toast.success(`Indexed ${e.payload.toLocaleString()} tracks`);
          }
        }),
      );
    };

    void setupListeners();

    return () => {
      cancelled = true;
      unsubShortcuts();
      for (const unsub of unlisteners) unsub();
    };
  }, []);

  return (
    <TooltipProvider delayDuration={250}>
      <div
        vaul-drawer-wrapper=""
        className="flex h-screen w-screen overflow-hidden bg-[#0A0B0D] text-[#F3F4F6]"
      >
        <Sidebar />
        <MainView />
        <PlayerBar />
      </div>

      {/* Dedicated Full-Screen Now Playing View */}
      <NowPlayingView />

      {/* 4 Separated vaul Drawers */}
      <AudioOutputDrawer />
      <EqDrawer />
      <SignalPathSpectrogramDrawer />
      <LyricsQueueDrawer />
      <TagEditorDrawer />
      <AlbumTagEditorDrawer />

      {/* cmdk Command Palette (Ctrl+K) */}
      <CommandPalette />

      {/* About Modal */}
      <AboutModal />

      {/* Native Drag-and-Drop Overlay */}
      {draggingFiles && (
        <div className="pointer-events-none fixed inset-0 z-[110] flex items-center justify-center bg-[#0A0B0D]/80 backdrop-blur-sm">
          <div className="flex flex-col items-center gap-3 rounded-2xl border border-[#818CF8]/60 bg-[#111317]/95 px-10 py-8 shadow-2xl">
            <UploadCloud className="h-9 w-9 text-[#818CF8]" strokeWidth={1.5} />
            <div className="text-[15px] font-medium text-[#F3F4F6]">
              Drop audio files to play or folders to scan
            </div>
            <div className="text-xs text-[#8A8F98]">
              FLAC · WAV · ALAC · AIFF · WV · DSF · DFF · ISO · CUE · MP3 · AAC · OGG · OPUS · WEBM · MKA
            </div>
          </div>
        </div>
      )}

      {/* sonner Toast Notifications */}
      <Toaster
        theme="dark"
        position="bottom-right"
        offset={102}
        toastOptions={{
          style: {
            background: "#111317",
            border: "1px solid rgba(255, 255, 255, 0.1)",
            color: "#F3F4F6",
            fontSize: "12.5px",
          },
        }}
      />
    </TooltipProvider>
  );
}
