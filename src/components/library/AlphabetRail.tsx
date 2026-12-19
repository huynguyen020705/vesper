import { memo, useCallback, useRef, useState } from "react";
import { cn } from "@/lib/utils";

export const ALPHABET = [
  "#",
  "A",
  "B",
  "C",
  "D",
  "E",
  "F",
  "G",
  "H",
  "I",
  "J",
  "K",
  "L",
  "M",
  "N",
  "O",
  "P",
  "Q",
  "R",
  "S",
  "T",
  "U",
  "V",
  "W",
  "X",
  "Y",
  "Z",
] as const;

/**
 * Normalizes Vietnamese & Unicode diacritics (`Đ → D`, `Á → A`, etc.) and returns
 * the uppercase index letter (`A–Z`) or `"#"` for digits/symbols.
 */
export function getIndexLetter(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed) return "#";
  const first = trimmed[0]
    .replace(/[đĐ]/g, "D")
    .normalize("NFD")
    .replace(/[\u0300-\u036f]/g, "")
    .toUpperCase();
  return first >= "A" && first <= "Z" ? first : "#";
}

interface AlphabetRailProps {
  availableLetters: Set<string>;
  activeLetter: string | null;
  visible: boolean;
  onSelectLetter: (letter: string) => void;
  onHoverChange?: (hovering: boolean) => void;
  className?: string;
}

/**
 * Auto-hiding right-side `# / A–Z` quick-jump and pointer-scrubbing index rail.
 * Hidden while idle; slides in smoothly on scroll or right-edge hover with a glowing
 * Twilight Indigo active-letter pill and floating HUD indicator.
 */
export const AlphabetRail = memo(function AlphabetRail({
  availableLetters,
  activeLetter,
  visible,
  onSelectLetter,
  onHoverChange,
  className,
}: AlphabetRailProps) {
  const railRef = useRef<HTMLDivElement | null>(null);
  const lastEmittedRef = useRef<string | null>(null);
  const [scrubLetter, setScrubLetter] = useState<string | null>(null);

  const pickNearestAvailable = useCallback(
    (target: string): string | null => {
      if (availableLetters.has(target)) return target;
      const idx = ALPHABET.indexOf(target as (typeof ALPHABET)[number]);
      if (idx < 0) return null;
      for (let i = idx + 1; i < ALPHABET.length; i++) {
        if (availableLetters.has(ALPHABET[i])) return ALPHABET[i];
      }
      for (let i = idx - 1; i >= 0; i--) {
        if (availableLetters.has(ALPHABET[i])) return ALPHABET[i];
      }
      return null;
    },
    [availableLetters],
  );

  const handlePointerAt = useCallback(
    (clientY: number) => {
      const rail = railRef.current;
      if (!rail) return;
      const rect = rail.getBoundingClientRect();
      if (rect.height <= 0) return;
      const ratio = Math.max(0, Math.min(0.9999, (clientY - rect.top) / rect.height));
      const idx = Math.floor(ratio * ALPHABET.length);
      const rawLetter = ALPHABET[idx];
      const resolved = pickNearestAvailable(rawLetter);
      if (resolved) {
        setScrubLetter(resolved);
        if (lastEmittedRef.current !== resolved) {
          lastEmittedRef.current = resolved;
          onSelectLetter(resolved);
        }
      }
    },
    [onSelectLetter, pickNearestAvailable],
  );

  if (availableLetters.size <= 1) return null;

  const displayLetter = scrubLetter ?? activeLetter;
  const activeIdx = displayLetter
    ? ALPHABET.indexOf(displayLetter as (typeof ALPHABET)[number])
    : -1;
  const isShown = visible || scrubLetter !== null;
  const hudTopPercent =
    activeIdx >= 0 ? ((activeIdx + 0.5) / ALPHABET.length) * 100 : 50;

  return (
    <>
      {/* Invisible slim hover zone along the right edge to summon the rail smoothly */}
      <div
        onMouseEnter={() => onHoverChange?.(true)}
        onMouseLeave={() => onHoverChange?.(false)}
        className="pointer-events-auto absolute inset-y-0 right-0 z-10 w-5"
        aria-hidden
      />

      <div
        onMouseEnter={() => onHoverChange?.(true)}
        onMouseLeave={() => onHoverChange?.(false)}
        className={cn(
          "absolute inset-y-0 right-2.5 z-20 flex items-center pb-24 pt-3 transition-all duration-200 ease-out select-none",
          isShown
            ? "opacity-100 translate-x-0 pointer-events-auto"
            : "opacity-0 translate-x-3 pointer-events-none",
          className,
        )}
      >
        <div
          ref={railRef}
          onPointerDown={(e) => {
            e.currentTarget.setPointerCapture(e.pointerId);
            lastEmittedRef.current = null;
            handlePointerAt(e.clientY);
          }}
          onPointerMove={(e) => {
            if (e.buttons === 1) {
              handlePointerAt(e.clientY);
            }
          }}
          onPointerUp={() => {
            setScrubLetter(null);
            lastEmittedRef.current = null;
          }}
          onPointerCancel={() => {
            setScrubLetter(null);
            lastEmittedRef.current = null;
          }}
          className="relative flex max-h-full w-6 flex-col items-center justify-between rounded-full border border-white/[0.1] bg-[#111317]/92 py-2 shadow-[0_12px_36px_rgba(0,0,0,0.72)] backdrop-blur-md touch-none cursor-pointer"
          aria-label="Alphabetical quick jump"
        >
          {ALPHABET.map((letter, idx) => {
            const available = availableLetters.has(letter);
            const isActive = idx === activeIdx;
            const isNeighbor = activeIdx >= 0 && Math.abs(idx - activeIdx) === 1;
            return (
              <span
                key={letter}
                className={cn(
                  "flex h-[15px] w-[15px] items-center justify-center rounded-full text-[9px] leading-none tabular-mono transition-all duration-150",
                  isActive
                    ? "bg-[#818CF8] text-[#0A0B0D] font-bold scale-125 shadow-[0_0_12px_rgba(129,140,248,0.8)]"
                    : isNeighbor && available
                      ? "text-[#E5E7EB] font-semibold scale-110"
                      : available
                        ? "text-[#8A8F98] font-medium hover:text-[#F3F4F6]"
                        : "text-[#2E323B]",
                )}
              >
                {letter}
              </span>
            );
          })}

          {/* Floating active-letter HUD pill tracking the current letter while scrolling/scrubbing */}
          {displayLetter && isShown && (
            <div
              style={{ top: `${hudTopPercent}%` }}
              className="pointer-events-none absolute right-9 -translate-y-1/2 flex h-11 w-11 items-center justify-center rounded-xl border border-[#818CF8]/45 bg-[#111317]/95 text-[20px] font-semibold tabular-mono text-[#F3F4F6] shadow-[0_10px_32px_rgba(0,0,0,0.8),0_0_18px_rgba(129,140,248,0.28)] backdrop-blur-md transition-[top] duration-100 ease-out"
            >
              {displayLetter}
            </div>
          )}
        </div>
      </div>
    </>
  );
});
