//! Shared zero-bloat encoding, escaping, and monotonic timestamp helpers used across
//! MCP, HTML exporters (`article`, `deck_export`, `journey`), branches, and history checkpoints.

use std::fs;
use std::io::{self, Read as _};
use std::net::IpAddr;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static HISTORY_CLOCK: AtomicU64 = AtomicU64::new(0);

/// Single-pass HTML attribute & text escaping.
pub(crate) fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 8);
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Escapes `<`, `>`, and `&` inside embedded `<script type="application/json">` blocks
/// so untrusted JSON strings can never close a `<script>` tag.
pub(crate) fn escape_script_json(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 16);
    for ch in raw.chars() {
        match ch {
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            _ => out.push(ch),
        }
    }
    out
}

/// Standard RFC 4648 base64 encoder (no external crate needed).
pub(crate) fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// Monotonic wall-clock epoch milliseconds.
pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Strictly monotonic microsecond key for `.atomic-history/` checkpoint filenames (`<micros>-<pid>`).
pub(crate) fn history_key() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_micros() as u64)
        .unwrap_or(0);
    let mut prev = HISTORY_CLOCK.load(Ordering::Relaxed);
    loop {
        let next = now.max(prev.saturating_add(1));
        match HISTORY_CLOCK.compare_exchange_weak(prev, next, Ordering::Relaxed, Ordering::Relaxed)
        {
            Ok(_) => return format!("{next}-{}", std::process::id()),
            Err(cur) => prev = cur,
        }
    }
}

