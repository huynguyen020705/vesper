import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowLeftRight,
  BookOpen,
  ChevronLeft,
  ChevronRight,
  FileImage,
  FolderOpen,
  Loader2,
  Maximize2,
  Minus,
  Plus,
  X,
} from "lucide-react";
import { toast } from "sonner";
import { api } from "@/lib/tauri";
import type { BookletInfo } from "@/lib/types";
import { useUiStore } from "@/stores/useUiStore";
import { Button } from "@/components/ui/button";
import { Slider } from "@/components/ui/slider";
import { cn } from "@/lib/utils";

type ViewMode = "single" | "spread";
type ReadDirection = "ltr" | "rtl";

const MAX_CACHED_PAGES = 10;
const MIN_ZOOM = 50;
const MAX_ZOOM = 300;
const ZOOM_STEP = 25;

function mimeFromFilename(name: string): string {
  const lower = name.toLowerCase();
  if (lower.endsWith(".png")) return "image/png";
  if (lower.endsWith(".webp")) return "image/webp";
  return "image/jpeg";
}

/** Returns 0-based page indices displayed for the current page & view mode. */
function getSpreadIndices(pageIndex: number, total: number, mode: ViewMode): number[] {
  if (total <= 0) return [];
  const clamped = Math.max(0, Math.min(pageIndex, total - 1));
  if (mode === "single" || clamped === 0) {
    return [clamped];
  }
  // Standard book spread: page 1 (index 0) is a solo cover; subsequent pages pair (2-3, 4-5, ...).
  const first = clamped % 2 === 1 ? clamped : clamped - 1;
  const second = first + 1;
  return second < total ? [first, second] : [first];
}

/** Advances forward or backward cleanly by single page or book spread. */
function stepSpread(current: number, delta: -1 | 1, total: number, mode: ViewMode): number {
  if (total <= 0) return 0;
  if (mode === "single") {
    return Math.max(0, Math.min(total - 1, current + delta));
  }
  const indices = getSpreadIndices(current, total, "spread");
  if (delta > 0) {
    const last = indices[indices.length - 1];
    return Math.min(total - 1, last + 1);
  }
  const first = indices[0];
  if (first <= 1) return 0;
  return Math.max(0, first - 2);
}

interface BookletViewerModalProps {
  info: BookletInfo;
  albumTitle: string;
  onClose: () => void;
}

