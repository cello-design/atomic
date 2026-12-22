# Security Policy

## Local-first posture

Atomic runs locally on your machine with no cloud account, no telemetry, and no background network calls.

- **Path safety:** Project saves, asset imports (`images/`), font registration (`fonts/`), and `.atomic-branches/` enforce path-traversal and symlink checks so operations stay inside the active project folder.
- **Sourcing adapters:** Optional visual/UI sourcing adapters (`Are.na`, `Wikimedia`, `HTTPS URL`, or a configured catalog) use HTTPS-only requests with bounded timeouts and payload limits. Atomic never bypasses authentication or CAPTCHAs.
- **Shader validation:** Custom WGSL materials are validated with `naga` before compiling on the GPU, with last-known-good fallback.
- **Opt-in visual decision checks:** `atomic_lint(visualCheck: true)` is strictly opt-in (default `false`) and the only network call lint can make. It fails closed when no key is set, enforces a local `$10/mo` hard spend cap (`$8/mo` warning), and passes API keys over HTTPS via `curl --config -` stdin so keys never appear on argv, on disk, in logs, or in the spend ledger.
- **Pairing:** Pairing one Mac with one PC is off until you list both Tailscale addresses in `~/.atomic-devices.json` and start sharing. The PC listens only on its own Tailscale address and only accepts a connection from the Mac address you listed. Tailscale encrypts the traffic. There is no pairing token, password or prompt: while you are sharing, any program on the paired computer can connect, read and change the open project, and ask this computer to render. Pair only computers you trust, and stop sharing when you are done.

## Reporting a vulnerability

Please report security issues privately by opening a GitHub Security Advisory on the repository (or emailing the maintainer listed in the GitHub profile) rather than posting exploit details in a public issue. Include reproduction steps, platform, and affected file or MCP tool.
