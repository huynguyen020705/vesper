import { open, save } from "@tauri-apps/plugin-dialog";
import {
  Disc3,
  Download,
  Folder,
  FolderOpen,
  ListMusic,
  Plus,
  Sparkles,
  Trash2,
  Upload,
  Users,
} from "lucide-react";
import { useCallback, useLayoutEffect, useMemo, useRef, useState } from "react";
import { toast } from "sonner";
import { pluralize } from "@/lib/format";
import { getSavedScroll, saveScroll } from "@/lib/scrollMemory";
import { api, coverUrl } from "@/lib/tauri";
import type { ArtistSummary, FolderNode, PlaylistSummary, SmartPlaylist } from "@/lib/types";
import { cn } from "@/lib/utils";
import { AlphabetRail, getIndexLetter } from "@/components/library/AlphabetRail";
import { useScrollRailVisibility } from "@/lib/useScrollRailVisibility";
import { Button } from "@/components/ui/button";

export function ArtistList({
  artists,
  scrollKey,
  onSelect,
}: {
  artists: ArtistSummary[];
  scrollKey?: string;
  onSelect: (artist: string) => void;
}) {
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const [activeLetter, setActiveLetter] = useState<string | null>(null);
  const { visible: railVisible, triggerScroll, setHovering } =
    useScrollRailVisibility();

  const { sortedArtists, availableLetters, firstIndexByLetter } = useMemo(() => {
    const sorted = [...artists].sort((a, b) =>
      a.artist.localeCompare(b.artist, undefined, { sensitivity: "base" }),
    );
    const letters = new Set<string>();
    const firstMap = new Map<string, number>();
    sorted.forEach((a, idx) => {
      const l = getIndexLetter(a.artist);
      if (!firstMap.has(l)) {
        firstMap.set(l, idx);
        letters.add(l);
      }
    });
    return {
      sortedArtists: sorted,
      availableLetters: letters,
      firstIndexByLetter: firstMap,
    };
  }, [artists]);

  const handleSelectLetter = useCallback((letter: string) => {
    const container = scrollRef.current;
    if (!container) return;
    const anchor = container.querySelector<HTMLElement>(
      `[data-alpha-anchor="${letter}"]`,
    );
    if (anchor) {
      anchor.scrollIntoView({ behavior: "auto", block: "start" });
      setActiveLetter(letter);
    }
  }, []);

  const syncActiveLetter = useCallback(() => {
    const container = scrollRef.current;
    if (!container) return;
    const top = container.getBoundingClientRect().top + 32;
    const anchors = container.querySelectorAll<HTMLElement>("[data-alpha-anchor]");
    let current: string | null = null;
    for (const el of anchors) {
      if (el.getBoundingClientRect().top <= top) {
        current = el.dataset.alphaAnchor ?? null;
      } else {
        break;
      }
    }
    if (current) setActiveLetter(current);
  }, []);

  useLayoutEffect(() => {
    if (!scrollKey || !scrollRef.current) return;
    const saved = getSavedScroll(scrollKey);
    scrollRef.current.scrollTop = saved;
    if (saved > 0) {
      syncActiveLetter();
    }
  }, [scrollKey, sortedArtists.length, syncActiveLetter]);

  const handleScroll = useCallback(() => {
    triggerScroll();
    const container = scrollRef.current;
    if (!container) return;
    if (scrollKey) saveScroll(scrollKey, container.scrollTop);
    syncActiveLetter();
  }, [triggerScroll, scrollKey, syncActiveLetter]);

  if (sortedArtists.length === 0) {
    return (
      <div className="flex h-48 items-center justify-center text-[13px] text-[#5B6069]">
        No artists indexed yet
      </div>
    );
  }
  return (
    <div className="relative flex h-full overflow-hidden">
      <div
        ref={scrollRef}
        onScroll={handleScroll}
        className="flex-1 overflow-y-auto p-6 pb-32"
      >
        <div className="grid grid-cols-[repeat(auto-fill,minmax(220px,1fr))] gap-3">
          {sortedArtists.map((a, idx) => {
            const art = coverUrl(a.coverPath);
            const letter = getIndexLetter(a.artist);
            const isAnchor = firstIndexByLetter.get(letter) === idx;
            return (
              <button
                key={a.artist}
                data-alpha-anchor={isAnchor ? letter : undefined}
                type="button"
                onClick={() => {
                  if (scrollKey && scrollRef.current) {
                    saveScroll(scrollKey, scrollRef.current.scrollTop);
                  }
                  onSelect(a.artist);
                }}
                className="flex items-center gap-3 scroll-mt-4 rounded-xl border border-white/[0.06] bg-[#111317] p-3 text-left transition-colors hover:border-white/[0.14] hover:bg-[#161920]"
              >
                <div className="h-11 w-11 shrink-0 overflow-hidden rounded-full border border-white/[0.08] bg-[#1A1D24]">
                  {art ? (
                    <img src={art} alt="" className="h-full w-full object-cover" />
                  ) : (
                    <div className="flex h-full w-full items-center justify-center text-[#5B6069]">
                      <Users className="h-4 w-4" strokeWidth={1.5} />
                    </div>
                  )}
                </div>
                <div className="min-w-0 flex-1">
                  <div className="truncate text-[13px] font-medium text-[#F3F4F6]">
                    {a.artist}
                  </div>
                  <div className="text-[11.5px] tabular-mono text-[#8A8F98]">
                    {pluralize(a.albumCount, "album")} · {pluralize(a.trackCount, "track")}
                  </div>
                </div>
              </button>
            );
          })}
        </div>
      </div>

      <AlphabetRail
        availableLetters={availableLetters}
        activeLetter={activeLetter}
        visible={railVisible}
        onHoverChange={setHovering}
        onSelectLetter={handleSelectLetter}
      />
    </div>
  );
}

