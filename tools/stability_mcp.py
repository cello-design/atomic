"""Offline end-to-end regression test. python tools/stability_mcp.py <Atomic executable>"""
import base64
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def exercise(exe, root, name):
    project = root / name
    project.mkdir()
    env = os.environ.copy()
    for key in ("HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "ATOMIC_CONFIG_DIR",
                "ATOMIC_SECRET_DIR", "XDG_CONFIG_HOME"):
        folder = root / key
        folder.mkdir(exist_ok=True)
        env[key] = str(folder)
    env["ATOMIC_BENCH"] = "1"

    def run(*tools):
        calls = [("initialize", dict(protocolVersion="2025-03-26", capabilities={},
                                     clientInfo=dict(name="offline-test", version="1"))),
                 ("tools/list", {})]
        calls.extend(("tools/call", dict(name="atomic_"+tool,
                                         arguments=dict(project=str(project), **params)))
                     for tool, params in tools)
        lines = [json.dumps(dict(jsonrpc="2.0", id=i, method=method, params=params))
                 for i, (method, params) in enumerate(calls, 1)]
        lines.insert(1, json.dumps(dict(jsonrpc="2.0", method="notifications/initialized")))
        child = subprocess.run([exe, "--mcp"], input="\n".join(lines)+"\n",
                               capture_output=True, text=True, encoding="utf-8", env=env,
                               timeout=45, check=True, cwd=root)
        results = [json.loads(line) for line in child.stdout.splitlines()]
        assert [r["id"] for r in results] == list(range(1, len(calls)+1))
        assert results[0]["result"]["protocolVersion"] == "2025-03-26"
        names = {tool["name"] for tool in results[1]["result"]["tools"]}
        assert all("atomic_"+tool in names for tool, _ in tools)
        return [r["result"] for r in results[2:]]

    def passed(r):
        assert not r.get("isError"), str(r)[:240]

    def png(result):
        passed(result)
        data = next(item["data"] for item in result["content"] if item["type"] == "image")
        image = base64.b64decode(data, validate=True)
        assert image.startswith(b"\x89PNG\r\n\x1a\n")
        return image

    frame = dict(op="add_frame", label="Poster", x=0, y=0, width=300, height=200, fill="bg")
    created, before = run(("create", dict(ephemeral=True, strict=True, renderPng=False,
                                         ops=[frame])), ("render", {}))
    passed(created)
    original = png(before)
    file = project / "atomic.json"
    saved = file.read_bytes()
    change = dict(op="update_node", target="Poster", fill="#FBA734")
    bad, inspect, dry, lint = run(
        ("edit", dict(strict=True, ops=[change, dict(op="update_node", target="Absent", x=10)])),
        ("inspect", {}), ("edit", dict(strict=True, dryRun=True, ops=[change])),
        ("lint", dict(skipDrafts=False)))
    assert bad.get("isError")
    for reply in (inspect, dry, lint):
        passed(reply)
    assert file.read_bytes() == saved, "failed batch or dry run wrote the document"
    edit, after = run(("edit", dict(strict=True, ops=[change])), ("render", {}))
    passed(edit)
    assert file.read_bytes() != saved
    changed = png(after)
    assert changed != original and png(run(("render", {}))[0]) == changed
    print("PASS", ascii(name), "strict create, failed batch, recovery, dry run, lint, edit, render, reopen")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as temp:
        for folder in ("plain", "studio.v2", "Logo études 2.1"):
            exercise(Path(sys.argv[1]).resolve(), Path(temp), folder)
