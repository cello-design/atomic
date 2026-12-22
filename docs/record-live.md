# Record live Atomic edits

Use a recorder-enabled Atomic build and a local ffmpeg executable with libx264 on PATH.

```sh
atomic "/path/to/Project" --record-live "/path/to/new take.mp4" --seconds 15 --fps 30 --size 1600x900
```

Windows PowerShell can wait for the GUI executable with a pipeline. Check the process exit code before using the movie.

```powershell
& '.\target\release\atomic.exe' 'C:\Work\Project' --record-live 'C:\Movies\new take.mp4' --seconds 15 --fps 30 --size 1600x900 | Out-Host
if ($LASTEXITCODE -ne 0) { throw "Atomic recording failed ($LASTEXITCODE)" }
```

The recorder runs in a separate process. Start it just before asking the agent to edit the same folder on the same machine. A separate MCP server or an open Atomic window can commit changes during capture. Use matching builds for the recorder and every client. Cursor filenames now use portable prefixes, including on NTFS. Each machine records its local copy. This feature does no synchronization or transfer.

## What appears in the movie

Rune draws Atomic's actual Design tab offscreen at scale 1. It shows the project and layer names, visible page labels, artwork, editor controls and matching on-disk agent presence. Check for sensitive information before sharing. Only use trusted projects, including their fonts, images and inherited styles. It never requests desktop pixels, audio, a browser, a camera or another app's window. Rune finishes native layout at the same timestamp before capture so the initial camera fits the actual viewport. Atomic animates only its own UI, including movement between compatible reported focus points and highlights at saved layer bounds. The encoder adds no frames, simulated input or scene transitions.

Pass one existing project directory or its root atomic.json. The recorder starts in a fresh single-tab editor, with an initial fit to the artwork. It stays on that canvas and preserves its camera across commits. It does not mirror unsaved actions, a visible window's pan/zoom, offscreen work, another page or a different machine. It skips Home, preference loading and saving, open requests, assistant recovery, the updater, cursor cleanup, and project saves. It never creates a project or a save lock. A missing style.json uses the in-memory editor default.

## Controls and limits

- Defaults are 15 seconds, 30 fps and 1600x900. Duration is finite from 0.1 to 3600 seconds. Frame rate is an integer from 1 to 60. Dimensions must be even, 1100–3840 wide and 720–2160 high. Frame count is the nearest whole frame, with at least one frame. Additional modes and duplicate options are errors.
- Choose a new .mp4 in an existing local APFS or NTFS directory outside the watched project. Rune streams to ffmpeg in a unique staging directory next to that file. Atomic creates the final name by hard link only after successful encoding. An existing name, even one created during recording, wins. A disk without hard-link support cannot publish the movie. A forced termination may leave a hidden .atomic-live-* directory.
- Startup and encoder shutdown add time. Rune waits for frame deadlines, starting at time zero. Slow rendering or encoding can extend wall time. The encoded frame count stays fixed. Use a smaller size or lower fps if rendering falls behind.
- The recorder checks artwork and style length and modification time on each frame. Valid changes with the same project ID replace the current revision. A busy or invalid project at launch fails. Later unreadable or invalid updates leave the last good frame in place until a valid revision arrives. An explicit saved projectId is required. Older projects without one would receive a different temporary ID on every load. Rapid commits between samples, changes preserving both timestamps and lengths, and asset-only changes can be missed. Use a local filesystem that supports native locks. A lockfile-only filesystem provides weaker coordination.
- Unset RUNE_MOTION_GATE, RUNE_FRAME_LOG, RUNE_LOOP_CHECK_LOG, RUNE_PAINT_KEEP_LOG, RUNE_METAL_CAPTURE, RUNE_READY_DIR, RUNE_INSPECT_SOCKET, RUNE_PIPELINE_CACHE, FFREPORT and OTEL_EXPORTER_OTLP_ENDPOINT to avoid auxiliary output or inspection. CLI usage errors exit 2 and capture failures exit 1. The Windows GUI build may hide diagnostics.

## Check after building on each platform

1. Run `cargo test --offline --locked record_live` and the regular desktop tests. Build the recorder-enabled binary. Confirm `ffmpeg -hide_banner -encoders` lists libx264.
2. Use a disposable existing project with a visible named shape. Start the example with a fresh output. A few seconds in, have an MCP agent move or recolor the shape, then commit a second change. Inspect the movie for the distinct updates and cursor activity. Only the explicit project should appear. Without the agent, confirm unchanged files and no new preferences, history, recents, sidecars or tree dumps.
3. Check the output with `ffprobe -v error -select_streams v:0 -show_entries stream=codec_name,width,height,r_frame_rate,nb_frames,duration -of json "new take.mp4"`. Expect H.264, 1600×900, 30/1, 450 frames and 15 seconds. Repeating the same command must fail and preserve the original movie. Try a missing project, a conflicting --export and a missing ffmpeg. Check normal launch, --mcp and --headless-png separately.
