import { open } from "@tauri-apps/plugin-dialog";
import {
  Clock,
  Disc3,
  FolderOpen,
  FolderPlus,
  Heart,
  Info,
  ListMusic,
  Music2,
  RefreshCw,
  Search,
  Trash2,
  Users,
} from "lucide-react";
import { toast } from "sonner";
import vesperLogo from "@/assets/vesper-logo.png";
import { cn } from "@/lib/utils";
import type { NavView } from "@/lib/types";
import { useLibraryStore } from "@/stores/useLibraryStore";
import { useUiStore } from "@/stores/useUiStore";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";

const NAV_ITEMS: { id: NavView; label: string; icon: typeof Disc3 }[] = [
  { id: "albums", label: "Albums", icon: Disc3 },
  { id: "artists", label: "Artists", icon: Users },
  { id: "folders", label: "Folders", icon: FolderOpen },
  { id: "playlists", label: "Playlists", icon: ListMusic },
  { id: "favorites", label: "Favorites", icon: Heart },
  { id: "tracks", label: "All Tracks", icon: Music2 },
  { id: "history", label: "History & Stats", icon: Clock },
];

export function Sidebar() {
  const activeNav = useUiStore((s) => s.activeNav);
  const setNav = useUiStore((s) => s.setNav);
  const setCmdkOpen = useUiStore((s) => s.setCmdkOpen);
  const setAboutOpen = useUiStore((s) => s.setAboutOpen);
  const watchedFolders = useLibraryStore((s) => s.watchedFolders);
  const addFolder = useLibraryStore((s) => s.addFolder);
  const removeFolder = useLibraryStore((s) => s.removeFolder);
  const rescan = useLibraryStore((s) => s.rescan);
  const scanning = useLibraryStore((s) => s.scanning);
  const scanProgress = useLibraryStore((s) => s.scanProgress);
  const analysisProgress = useLibraryStore((s) => s.analysisProgress);
  const trackCount = useLibraryStore((s) => s.tracks.length);

  const handleAddFolder = async () => {
    const selected = await open({
      directory: true,
      multiple: false,
      title: "Add Music Folder to Vesper",
    });
    if (typeof selected === "string") {
      await addFolder(selected);
      toast.info(`Scanning ${selected}...`);
    }
  };

  return (
    <aside className="flex h-full w-[224px] shrink-0 flex-col border-r border-white/[0.08] bg-[#0A0B0D] select-none">
      {/* Branding */}
      <div className="flex items-center justify-between px-4 pt-4 pb-3">
        <div className="flex items-center gap-2.5">
          <img
            src={vesperLogo}
            alt="Vesper"
            className="h-[26px] w-[26px] rounded-md object-cover shadow-sm ring-1 ring-white/[0.08]"
          />
          <span className="text-[15px] font-semibold tracking-[0.06em] text-[#F3F4F6]">
            Vesper
          </span>
        </div>
        <Button
          variant="ghost"
          size="icon-sm"
          onClick={() => setAboutOpen(true)}
          title="About Vesper"
        >
          <Info className="h-3.5 w-3.5" strokeWidth={1.5} />
        </Button>
      </div>

      {/* Quick Command Palette Trigger */}
      <div className="px-3 pb-3">
        <button
          type="button"
          onClick={() => setCmdkOpen(true)}
          className="flex w-full items-center justify-between rounded-lg border border-white/[0.08] bg-[#111317] px-2.5 py-1.5 text-xs text-[#8A8F98] hover:border-white/[0.14] hover:text-[#F3F4F6] transition-colors"
        >
          <span className="flex items-center gap-2">
            <Search className="h-3.5 w-3.5" strokeWidth={1.5} />
            <span>Search...</span>
          </span>
          <kbd className="rounded border border-white/[0.1] bg-white/[0.04] px-1.5 py-0.5 text-[10px] tabular-mono text-[#8A8F98]">
            Ctrl K
          </kbd>
        </button>
      </div>

      <ScrollArea className="flex-1 px-2">
        <div className="px-2 pb-1.5 pt-1 text-[10px] font-medium uppercase tracking-[0.08em] text-[#5B6069]">
          Library
        </div>
        <nav className="space-y-0.5">
          {NAV_ITEMS.map((item) => {
            const Icon = item.icon;
            const active = activeNav === item.id;
            return (
              <button
                key={item.id}
                type="button"
                onClick={() => setNav(item.id)}
                className={cn(
                  "flex w-full items-center gap-2.5 rounded-lg px-2.5 py-1.5 text-[13px] font-medium transition-colors",
                  active
                    ? "bg-[#111317] text-[#F3F4F6] ring-1 ring-white/[0.07]"
                    : "text-[#8A8F98] hover:bg-white/[0.04] hover:text-[#F3F4F6]",
                )}
              >
                <Icon
                  className={cn(
                    "h-4 w-4 shrink-0",
                    active ? "text-[#818CF8]" : "text-[#8A8F98]",
                  )}
                  strokeWidth={1.5}
                />
                <span className="truncate">{item.label}</span>
              </button>
            );
          })}
        </nav>

        <div className="mt-6 flex items-center justify-between px-2 pb-1.5">
          <span className="text-[10px] font-medium uppercase tracking-[0.08em] text-[#5B6069]">
            Watched Folders
          </span>
          <button
            type="button"
            onClick={(e) => {
              const force = e.shiftKey;
              void rescan(force);
              toast.info(
                force
                  ? "Force full rescanning library..."
                  : "Rescanning library...",
              );
            }}
            disabled={scanning || watchedFolders.length === 0}
            className="text-[#8A8F98] hover:text-[#F3F4F6] disabled:opacity-40"
            title="Rescan Library (Shift+Click for Force Full Rescan)"
          >
            <RefreshCw
              className={cn("h-3 w-3", scanning && "animate-spin text-[#818CF8]")}
              strokeWidth={1.5}
            />
          </button>
        </div>

        <div className="space-y-0.5 px-0.5">
          {watchedFolders.length === 0 ? (
            <p className="px-2 py-1.5 text-[11px] text-[#5B6069]">
              No folders added yet
            </p>
          ) : (
            watchedFolders.map((folder) => {
              const name = folder.split(/[/\\]/).filter(Boolean).pop() ?? folder;
              return (
                <div
                  key={folder}
                  className="group flex items-center justify-between gap-1 rounded-md px-2 py-1 text-[12px] text-[#8A8F98] hover:bg-white/[0.04] hover:text-[#F3F4F6]"
                  title={folder}
                >
                  <span className="truncate">{name}</span>
                  <button
                    type="button"
                    onClick={() => void removeFolder(folder)}
                    className="opacity-0 group-hover:opacity-100 text-[#8A8F98] hover:text-[#F87171] transition-opacity"
                    title="Remove folder"
                  >
                    <Trash2 className="h-3 w-3" strokeWidth={1.5} />
                  </button>
                </div>
              );
            })
          )}
        </div>
      </ScrollArea>

      {/* Bottom Action */}
      <div className="border-t border-white/[0.08] p-3 space-y-2">
        {scanning && scanProgress && (
          <div className="text-[10px] tabular-mono text-[#818CF8] truncate">
            Indexing {scanProgress.scanned}/{scanProgress.total}...
          </div>
        )}
        {analysisProgress?.running && (
          <div className="text-[10px] tabular-mono text-[#34D399] truncate">
            DR/R128 {analysisProgress.analyzed}/{analysisProgress.total}...
          </div>
        )}
        <Button
          variant="secondary"
          className="w-full justify-start"
          onClick={() => void handleAddFolder()}
        >
          <FolderPlus className="h-3.5 w-3.5 text-[#818CF8]" strokeWidth={1.5} />
          <span>Add Folder</span>
        </Button>
        <div className="px-1 text-[10px] tabular-mono text-[#5B6069]">
          {trackCount.toLocaleString()} indexed tracks
        </div>
      </div>
    </aside>
  );
}
