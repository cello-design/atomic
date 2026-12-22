# Run the editor offscreen

Use the MCP tools for document operations. Use the editor runner to exercise controls, shortcuts, gestures and layouts in the same Rune UI as the desktop app. Events go to a virtual window. No system cursor or accessibility service is required.

Run trusted scripts only. A script can save a real document, import files, change preferences or invoke configured integrations. For QA, use a disposable profile and project. The automated test below creates both. The runner is not a sandbox.

## Try a settings change

Save the following JSON as `events.json`.

```json
[
  {"t": 0.1, "type": "tap", "key": "grid"}
]
```

Run the command on a project copy.

```sh
atomic ./sample/atomic.json --scene settings --headless-script events.json --headless-png result.png --tree result.tree.json
```

Inspect the tree for the new Dot grid label. You can omit the script on a first run to discover control keys. Without an explicit tree path, Atomic places a tree beside the PNG.

## Draw and save

Omit `--scene settings` and use this script on a disposable canvas. Times are seconds. The default viewport is 1480 by 1000. The `cmd` modifier maps to the platform's primary shortcut modifier.

```json
[
  {"t": 0.1, "type": "type", "text": "r"},
  {"t": 0.3, "type": "drag", "x": 680, "y": 460, "dx": 110, "dy": 85, "dur": 0.25},
  {"t": 0.9, "type": "key", "cmd": true, "name": "s"}
]
```

Omit the save event for an in-memory preview. Ending the script needs no close event. An attempted close with pending edits reports an error instead of choosing a response on your behalf.

Supply one `--dialog-path PATH` per file or folder picker in order. A multi-file picker accepts one path per invocation. A missing or unused response returns an error. Desktop file reveals and manual launches are disabled. Check the exit code before using output files. A failed script does not undo earlier saves.

## Regression checks

```sh
python3 tools/stability_headless.py target/release/atomic
python3 tools/stability_mcp.py target/release/atomic
python3 tools/stability_diagnostics.py target/release/atomic
```

These checks exercise offscreen interaction, document persistence and local diagnostics. They cannot measure real desktop compositing, native modal behavior, display focus or the operating system's hung-window detection.