/// Returns a [`std::process::Command`] configured with `CREATE_NO_WINDOW` on Windows
/// so background subprocesses never flash a black console window over the GUI.
#[allow(dead_code)]
pub(crate) fn quiet_command<S: AsRef<std::ffi::OsStr>>(program: S) -> std::process::Command {
    #[allow(unused_mut)]
    let mut cmd = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Returns `true` if `name` (or its stem before the first `.`) is a Windows reserved device name.
fn is_windows_device_name(name: &str) -> bool {
    let trimmed = name.trim_end_matches([' ', '.']);
    let stem = trimmed.split('.').next().unwrap_or(trimmed);
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// Rejects Windows UNC (`\\host\share`, `//host/share`, `\\?\`, `\\.\`), NUL bytes,
/// and Windows reserved device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1..9`, `LPT1..9`).
pub fn is_unc_or_device_path(p: &Path) -> bool {
    if p.as_os_str().as_encoded_bytes().contains(&0) {
        return true;
    }
    let raw = p.to_string_lossy();
    if raw.starts_with(r"\\") || raw.starts_with("//") {
        return true;
    }
    for comp in p.components() {
        match comp {
            Component::Prefix(prefix) => {
                use std::path::Prefix;
                if matches!(
                    prefix.kind(),
                    Prefix::UNC(..)
                        | Prefix::VerbatimUNC(..)
                        | Prefix::Verbatim(..)
                        | Prefix::VerbatimDisk(..)
                        | Prefix::DeviceNS(..)
                ) {
                    return true;
                }
            }
            Component::Normal(seg) => {
                let s = seg.to_string_lossy();
                for part in s.split(['/', '\\']) {
                    if !part.is_empty() && is_windows_device_name(part) {
                        return true;
                    }
                }
            }
            _ => {}
        }
    }
    false
}

/// Walks existing path components from `root` to `target` using `symlink_metadata`
/// (never following symlinks) and returns an error if any component is a symlink.
pub fn reject_symlink_chain(root: &Path, target: &Path) -> Result<(), String> {
    if is_unc_or_device_path(root) || is_unc_or_device_path(target) {
        return Err("UNC or device paths are not allowed".into());
    }
    let rel = if target.is_absolute() {
        if let Ok(r) = target.strip_prefix(root) {
            Some(r)
        } else if let Ok(canon_root) = fs::canonicalize(root) {
            target.strip_prefix(&canon_root).ok()
        } else {
            None
        }
    } else {
        Some(target)
    };

    if let Some(rel_path) = rel {
        let mut cur = root.to_path_buf();
        match fs::symlink_metadata(&cur) {
            Ok(m) if m.file_type().is_symlink() => {
                return Err(format!("Refusing symlink root path: {}", cur.display()));
            }
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(format!("Cannot inspect path {}: {e}", cur.display())),
        }
        for comp in rel_path.components() {
            match comp {
                Component::CurDir => continue,
                Component::ParentDir => {
                    cur.pop();
                }
                Component::Normal(seg) => {
                    cur.push(seg);
                }
                Component::RootDir | Component::Prefix(_) => {
                    return Err(format!("Unexpected path prefix in {}", target.display()));
                }
            }
            match fs::symlink_metadata(&cur) {
                Ok(m) if m.file_type().is_symlink() => {
                    return Err(format!("Refusing symlink path component: {}", cur.display()));
                }
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => break,
                Err(e) => return Err(format!("Cannot inspect path {}: {e}", cur.display())),
            }
        }
        Ok(())
    } else {
        match fs::symlink_metadata(target) {
            Ok(m) if m.file_type().is_symlink() => {
                Err(format!("Refusing symlink path: {}", target.display()))
            }
            Ok(_) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("Cannot inspect path {}: {e}", target.display())),
        }
    }
}

/// Rejects UNC/device paths and symlinks, canonicalizes `root` and `candidate`,
/// and verifies that `canonical_candidate` resides inside `canonical_root`.
pub fn confine_existing_file(root: &Path, candidate: &Path) -> Result<PathBuf, String> {
    if is_unc_or_device_path(root) || is_unc_or_device_path(candidate) {
        return Err("UNC or device paths are not allowed".into());
    }
    let resolved = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        root.join(candidate)
    };
    reject_symlink_chain(root, &resolved)?;
    let meta = fs::symlink_metadata(&resolved)
        .map_err(|e| format!("Cannot read {}: {e}", resolved.display()))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(format!(
            "Path must be a regular non-symlink file: {}",
            resolved.display()
        ));
    }
    let canonical_root = fs::canonicalize(root)
        .map_err(|e| format!("Cannot resolve root {}: {e}", root.display()))?;
    let canonical_candidate = fs::canonicalize(&resolved)
        .map_err(|e| format!("Cannot resolve file {}: {e}", resolved.display()))?;
    if !canonical_candidate.starts_with(&canonical_root) {
        return Err(format!(
            "Path escapes allowed root directory: {}",
            candidate.display()
        ));
    }
    // Not the canonical path: on Windows that starts with `\\?\`, which the file readers refuse.
    Ok(resolved)
}

/// Ensures `root.join(rel)` exists as a real non-symlink directory confined within `root`.
pub(crate) fn ensure_non_symlink_dir(root: &Path, rel: &Path) -> Result<PathBuf, String> {
    if is_unc_or_device_path(root) || is_unc_or_device_path(rel) {
        return Err("UNC or device paths are not allowed".into());
    }
    if rel.is_absolute()
        || !rel
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return Err(format!("Invalid relative directory: {}", rel.display()));
    }
    let dir = root.join(rel);
    reject_symlink_chain(root, &dir)?;
    fs::create_dir_all(&dir).map_err(|e| format!("Create directory {} failed: {e}", dir.display()))?;
    reject_symlink_chain(root, &dir)?;
    let meta = fs::symlink_metadata(&dir)
        .map_err(|e| format!("Inspect directory {} failed: {e}", dir.display()))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(format!("Expected non-symlink directory: {}", dir.display()));
    }
    Ok(dir)
}

/// The largest project, page or saved version the app opens.
pub(crate) const MAX_SCENE_BYTES: u64 = 256 * 1024 * 1024;
/// The largest flow or board file.
pub(crate) const MAX_SIDE_FILE_BYTES: u64 = 32 * 1024 * 1024;

