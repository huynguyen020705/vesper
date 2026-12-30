import { Save, X } from "lucide-react";
import type { FocusFilter } from "@/lib/types";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";

export const EMPTY_FOCUS: FocusFilter = {
  codecs: [],
  minBitDepth: null,
  minSampleRate: null,
  minDr: null,
  maxDr: null,
  minYear: null,
  maxYear: null,
  genres: [],
  onlyFavorites: false,
  onlyHires: false,
  onlyDsd: false,
  minPlayCount: null,
};

export function hasActiveFocus(f: FocusFilter): boolean {
  return (
    f.codecs.length > 0 ||
    f.onlyFavorites ||
    f.onlyHires ||
    f.onlyDsd ||
    f.minDr !== null ||
    f.minYear !== null ||
    f.maxYear !== null
  );
}

const CODEC_CHIPS = ["FLAC", "WAV", "WV", "ALAC", "OPUS", "MP3", "AAC", "OGG"] as const;

interface FocusFilterBarProps {
  focus: FocusFilter;
  onChange: React.Dispatch<React.SetStateAction<FocusFilter>>;
  onSaveSmartPlaylist: () => void;
}

export function FocusFilterBar({
  focus,
  onChange,
  onSaveSmartPlaylist,
}: FocusFilterBarProps) {
  return (
    <div className="flex flex-wrap items-center gap-2 border-b border-white/[0.06] bg-[#111317]/60 px-6 py-2.5 text-xs">
      <FilterChip
        active={focus.onlyHires}
        label="Hi-Res"
        onClick={() => onChange((f) => ({ ...f, onlyHires: !f.onlyHires }))}
      />
      <FilterChip
        active={focus.onlyDsd}
        label="DSD / SACD"
        onClick={() => onChange((f) => ({ ...f, onlyDsd: !f.onlyDsd }))}
      />
      <FilterChip
        active={focus.onlyFavorites}
        label="Favorites"
        onClick={() => onChange((f) => ({ ...f, onlyFavorites: !f.onlyFavorites }))}
      />
      <FilterChip
        active={focus.minDr === 10}
        label="DR10+"
        onClick={() =>
          onChange((f) => ({ ...f, minDr: f.minDr === 10 ? null : 10 }))
        }
      />
      <FilterChip
        active={focus.minDr === 12}
        label="DR12+"
        onClick={() =>
          onChange((f) => ({ ...f, minDr: f.minDr === 12 ? null : 12 }))
        }
      />
      {CODEC_CHIPS.map((codec) => {
        const on = focus.codecs.includes(codec);
        return (
          <FilterChip
            key={codec}
            active={on}
            label={codec}
            onClick={() =>
              onChange((f) => ({
                ...f,
                codecs: on
                  ? f.codecs.filter((c) => c !== codec)
                  : [...f.codecs, codec],
              }))
            }
          />
        );
      })}
      <div className="ml-auto flex items-center gap-1.5">
        {hasActiveFocus(focus) && (
          <>
            <Button
              variant="secondary"
              size="sm"
              className="h-7 text-[11px]"
              onClick={onSaveSmartPlaylist}
            >
              <Save className="h-3 w-3" strokeWidth={1.5} />
              <span>Save Smart Playlist</span>
            </Button>
            <Button
              variant="ghost"
              size="icon-sm"
              onClick={() => onChange(EMPTY_FOCUS)}
              title="Clear filters"
            >
              <X className="h-3.5 w-3.5" strokeWidth={1.5} />
            </Button>
          </>
        )}
      </div>
    </div>
  );
}

function FilterChip({
  label,
  active,
  onClick,
}: {
  label: string;
  active: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      className={cn(
        "rounded-full border px-2.5 py-0.5 text-[11px] font-medium transition-colors",
        active
          ? "border-[#818CF8]/60 bg-[#818CF8]/18 text-[#C7D2FE]"
          : "border-white/[0.08] bg-white/[0.03] text-[#8A8F98] hover:text-[#F3F4F6]",
      )}
    >
      {label}
    </button>
  );
}
