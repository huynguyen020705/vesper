import { openUrl } from "@tauri-apps/plugin-opener";
import { toast } from "sonner";
import { api } from "@/lib/tauri";

/**
 * Checks GitHub Releases on user demand and offers a SHA-256-verified one-click
 * NSIS installer update when an official installer and checksum file are attached.
 */
export async function runUpdateCheck(): Promise<void> {
  const id = toast.loading("Checking GitHub Releases...");
  try {
    const res = await api.checkForUpdates();
    if (!res.updateAvailable) {
      toast.success(`You are up to date (v${res.currentVersion})`, { id });
      return;
    }

    if (res.installerUrl && res.installerName && res.checksumsUrl) {
      const { installerUrl, installerName, checksumsUrl } = res;
      toast.success(`Vesper v${res.latestVersion} available`, {
        id,
        duration: 15000,
        action: {
          label: "Update Now",
          onClick: () => {
            const dlId = toast.loading(
              `Downloading & verifying Vesper v${res.latestVersion}...`,
            );
            void api
              .installUpdate(installerUrl, installerName, checksumsUrl)
              .then(() => {
                toast.success("Launching Vesper installer...", { id: dlId });
              })
              .catch((err) => {
                toast.error(`Auto-update failed: ${String(err)}`, {
                  id: dlId,
                  action: {
                    label: "Open GitHub",
                    onClick: () => void openUrl(res.releaseUrl),
                  },
                });
              });
          },
        },
      });
    } else {
      toast.success(`Vesper v${res.latestVersion} available`, {
        id,
        duration: 12000,
        action: {
          label: "Open",
          onClick: () => void openUrl(res.releaseUrl),
        },
      });
    }
  } catch (e) {
    toast.error(`Update check failed: ${String(e)}`, { id });
  }
}