/// `fs::read` that refuses a file over `max_bytes` instead of filling memory with it.
pub(crate) fn read_limited(path: &Path, max_bytes: u64) -> io::Result<Vec<u8>> {
    let file = fs::File::open(path)?;
    let size = file.metadata()?.len();
    let mut buf = Vec::with_capacity(size.min(max_bytes) as usize);
    if size <= max_bytes {
        file.take(max_bytes + 1).read_to_end(&mut buf)?;
    }
    if size > max_bytes || buf.len() as u64 > max_bytes {
        let limit = max_bytes / (1024 * 1024);
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("the file is larger than {limit} MB")));
    }
    Ok(buf)
}

/// Reads a regular non-symlink file with a hard byte cap to prevent OOM DoS.
pub(crate) fn read_file_bounded(path: &Path, max_bytes: u64) -> Result<Vec<u8>, String> {
    if is_unc_or_device_path(path) {
        return Err(format!("UNC or device path rejected: {}", path.display()));
    }
    let meta = fs::symlink_metadata(path)
        .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    if meta.file_type().is_symlink() {
        return Err(format!("Refusing symlink file: {}", path.display()));
    }
    if !meta.is_file() {
        return Err(format!("Not a regular file: {}", path.display()));
    }
    if meta.len() > max_bytes {
        return Err(format!(
            "File {} exceeds {} byte limit",
            path.display(),
            max_bytes
        ));
    }
    let file =
        fs::File::open(path).map_err(|e| format!("Cannot open {}: {e}", path.display()))?;
    let mut buf = Vec::with_capacity((meta.len() as usize).min(max_bytes as usize));
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    if buf.len() as u64 > max_bytes {
        return Err(format!(
            "File {} exceeds {} byte limit",
            path.display(),
            max_bytes
        ));
    }
    Ok(buf)
}

fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, _, _] = v4.octets();
            let is_cgnat = a == 100 && (b & 0b1100_0000) == 64;
            let is_zero_net = a == 0;
            let is_reserved = a >= 240;
            !(v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || is_cgnat
                || is_zero_net
                || is_reserved)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public_ip(IpAddr::V4(v4));
            }
            let [s0, s1, s2, .., s6, s7] = v6.segments();
            let v4 = |hi: u16, lo: u16| {
                let ([a, b], [c, d]) = (hi.to_be_bytes(), lo.to_be_bytes());
                is_public_ip(IpAddr::from([a, b, c, d]))
            };
            // Addresses that carry an IPv4 address inside: NAT64, 6to4 and the old compatible form.
            if s0 == 0x64 && s1 == 0xff9b {
                return s2 == 0 && v4(s6, s7);
            }
            if s0 == 0x2002 {
                return v4(s1, s2);
            }
            if v6.segments()[..6] == [0; 6] {
                return v4(s6, s7);
            }
            let is_ula = (s0 & 0xfe00) == 0xfc00;
            let is_link_local = (s0 & 0xffc0) == 0xfe80;
            let is_site_local = (s0 & 0xffc0) == 0xfec0;
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || is_ula
                || is_link_local
                || is_site_local)
        }
    }
}

