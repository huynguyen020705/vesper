import { toast } from "sonner";
import { useAudioConfigStore } from "@/stores/useAudioConfigStore";
import { usePlayerStore } from "@/stores/usePlayerStore";
import { useProgressStore } from "@/stores/useProgressStore";
import { useUiStore } from "@/stores/useUiStore";

export function registerVesperShortcuts(): () => void {
  let preMuteShared = 1.0;
  let preMuteExclusive = 1.0;

  const onKeyDown = (e: KeyboardEvent) => {
    const target = e.target as HTMLElement | null;
    const isInput =
      target?.tagName === "INPUT" ||
      target?.tagName === "TEXTAREA" ||
      target?.isContentEditable;

    // Ctrl+K toggles Command Palette from anywhere.
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
      e.preventDefault();
      useUiStore.getState().toggleCmdk();
      return;
    }

    // Ctrl+B toggles Local Auto-DJ from anywhere.
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "b") {
      e.preventDefault();
      void usePlayerStore.getState().toggleAutoDj();
      return;
    }

    // Ignore all single-key shortcuts when modifiers are held.
    if (e.ctrlKey || e.altKey || e.metaKey) return;

    const ui = useUiStore.getState();
    if (
      isInput ||
      ui.bookletModalOpen ||
      ui.tagEditorTrack !== null ||
      ui.albumTagEditor !== null
    ) {
      return;
    }

    const player = usePlayerStore.getState();
    const progress = useProgressStore.getState();
    const audio = useAudioConfigStore.getState();

    switch (e.key) {
      case " ":
        if (
          (ui.activeDrawer !== null || ui.cmdkOpen) &&
          target?.closest('button, [role="combobox"], [role="slider"], [role="switch"]')
        ) {
          return;
        }
        e.preventDefault();
        void player.togglePlay();
        break;
      case "ArrowRight":
        e.preventDefault();
        if (e.shiftKey) {
          void player.next();
        } else {
          void player.seek(Math.min(progress.durationMs, progress.positionMs + 5000));
        }
        break;
      case "ArrowLeft":
        e.preventDefault();
        if (e.shiftKey) {
          void player.prev();
        } else {
          void player.seek(Math.max(0, progress.positionMs - 5000));
        }
        break;
      case "e":
      case "E": {
        e.preventDefault();
        const nextMode =
          audio.config?.output_mode === "WasapiExclusive"
            ? "WasapiShared"
            : "WasapiExclusive";
        void audio.setOutputMode(nextMode).then(() => {
          toast.success(
            nextMode === "WasapiExclusive"
              ? "Vesper · WASAPI Exclusive enabled"
              : "Vesper · Switched to WASAPI Shared",
          );
        });
        break;
      }
      case "m":
      case "M": {
        const cfg = audio.config;
        if (!cfg) break;
        if (cfg.output_mode === "WasapiShared") {
          if (cfg.shared_volume_linear > 0.01) {
            preMuteShared = cfg.shared_volume_linear;
            void audio.setSharedVolume(0);
          } else {
            void audio.setSharedVolume(preMuteShared > 0.01 ? preMuteShared : 1.0);
          }
        } else if (
          cfg.volume_mode !== "FixedFullScale" &&
          audio.signalPath?.volumeControllable !== false
        ) {
          if (cfg.exclusive_volume_linear > 0.01) {
            preMuteExclusive = cfg.exclusive_volume_linear;
            void audio.setExclusiveVolume(0, true);
          } else {
            void audio.setExclusiveVolume(
              preMuteExclusive > 0.01 ? preMuteExclusive : 1.0,
              true,
            );
          }
        }
        break;
      }
      case "o":
      case "O":
        ui.toggleDrawer("output");
        break;
      case "s":
      case "S":
        ui.toggleDrawer("signal");
        break;
      case "g":
      case "G":
        ui.toggleDrawer("eq");
        break;
      case "l":
      case "L":
        ui.openLyricsQueueTab("lyrics");
        break;
      case "q":
      case "Q":
        ui.openLyricsQueueTab("queue");
        break;
      case "n":
      case "N":
        ui.toggleNowPlaying();
        break;
      case "Escape":
        if (ui.cmdkOpen) {
          ui.setCmdkOpen(false);
        } else if (ui.activeDrawer !== null) {
          ui.openDrawer(null);
        } else if (ui.nowPlayingOpen) {
          ui.setNowPlayingOpen(false);
        } else if (
          ui.selectedAlbum !== null ||
          ui.selectedArtist !== null ||
          ui.selectedFolder !== null ||
          ui.selectedPlaylistId !== null ||
          ui.selectedSmartPlaylistId !== null
        ) {
          ui.goBack();
        }
        break;
    }
  };

  const onMouseUp = (e: MouseEvent) => {
    if (e.button !== 3) return;
    const ui = useUiStore.getState();
    if (
      ui.cmdkOpen ||
      ui.activeDrawer !== null ||
      ui.nowPlayingOpen ||
      ui.bookletModalOpen
    )
      return;
    if (
      ui.selectedAlbum !== null ||
      ui.selectedArtist !== null ||
      ui.selectedFolder !== null ||
      ui.selectedPlaylistId !== null ||
      ui.selectedSmartPlaylistId !== null
    ) {
      e.preventDefault();
      ui.goBack();
    }
  };

  window.addEventListener("keydown", onKeyDown);
  window.addEventListener("mouseup", onMouseUp);
  return () => {
    window.removeEventListener("keydown", onKeyDown);
    window.removeEventListener("mouseup", onMouseUp);
  };
}