export function FolderTree({
  nodes,
  selectedFolder,
  onSelect,
}: {
  nodes: FolderNode[];
  selectedFolder: string | null;
  onSelect: (path: string) => void;
}) {
  return (
    <div className="space-y-2 p-6 pb-32">
      {nodes.length === 0 ? (
        <div className="flex h-48 items-center justify-center text-[13px] text-[#5B6069]">
          No watched folders
        </div>
      ) : (
        nodes.map((root) => (
          <div
            key={root.path}
            className="rounded-xl border border-white/[0.07] bg-[#111317] overflow-hidden"
          >
            <button
              type="button"
              onClick={() => onSelect(root.path)}
              className={cn(
                "flex w-full items-center justify-between px-4 py-2.5 text-left text-[13px] font-medium transition-colors hover:bg-white/[0.04]",
                selectedFolder === root.path
                  ? "bg-[#818CF8]/10 text-[#C7D2FE]"
                  : "text-[#F3F4F6]",
              )}
            >
              <span className="flex items-center gap-2.5 truncate">
                <FolderOpen className="h-4 w-4 text-[#818CF8]" strokeWidth={1.5} />
                <span className="truncate">{root.name}</span>
              </span>
              <span className="text-[11px] tabular-mono text-[#8A8F98]">
                {pluralize(root.trackCount, "track")}
              </span>
            </button>
            {root.children.length > 0 && (
              <div className="border-t border-white/[0.06] divide-y divide-white/[0.04]">
                {root.children.map((child) => (
                  <button
                    key={child.path}
                    type="button"
                    onClick={() => onSelect(child.path)}
                    className={cn(
                      "flex w-full items-center justify-between pl-10 pr-4 py-2 text-left text-[12.5px] transition-colors hover:bg-white/[0.04]",
                      selectedFolder === child.path
                        ? "bg-[#818CF8]/10 text-[#C7D2FE]"
                        : "text-[#8A8F98]",
                    )}
                  >
                    <span className="flex items-center gap-2 truncate">
                      <Folder className="h-3.5 w-3.5 shrink-0" strokeWidth={1.5} />
                      <span className="truncate">{child.name}</span>
                    </span>
                    <span className="text-[11px] tabular-mono">
                      {child.trackCount}
                    </span>
                  </button>
                ))}
              </div>
            )}
          </div>
        ))
      )}
    </div>
  );
}

