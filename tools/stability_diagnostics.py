"""Check opt-in and redaction against a running Atomic MCP binary in a disposable profile."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def exercise(exe, root):
    env = os.environ.copy()
    for key in ("LOCALAPPDATA", "APPDATA", "USERPROFILE", "HOME", "XDG_CONFIG_HOME",
                "ATOMIC_CONFIG_DIR", "ATOMIC_SECRET_DIR"):
        path = root / key
        path.mkdir()
        env[key] = str(path)
    if sys.platform == "win32":
        base = root / "LOCALAPPDATA"
    elif sys.platform == "darwin":
        base = root / "HOME/Library/Application Support"
    else:
        base = root / "XDG_CONFIG_HOME"
    prefs = base / "Atomic/preferences.json"
    prefs.parent.mkdir(parents=True)
    log = prefs.with_name("telemetry.jsonl")
    with subprocess.Popen([str(exe), "--mcp"], cwd=root, env=env, text=True,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as child:
        for i, settings in enumerate(({}, {"telemetry_opt_in": True},
                                      {"telemetry_enabled": True}, {"telemetry_enabled": False})):
            prefs.write_text(json.dumps(settings), encoding="utf8")
            for name in ("atomic_edit", "PRIVATE_TOOL"):
                params = dict(name=name, arguments=dict(project=str(root / "PRIVATE_DOC.json"),
                                                        prompt="PRIVATE_PROMPT", ops=[]))
                request = dict(jsonrpc="2.0", id=i, method="tools/call", params=params)
                print(json.dumps(request), file=child.stdin, flush=True)
                response = json.loads(child.stdout.readline())
                assert response["result"]["isError"] and response["id"] == i
            if i < 2:
                assert not log.exists()
            else:
                raw = log.read_text(encoding="utf8")
                assert "PRIVATE" not in raw and str(root.name) not in raw
                rows = [json.loads(line) for line in raw.splitlines()]
                assert [row["kind"] for row in rows] == ["mcp_error", "mcp_error"]
                assert [row["detail"].split()[0] for row in rows] == ["atomic_edit", "other"]
        child.stdin.close()
        assert child.wait(timeout=10) == 0
    print("PASS default off, legacy off, opt-in, live opt-out and redaction")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as temp:
        exercise(Path(sys.argv[1]).resolve(), Path(temp))