/// Validates that `raw` is a public `https://` URL:
/// - requires `https://`
/// - rejects whitespace, CR/LF, control chars, NUL, backslashes, and userinfo (`user:pass@`)
/// - rejects `localhost`, `*.local`, `*.internal`, and literal private/loopback/link-local/metadata IPs.
pub fn validate_public_https_url(raw: &str) -> Result<(), String> {
    if raw.is_empty() || raw.len() > 2048 {
        return Err("URL must be non-empty and <= 2048 bytes".into());
    }
    if raw.as_bytes().contains(&0)
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
        || raw.contains('\\')
    {
        return Err("URL contains invalid whitespace, control, or backslash characters".into());
    }
    let Some(rest) = raw.strip_prefix("https://") else {
        return Err("URL must use https://".into());
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() {
        return Err("URL missing host".into());
    }
    if authority.contains('@') {
        return Err("URL must not contain credentials or userinfo".into());
    }
    let host = if let Some(after_open) = authority.strip_prefix('[') {
        let Some(close) = after_open.find(']') else {
            return Err("Malformed IPv6 host in URL".into());
        };
        let ipv6_host = &after_open[..close];
        let trailing = &after_open[close + 1..];
        if !trailing.is_empty() {
            let Some(port_str) = trailing.strip_prefix(':') else {
                return Err("Malformed host/port in URL".into());
            };
            if port_str.is_empty() || port_str.parse::<u16>().is_err() {
                return Err("Invalid port in URL".into());
            }
        }
        ipv6_host
    } else if let Some((h, port_str)) = authority.split_once(':') {
        if port_str.is_empty() || port_str.parse::<u16>().is_err() {
            return Err("Invalid port in URL".into());
        }
        h
    } else {
        authority
    };
    if host.is_empty() || host.contains("..") {
        return Err("Invalid host in URL".into());
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        if !is_public_ip(ip) {
            return Err(format!("URL host IP {ip} is not publicly routable"));
        }
        return Ok(());
    }
    let normalized = host.trim_end_matches('.').to_ascii_lowercase();
    if normalized.is_empty()
        || normalized == "localhost"
        || normalized.ends_with(".localhost")
        || normalized.ends_with(".local")
        || normalized.ends_with(".internal")
        || normalized.ends_with(".localdomain")
    {
        return Err(format!("URL host '{host}' is not a public host"));
    }
    // Reject single-label numeric/hex/octal IP obfuscations (e.g. `2130706433` or `0x7f000001`).
    let last_label = normalized.rsplit('.').next().unwrap_or("");
    if last_label.chars().all(|c| c.is_ascii_digit())
        || last_label
            .strip_prefix("0x")
            .is_some_and(|hex| !hex.is_empty() && hex.chars().all(|c| c.is_ascii_hexdigit()))
    {
        return Err(format!("Numeric or obfuscated IP host '{host}' is not allowed"));
    }
    Ok(())
}

const MAX_REDIRECTS: usize = 3;
/// Room after the body for the status line and the next address.
const REPLY_TAIL: u64 = 8 * 1024;

/// A GET from the public web.
pub(crate) struct WebGet<'a> {
    pub url: &'a str,
    pub accept: &'a str,
    pub bearer: Option<&'a str>,
    pub max_bytes: usize,
    /// The person typed this server into their settings, so it may be on their own network.
    pub own_server: bool,
}

#[derive(Debug)]
struct WebReply {
    body: Vec<u8>,
    status: u16,
    next: String,
}

/// Downloads `get.url` with the system `curl`. Every hop must be a public address, curl connects to
/// the address that was checked, and the download stops at the size limit.
pub(crate) fn fetch_public(get: &WebGet) -> Result<Vec<u8>, String> {
    fetch_with(get, &resolve_host, &|url, pin, bearer| curl_once(get, url, pin, bearer))
}

fn host_and_port(url: &str) -> Result<(String, u16), String> {
    validate_public_https_url(url)?;
    let rest = &url["https://".len()..];
    let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    let (host, port) = match authority.rfind(':').filter(|i| !authority[*i..].contains(']')) {
        Some(i) => (&authority[..i], authority[i + 1..].parse().map_err(|_| "Invalid port in URL")?),
        None => (authority, 443),
    };
    // curl reads these spellings its own way, so the address it uses could differ from the one checked.
    if host.ends_with('.') || host.contains('%') || !host.is_ascii() {
        return Err(format!("URL host '{host}' is not a plain host name"));
    }
    Ok((host.to_ascii_lowercase(), port))
}

fn resolve_host(host: &str, port: u16) -> Result<Vec<IpAddr>, String> {
    use std::net::ToSocketAddrs;
    (host, port)
        .to_socket_addrs()
        .map(|found| found.map(|a| a.ip()).collect())
        .map_err(|e| format!("Could not find '{host}': {e}"))
}

