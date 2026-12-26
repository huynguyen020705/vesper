//! Adaptive inverse-album color palette extractor for Vesper's Taskbar Dynamic Island.
//!
//! Computes the dominant hue and perceptual lightness of the active album cover on a tiny
//! 24×24 offscreen canvas, then derives a high-contrast complementary (opposite-color)
//! surface and harmonized lightning progress accents.

export interface IslandThemePalette {
  /** True when a dark monochrome cover inverts to a frosted light-platinum surface. */
  isLightSurface: boolean;
  /** Subtle tinted surface used when the pill is collapsed. */
  compactBg: string;
  /** Rich opposite-album gradient surface shown when the pill expands on hover. */
  hoverBg: string;
  /** Hairline border color harmonized with the opposite hue. */
  borderColor: string;
  /** Linear gradient fill behind the GPU-composited progress sweep. */
  progressFill: string;
  /** Complementary accent hex for seekbar, icons, and FFT bars. */
  accentHex: string;
  /** Bright complementary highlight tint flanking the pure-white lightning core. */
  accentBrightHex: string;
  /** Outer bloom RGBA for the lyrics-style lightning leading edge & seekbar thumb. */
  glowRgba: string;
  /** Mid-tone feather tint trailing behind the white lightning core. */
  featherMidRgba: string;
  /** Far atmospheric mist tint for the long comet-like tail fade-out. */
  featherTailRgba: string;
}

export const DEFAULT_ISLAND_PALETTE: IslandThemePalette = {
  isLightSurface: false,
  compactBg: "rgba(17, 19, 23, 0.95)",
  hoverBg:
    "linear-gradient(135deg, rgba(22, 24, 34, 0.96) 0%, rgba(17, 19, 23, 0.95) 55%, rgba(28, 30, 44, 0.96) 100%)",
  borderColor: "rgba(255, 255, 255, 0.10)",
  progressFill:
    "linear-gradient(90deg, rgba(99, 102, 241, 0.14) 0%, rgba(129, 140, 248, 0.28) 100%)",
  accentHex: "#818CF8",
  accentBrightHex: "#C7D2FE",
  glowRgba: "rgba(165, 180, 252, 0.94)",
  featherMidRgba: "rgba(199, 210, 254, 0.38)",
  featherTailRgba: "rgba(199, 210, 254, 0.13)",
};

const MAX_CACHE_ENTRIES = 64;
const paletteCache = new Map<string, IslandThemePalette>();

function clamp(v: number, min: number, max: number): number {
  return v < min ? min : v > max ? max : v;
}

function rgbToHsl(r: number, g: number, b: number): [number, number, number] {
  const rn = r / 255;
  const gn = g / 255;
  const bn = b / 255;
  const max = Math.max(rn, gn, bn);
  const min = Math.min(rn, gn, bn);
  const l = (max + min) / 2;
  if (max === min) return [0, 0, l];
  const d = max - min;
  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
  let h = 0;
  if (max === rn) {
    h = (gn - bn) / d + (gn < bn ? 6 : 0);
  } else if (max === gn) {
    h = (bn - rn) / d + 2;
  } else {
    h = (rn - gn) / d + 4;
  }
  return [h * 60, s, l];
}

function hslToRgb(h: number, s: number, l: number): [number, number, number] {
  const hue = ((h % 360) + 360) % 360;
  const sat = clamp(s, 0, 1);
  const lig = clamp(l, 0, 1);
  const c = (1 - Math.abs(2 * lig - 1)) * sat;
  const x = c * (1 - Math.abs(((hue / 60) % 2) - 1));
  const m = lig - c / 2;
  let rp = 0;
  let gp = 0;
  let bp = 0;
  if (hue < 60) [rp, gp, bp] = [c, x, 0];
  else if (hue < 120) [rp, gp, bp] = [x, c, 0];
  else if (hue < 180) [rp, gp, bp] = [0, c, x];
  else if (hue < 240) [rp, gp, bp] = [0, x, c];
  else if (hue < 300) [rp, gp, bp] = [x, 0, c];
  else [rp, gp, bp] = [c, 0, x];
  return [
    Math.round((rp + m) * 255),
    Math.round((gp + m) * 255),
    Math.round((bp + m) * 255),
  ];
}

