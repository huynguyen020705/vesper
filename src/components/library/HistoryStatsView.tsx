import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { Clock } from "lucide-react";
import { getSavedScroll, saveScroll } from "@/lib/scrollMemory";
import { api } from "@/lib/tauri";
import type { ListeningStats, PlayHistoryEntry } from "@/lib/types";
import { Badge } from "@/components/ui/badge";

interface HistoryStatsViewProps {
  trackCount: number;
  libraryVersion: number;
}

export function HistoryStatsView({
  trackCount,
  libraryVersion,
}: HistoryStatsViewProps) {
  const [historyEntries, setHistoryEntries] = useState<PlayHistoryEntry[]>([]);
  const [stats, setStats] = useState<ListeningStats | null>(null);
  const scrollRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    void api.getPlayHistory(100).then(setHistoryEntries).catch(() => {});
    void api.getListeningStats().then(setStats).catch(() => {});
  }, [trackCount, libraryVersion]);

  useLayoutEffect(() => {
    if (scrollRef.current) {
      scrollRef.current.scrollTop = getSavedScroll("history");
    }
  }, [historyEntries.length]);

  return (
    <div
      ref={scrollRef}
      onScroll={(e) => saveScroll("history", e.currentTarget.scrollTop)}
      className="flex-1 overflow-y-auto p-6 pb-32 space-y-6"
    >
      <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
        <div className="rounded-xl border border-white/[0.07] bg-[#111317] p-4">
          <div className="text-[11px] uppercase tracking-[0.06em] text-[#5B6069]">
            Total Plays
          </div>
          <div className="mt-1 text-2xl font-semibold tabular-mono text-[#F3F4F6]">
            {stats?.totalPlays ?? 0}
          </div>
        </div>
        <div className="rounded-xl border border-white/[0.07] bg-[#111317] p-4">
          <div className="text-[11px] uppercase tracking-[0.06em] text-[#5B6069]">
            Listening Time
          </div>
          <div className="mt-1 text-2xl font-semibold tabular-mono text-[#818CF8]">
            {((stats?.totalDurationMs ?? 0) / 3_600_000).toFixed(1)} h
          </div>
        </div>
        <div className="rounded-xl border border-white/[0.07] bg-[#111317] p-4">
          <div className="text-[11px] uppercase tracking-[0.06em] text-[#5B6069]">
            Top Codec
          </div>
          <div className="mt-1 text-2xl font-semibold tabular-mono text-[#34D399]">
            {stats?.byCodec[0]?.codec ?? "—"}
          </div>
        </div>
      </div>

      {stats && stats.topArtists.length > 0 && (
        <div className="rounded-xl border border-white/[0.07] bg-[#111317] p-4 space-y-2">
          <div className="text-[11px] font-medium uppercase tracking-[0.06em] text-[#5B6069]">
            Top Artists (Local Only)
          </div>
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
            {stats.topArtists.map(([artist, cnt]) => (
              <div
                key={artist}
                className="flex items-center justify-between rounded-lg bg-[#0A0B0D] px-3 py-2 text-xs"
              >
                <span className="truncate text-[#F3F4F6]">{artist}</span>
                <span className="tabular-mono text-[#8A8F98]">{cnt} plays</span>
              </div>
            ))}
          </div>
        </div>
      )}

      <div className="rounded-xl border border-white/[0.07] bg-[#111317] overflow-hidden">
        <div className="flex items-center gap-2 border-b border-white/[0.06] px-4 py-3 text-[11px] font-medium uppercase tracking-[0.06em] text-[#5B6069]">
          <Clock className="h-3.5 w-3.5 text-[#818CF8]" strokeWidth={1.5} />
          <span>Recent Play History</span>
        </div>
        {historyEntries.length === 0 ? (
          <div className="py-12 text-center text-xs text-[#5B6069]">
            No local listening history recorded yet.
          </div>
        ) : (
          <div className="divide-y divide-white/[0.04]">
            {historyEntries.map((h) => (
              <div
                key={h.id}
                className="flex items-center justify-between px-4 py-2.5 text-xs"
              >
                <div className="min-w-0 pr-3">
                  <div className="truncate font-medium text-[#F3F4F6]">{h.title}</div>
                  <div className="truncate text-[#8A8F98]">
                    {h.artist} · {h.album}
                  </div>
                </div>
                <div className="flex items-center gap-3 shrink-0">
                  <Badge variant="default">{h.codec}</Badge>
                  <span className="tabular-mono text-[#5B6069]">
                    {new Date(h.playedAt * 1000).toLocaleDateString()}
                  </span>
                </div>
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
