# Atomic agent and contributor guide

Atomic is a native macOS and Windows design app that works standalone on local project folders and also plugs into a wider creative harness. Designers work directly on the canvas; AI agents edit the same folder through `atomic --mcp`; Slate, Tabor, and `@cello-kit` code connect strictly through the plain files Atomic reads and writes. The invariants below protect that file boundary.

This guide is for developing Atomic itself. The app is written in Rust on the Rune UI framework, drawing with wgpu and Vello and handling layout, text, and geometry with Taffy, Parley, Skrifa, and Kurbo.

## Core Invariants
- **Zero compiler warnings in `atomic`** in both `cargo test` and `cargo build --release`.
- **`MemoVerifyMode::STRICT` must pass:** every field read inside a `rune::memo(...)` closure must be included in its version hash (`src/view/workspace.rs` `hash_scene`/`hash_node`/`hash_pack`, `src/view/editor.rs` `rail_ver`/`tools_ver`/`inspector_ver`/`foot_ver`).
- **Additive `atomic.json` & `style.json`:** never break existing project files; new fields use `#[serde(default, skip_serializing_if = ...)]`.
- **Plain-file boundary with Slate:** never link Slate crates or add an IPC daemon; integrate strictly via `style.json`, `--slate-context`, `--slate-inbox`, `--json-receipt`, and `Slate/<uuid>/`.
- **No secrets or personal data in git or fixtures.**

## Agentic Authoring (`atomic --mcp`)
Always prefer the native stdio MCP server over hand-editing `atomic.json`:
```bash
Atomic --mcp [project_dir]
```
- **18 transactional MCP tools:** `atomic_inspect`, `atomic_lint`, `atomic_create`, `atomic_edit`, `atomic_render`, `atomic_rollback`, `atomic_branch`, `atomic_flow_inspect`, `atomic_flow_edit`, `atomic_flow_attach_captures`, `atomic_source_search`, `atomic_source_import`, `atomic_inbox_pull`, `atomic_open`, `atomic_isometric`, `atomic_board`, `atomic_page`, `atomic_decide`.
- **Pages & Lifecycle Threads:** Page 0 is `atomic.json`; additional deliverables live under `pages/<slug>.json` indexed by `pages.json` and always share the project root's `style.json`, `components/`, `flow.json`, and `.atomic-session/threads/`. Always resolve project root via `crate::pages::project_root_for(&file)`.
- **Strict by default for agents:** pass `strict: true` on `atomic_create` / `atomic_edit` and `lintComponentMatrix: true` on `atomic_lint` before shipping components.
- Full reference & recipes: [docs/agent/mcp-reference.md](docs/agent/mcp-reference.md) and [docs/agent/workflows-and-safety.md](docs/agent/workflows-and-safety.md).

## Human Manual & Keymap
- Task guides: [docs/manual/index.md](docs/manual/index.md)
- Single-source keymap: `src/view/keymap.rs` ↔ [docs/manual/06-keymap.md](docs/manual/06-keymap.md)
