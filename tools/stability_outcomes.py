"""Offline end-to-end outcome contract & diagnostics test.

python tools/stability_outcomes.py <Atomic executable>
"""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def exercise(exe: Path, root: Path):
    project = root / "outcome-proj"
    project.mkdir()
    env = os.environ.copy()
    for key in (
        "LOCALAPPDATA",
        "APPDATA",
        "USERPROFILE",
        "HOME",
        "XDG_CONFIG_HOME",
        "ATOMIC_CONFIG_DIR",
        "ATOMIC_SECRET_DIR",
    ):
        folder = root / key
        folder.mkdir(exist_ok=True)
        env[key] = str(folder)
    env["ATOMIC_BENCH"] = "1"

    if sys.platform == "win32":
        base = root / "LOCALAPPDATA"
    elif sys.platform == "darwin":
        base = root / "HOME/Library/Application Support"
    else:
        base = root / "XDG_CONFIG_HOME"
    prefs = base / "Atomic/preferences.json"
    prefs.parent.mkdir(parents=True, exist_ok=True)
    prefs.write_text(json.dumps({"telemetry_enabled": True}), encoding="utf-8")
    telemetry_log = prefs.with_name("telemetry.jsonl")

    def call_sequence(*tools):
        calls = [
            (
                "initialize",
                dict(
                    protocolVersion="2025-03-26",
                    capabilities={},
                    clientInfo=dict(name="outcome-test", version="1"),
                ),
            )
        ]
        calls.extend(
            (
                "tools/call",
                dict(name="atomic_" + tool, arguments=dict(project=str(project), **params)),
            )
            for tool, params in tools
        )
        lines = [
            json.dumps(dict(jsonrpc="2.0", id=i, method=method, params=params))
            for i, (method, params) in enumerate(calls, 1)
        ]
        lines.insert(1, json.dumps(dict(jsonrpc="2.0", method="notifications/initialized")))
        child = subprocess.run(
            [str(exe), "--mcp"],
            input="\n".join(lines) + "\n",
            capture_output=True,
            text=True,
            encoding="utf-8",
            env=env,
            timeout=45,
            check=True,
            cwd=root,
        )
        results = [json.loads(line) for line in child.stdout.splitlines()]
        assert [r["id"] for r in results] == list(range(1, len(calls) + 1))
        return [r["result"] for r in results[1:]]

    def body_of(result):
        assert not result.get("isError"), str(result)[:300]
        return json.loads(result["content"][0]["text"])

    # 1. Create blocked by strict lint -> outcome=blocked, changed=false, retryable=false, action=fix_lint
    (lint_create_res,) = call_sequence(
        (
            "create",
            dict(
                ephemeral=True,
                strict=True,
                renderPng=False,
                ops=[
                    dict(op="add_frame", ref="f", label="Card", x=0, y=0, width=320, height=180, fill="bg"),
                    dict(
                        op="add_text",
                        parent="f",
                        label="Heading",
                        x=20,
                        y=20,
                        role="headline",
                        family="Inter",
                        content="Hello",
                    ),
                ],
            ),
        )
    )
    lint_create = body_of(lint_create_res)
    assert lint_create["committed"] is False
    assert lint_create["errorCode"] == "LINT_BLOCKED"
    assert lint_create["outcome"] == "blocked"
    assert lint_create["code"] == "LINT_BLOCKED"
    assert lint_create["changed"] is False
    assert lint_create["retryable"] is False
    assert lint_create["action"] == "fix_lint"
    assert lint_create_res["structuredContent"]["outcome"] == "blocked"
    assert not (project / "atomic.json").exists()

    # 2. Valid create -> outcome=committed, changed=true
    (created_res,) = call_sequence(
        (
            "create",
            dict(
                ephemeral=True,
                strict=True,
                renderPng=False,
                ops=[
                    dict(op="add_frame", ref="f", label="Card", x=0, y=0, width=320, height=180, fill="bg"),
                    dict(
                        op="add_shape",
                        parent="f",
                        label="Badge",
                        kind="Rectangle",
                        x=20,
                        y=20,
                        width=80,
                        height=40,
                        fill="accent",
                    ),
                ],
            ),
        )
    )
    created = body_of(created_res)
    assert created["committed"] is True
    assert created["outcome"] == "committed"
    assert created["changed"] is True
    assert created["retryable"] is False
    h1 = created["stateHash"]

    # Pin Badge.fill directly in atomic.json to trigger TASTE_PINNED on autonomous main edit.
    doc_path = project / "atomic.json"
    scene = json.loads(doc_path.read_text(encoding="utf-8"))
    pinned = False
    for slot in scene["nodes"]:
        node = slot.get("value") or {}
        if node.get("name") == "Badge" or node.get("frame_title") == "Badge":
            node["taste_pins"] = {"props": ["fill"]}
            pinned = True
    assert pinned, "Badge node not found in atomic.json"
    doc_path.write_text(json.dumps(scene), encoding="utf-8")
    pinned_bytes = doc_path.read_bytes()

    # 3. Edit conflict, taste pin, and repeated missing target leave file untouched.
    conflict_res, pin_res, bad1_res, bad2_res = call_sequence(
        ("edit", dict(expectedStateHash=h1, renderPng=False, ops=[dict(op="update_node", target="Badge", x=30)])),
        ("edit", dict(renderPng=False, ops=[dict(op="update_node", target="Badge", fill="#ff6600")])),
        ("edit", dict(renderPng=False, ops=[dict(op="update_node", target="AbsentLayer", x=10)])),
        ("edit", dict(renderPng=False, ops=[dict(op="update_node", target="AbsentLayer", x=10)])),
    )
    conflict = body_of(conflict_res)
    assert conflict["committed"] is False
    assert conflict["errorCode"] == "CONFLICT"
    assert conflict["outcome"] == "blocked"
    assert conflict["code"] == "CONFLICT"
    assert conflict["changed"] is False
    assert conflict["retryable"] is True
    assert conflict["safeToRetry"] is False
    assert conflict_res["structuredContent"]["safeToRetry"] is False
    assert conflict["action"] == "inspect_and_retry"

    pin = body_of(pin_res)
    assert pin["committed"] is False
    assert pin["errorCode"] == "TASTE_PINNED"
    assert pin["outcome"] == "blocked"
    assert pin["code"] == "TASTE_PINNED"
    assert pin["changed"] is False
    assert pin["retryable"] is False
    assert pin["action"] == "use_branch"

    for bad in (bad1_res, bad2_res):
        assert bad["isError"] is True
        legacy_text = bad["content"][0]["text"]
        assert isinstance(legacy_text, str) and legacy_text
        sc = bad["structuredContent"]
        assert sc["outcome"] == "invalid_input"
        assert sc["code"] == "TARGET_NOT_FOUND"
        assert sc["changed"] is False
        assert sc["retryable"] is False
        assert sc["action"] == "inspect_and_fix_input"
        assert sc["error"] == legacy_text
    assert doc_path.read_bytes() == pinned_bytes, "blocked or invalid edits mutated atomic.json"

    # 4. Branch, render, and rollback contracts.
    br_edit_res, diff_res, br_conflict_res, br_accept_res, render_mem_res, render_svg_res, rb_list_res, rb_err_res = (
        call_sequence(
            ("edit", dict(branch="alt-badge", renderPng=False, ops=[dict(op="update_node", target="Badge", x=40)])),
            ("branch", dict(action="diff", branch="alt-badge")),
            ("branch", dict(action="accept", branch="alt-badge", expectedStateHash=h1)),
            ("branch", dict(action="accept", branch="alt-badge")),
            ("render", dict(format="png")),
            ("render", dict(format="svg", outputPath="out/card.svg")),
            ("rollback", {}),
            ("rollback", dict(checkpoint="missing-checkpoint.json")),
        )
    )
    assert body_of(br_edit_res)["outcome"] == "committed"
    assert body_of(diff_res)["outcome"] == "read_only"
    assert body_of(diff_res)["changed"] is False
    br_conflict = body_of(br_conflict_res)
    assert br_conflict["outcome"] == "blocked" and br_conflict["code"] == "CONFLICT"
    assert br_conflict["action"] == "inspect_and_retry" and br_conflict["changed"] is False
    assert body_of(br_accept_res)["outcome"] == "committed" and body_of(br_accept_res)["changed"] is True
    assert body_of(render_mem_res)["outcome"] == "read_only" and body_of(render_mem_res)["changed"] is False
    assert body_of(render_svg_res)["outcome"] == "committed" and body_of(render_svg_res)["changed"] is True
    rb_list = body_of(rb_list_res)
    assert rb_list["outcome"] == "read_only" and rb_list["changed"] is False
    assert rb_err_res["isError"] is True
    assert rb_err_res["structuredContent"]["code"] == "TARGET_NOT_FOUND"
    assert rb_err_res["structuredContent"]["changed"] is False
    assert rb_err_res["structuredContent"]["retryable"] is False

    (rb_ok_res,) = call_sequence(("rollback", dict(checkpoint=rb_list["checkpoints"][0])))
    rb_ok = body_of(rb_ok_res)
    assert rb_ok["outcome"] == "committed" and rb_ok["changed"] is True

    # 5. Local diagnostics log separates mcp_blocked from mcp_error and leaks no paths or arguments.
    raw_log = telemetry_log.read_text(encoding="utf-8")
    assert str(root.name) not in raw_log
    assert "outcome-proj" not in raw_log
    assert "AbsentLayer" not in raw_log
    assert "missing-checkpoint" not in raw_log
    rows = [json.loads(line) for line in raw_log.splitlines()]
    blocked_rows = [r for r in rows if r["kind"] == "mcp_blocked"]
    error_rows = [r for r in rows if r["kind"] == "mcp_error"]
    assert any("LINT_BLOCKED" in r["detail"] for r in blocked_rows), blocked_rows
    assert any("CONFLICT" in r["detail"] for r in blocked_rows), blocked_rows
    assert any("TASTE_PINNED" in r["detail"] for r in blocked_rows), blocked_rows
    assert any("TARGET_NOT_FOUND" in r["detail"] for r in error_rows), error_rows

    print(
        "PASS outcome contract: create, edit, branch, render, rollback, "
        f"diagnostics ({len(blocked_rows)} blocked, {len(error_rows)} errors)"
    )


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as temp:
        exercise(Path(sys.argv[1]).resolve(), Path(temp))
