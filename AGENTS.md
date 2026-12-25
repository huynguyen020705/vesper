# Vesper — Agent Operating Rules

## 1. Context Loading (Before Working)
- Always read `PROJECT_CONTEXT.md` **first** at the start of a task to understand architecture, file map, Tauri IPC commands/events, SQLite schema, conventions, and known gotchas.
- Do **not** scan the entire repository when `PROJECT_CONTEXT.md` already tells you where the relevant files live—read only the specific target files needed for the task.

## 2. Context Maintenance (After Finishing)
- Before concluding any task that modifies code or configuration, check whether your changes affect:
  - Directory/file map (added, renamed, or deleted modules)
  - Dependencies, toolchain versions, or CLI commands
  - Tauri IPC commands, events, channels, or shared Rust/TS types (watch the `snake_case` vs `camelCase` split)
  - SQLite schema or migrations
  - Architecture, threading, constraints, or items in Section 8 (Critical Constraints, Gotchas & Tech Debt — e.g., resolving a documented bug or introducing a new limitation)
- If yes, update **only the affected sections** of `PROJECT_CONTEXT.md` in the same task (concise, factual, strictly aligned with actual code—no marketing fluff).
- For purely internal or trivial edits (typos, styling tweaks, bug fixes that do not alter architecture, APIs, schemas, or tech debt), leave `PROJECT_CONTEXT.md` unchanged.

## 3. Core Project Invariants
- Keep `crate-type = ["rlib"]` and `[profile.dev.package."*"] opt-level = 3` in `src-tauri/Cargo.toml` (MinGW compatibility & real-time DSP speed).
- Real-time audio safety: zero heap allocations and zero blocking mutex locks inside `run_wasapi_render_loop` and `asio_buffer_switch`; every `unsafe` block needs a `// SAFETY:` comment.
- Reuse `platform::updater::build_https_agent()` for any opt-in HTTPS call (`ureq 3.6` with `native-tls` panics otherwise).
- Restrict frontend UI strictly to the 5-repo set: `shadcn/ui`, `lucide-react` (`strokeWidth={1.5}`), `cmdk`, `sonner`, and `vaul`.
