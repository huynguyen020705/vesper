import { useCallback, useEffect, useRef, useState } from "react";

/**
 * Reveals the right-side alphabet rail while scrolling or hovering the right edge,
 * and smoothly hides it again after `hideDelayMs` of inactivity.
 */
export function useScrollRailVisibility(hideDelayMs = 1400) {
  const [scrolling, setScrolling] = useState(false);
  const [hovering, setHovering] = useState(false);
  const timerRef = useRef<number | null>(null);

  const clearTimer = useCallback(() => {
    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current);
      timerRef.current = null;
    }
  }, []);

  const triggerScroll = useCallback(() => {
    setScrolling(true);
    clearTimer();
    timerRef.current = window.setTimeout(() => {
      setScrolling(false);
      timerRef.current = null;
    }, hideDelayMs);
  }, [clearTimer, hideDelayMs]);

  useEffect(() => clearTimer, [clearTimer]);

  return {
    visible: scrolling || hovering,
    triggerScroll,
    setHovering,
  };
}
