"""Drive the editor using only offscreen events. No GUI automation or live profiles."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def check(exe, root):
    env = os.environ.copy()
    for key in ("HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "ATOMIC_CONFIG_DIR",
                "ATOMIC_SECRET_DIR", "XDG_CONFIG_HOME"):
        path = root / key
        path.mkdir()
        env[key] = str(path)
    env["ATOMIC_BENCH"] = "1"
    project = root / "sample"
    project.mkdir()
    args = dict(project=str(project), strict=True, ephemeral=True, renderPng=False,
                ops=[dict(op="add_frame", label="Poster", x=0, y=0, width=300, height=200, fill="bg")])
    request = dict(jsonrpc="2.0", id=1, method="tools/call", params=dict(name="atomic_create", arguments=args))
    result = subprocess.run([exe, "--mcp"], input=json.dumps(request)+"\n", cwd=root,
                            env=env, text=True, capture_output=True, check=True, timeout=30)
    assert not json.loads(result.stdout)["result"]["isError"]
    doc = project / "atomic.json"
    original = doc.read_bytes()

    def replay(name, events, *flags, error=None):
        script = root / (name+".json")
        png = root / (name+".png")
        tree = root / (name+".tree.json")
        script.write_text(json.dumps(events), encoding="utf8")
        command = [exe, doc, "--headless-script", script, "--headless-png", png, "--tree", tree, *flags]
        run = subprocess.run(command, capture_output=True, cwd=root, env=env, timeout=45)
        if error:
            assert run.returncode != 0 and error in run.stderr, (name, run.returncode, run.stderr[-500:])
            return
        assert run.returncode == 0, (name, run.stderr[-500:])
        assert png.read_bytes().startswith(b"\x89PNG\r\n\x1a\n")
        return json.dumps(json.loads(tree.read_bytes()), ensure_ascii=False)

    before = replay("before", [], "--scene", "settings")
    after = replay("toggle", [dict(t=0.1, type="tap", key="grid")], "--scene", "settings")
    assert "Dot grid · On" in before and "Dot grid · Off" in after
    replay("invalid", [dict(type="invalid-operation")], error=b"invalid-operation")
    open_project = [dict(t=0.1, type="key", name="o", cmd=True)]
    replay("no-picker", open_project, error=b"--dialog-path")
    replay("picker", open_project, "--dialog-path", str(project))
    assert doc.read_bytes() == original
    draw = [dict(t=0.1, type="type", text="r"),
            dict(t=0.3, type="drag", x=680, y=460, dx=110, dy=85, dur=0.25)]
    def shortcut(name):
        return dict(t=0.9, type="key", name=name, cmd=True)
    replay("unsaved", draw + [shortcut("w")], error=b"unsaved changes")
    assert doc.read_bytes() == original
    replay("undo", draw + [shortcut("z"), dict(t=1.2, type="key", name="s", cmd=True)])
    assert json.loads(doc.read_bytes())["nodes"] == json.loads(original)["nodes"]
    replay("save", draw + [shortcut("s")])
    assert doc.read_bytes() != original and b"Rectangle" in doc.read_bytes()
    replay("reopen", [])
    request["params"] = dict(name="atomic_inspect", arguments=dict(project=str(project)))
    result = subprocess.run([exe, "--mcp"], input=json.dumps(request)+"\n", cwd=root,
                            env=env, text=True, capture_output=True, check=True, timeout=30)
    assert not json.loads(result.stdout)["result"]["isError"] and "Rectangle" in result.stdout
    print("PASS headless drawing, unsaved close guard, undo, explicit save and reopen")
    print("PASS headless settings, tree, PNG, invalid events, missing and supplied picker, original unchanged")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as temp:
        check(Path(sys.argv[1]).resolve(), Path(temp))