export function PlaylistsView({
  playlists,
  smartPlaylists,
  onSelect,
  onSelectSmart,
  onCreate,
  onDelete,
  onDeleteSmart,
  onRefresh,
}: {
  playlists: PlaylistSummary[];
  smartPlaylists: SmartPlaylist[];
  onSelect: (id: number) => void;
  onSelectSmart: (id: number) => void;
  onCreate: (name: string) => Promise<void>;
  onDelete: (id: number) => Promise<void>;
  onDeleteSmart: (id: number) => Promise<void>;
  onRefresh: () => Promise<void>;
}) {
  const [name, setName] = useState("");

  const handleCreate = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = name.trim();
    if (!trimmed) return;
    await onCreate(trimmed);
    setName("");
    toast.success(`Created playlist "${trimmed}"`);
  };

  const handleImportM3u8 = async () => {
    const file = await open({
      filters: [{ name: "M3U / M3U8 Playlist", extensions: ["m3u8", "m3u"] }],
      multiple: false,
    });
    if (typeof file === "string") {
      try {
        const res = await api.importM3u8Playlist(file);
        await onRefresh();
        toast.success(
          `Imported "${res.playlist.name}" (${res.matched} matched${res.missing > 0 ? `, ${res.missing} missing` : ""})`,
        );
      } catch (e) {
        toast.error(String(e));
      }
    }
  };

  const handleExportM3u8 = async (pl: PlaylistSummary) => {
    const file = await save({
      filters: [{ name: "M3U8 Playlist", extensions: ["m3u8"] }],
      defaultPath: `${pl.name}.m3u8`,
    });
    if (typeof file === "string") {
      try {
        await api.exportM3u8Playlist(pl.id, file);
        toast.success(`Exported "${pl.name}.m3u8"`);
      } catch (e) {
        toast.error(String(e));
      }
    }
  };

  return (
    <div className="space-y-6 p-6 pb-32">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <form onSubmit={(e) => void handleCreate(e)} className="flex w-full max-w-md gap-2">
          <input
            value={name}
            onChange={(e) => setName(e.target.value)}
            placeholder="New playlist name..."
            className="flex-1 rounded-lg border border-white/[0.08] bg-[#111317] px-3 py-1.5 text-[13px] text-[#F3F4F6] placeholder:text-[#5B6069] focus:border-[#818CF8] focus:outline-none"
          />
          <Button type="submit" variant="default">
            <Plus className="h-3.5 w-3.5" strokeWidth={1.5} />
            <span>Create</span>
          </Button>
        </form>

        <Button variant="secondary" size="sm" onClick={() => void handleImportM3u8()}>
          <Upload className="h-3.5 w-3.5" strokeWidth={1.5} />
          <span>Import .m3u8</span>
        </Button>
      </div>

      <div className="grid grid-cols-[repeat(auto-fill,minmax(240px,1fr))] gap-3">
        {playlists.map((pl) => (
          <div
            key={pl.id}
            onClick={() => onSelect(pl.id)}
            className="group flex cursor-pointer items-center justify-between rounded-xl border border-white/[0.07] bg-[#111317] p-3.5 transition-colors hover:border-white/[0.14] hover:bg-[#161920]"
          >
            <div className="flex items-center gap-3 min-w-0">
              <div className="flex h-10 w-10 shrink-0 items-center justify-center rounded-lg bg-[#818CF8]/10 text-[#818CF8]">
                {pl.trackCount > 0 ? (
                  <ListMusic className="h-4 w-4" strokeWidth={1.5} />
                ) : (
                  <Disc3 className="h-4 w-4" strokeWidth={1.5} />
                )}
              </div>
              <div className="min-w-0">
                <div className="truncate text-[13px] font-medium text-[#F3F4F6]">
                  {pl.name}
                </div>
                <div className="text-[11px] tabular-mono text-[#8A8F98]">
                  {pluralize(pl.trackCount, "track")}
                </div>
              </div>
            </div>
            <div className="flex items-center gap-0.5 opacity-0 group-hover:opacity-100 transition-opacity">
              <button
                type="button"
                onClick={(e) => {
                  e.stopPropagation();
                  void handleExportM3u8(pl);
                }}
                className="text-[#8A8F98] hover:text-[#F3F4F6] p-1"
                title="Export .m3u8"
              >
                <Download className="h-3.5 w-3.5" strokeWidth={1.5} />
              </button>
              <button
                type="button"
                onClick={(e) => {
                  e.stopPropagation();
                  void onDelete(pl.id);
                }}
                className="text-[#8A8F98] hover:text-[#F87171] p-1"
                title="Delete Playlist"
              >
                <Trash2 className="h-3.5 w-3.5" strokeWidth={1.5} />
              </button>
            </div>
          </div>
        ))}
      </div>

      {smartPlaylists.length > 0 && (
        <div className="space-y-3 pt-2">
          <div className="flex items-center gap-2 text-[11px] font-medium uppercase tracking-[0.08em] text-[#5B6069]">
            <Sparkles className="h-3.5 w-3.5 text-[#818CF8]" strokeWidth={1.5} />
            <span>Smart Playlists (Focus Rules)</span>
          </div>
          <div className="grid grid-cols-[repeat(auto-fill,minmax(240px,1fr))] gap-3">
            {smartPlaylists.map((sp) => (
              <div
                key={sp.id}
                onClick={() => onSelectSmart(sp.id)}
                className="group flex cursor-pointer items-center justify-between rounded-xl border border-[#818CF8]/20 bg-[#111317] p-3.5 transition-colors hover:border-[#818CF8]/45 hover:bg-[#161920]"
              >
                <div className="flex items-center gap-3 min-w-0">
                  <div className="flex h-10 w-10 shrink-0 items-center justify-center rounded-lg bg-[#34D399]/10 text-[#34D399]">
                    <Sparkles className="h-4 w-4" strokeWidth={1.5} />
                  </div>
                  <div className="min-w-0">
                    <div className="truncate text-[13px] font-medium text-[#F3F4F6]">
                      {sp.name}
                    </div>
                    <div className="text-[11px] text-[#8A8F98]">Dynamic Focus Filter</div>
                  </div>
                </div>
                <button
                  type="button"
                  onClick={(e) => {
                    e.stopPropagation();
                    void onDeleteSmart(sp.id);
                  }}
                  className="opacity-0 group-hover:opacity-100 text-[#8A8F98] hover:text-[#F87171] p-1 transition-opacity"
                  title="Delete Smart Playlist"
                >
                  <Trash2 className="h-3.5 w-3.5" strokeWidth={1.5} />
                </button>
              </div>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
