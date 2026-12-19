import { open } from "@tauri-apps/plugin-dialog";
import { FolderPlus } from "lucide-react";
import { toast } from "sonner";
import vesperMark from "@/assets/vesper-mark.svg";
import { useLibraryStore } from "@/stores/useLibraryStore";
import { Button } from "@/components/ui/button";

export function EmptyState() {
  const addFolder = useLibraryStore((s) => s.addFolder);

  const handleAdd = async () => {
    const selected = await open({
      directory: true,
      multiple: false,
      title: "Select your Hi-Res music folder",
    });
    if (typeof selected === "string") {
      await addFolder(selected);
      toast.info(`Indexing ${selected}...`);
    }
  };

  return (
    <div className="relative flex h-full flex-col items-center justify-center px-6 text-center select-none">
      <img
        src={vesperMark}
        alt=""
        className="pointer-events-none mb-6 h-28 w-28 opacity-[0.18]"
      />
      <h1 className="text-xl font-medium tracking-[-0.02em] text-[#F3F4F6]">
        Pure Bit-Perfect Listening
      </h1>
      <p className="mt-2 max-w-sm text-[13px] leading-relaxed text-[#8A8F98]">
        Add a local music directory containing FLAC, WAV, ALAC, DSD, Opus, or
        CUE sheets. Audio decodes natively in Rust with WASAPI Exclusive output.
      </p>
      <Button
        variant="default"
        size="lg"
        className="mt-6"
        onClick={() => void handleAdd()}
      >
        <FolderPlus className="h-4 w-4" strokeWidth={1.5} />
        <span>Add Music Folder</span>
      </Button>
      <p className="mt-4 text-[11px] text-[#5B6069] tabular-mono">
        Press <span className="text-[#8A8F98]">Ctrl+K</span> anytime for quick actions
      </p>
    </div>
  );
}
