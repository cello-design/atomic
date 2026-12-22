#!/usr/bin/env python3
"""Can real agents read what Atomic answers? Run before each release.

  python3 tools/agents/reads-replies.py PATH_TO_ATOMIC [claude] [codex]

Uses your own signed-in Claude Code and Codex, one short turn each. A random word goes into a
layer, and the agent has to say it back using Atomic's MCP tools only. It also adds a frame with a
preview picture and has to say the id Atomic gave it. A client that hides part of a reply fails.
"""
import json, os, shutil, subprocess, sys, tempfile, uuid
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

exe = str(Path(sys.argv[1]).resolve())
clients = sys.argv[2:] or [c for c in ("claude", "codex") if shutil.which(c)]


def mcp(project, *calls):
    """Atomic's own answers, with no agent in between."""
    rows = [{"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "check", "version": "1"}}}]
    rows += [{"jsonrpc": "2.0", "id": i + 1, "method": "tools/call", "params": {"name": n, "arguments": a}} for i, (n, a) in enumerate(calls)]
    run = subprocess.run([exe, "--mcp", str(project)], input="".join(json.dumps(r) + "\n" for r in rows), capture_output=True, text=True, timeout=60)
    replies = {r["id"]: r for r in map(json.loads, run.stdout.splitlines()) if "id" in r}
    return [json.loads(replies[i + 1]["result"]["content"][0]["text"]) for i in range(len(calls))]


def check(client):
    home = Path(tempfile.mkdtemp(prefix="atomic-agent-"))
    project, word = home / "project", "canary-" + uuid.uuid4().hex[:10]
    made = mcp(project, ("atomic_create", {"project": str(project), "ephemeral": True, "strict": False, "renderPng": False, "ops": [
        {"op": "add_frame", "ref": "f", "label": "Card", "x": 0, "y": 0, "width": 400, "height": 200, "fill": "bg"},
        {"op": "add_text", "parent": "f", "label": "Secret", "content": word, "role": "body", "x": 20, "y": 20, "fill": "ink"}]}))[0]
    assert made["committed"], made
    ask = (f"Use only the atomic MCP tools, never a shell or files. Project: {project}\n"
           "1. Inspect it and find the text of the layer labelled Secret.\n"
           "2. In one atomic_edit call with renderPng true and strict false, add a 100 by 100 frame labelled Probe at x 600, y 0.\n"
           "Answer with one line of JSON: {\"secret\": the exact text, \"probeId\": the id Atomic's edit reply gave the new frame}. "
           "Write null for anything the replies did not show you. Do not guess.")
    if client == "claude":
        config = json.dumps({"mcpServers": {"atomic": {"command": exe, "args": ["--mcp", str(project)]}}})
        cmd = ["claude", "-p", "--setting-sources", "project", "--strict-mcp-config", "--mcp-config", config, "--no-session-persistence",
               "--allowedTools", "mcp__atomic", "--output-format", "stream-json", "--verbose"]
    else:
        cmd = ["codex", "exec", "--ignore-user-config", "--ephemeral", "--skip-git-repo-check", "--dangerously-bypass-approvals-and-sandbox",
               "-c", f"mcp_servers.atomic.command={json.dumps(exe)}", "-c", f"mcp_servers.atomic.args={json.dumps(['--mcp', str(project)])}", "--json", "-"]
    run = subprocess.run(cmd, input=ask, capture_output=True, text=True, timeout=240, cwd=home)
    said, cheated = "", False
    for line in run.stdout.splitlines():
        try:
            e = json.loads(line)
        except ValueError:
            continue
        said = e.get("result", said) if e.get("type") == "result" else said
        item = e.get("item") or {}
        said = item.get("text", said) if item.get("type") == "agent_message" else said
        cheated |= item.get("type") == "command_execution"
    (home / "stream.jsonl").write_text(run.stdout + run.stderr)
    try:
        got = json.loads(said[said.index("{"):said.rindex("}") + 1])
    except ValueError:
        return client, False, f"no answer: {said[:200] or run.stderr[-200:]!r}", home
    nodes = json.loads((project / "atomic.json").read_text())
    known = json.dumps(mcp(project, ("atomic_inspect", {"nodes": "all", "select": "Probe"}))[0])
    ok = got.get("secret") == word and got.get("probeId") is not None and json.dumps(got["probeId"]) in known and not cheated
    return client, ok and bool(nodes), f"{got}{' (used a shell)' if cheated else ''}, the word was {word}", home


with ThreadPoolExecutor() as pool:
    results = list(pool.map(check, clients))
for client, ok, why, home in results:
    print("ok  " if ok else "FAIL", client, why, "" if ok else home)
    if ok:
        shutil.rmtree(home)
sys.exit(not results or not all(r[1] for r in results))
