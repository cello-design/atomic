#!/usr/bin/env python3
"""Atomic Private Sync Vault — lightweight, zero-dependency, content-addressed sync server.

Bind strictly to a private Tailscale/LAN IP (never 0.0.0.0 on the public internet).
Auth: Bearer token stored in ATOMIC_VAULT_TOKEN_FILE (or ATOMIC_VAULT_TOKEN env).
Storage:
  <data_dir>/blobs/<sha256[:2]>/<sha256>
  <data_dir>/projects/<projectId>/manifest.json
  <data_dir>/projects/<projectId>/revs/<rev>.json
  <data_dir>/index.json
"""

from __future__ import annotations

import argparse
import hashlib
import hmac
import http.server
import json
import os
import re
import socketserver
import tempfile
import threading
import time
from pathlib import Path
from typing import Any
from urllib.parse import parse_qs, urlparse

MAX_BLOB_BYTES = 32 * 1024 * 1024  # 32 MB per blob
MAX_MANIFEST_BYTES = 2 * 1024 * 1024
SAFE_ID_RE = re.compile(r"^[A-Za-z0-9_-]{1,64}$")
SHA256_RE = re.compile(r"^[0-9a-f]{64}$")


def atomic_write_bytes(path: Path, data: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp_name = tempfile.mkstemp(prefix=".tmp-", dir=str(path.parent))
    try:
        with os.fdopen(fd, "wb") as f:
            f.write(data)
            f.flush()
            os.fsync(f.fileno())
        os.replace(tmp_name, path)
    except Exception:
        try:
            os.unlink(tmp_name)
        except OSError:
            pass
        raise


def atomic_write_json(path: Path, obj: Any) -> None:
    raw = json.dumps(obj, separators=(",", ":"), sort_keys=True).encode("utf-8")
    atomic_write_bytes(path, raw)


def is_safe_rel_path(rel: str) -> bool:
    if not rel or len(rel) > 512 or "\\" in rel or rel.startswith("/"):
        return False
    parts = rel.split("/")
    for p in parts:
        if p in ("", ".", "..") or "\x00" in p:
            return False
    if parts[0] in (".atomic-history", ".atomic-generated", ".atomic-session", ".atomic-branches"):
        return False
    return True


class VaultStore:
    def __init__(self, data_dir: Path) -> None:
        self.root = data_dir
        self.blobs_dir = self.root / "blobs"
        self.projects_dir = self.root / "projects"
        self.index_path = self.root / "index.json"
        self.blobs_dir.mkdir(parents=True, exist_ok=True)
        self.projects_dir.mkdir(parents=True, exist_ok=True)
        self.lock = threading.RLock()
        if not self.index_path.is_file():
            self._rebuild_index_locked()

    def blob_path(self, digest: str) -> Path:
        return self.blobs_dir / digest[:2] / digest

    def has_blob(self, digest: str) -> bool:
        return SHA256_RE.match(digest) is not None and self.blob_path(digest).is_file()

    def put_blob(self, digest: str, data: bytes) -> bool:
        if SHA256_RE.match(digest) is None:
            return False
        actual = hashlib.sha256(data).hexdigest()
        if actual != digest:
            return False
        p = self.blob_path(digest)
        if not p.is_file():
            atomic_write_bytes(p, data)
        return True

    def get_blob(self, digest: str) -> bytes | None:
        if SHA256_RE.match(digest) is None:
            return None
        p = self.blob_path(digest)
        if not p.is_file():
            return None
        return p.read_bytes()

    def project_dir(self, pid: str) -> Path:
        return self.projects_dir / pid

    def load_manifest(self, pid: str, rev: int | None = None) -> dict[str, Any] | None:
        if SAFE_ID_RE.match(pid) is None:
            return None
        pdir = self.project_dir(pid)
        path = pdir / "manifest.json" if rev is None else pdir / "revs" / f"{rev}.json"
        if not path.is_file():
            return None
        try:
            return json.loads(path.read_text("utf-8"))
        except Exception:
            return None

    def _summary_of(self, m: dict[str, Any]) -> dict[str, Any]:
        files = m.get("files") or {}
        total_bytes = sum(int(v.get("size", 0)) for v in files.values() if isinstance(v, dict))
        return {
            "projectId": m.get("projectId", ""),
            "name": m.get("name", "Untitled"),
            "rev": int(m.get("rev", 0)),
            "updatedAtMs": int(m.get("updatedAtMs", 0)),
            "updatedBy": m.get("updatedBy", ""),
            "provider": m.get("provider", ""),
            "pageCount": int(m.get("pageCount", 1)),
            "thumbSha256": m.get("thumbSha256", ""),
            "fileCount": len(files),
            "totalBytes": total_bytes,
        }

    def _rebuild_index_locked(self) -> dict[str, Any]:
        items: list[dict[str, Any]] = []
        if self.projects_dir.is_dir():
            for child in self.projects_dir.iterdir():
                if not child.is_dir() or SAFE_ID_RE.match(child.name) is None:
                    continue
                m = self.load_manifest(child.name)
                if m is not None:
                    items.append(self._summary_of(m))
        items.sort(key=lambda x: x["updatedAtMs"], reverse=True)
        idx = {"version": 1, "projects": items}
        atomic_write_json(self.index_path, idx)
        return idx

    def read_index(self) -> dict[str, Any]:
        with self.lock:
            if self.index_path.is_file():
                try:
                    return json.loads(self.index_path.read_text("utf-8"))
                except Exception:
                    pass
            return self._rebuild_index_locked()

    def push_project(self, pid: str, body: dict[str, Any]) -> tuple[int, dict[str, Any]]:
        if SAFE_ID_RE.match(pid) is None:
            return 400, {"error": "invalid projectId"}
        files = body.get("files")
        if not isinstance(files, dict) or "atomic.json" not in files:
            return 400, {"error": "files map must include atomic.json"}

        clean_files: dict[str, dict[str, Any]] = {}
        needed_digests: set[str] = set()
        for rel, meta in files.items():
            if not isinstance(rel, str) or not is_safe_rel_path(rel) or not isinstance(meta, dict):
                return 400, {"error": f"invalid file entry: {rel}"}
            sha = meta.get("sha256")
            size = meta.get("size", 0)
            if not isinstance(sha, str) or SHA256_RE.match(sha) is None:
                return 400, {"error": f"invalid sha256 for {rel}"}
            clean_files[rel] = {"sha256": sha, "size": int(size)}
            needed_digests.add(sha)

        thumb_sha = str(body.get("thumbSha256") or "")
        if thumb_sha:
            if SHA256_RE.match(thumb_sha) is None:
                return 400, {"error": "invalid thumbSha256"}
            needed_digests.add(thumb_sha)

        base_rev = int(body.get("baseRev", 0))
        name = str(body.get("name") or pid).strip()[:120] or pid
        updated_by = str(body.get("updatedBy") or "").strip()[:80]
        provider = str(body.get("provider") or "").strip()[:40]
        page_count = max(1, int(body.get("pageCount", 1)))

        with self.lock:
            current = self.load_manifest(pid)
            cur_rev = int(current["rev"]) if current is not None else 0

            # If exact same content + metadata already at head, return idempotent success!
            if (
                current is not None
                and cur_rev == base_rev
                and current.get("files") == clean_files
                and current.get("thumbSha256", "") == thumb_sha
                and current.get("name") == name
                and current.get("provider", "") == provider
            ):
                return 200, {"ok": True, "unchanged": True, "rev": cur_rev, "manifest": current}

            if current is not None and base_rev != cur_rev:
                base_manifest = self.load_manifest(pid, base_rev) if base_rev > 0 else None
                return 409, {
                    "error": "conflict",
                    "currentRev": cur_rev,
                    "current": current,
                    "base": base_manifest,
                }

            missing = sorted(d for d in needed_digests if not self.has_blob(d))
            if missing:
                return 202, {"ok": False, "missingBlobs": missing}

            next_rev = cur_rev + 1
            now_ms = int(time.time() * 1000)
            manifest = {
                "projectId": pid,
                "name": name,
                "rev": next_rev,
                "updatedAtMs": now_ms,
                "updatedBy": updated_by,
                "provider": provider,
                "pageCount": page_count,
                "thumbSha256": thumb_sha,
                "files": clean_files,
            }
            pdir = self.project_dir(pid)
            atomic_write_json(pdir / "revs" / f"{next_rev}.json", manifest)
            atomic_write_json(pdir / "manifest.json", manifest)
            self._rebuild_index_locked()
            return 200, {"ok": True, "rev": next_rev, "manifest": manifest}


class ThreadedHTTPServer(socketserver.ThreadingMixIn, http.server.HTTPServer):
    daemon_threads = True
    allow_reuse_address = True


def make_handler(store: VaultStore, token: str):
    expected_auth = f"Bearer {token}".encode("utf-8")

    class Handler(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, fmt: str, *args: Any) -> None:
            pass  # Quiet by default; systemd captures errors only.

        def _send_json(self, code: int, obj: Any) -> None:
            raw = json.dumps(obj, separators=(",", ":")).encode("utf-8")
            self.send_response(code)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(raw)))
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(raw)

        def _send_bytes(self, code: int, data: bytes, ctype: str = "application/octet-stream") -> None:
            self.send_response(code)
            self.send_header("Content-Type", ctype)
            self.send_header("Content-Length", str(len(data)))
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(data)

        def _check_auth(self) -> bool:
            got = self.headers.get("Authorization", "").encode("utf-8")
            if not hmac.compare_digest(got, expected_auth):
                self._send_json(401, {"error": "unauthorized"})
                return False
            return True

        def _read_body(self, limit: int) -> bytes | None:
            try:
                length = int(self.headers.get("Content-Length", "0"))
            except ValueError:
                self._send_json(400, {"error": "invalid Content-Length"})
                return None
            if length < 0 or length > limit:
                self._send_json(413, {"error": "payload too large"})
                return None
            return self.rfile.read(length)

        def do_HEAD(self) -> None:
            if not self._check_auth():
                return
            parsed = urlparse(self.path)
            if parsed.path.startswith("/v1/blobs/"):
                digest = parsed.path[len("/v1/blobs/") :]
                if store.has_blob(digest):
                    size = store.blob_path(digest).stat().st_size
                    self.send_response(200)
                    self.send_header("Content-Length", str(size))
                    self.send_header("Connection", "close")
                    self.end_headers()
                    return
            self.send_response(404)
            self.send_header("Content-Length", "0")
            self.send_header("Connection", "close")
            self.end_headers()

        def do_GET(self) -> None:
            if not self._check_auth():
                return
            parsed = urlparse(self.path)
            path = parsed.path
            if path == "/v1/health":
                idx = store.read_index()
                self._send_json(200, {"ok": True, "projects": len(idx.get("projects", []))})
                return
            if path == "/v1/index":
                self._send_json(200, store.read_index())
                return
            if path.startswith("/v1/projects/"):
                pid = path[len("/v1/projects/") :]
                qs = parse_qs(parsed.query)
                rev_param = qs.get("rev", [None])[0]
                rev = int(rev_param) if rev_param and rev_param.isdigit() else None
                m = store.load_manifest(pid, rev)
                if m is None:
                    self._send_json(404, {"error": "not found"})
                else:
                    self._send_json(200, m)
                return
            if path.startswith("/v1/blobs/"):
                digest = path[len("/v1/blobs/") :]
                data = store.get_blob(digest)
                if data is None:
                    self._send_json(404, {"error": "blob not found"})
                else:
                    self._send_bytes(200, data)
                return
            self._send_json(404, {"error": "unknown endpoint"})

        def do_PUT(self) -> None:
            if not self._check_auth():
                return
            parsed = urlparse(self.path)
            if not parsed.path.startswith("/v1/blobs/"):
                self._send_json(404, {"error": "unknown endpoint"})
                return
            digest = parsed.path[len("/v1/blobs/") :]
            data = self._read_body(MAX_BLOB_BYTES)
            if data is None:
                return
            if not store.put_blob(digest, data):
                self._send_json(400, {"error": "sha256 mismatch or invalid digest"})
                return
            self._send_json(200, {"ok": True, "sha256": digest, "size": len(data)})

        def do_POST(self) -> None:
            if not self._check_auth():
                return
            parsed = urlparse(self.path)
            if parsed.path.startswith("/v1/projects/") and parsed.path.endswith("/push"):
                pid = parsed.path[len("/v1/projects/") : -len("/push")]
                raw = self._read_body(MAX_MANIFEST_BYTES)
                if raw is None:
                    return
                try:
                    body = json.loads(raw.decode("utf-8"))
                except Exception:
                    self._send_json(400, {"error": "invalid json"})
                    return
                if not isinstance(body, dict):
                    self._send_json(400, {"error": "expected object"})
                    return
                code, resp = store.push_project(pid, body)
                self._send_json(code, resp)
                return
            self._send_json(404, {"error": "unknown endpoint"})

    return Handler


def main() -> None:
    ap = argparse.ArgumentParser(description="Atomic Private Sync Vault server")
    ap.add_argument("--host", default=os.environ.get("ATOMIC_VAULT_HOST", "127.0.0.1"))
    ap.add_argument("--port", type=int, default=int(os.environ.get("ATOMIC_VAULT_PORT", "8788")))
    ap.add_argument("--data", default=os.environ.get("ATOMIC_VAULT_DATA", "/var/lib/atomic-vault"))
    ap.add_argument("--token-file", default=os.environ.get("ATOMIC_VAULT_TOKEN_FILE", ""))
    args = ap.parse_args()

    token = os.environ.get("ATOMIC_VAULT_TOKEN", "").strip()
    if not token and args.token_file:
        token = Path(args.token_file).read_text("utf-8").strip()
    if len(token) < 24:
        raise SystemExit("ATOMIC_VAULT_TOKEN or --token-file (>= 24 chars) is required")

    store = VaultStore(Path(args.data))
    httpd = ThreadedHTTPServer((args.host, args.port), make_handler(store, token))
    print(f"atomic-vault listening on http://{args.host}:{args.port} data={args.data}", flush=True)
    httpd.serve_forever()


if __name__ == "__main__":
    main()
