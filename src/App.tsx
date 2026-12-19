import { useEffect } from "react";
import { listen } from "@tauri-apps/api/event";
import { Toaster, toast } from "sonner";
import vesperLogo from "@/assets/vesper-logo.png";
import { registerVesperShortcuts } from "@/lib/shortcuts";
import type {
  PlaybackState,
  ScanProgress,
  SignalPath,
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
import { MainView } from "@/components/layout/MainView";
import { NowPlayingView } from "@/components/layout/NowPlayingView";
import { PlayerBar } from "@/components/layout/PlayerBar";
import { Sidebar } from "@/components/layout/Sidebar";
import { Button } from "@/components/ui/button";
import { TooltipProvider } from "@/components/ui/tooltip";

function AboutModal() {
  const open = useUiStore((s) => s.aboutOpen);
  const setOpen = useUiStore((s) => s.setAboutOpen);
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
          v0.1.0 · com.vesper.audio
        </p>
        <p className="mt-3 text-[12.5px] leading-relaxed text-[#8A8F98]">
          Local audiophile music player powered by native Rust Symphonia + Opus,
          DSD DoP/PCM, Rubato Windowed Sinc, and WASAPI Exclusive output.
        </p>
        <Button
          variant="secondary"
          className="mt-5 w-full"
          onClick={() => setOpen(false)}
        >
          Close
        </Button>
      </div>
    </div>
  );
}

export function App() {
  useEffect(() => {
    void Promise.all([
      useAudioConfigStore.getState().hydrate(),
      useLibraryStore.getState().hydrate(),
      usePlayerStore.getState().hydrate(),
    ]);

    const unsubShortcuts = registerVesperShortcuts();
    const unlisteners: Array<() => void> = [];

    const setupListeners = async () => {
      unlisteners.push(
        await listen<PlaybackState>("player://state-changed", (e) => {
          usePlayerStore.getState().setPlaybackState(e.payload);
        }),
      );
      unlisteners.push(
        await listen<TrackRecord>("player://track-changed", (e) => {
          usePlayerStore.getState().setCurrentTrack(e.payload);
        }),
      );
      unlisteners.push(
        await listen<number>("player://progress", (e) => {
          useProgressStore.getState().setPositionMs(e.payload);
        }),
      );
      unlisteners.push(
        await listen<SignalPath>("audio://signal-path", (e) => {
          useAudioConfigStore.getState().setSignalPath(e.payload);
        }),
      );
      unlisteners.push(
        await listen<{ deviceId: string; reason: string }>(
          "audio://device-lost",
          (e) => {
            toast.error(e.payload.reason || "DAC disconnected — playback paused");
            void useAudioConfigStore.getState().refreshDevices();
          },
        ),
      );
      unlisteners.push(
        await listen("audio://devices-changed", () => {
          void useAudioConfigStore.getState().refreshDevices();
        }),
      );
      unlisteners.push(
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
      unlisteners.push(
        await listen<string>("audio://error", (e) => {
          toast.error(e.payload);
        }),
      );
      unlisteners.push(
        await listen<ScanProgress>("library://scan-progress", (e) => {
          useLibraryStore.getState().setScanProgress(e.payload);
        }),
      );
      unlisteners.push(
        await listen<number>("library://updated", (e) => {
          void useLibraryStore.getState().refreshAll();
          toast.success(`Indexed ${e.payload.toLocaleString()} tracks`);
        }),
      );
    };

    void setupListeners();

    return () => {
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

      {/* cmdk Command Palette (Ctrl+K) */}
      <CommandPalette />

      {/* About Modal */}
      <AboutModal />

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
