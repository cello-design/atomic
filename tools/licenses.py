#!/usr/bin/env python3
"""Write one license file for the downloads: python3 tools/licenses.py LICENSES.txt

Covers Atomic, the adapted works, the bundled fonts and every Rust library in the
macOS, Windows and Linux builds. Needs the libraries fetched already (cargo fetch).
Set CARGO to use another cargo command."""
import json
import os
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TARGETS = ["aarch64-apple-darwin", "x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu"]
NAMES = ("license", "licence", "copying", "notice", "unlicense")


def shipped(target):
    """The packages built into the app on one target. Test-only ones are left out."""
    out = subprocess.run(
        [os.environ.get("CARGO", "cargo"), "metadata", "--format-version", "1", "--locked",
         "--offline", "--filter-platform", target],
        cwd=ROOT, capture_output=True, check=True).stdout
    data = json.loads(out)
    packages = {p["id"]: p for p in data["packages"]}
    nodes = {n["id"]: n for n in data["resolve"]["nodes"]}
    todo, seen = [data["resolve"]["root"]], set()
    while todo:
        node = todo.pop()
        if node in seen:
            continue
        seen.add(node)
        todo += [d["pkg"] for d in nodes[node]["deps"]
                 if any(k["kind"] != "dev" for k in d["dep_kinds"])]
    # Rune's patched copies in deps/rune/vendor have no source but keep their own licenses.
    return [packages[i] for i in seen
            if packages[i]["source"] or "/vendor/" in packages[i]["manifest_path"].replace("\\", "/")]


def folder(manifest):
    if len(manifest) > 2 and manifest[1] == ":" and os.name != "nt":
        manifest = "/mnt/" + manifest[0].lower() + manifest[2:].replace("\\", "/")
    return Path(manifest).parent


def main():
    parts = [ROOT / "LICENSE", ROOT / "THIRD_PARTY_NOTICES.md", ROOT / "licenses/Apache-2.0.txt",
             ROOT / "deps/rune/LICENSE", ROOT / "deps/rune/THIRD_PARTY_NOTICES.md",
             *sorted((ROOT / "assets/fonts").glob("*/OFL.txt"))]
    out = [f"===== {p.relative_to(ROOT).as_posix()} =====\n\n{p.read_text(encoding='utf-8').strip()}\n" for p in parts]
    crates = {(p["name"], p["version"]): p for t in TARGETS for p in shipped(t)}
    texts, missing = {}, []
    for (name, version), p in sorted(crates.items()):
        label = f"{name} {version} ({p['license'] or 'see license file'})"
        files = [f for f in sorted(folder(p["manifest_path"]).iterdir())
                 if f.is_file() and f.name.lower().startswith(NAMES)]
        if not files:
            missing.append(f"{label} {p['repository'] or ''}".rstrip())
        for f in files:
            text = f.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip()
            texts.setdefault(text, []).append(label)
    out.append("===== Rust libraries =====\n")
    for text, users in texts.items():
        out.append("Used by:\n" + "\n".join(f"- {u}" for u in dict.fromkeys(users)) + f"\n\n{text}\n")
    if missing:
        out.append("These libraries name their license but ship no license file:\n"
                   + "\n".join(f"- {m}" for m in missing) + "\n")
    Path(sys.argv[1]).write_text("\n".join(out), encoding="utf-8")
    print(f"{len(crates)} Rust libraries, {len(missing)} without a license file")


if __name__ == "__main__":
    main()