type Resolve<'a> = &'a dyn Fn(&str, u16) -> Result<Vec<IpAddr>, String>;
type Send<'a> = &'a dyn Fn(&str, Option<&str>, Option<&str>) -> Result<WebReply, String>;

fn fetch_with(get: &WebGet, resolve: Resolve, send: Send) -> Result<Vec<u8>, String> {
    let first = host_and_port(get.url)?;
    let mut url = get.url.to_owned();
    for _ in 0..=MAX_REDIRECTS {
        let at = host_and_port(&url)?;
        let same = at == first;
        let (host, port) = &at;
        let literal = host.starts_with('[') || host.parse::<IpAddr>().is_ok();
        let pin = if literal || (get.own_server && same) {
            None
        } else {
            let found = resolve(host, *port)?;
            if found.is_empty() || !found.iter().all(|ip| is_public_ip(*ip)) {
                return Err(format!("'{host}' is not on the public internet"));
            }
            let list: Vec<String> = found
                .iter()
                .map(|ip| if ip.is_ipv6() { format!("[{ip}]") } else { ip.to_string() })
                .collect();
            Some(format!("{host}:{port}:{}", list.join(",")))
        };
        let reply = send(&url, pin.as_deref(), get.bearer.filter(|_| same))?;
        if reply.body.len() > get.max_bytes {
            return Err(too_big(get.max_bytes));
        }
        match reply.status {
            200..=299 => return Ok(reply.body),
            300..=399 if !reply.next.is_empty() => url = reply.next,
            code => return Err(format!("Request failed (HTTP {code})")),
        }
    }
    Err("Request failed: too many redirects".into())
}

fn too_big(max: usize) -> String {
    format!("The download is larger than {} KB", max / 1024)
}

/// Splits curl's output into the body and the `status next-address` line, reading no further than
/// the limit allows.
fn read_reply(out: impl io::Read, max: usize) -> Result<WebReply, String> {
    let cap = max as u64 + REPLY_TAIL;
    let mut body = Vec::new();
    out.take(cap).read_to_end(&mut body).map_err(|e| format!("Download failed: {e}"))?;
    if body.len() as u64 >= cap {
        return Err(too_big(max));
    }
    let cut = body.iter().rposition(|b| *b == b'\n').ok_or("Download failed: no answer")?;
    let tail = String::from_utf8_lossy(&body[cut + 1..]).into_owned();
    body.truncate(cut);
    let (status, next) = tail.split_once(' ').unwrap_or((&tail, ""));
    Ok(WebReply {
        body,
        status: status.parse().map_err(|_| "Download failed: no answer")?,
        next: next.trim().to_owned(),
    })
}

