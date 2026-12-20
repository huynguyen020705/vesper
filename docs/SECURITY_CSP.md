# Vesper Security & Content Security Policy (CSP)

## Active CSP (`src-tauri/tauri.conf.json`)

```
default-src 'self';
img-src 'self' asset: http://asset.localhost data: blob:;
style-src 'self' 'unsafe-inline';
font-src 'self' data:;
connect-src 'self' ipc: http://ipc.localhost
```

## Offline Asset Guarantees

- **Zero external font or CDN origins:** `Inter` (variable weight `100–900`) and `JetBrains Mono` (variable weight `100–800`) are bundled locally under `src/assets/fonts/` (`vietnamese`, `latin-ext`, and `latin` `.woff2` subsets, ~207 KB total) and declared via local `@font-face` rules in `src/styles/globals.css`. Both `https://fonts.googleapis.com` and `https://fonts.gstatic.com` have been removed from `index.html` and the CSP.
- **Scoped `assetProtocol`:** `assetProtocol.scope` is restricted to `["$APPCACHE/covers/**"]`, preventing arbitrary host-filesystem reads via `asset:` URLs while keeping album artwork working across Library, Album, Player Bar, Now Playing, and Windows SMTC.
- **Strict script policy:** `script-src` inherits `default-src 'self'`, disallowing inline scripts, `eval`, and remote script origins.
- **Strict connect policy:** Only Tauri IPC (`ipc:` / `http://ipc.localhost`) is permitted from the WebView. Optional user-triggered actions (such as manual LRCLIB `.lrc` lookup and opt-in update checks) execute in the Rust backend only when explicitly requested by the user.

## Why `'unsafe-inline'` Remains in `style-src`

`'unsafe-inline'` is scoped **strictly** to `style-src` (not `script-src` or `default-src`) because:

1. **Application runtime inline styles (9 sites in `src/`):**
   - `src/components/drawers/LyricsQueueDrawer.tsx` (lines 100, 114, 152, 157, 164): 60fps per-frame lyrics sweep gradients, clip-path/mask progress, and leading-edge glow computed from playback position.
   - `src/components/library/AlphabetRail.tsx` (line 192): dynamic vertical HUD indicator position (`top: ${hudTopPercent}%`).
   - `src/components/library/TrackListVirtual.tsx` (lines 138, 155): `@tanstack/react-virtual` total container height and `translateY` row transforms.
   - `src/components/visualizer/SpectrogramCanvas.tsx` (line 83): `imageRendering: "auto"` canvas rendering attribute.
2. **UI library runtime `<style>` / `style` attributes:** `radix-ui` Popper positioning, `vaul` drawer transforms/scale effects, and `sonner` toast stacking/animation inject dynamic inline styles and runtime `<style>` elements that cannot be replaced with static nonces inside a static Vite SPA bundle served by Tauri.

Removing `'unsafe-inline'` from `style-src` would break virtualized track scrolling, drawer animations, toast positioning, and 60fps word-synced lyrics rendering. Keeping it isolated to `style-src` preserves full UI functionality with zero weakening of script execution or network isolation.
