# Install and connect Atomic with an AI agent

Give this prompt to Claude Code, Codex, Gemini CLI, Cursor, or another coding agent with shell access:

---

```text
Clone and build Atomic locally, then connect its built-in stdio MCP server (`atomic --mcp`) to my agent setup.

1. Check prerequisites: `rustc --version` (a recent stable Rust; 1.99 is tested) and `cargo --version`. On macOS, ensure Xcode Command Line Tools are installed; on Windows, ensure MSVC Build Tools are installed.
2. Clone `https://github.com/cello-design/atomic.git` into a clean local folder (for example `~/Projects/atomic` or `C:\Users\<me>\atomic`).
3. Run `cargo test` to verify all unit tests pass, then build the release binary with `cargo build --release`.
4. Smoke-test the built-in MCP server by sending an `initialize` and `tools/list` JSON-RPC request to `./target/release/atomic --mcp` (or `.\target\release\atomic.exe --mcp` on Windows) and confirm it reports 18 tools (including `atomic_decide`) and serves 11 embedded resources including `atomic://docs/mcp-reference`.
5. Register `atomic` as a stdio MCP server in my active agent client configuration pointing at the built release binary with argument `--mcp`. Do not modify any unrelated MCP servers or secrets.
6. Report the exact binary path, test count, and one sample prompt I can run to create my first Atomic project folder.
```