fn curl_once(get: &WebGet, url: &str, pin: Option<&str>, bearer: Option<&str>) -> Result<WebReply, String> {
    use std::io::Write as _;
    use std::process::Stdio;
    let mut cmd = quiet_command(if cfg!(windows) { "curl.exe" } else { "curl" });
    cmd.args(["-fsS", "--globoff", "--proto", "=https", "--max-redirs", "0", "--max-time", "15"]);
    cmd.args(["--max-filesize", &get.max_bytes.to_string()]);
    cmd.args(["-H", "User-Agent: AtomicDesignStudio/0.1 (+https://atomic.local)"]);
    cmd.args(["-H", &format!("Accept: {}", get.accept)]);
    cmd.args(["-w", "\n%{http_code} %{redirect_url}"]);
    if let Some(pin) = pin {
        cmd.args(["--resolve", pin]);
    }
    // The token goes through stdin so it never shows in the process list.
    cmd.args(["--config", "-", "--url", url]);
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Failed to invoke curl: {e}"))?;
    if let (Some(mut stdin), Some(tok)) = (child.stdin.take(), bearer) {
        let quoted = tok.replace('\\', "\\\\").replace('"', "\\\"");
        let _ = stdin.write_all(format!("header = \"Authorization: Bearer {quoted}\"\n").as_bytes());
    }
    let reply = read_reply(child.stdout.take().ok_or("Failed to read from curl")?, get.max_bytes);
    if reply.is_err() {
        let _ = child.kill();
    }
    let done = child.wait_with_output().map_err(|e| format!("Failed waiting for curl: {e}"))?;
    if !done.status.success() {
        let why = String::from_utf8_lossy(&done.stderr);
        if !why.trim().is_empty() {
            return Err(format!("Request failed: {}", why.trim().chars().take(200).collect::<String>()));
        }
    }
    reply
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_tools_never_flash_a_console_on_windows() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut folders = vec![src];
        while let Some(folder) = folders.pop() {
            for path in std::fs::read_dir(folder).unwrap().flatten().map(|e| e.path()) {
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|x| x == "rs") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    for program in ["\"curl", "curl_bin()", "\"cmd\""] {
                        let loud = format!("Command::new({program}");
                        assert!(!text.contains(&loud), "{} runs {program} with a visible console", path.display());
                    }
                }
            }
        }
    }

    #[test]
    fn unc_and_device_paths_are_rejected() {
        for bad in [
            r"\\attacker.invalid\share\leak.png",
            "//attacker.invalid/share/leak.png",
            r"\\?\C:\Windows\System32",
            r"\\.\PhysicalDrive0",
            "CON",
            "nul.txt",
            "dir/COM1.json",
            "dir/lpt9",
            "safe\0hidden.png",
        ] {
            assert!(is_unc_or_device_path(Path::new(bad)), "should reject {bad}");
        }
        assert!(!is_unc_or_device_path(Path::new("images/hero.png")));
        assert!(!is_unc_or_device_path(Path::new("/tmp/atomic-test/project/atomic.json")));
    }

    #[test]
    fn public_https_url_blocks_ssrf_targets() {
        assert!(validate_public_https_url("https://example.com/assets/hero.png").is_ok());
        assert!(validate_public_https_url("https://decision.cello.design/v1/decisions").is_ok());
        for bad in [
            "http://example.com/plain",
            "https://127.0.0.1/admin",
            "https://127.0.0.2:8443/admin",
            "https://169.254.169.254/latest/meta-data/",
            "https://10.0.0.1/internal",
            "https://172.16.0.5/internal",
            "https://192.168.1.1/router",
            "https://100.64.0.1/cgnat",
            "https://0.0.0.0/zero",
            "https://[::1]/secret",
            "https://[fc00::1]/ula",
            "https://[fe80::1]/link",
            "https://[::ffff:127.0.0.1]/mapped",
            "https://localhost:8443/secret",
            "https://service.local/api",
            "https://metadata.google.internal/computeMetadata/v1/",
            "https://user:pass@example.com/a",
            "https://example.com/a\r\nb",
            "https://example.com/a b",
            "https://2130706433/int-ip",
        ] {
            assert!(validate_public_https_url(bad).is_err(), "should reject {bad}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn symlink_escape_is_rejected() {
        use std::os::unix::fs::symlink;
        let base = std::env::temp_dir().join(format!(
            "atomic-enc-symlink-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let root = base.join("proj");
        let outside = base.join("outside");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let secret = outside.join("secret.txt");
        fs::write(&secret, b"secret").unwrap();
        let link = root.join("link.txt");
        symlink(&secret, &link).unwrap();

        assert!(reject_symlink_chain(&root, &link).is_err());
        assert!(confine_existing_file(&root, &link).is_err());
        assert!(confine_existing_file(&root, &secret).is_err());

        let inside = root.join("ok.txt");
        fs::write(&inside, b"ok").unwrap();
        assert!(confine_existing_file(&root, &inside).is_ok());

        let _ = fs::remove_dir_all(base);
    }

    fn get(url: &str) -> WebGet<'_> {
        WebGet { url, accept: "*/*", bearer: Some("tok"), max_bytes: 1000, own_server: false }
    }

    fn reply(status: u16, next: &str) -> Result<WebReply, String> {
        Ok(WebReply { body: b"hi".to_vec(), status, next: next.into() })
    }

    #[test]
    fn web_fetches_refuse_names_and_redirects_to_private_addresses() {
        let names = |host: &str, _: u16| -> Result<Vec<IpAddr>, String> {
            Ok(match host {
                "good.example" | "cdn.example" => vec!["93.184.216.34".parse().unwrap()],
                // One private answer is enough to refuse the name.
                "mixed.example" => vec!["93.184.216.34".parse().unwrap(), "10.0.0.8".parse().unwrap()],
                _ => vec!["127.0.0.1".parse().unwrap()],
            })
        };
        let sent = std::cell::RefCell::new(Vec::new());
        let send = |url: &str, pin: Option<&str>, bearer: Option<&str>| {
            sent.borrow_mut().push((url.to_owned(), pin.map(str::to_owned), bearer.map(str::to_owned)));
            match url {
                "https://good.example/private" => reply(302, "https://inside.example/"),
                "https://good.example/metadata" => reply(302, "https://169.254.169.254/"),
                "https://good.example/plain" => reply(302, "http://good.example/"),
                "https://good.example/cdn" => reply(302, "https://cdn.example/a.png"),
                "https://good.example/loop" => reply(302, "https://good.example/loop"),
                _ => reply(200, ""),
            }
        };
        for bad in ["https://inside.example/", "https://mixed.example/", "https://good.example./", "https://g%6fod.example/"] {
            assert!(fetch_with(&get(bad), &names, &send).is_err(), "{bad}");
        }
        assert!(sent.borrow().is_empty(), "nothing is sent to a refused host");
        for bad in ["private", "metadata", "plain", "loop"] {
            assert!(fetch_with(&get(&format!("https://good.example/{bad}")), &names, &send).is_err(), "{bad}");
        }
        assert!(sent.borrow().iter().all(|(url, ..)| url.starts_with("https://good.example/")));

        // A public redirect works, connects to the checked address and leaves the token behind.
        sent.borrow_mut().clear();
        assert_eq!(fetch_with(&get("https://good.example/cdn"), &names, &send).unwrap(), b"hi");
        let last = sent.borrow().last().cloned().unwrap();
        assert_eq!(last, ("https://cdn.example/a.png".into(), Some("cdn.example:443:93.184.216.34".into()), None));
        assert_eq!(sent.borrow()[0].2.as_deref(), Some("tok"));

        // A server the person set up may be on their own network, but may not send us elsewhere on it.
        let own = |url| WebGet { own_server: true, ..get(url) };
        assert!(fetch_with(&own("https://box.example/"), &names, &send).is_ok());
        assert!(fetch_with(&own("https://good.example/private"), &names, &send).is_err());
    }

    #[test]
    fn web_fetches_stop_reading_at_the_size_limit() {
        struct Endless(u64);
        impl io::Read for Endless {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                buf.fill(b'x');
                self.0 += buf.len() as u64;
                Ok(buf.len())
            }
        }
        let mut endless = Endless(0);
        assert!(read_reply(&mut endless, 1000).unwrap_err().contains("larger"));
        assert!(endless.0 <= 1000 + REPLY_TAIL, "read {} bytes", endless.0);

        let ok = read_reply(&b"line\nbody\n302 https://a.example/x"[..], 1000).unwrap();
        assert_eq!((ok.body.as_slice(), ok.status, ok.next.as_str()), (&b"line\nbody"[..], 302, "https://a.example/x"));
    }

    #[test]
    fn private_addresses_inside_ipv6_are_not_public() {
        for bad in ["::127.0.0.1", "64:ff9b::10.0.0.1", "64:ff9b:1::1", "2002:7f00:1::", "::ffff:192.168.0.1"] {
            assert!(!is_public_ip(bad.parse().unwrap()), "{bad}");
        }
        for good in ["64:ff9b::93.184.216.34", "2606:4700::1111", "2002:5db8:d822::"] {
            assert!(is_public_ip(good.parse().unwrap()), "{good}");
        }
    }
}