export function BookletViewerModal({
  info,
  albumTitle,
  onClose,
}: BookletViewerModalProps) {
  const setBookletModalOpen = useUiStore((s) => s.setBookletModalOpen);

  const [currentPage, setCurrentPage] = useState(0);
  const [viewMode, setViewMode] = useState<ViewMode>("single");
  const [direction, setDirection] = useState<ReadDirection>("ltr");
  const [zoom, setZoom] = useState<number | null>(null); // null = fit viewport
  const [pageUrls, setPageUrls] = useState<Record<number, string>>({});
  const [failedPages, setFailedPages] = useState<Record<number, boolean>>({});

  // Strictly bounded LRU cache of Blob Object URLs so 147 high-res scans stay lightweight in RAM.
  const cacheRef = useRef<Map<number, string>>(new Map());
  const inFlightRef = useRef<Set<number>>(new Set());
  const unmountedRef = useRef(false);
  const visibleIndicesRef = useRef<number[]>([0]);

  const total = info.pageCount;

  const visibleIndices = useMemo(
    () => getSpreadIndices(currentPage, total, viewMode),
    [currentPage, total, viewMode],
  );
  visibleIndicesRef.current = visibleIndices;

  // Ordered display array respects LTR vs RTL (Japanese book reading order in spread mode).
  const displayIndices = useMemo(() => {
    if (viewMode === "spread" && direction === "rtl" && visibleIndices.length === 2) {
      return [visibleIndices[1], visibleIndices[0]];
    }
    return visibleIndices;
  }, [viewMode, direction, visibleIndices]);

  // Register modal open state so global playback hotkeys stay blocked while reading.
  useEffect(() => {
    unmountedRef.current = false;
    setBookletModalOpen(true);
    return () => {
      unmountedRef.current = true;
      setBookletModalOpen(false);
      for (const url of cacheRef.current.values()) {
        URL.revokeObjectURL(url);
      }
      cacheRef.current.clear();
      inFlightRef.current.clear();
    };
  }, [setBookletModalOpen]);

  const evictIfNeeded = useCallback(() => {
    const cache = cacheRef.current;
    if (cache.size <= MAX_CACHED_PAGES) return;
    const pinned = new Set(visibleIndicesRef.current);
    const evicted: number[] = [];
    for (const [key, url] of cache.entries()) {
      if (cache.size - evicted.length <= MAX_CACHED_PAGES) break;
      if (pinned.has(key)) continue;
      URL.revokeObjectURL(url);
      evicted.push(key);
    }
    for (const key of evicted) {
      cache.delete(key);
    }
    if (evicted.length > 0 && !unmountedRef.current) {
      setPageUrls((prev) => {
        const next = { ...prev };
        for (const k of evicted) {
          delete next[k];
        }
        return next;
      });
    }
  }, []);

  const loadPage = useCallback(
    (index: number) => {
      if (index < 0 || index >= total) return;
      const cache = cacheRef.current;
      const existing = cache.get(index);
      if (existing) {
        // Refresh LRU recency order.
        cache.delete(index);
        cache.set(index, existing);
        return;
      }
      if (inFlightRef.current.has(index)) return;
      inFlightRef.current.add(index);

      void api
        .readBookletPage(info.path, index)
        .then((buf) => {
          inFlightRef.current.delete(index);
          const name = info.pageNames[index] ?? `${index + 1}.jpg`;
          const blob = new Blob([buf], { type: mimeFromFilename(name) });
          const url = URL.createObjectURL(blob);
          if (unmountedRef.current) {
            URL.revokeObjectURL(url);
            return;
          }
          cache.set(index, url);
          setPageUrls((prev) => ({ ...prev, [index]: url }));
          setFailedPages((prev) => {
            if (!prev[index]) return prev;
            const next = { ...prev };
            delete next[index];
            return next;
          });
          evictIfNeeded();
        })
        .catch(() => {
          inFlightRef.current.delete(index);
          if (!unmountedRef.current) {
            setFailedPages((prev) => ({ ...prev, [index]: true }));
          }
        });
    },
    [info.path, info.pageNames, total, evictIfNeeded],
  );

  // Load visible page(s) and prefetch 1–2 ahead + 1 behind for instant page turns.
  useEffect(() => {
    for (const idx of visibleIndices) {
      loadPage(idx);
    }
    const last = visibleIndices[visibleIndices.length - 1] ?? 0;
    const first = visibleIndices[0] ?? 0;
    loadPage(last + 1);
    loadPage(last + 2);
    loadPage(first - 1);
  }, [visibleIndices, loadPage]);

  const goForward = useCallback(() => {
    setCurrentPage((p) => stepSpread(p, 1, total, viewMode));
  }, [total, viewMode]);

  const goBackward = useCallback(() => {
    setCurrentPage((p) => stepSpread(p, -1, total, viewMode));
  }, [total, viewMode]);

  const zoomOut = useCallback(() => {
    setZoom((z) => {
      const base = z ?? 100;
      return Math.max(MIN_ZOOM, base - ZOOM_STEP);
    });
  }, []);

  const zoomIn = useCallback(() => {
    setZoom((z) => {
      const base = z ?? 100;
      return Math.min(MAX_ZOOM, base + ZOOM_STEP);
    });
  }, []);

  // Capture keyboard shortcuts inside the viewer so Space/Arrows never control playback.
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        onClose();
        return;
      }
      if (e.key === "ArrowRight") {
        e.preventDefault();
        e.stopPropagation();
        if (direction === "rtl") goBackward();
        else goForward();
        return;
      }
      if (e.key === "ArrowLeft") {
        e.preventDefault();
        e.stopPropagation();
        if (direction === "rtl") goForward();
        else goBackward();
        return;
      }
      if (e.key === " ") {
        e.preventDefault();
        e.stopPropagation();
        if (e.shiftKey) goBackward();
        else goForward();
        return;
      }
      if (e.key === "Home") {
        e.preventDefault();
        e.stopPropagation();
        setCurrentPage(0);
        return;
      }
      if (e.key === "End") {
        e.preventDefault();
        e.stopPropagation();
        setCurrentPage(Math.max(0, total - 1));
        return;
      }
      if (e.key === "+" || e.key === "=") {
        e.preventDefault();
        e.stopPropagation();
        zoomIn();
        return;
      }
      if (e.key === "-") {
        e.preventDefault();
        e.stopPropagation();
        zoomOut();
        return;
      }
      if (e.key === "0") {
        e.preventDefault();
        e.stopPropagation();
        setZoom(null);
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [direction, goBackward, goForward, onClose, total, zoomIn, zoomOut]);

  const pageLabel =
    visibleIndices.length === 2
      ? `${visibleIndices[0] + 1}–${visibleIndices[1] + 1} / ${total}`
      : `${(visibleIndices[0] ?? 0) + 1} / ${total}`;

  const currentNames = visibleIndices.map((i) => info.pageNames[i]).filter(Boolean).join(" · ");
  const canGoBack = (visibleIndices[0] ?? 0) > 0;
  const canGoForward = (visibleIndices[visibleIndices.length - 1] ?? 0) < total - 1;

  return (
    <div
      className="fixed inset-0 z-50 flex flex-col bg-[#0A0B0D]/95 backdrop-blur-xl"
      role="dialog"
      aria-modal="true"
      aria-label={`${albumTitle} Digital Booklet`}
    >
      {/* Top Toolbar */}
      <header className="flex h-12 shrink-0 items-center justify-between gap-3 border-b border-white/[0.08] bg-[#111317]/80 px-4">
        <div className="flex min-w-0 items-center gap-3">
          <BookOpen className="h-4 w-4 shrink-0 text-[#818CF8]" strokeWidth={1.5} />
          <span className="truncate text-[13px] font-semibold text-[#F3F4F6]">
            {albumTitle}
          </span>
          <span className="tabular-mono shrink-0 rounded-md border border-white/[0.08] bg-white/[0.04] px-2 py-0.5 text-[11px] text-[#C7D2FE]">
            {pageLabel}
          </span>
          {currentNames && (
            <span className="hidden truncate text-[11px] text-[#8A8F98] md:inline">
              {currentNames}
            </span>
          )}
        </div>

        <div className="flex shrink-0 items-center gap-1.5">
          {/* Single / Spread toggle */}
          <div className="flex items-center rounded-lg border border-white/[0.08] bg-[#0A0B0D]/70 p-0.5">
            <button
              type="button"
              onClick={() => setViewMode("single")}
              className={cn(
                "inline-flex items-center gap-1 rounded-md px-2 py-1 text-[11px] font-medium transition-colors",
                viewMode === "single"
                  ? "bg-white/[0.10] text-[#F3F4F6]"
                  : "text-[#8A8F98] hover:text-[#F3F4F6]",
              )}
              title="Single page"
            >
              <FileImage className="h-3.5 w-3.5" strokeWidth={1.5} />
              <span className="hidden sm:inline">Single</span>
            </button>
            <button
              type="button"
              onClick={() => setViewMode("spread")}
              className={cn(
                "inline-flex items-center gap-1 rounded-md px-2 py-1 text-[11px] font-medium transition-colors",
                viewMode === "spread"
                  ? "bg-white/[0.10] text-[#F3F4F6]"
                  : "text-[#8A8F98] hover:text-[#F3F4F6]",
              )}
              title="Book spread (page 1 solo cover)"
            >
              <BookOpen className="h-3.5 w-3.5" strokeWidth={1.5} />
              <span className="hidden sm:inline">Spread</span>
            </button>
          </div>

          {/* LTR / RTL reading direction */}
          <Button
            variant={direction === "rtl" ? "secondary" : "ghost"}
            size="sm"
            onClick={() => setDirection((d) => (d === "ltr" ? "rtl" : "ltr"))}
            title={
              direction === "ltr"
                ? "Reading Left to Right (click for RTL)"
                : "Reading Right to Left (Japanese book style)"
            }
            className="h-7 gap-1 px-2 text-[11px]"
          >
            <ArrowLeftRight className="h-3.5 w-3.5" strokeWidth={1.5} />
            <span className="tabular-mono uppercase">{direction}</span>
          </Button>

          {/* Zoom controls */}
          <div className="flex items-center gap-0.5 rounded-lg border border-white/[0.08] bg-[#0A0B0D]/70 px-1 py-0.5">
            <Button
              variant="ghost"
              size="icon-sm"
              className="h-6 w-6"
              onClick={zoomOut}
              disabled={(zoom ?? 100) <= MIN_ZOOM}
              title="Zoom out (-)"
            >
              <Minus className="h-3.5 w-3.5" strokeWidth={1.5} />
            </Button>
            <button
              type="button"
              onClick={() => setZoom(null)}
              className="tabular-mono min-w-[44px] rounded px-1 py-0.5 text-[11px] text-[#F3F4F6] hover:bg-white/[0.08]"
              title="Fit to window (0)"
            >
              {zoom === null ? "Fit" : `${zoom}%`}
            </button>
            <Button
              variant="ghost"
              size="icon-sm"
              className="h-6 w-6"
              onClick={zoomIn}
              disabled={(zoom ?? 100) >= MAX_ZOOM}
              title="Zoom in (+)"
            >
              <Plus className="h-3.5 w-3.5" strokeWidth={1.5} />
            </Button>
            <Button
              variant="ghost"
              size="icon-sm"
              className="h-6 w-6"
              onClick={() => setZoom(null)}
              title="Reset fit (0)"
            >
              <Maximize2 className="h-3 w-3" strokeWidth={1.5} />
            </Button>
          </div>

          <Button
            variant="ghost"
            size="icon-sm"
            onClick={() => {
              void api.openBookletExternal(info.path).catch((e) => toast.error(String(e)));
            }}
            title="Open folder in Explorer"
          >
            <FolderOpen className="h-4 w-4" strokeWidth={1.5} />
          </Button>
          <Button
            variant="ghost"
            size="icon-sm"
            onClick={onClose}
            title="Close booklet (Esc)"
          >
            <X className="h-4 w-4" strokeWidth={1.5} />
          </Button>
        </div>
      </header>

      {/* Main Viewport */}
      <div className="relative flex flex-1 items-center justify-center overflow-auto p-4 select-none">
        {/* Floating side nav buttons */}
        <button
          type="button"
          onClick={direction === "rtl" ? goForward : goBackward}
          disabled={direction === "rtl" ? !canGoForward : !canGoBack}
          aria-label="Previous page"
          className="fixed left-4 top-1/2 z-10 flex h-10 w-10 -translate-y-1/2 items-center justify-center rounded-full border border-white/[0.10] bg-[#111317]/80 text-[#F3F4F6] transition-opacity hover:border-[#818CF8]/50 hover:bg-[#1A1D24] disabled:pointer-events-none disabled:opacity-20"
        >
          <ChevronLeft className="h-5 w-5" strokeWidth={1.5} />
        </button>

        <button
          type="button"
          onClick={direction === "rtl" ? goBackward : goForward}
          disabled={direction === "rtl" ? !canGoBack : !canGoForward}
          aria-label="Next page"
          className="fixed right-4 top-1/2 z-10 flex h-10 w-10 -translate-y-1/2 items-center justify-center rounded-full border border-white/[0.10] bg-[#111317]/80 text-[#F3F4F6] transition-opacity hover:border-[#818CF8]/50 hover:bg-[#1A1D24] disabled:pointer-events-none disabled:opacity-20"
        >
          <ChevronRight className="h-5 w-5" strokeWidth={1.5} />
        </button>

        <div
          className={cn(
            "flex items-center justify-center gap-2",
            zoom === null ? "h-full w-full" : "m-auto",
          )}
        >
          {displayIndices.map((idx) => {
            const src = pageUrls[idx];
            const failed = failedPages[idx];
            return (
              <div
                key={idx}
                className={cn(
                  "flex items-center justify-center overflow-hidden rounded-lg border border-white/[0.08] bg-[#111317] shadow-2xl",
                  zoom === null && "max-h-full",
                  zoom === null && displayIndices.length === 2
                    ? "max-w-[calc(50%-0.5rem)]"
                    : zoom === null
                      ? "max-w-[calc(100%-5rem)]"
                      : "",
                )}
              >
                {src ? (
                  <img
                    src={src}
                    alt={info.pageNames[idx] ?? `Page ${idx + 1}`}
                    draggable={false}
                    style={
                      zoom === null
                        ? undefined
                        : {
                            width: `${zoom * (displayIndices.length === 2 ? 0.5 : 0.85)}vw`,
                            maxWidth: "none",
                          }
                    }
                    className={cn(
                      "block object-contain",
                      zoom === null && "max-h-[calc(100vh-8.5rem)] w-auto",
                    )}
                  />
                ) : failed ? (
                  <div className="flex h-64 w-52 flex-col items-center justify-center gap-2 text-[12px] text-[#8A8F98]">
                    <FileImage className="h-6 w-6 opacity-50" strokeWidth={1.5} />
                    <span>Failed to load page {idx + 1}</span>
                  </div>
                ) : (
                  <div className="flex h-64 w-52 items-center justify-center text-[#8A8F98]">
                    <Loader2 className="h-6 w-6 animate-spin text-[#818CF8]" strokeWidth={1.5} />
                  </div>
                )}
              </div>
            );
          })}
        </div>
      </div>

      {/* Bottom Scrubber Bar */}
      <footer className="flex h-12 shrink-0 items-center gap-3 border-t border-white/[0.08] bg-[#111317]/80 px-4">
        <Button
          variant="ghost"
          size="icon-sm"
          onClick={goBackward}
          disabled={!canGoBack}
          title="Previous"
        >
          <ChevronLeft className="h-4 w-4" strokeWidth={1.5} />
        </Button>

        <Slider
          min={0}
          max={Math.max(0, total - 1)}
          step={1}
          value={[currentPage]}
          onValueChange={([v]) => {
            if (typeof v === "number") setCurrentPage(v);
          }}
          className={cn("flex-1", direction === "rtl" && "rotate-180")}
          aria-label="Jump to booklet page"
        />

        <Button
          variant="ghost"
          size="icon-sm"
          onClick={goForward}
          disabled={!canGoForward}
          title="Next"
        >
          <ChevronRight className="h-4 w-4" strokeWidth={1.5} />
        </Button>

        <span className="tabular-mono min-w-[74px] text-right text-[11.5px] text-[#8A8F98]">
          {pageLabel}
        </span>
      </footer>
    </div>
  );
}