function relativeLuminance(r: number, g: number, b: number): number {
  const toLinear = (v: number) => {
    const n = v / 255;
    return n <= 0.03928 ? n / 12.92 : Math.pow((n + 0.055) / 1.055, 2.4);
  };
  return 0.2126 * toLinear(r) + 0.7152 * toLinear(g) + 0.0722 * toLinear(b);
}

function rgbToHex(r: number, g: number, b: number): string {
  const hex = (v: number) => clamp(Math.round(v), 0, 255).toString(16).padStart(2, "0");
  return `#${hex(r)}${hex(g)}${hex(b)}`;
}

function rgba(rgb: [number, number, number], a: number): string {
  return `rgba(${rgb[0]}, ${rgb[1]}, ${rgb[2]}, ${a.toFixed(2)})`;
}

/** Clamps lightness downward until sRGB relative luminance `Y <= maxLuminance`. */
function clampHslForDarkSurface(
  h: number,
  s: number,
  startL: number,
  maxLuminance = 0.13,
): [number, number, number] {
  let l = clamp(startL, 0.08, 0.36);
  let rgb = hslToRgb(h, s, l);
  let guard = 0;
  while (relativeLuminance(rgb[0], rgb[1], rgb[2]) > maxLuminance && l > 0.06 && guard < 24) {
    l -= 0.015;
    rgb = hslToRgb(h, s, l);
    guard += 1;
  }
  return rgb;
}

function buildInversePalette(h: number, s: number, avgL: number): IslandThemePalette {
  // Achromatic / monochrome album covers invert lightness directly.
  if (s < 0.14) {
    if (avgL < 0.48) {
      // Dark B&W cover -> frosted light-platinum hover surface with dark ink.
      return {
        isLightSurface: true,
        compactBg: "rgba(17, 19, 23, 0.95)",
        hoverBg:
          "linear-gradient(135deg, rgba(226, 232, 240, 0.95) 0%, rgba(241, 245, 249, 0.94) 55%, rgba(219, 227, 238, 0.96) 100%)",
        borderColor: "rgba(15, 23, 42, 0.18)",
        progressFill:
          "linear-gradient(90deg, rgba(79, 70, 229, 0.14) 0%, rgba(99, 102, 241, 0.28) 100%)",
        accentHex: "#4F46E5",
        accentBrightHex: "#818CF8",
        glowRgba: "rgba(99, 102, 241, 0.88)",
        featherMidRgba: "rgba(129, 140, 248, 0.32)",
        featherTailRgba: "rgba(129, 140, 248, 0.10)",
      };
    }
    // Bright/white cover -> deep obsidian surface.
    return {
      isLightSurface: false,
      compactBg: "rgba(12, 14, 19, 0.95)",
      hoverBg:
        "linear-gradient(135deg, rgba(10, 12, 18, 0.97) 0%, rgba(16, 18, 26, 0.96) 55%, rgba(24, 26, 38, 0.96) 100%)",
      borderColor: "rgba(255, 255, 255, 0.14)",
      progressFill:
        "linear-gradient(90deg, rgba(99, 102, 241, 0.18) 0%, rgba(129, 140, 248, 0.34) 100%)",
      accentHex: "#818CF8",
      accentBrightHex: "#E0E7FF",
      glowRgba: "rgba(165, 180, 252, 0.94)",
      featherMidRgba: "rgba(199, 210, 254, 0.40)",
      featherTailRgba: "rgba(199, 210, 254, 0.14)",
    };
  }

  // Chromatic cover -> exact opposite (complementary) hue on the color wheel.
  const oppH = (h + 180) % 360;
  const oppSat = clamp(0.46 + s * 0.34, 0.44, 0.78);
  // Inverse lightness: brighter cover -> deeper opposite base; darker cover -> richer opposite tone.
  const baseL = clamp(0.31 - avgL * 0.18, 0.13, 0.30);

  const bgStart = clampHslForDarkSurface(oppH - 12, oppSat, baseL - 0.03, 0.11);
  const bgMid = clampHslForDarkSurface(oppH, oppSat * 1.05, baseL, 0.13);
  const bgEnd = clampHslForDarkSurface(oppH + 16, oppSat * 0.95, baseL + 0.02, 0.13);
  const compactTint = clampHslForDarkSurface(oppH, oppSat * 0.55, 0.11, 0.06);

  const accentRgb = hslToRgb(oppH, clamp(oppSat * 1.15, 0.62, 0.88), 0.70);
  const brightRgb = hslToRgb(oppH, clamp(oppSat * 0.95, 0.55, 0.85), 0.87);
  const borderRgb = hslToRgb(oppH, clamp(oppSat * 0.9, 0.50, 0.80), 0.68);
  const fillStartRgb = hslToRgb(oppH, oppSat, 0.58);
  const fillEndRgb = hslToRgb(oppH, clamp(oppSat * 1.1, 0.55, 0.90), 0.72);

  return {
    isLightSurface: false,
    compactBg: rgba(compactTint, 0.94),
    hoverBg: `linear-gradient(135deg, ${rgba(bgStart, 0.96)} 0%, ${rgba(bgMid, 0.95)} 55%, ${rgba(bgEnd, 0.96)} 100%)`,
    borderColor: rgba(borderRgb, 0.34),
    progressFill: `linear-gradient(90deg, ${rgba(fillStartRgb, 0.16)} 0%, ${rgba(fillEndRgb, 0.32)} 100%)`,
    accentHex: rgbToHex(accentRgb[0], accentRgb[1], accentRgb[2]),
    accentBrightHex: rgbToHex(brightRgb[0], brightRgb[1], brightRgb[2]),
    glowRgba: rgba(accentRgb, 0.94),
    featherMidRgba: rgba(brightRgb, 0.38),
    featherTailRgba: rgba(brightRgb, 0.13),
  };
}

