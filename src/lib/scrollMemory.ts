const scrollPositions = new Map<string, number>();

/** Returns the last saved vertical scroll offset (`px`) for `key`, or `0`. */
export function getSavedScroll(key: string): number {
  return scrollPositions.get(key) ?? 0;
}

/** Records the vertical scroll offset (`px`) for `key` without triggering React renders. */
export function saveScroll(key: string, top: number): void {
  scrollPositions.set(key, Math.max(0, top));
}

/** Resets the saved vertical scroll offset for `key` (e.g. when a search filter changes). */
export function clearSavedScroll(key: string): void {
  scrollPositions.delete(key);
}