function storeInCache(key: string, palette: IslandThemePalette): void {
  if (paletteCache.size >= MAX_CACHE_ENTRIES) {
    const oldest = paletteCache.keys().next().value;
    if (oldest !== undefined) paletteCache.delete(oldest);
  }
  paletteCache.set(key, palette);
}

/**
 * Extracts a complementary (opposite-color) UI palette from an album cover URL.
 * Falls back safely to `DEFAULT_ISLAND_PALETTE` on missing images or canvas errors.
 */
export async function extractInverseAlbumPalette(
  imageUrl: string | null,
): Promise<IslandThemePalette> {
  if (!imageUrl) return DEFAULT_ISLAND_PALETTE;
  const cached = paletteCache.get(imageUrl);
  if (cached) return cached;

  try {
    const img = new Image();
    img.crossOrigin = "anonymous";
    await new Promise<void>((resolve, reject) => {
      img.onload = () => resolve();
      img.onerror = () => reject(new Error("cover load failed"));
      img.src = imageUrl;
    });

    const size = 24;
    const canvas = document.createElement("canvas");
    canvas.width = size;
    canvas.height = size;
    const ctx = canvas.getContext("2d", { willReadFrequently: true });
    if (!ctx) return DEFAULT_ISLAND_PALETTE;

    ctx.drawImage(img, 0, 0, size, size);
    const { data } = ctx.getImageData(0, 0, size, size);

    let sumR = 0;
    let sumG = 0;
    let sumB = 0;
    let weightSum = 0;
    let totalL = 0;
    let opaqueCount = 0;

    for (let i = 0; i < data.length; i += 4) {
      const a = data[i + 3];
      if (a < 128) continue;
      const r = data[i];
      const g = data[i + 1];
      const b = data[i + 2];
      const [, s, l] = rgbToHsl(r, g, b);
      totalL += l;
      opaqueCount += 1;

      // Down-weight near-black/near-white borders so actual album hues dominate.
      const midtoneBoost = 1 - Math.abs(l - 0.5) * 1.45;
      const weight = (0.08 + s * s * 2.4) * Math.max(0.15, midtoneBoost);
      sumR += r * weight;
      sumG += g * weight;
      sumB += b * weight;
      weightSum += weight;
    }

    if (opaqueCount === 0 || weightSum <= 0) {
      return DEFAULT_ISLAND_PALETTE;
    }

    const avgL = totalL / opaqueCount;
    const domR = sumR / weightSum;
    const domG = sumG / weightSum;
    const domB = sumB / weightSum;
    const [h, s] = rgbToHsl(domR, domG, domB);

    const palette = buildInversePalette(h, s, avgL);
    storeInCache(imageUrl, palette);
    return palette;
  } catch {
    return DEFAULT_ISLAND_PALETTE;
  }
}
