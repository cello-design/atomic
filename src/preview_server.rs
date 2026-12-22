//! Local `127.0.0.1` loopback live-reload preview server for Atomic components & prototypes.
//!
//! Zero external crates: uses `std::net::TcpListener`, strict `Host` header validation to block
//! DNS rebinding, SSE live reload driven by `recent::file_mtime_key` polling, and shell-free
//! browser launching (`ShellExecuteW` / `CREATE_NO_WINDOW` on Windows, `/usr/bin/open` on macOS,
//! `xdg-open` on Linux).

use crate::arrangement::{Axis, Cross, Flow, Justify};
use crate::components::{
    self, ComponentDef, PropDef, PropField, PropKind, PropValue, bake_css_spring_linear,
    export_tsx, lint_component_matrix,
};
use crate::lettering::resolve_token_placeholders;
use crate::lint::LintOptions;
use crate::pack::{self, StylePack, TypeRole};
use crate::prototype;
use crate::recent::{self, PreviewBrowser};
use crate::scene::{Id, Node, Scene};
use crate::still::Still;
use crate::system_tokens;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const MAX_REQUEST_BYTES: usize = 16 * 1024;
const MAX_ACTIVE_CONNS: usize = 32;
const MAX_SSE_CONNS: usize = 8;
const MAX_FONT_BYTES: u64 = 16 * 1024 * 1024;
const MAX_CUSTOM_BROWSER_PATH_BYTES: usize = 4096;
const WATCH_POLL_MS: u64 = 150;
const WATCH_DEBOUNCE_MS: u64 = 80;
const SSE_KEEPALIVE_SECS: u64 = 15;

struct ConnGuard {
    counter: Arc<AtomicUsize>,
}

impl Drop for ConnGuard {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::AcqRel);
    }
}

fn try_acquire_conn(counter: &Arc<AtomicUsize>, limit: usize) -> Option<ConnGuard> {
    let mut cur = counter.load(Ordering::Acquire);
    loop {
        if cur >= limit {
            return None;
        }
        match counter.compare_exchange_weak(cur, cur + 1, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => {
                return Some(ConnGuard {
                    counter: Arc::clone(counter),
                });
            }
            Err(actual) => cur = actual,
        }
    }
}

static ACTIVE_SERVER: OnceLock<Mutex<Option<PreviewServer>>> = OnceLock::new();

#[derive(Clone)]
struct ServerConfig {
    atomic_json: PathBuf,
    default_component_id: Option<String>,
    flow_mode: bool,
}

/// Loopback-only HTTP + SSE live-reload preview server bound to `127.0.0.1:<ephemeral>`.
pub(crate) struct PreviewServer {
    port: u16,
    stop: Arc<AtomicBool>,
    #[cfg(test)]
    watch: Arc<FileWatch>,
    accept_thread: Option<JoinHandle<()>>,
}

impl PreviewServer {
    /// Starts a new loopback preview server watching `atomic_json` and its sibling `style.json`.
    pub(crate) fn start(
        atomic_json: PathBuf,
        default_component_id: Option<String>,
        flow_mode: bool,
    ) -> Result<Self, String> {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .map_err(|e| format!("failed to bind loopback preview server: {e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("failed to inspect preview server address: {e}"))?
            .port();

        let stop = Arc::new(AtomicBool::new(false));
        let watch = Arc::new(FileWatch::new(atomic_json.clone()));
        let config = Arc::new(ServerConfig {
            atomic_json,
            default_component_id,
            flow_mode,
        });

        let accept_thread = {
            let stop = Arc::clone(&stop);
            let watch = Arc::clone(&watch);
            let config = Arc::clone(&config);
            thread::Builder::new()
                .name("atomic-preview-http".into())
                .spawn(move || accept_loop(listener, port, stop, watch, config))
                .map_err(|e| format!("failed to spawn preview server thread: {e}"))?
        };

        Ok(Self {
            port,
            stop,
            #[cfg(test)]
            watch,
            accept_thread: Some(accept_thread),
        })
    }

    pub(crate) fn port(&self) -> u16 {
        self.port
    }

    pub(crate) fn url(&self) -> String {
        format!("http://127.0.0.1:{}/", self.port)
    }

    #[cfg(test)]
    pub(crate) fn rev(&self) -> u64 {
        self.watch.rev.load(Ordering::Acquire)
    }
}

impl Drop for PreviewServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wake up blocking `TcpListener::accept()` with a brief loopback connect.
        let _ = TcpStream::connect_timeout(
            &std::net::SocketAddr::from(([127, 0, 0, 1], self.port)),
            Duration::from_millis(200),
        );
        if let Some(handle) = self.accept_thread.take() {
            let _ = handle.join();
        }
    }
}

/// Starts (or replaces) the process-local live preview server and opens it in `browser`.
pub(crate) fn open_live_preview(
    atomic_json: &Path,
    component_id: Option<&str>,
    flow_mode: bool,
    browser: &PreviewBrowser,
) -> Result<String, String> {
    let server = PreviewServer::start(
        atomic_json.to_path_buf(),
        component_id.map(str::to_owned),
        flow_mode,
    )?;
    let url = if flow_mode {
        format!("http://127.0.0.1:{}/?flow=1", server.port())
    } else {
        server.url()
    };
    let slot = ACTIVE_SERVER.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = slot.lock() {
        *guard = Some(server);
    }
    open_preview_url(&url, browser)?;
    Ok(url)
}

fn project_root_for_atomic(atomic_json: &Path) -> PathBuf {
    crate::pages::project_root_for(atomic_json)
        .unwrap_or_else(|| atomic_json.parent().unwrap_or_else(|| Path::new(".")).to_path_buf())
}

fn style_json_for(atomic_json: &Path) -> PathBuf {
    project_root_for_atomic(atomic_json).join("style.json")
}

fn font_mime_and_format(filename: &str) -> Option<(&'static str, &'static str)> {
    let ext = Path::new(filename)
        .extension()
        .and_then(|e| e.to_str())?
        .to_ascii_lowercase();
    match ext.as_str() {
        "ttf" => Some(("font/ttf", "truetype")),
        "otf" => Some(("font/otf", "opentype")),
        "woff2" => Some(("font/woff2", "woff2")),
        "woff" => Some(("font/woff", "woff")),
        _ => None,
    }
}

fn guess_font_family(stem: &str) -> String {
    const SUFFIXES: &[&str] = &[
        "extrabolditalic",
        "extralightitalic",
        "semibolditalic",
        "bolditalic",
        "mediumitalic",
        "lightitalic",
        "thinitalic",
        "blackitalic",
        "extrabold",
        "extralight",
        "semibold",
        "regular",
        "medium",
        "italic",
        "light",
        "bold",
        "thin",
        "black",
        "variable",
        "vf",
    ];
    let mut base = stem.trim();
    loop {
        let mut stripped = false;
        for sep in ['-', '_', ' '] {
            if let Some((head, tail)) = base.rsplit_once(sep) {
                let tail_low = tail.trim().to_ascii_lowercase();
                if !head.trim().is_empty() && SUFFIXES.contains(&tail_low.as_str()) {
                    base = head.trim();
                    stripped = true;
                    break;
                }
            }
        }
        if !stripped {
            break;
        }
    }
    let normalized: String = base
        .replace(['-', '_'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if normalized.is_empty() {
        stem.trim().to_owned()
    } else {
        normalized
    }
}

fn escape_css_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '"' => out.push_str("\\\""),
            '<' => out.push_str("\\3c "),
            '>' => out.push_str("\\3e "),
            '\n' => out.push_str("\\a "),
            '\r' | '\0' => {}
            c if c.is_control() => {}
            _ => out.push(ch),
        }
    }
    out
}

fn encode_css_url_segment(filename: &str) -> String {
    let mut out = String::with_capacity(filename.len());
    for b in filename.bytes() {
        let safe = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~');
        if safe {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// Scans `<root>/fonts/` for `.ttf`, `.otf`, `.woff2`, `.woff` files, sorted deterministically
/// by filename, returning `(family_guess, filename, full_path)`.
pub(crate) fn project_font_files(root: &Path) -> Vec<(String, String, PathBuf)> {
    let fonts_dir = root.join("fonts");
    let Ok(dir_meta) = fs::symlink_metadata(&fonts_dir) else {
        return Vec::new();
    };
    if dir_meta.is_symlink() || !dir_meta.is_dir() {
        return Vec::new();
    }
    let Ok(rd) = fs::read_dir(&fonts_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_symlink() || !meta.is_file() {
            continue;
        }
        let Some(filename) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if font_mime_and_format(filename).is_none() {
            continue;
        }
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(filename);
        let family = font_face_info(&path).map_or_else(|| guess_font_family(stem), |f| f.0);
        out.push((family, filename.to_owned(), path));
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

/// The family name inside the font file, and its CSS `font-weight` (a range when variable).
/// `None` for formats the parser can't read (WOFF, WOFF2); callers fall back to the file name.
fn font_face_info(path: &Path) -> Option<(String, String)> {
    use skrifa::{FontRef, MetadataProvider, Tag, string::StringId};
    let bytes = crate::encoding::read_file_bounded(path, 16 * 1024 * 1024).ok()?;
    let font = FontRef::from_index(&bytes, 0).ok()?;
    let family = [StringId::TYPOGRAPHIC_FAMILY_NAME, StringId::FAMILY_NAME]
        .into_iter()
        .find_map(|id| font.localized_strings(id).english_or_first())?
        .to_string();
    let weight = match font.axes().get_by_tag(Tag::new(b"wght")) {
        Some(a) => format!("{} {}", a.min_value().round(), a.max_value().round()),
        None => format!("{}", font.attributes().weight.value().round()),
    };
    (!family.trim().is_empty()).then_some((family, weight))
}

/// Generates `@font-face` CSS rules for all local project fonts in `<root>/fonts/`.
pub(crate) fn font_face_css(root: &Path, url_prefix: &str) -> String {
    let fonts = project_font_files(root);
    if fonts.is_empty() {
        return String::new();
    }
    let prefix = url_prefix.trim_end_matches('/');
    let mut out = String::new();
    for (family, filename, path) in fonts {
        let weight = font_face_info(&path)
            .map(|f| format!("\n  font-weight: {};", f.1))
            .unwrap_or_default();
        let Some((_, format_name)) = font_mime_and_format(&filename) else {
            continue;
        };
        let esc_family = escape_css_string(&family);
        let url_seg = encode_css_url_segment(&filename);
        let url = if prefix.is_empty() {
            url_seg
        } else {
            format!("{prefix}/{url_seg}")
        };
        let esc_url = escape_css_string(&url);
        let _ = writeln!(
            out,
            "@font-face {{\n  font-family: '{esc_family}';\n  src: url('{esc_url}') format('{format_name}');{weight}\n  font-display: swap;\n}}"
        );
    }
    out
}

/// Emits standalone `tokens.css` with `@font-face` rules (prefixed `./fonts`) and `:root` `--kit-*`
/// CSS custom properties (palette, radius/pad/stroke, typography families, baked CSS `linear(...)` spring).
pub(crate) fn export_tokens_css(root: &Path, pack: &StylePack) -> String {
    let mut out = String::new();
    let faces = font_face_css(root, "./fonts");
    if !faces.is_empty() {
        out.push_str(&faces);
        out.push('\n');
    }
    out.push_str(":root {\n");
    out.push_str(&kit_root_css_vars(pack));
    out.push_str("}\n");
    out
}

/// Counts changes to `atomic.json` and `style.json`. Nothing polls it on its own: an open page's
/// event stream checks the files, so a preview with no browser connected does no work.
struct FileWatch {
    atomic_json: PathBuf,
    style_json: PathBuf,
    seen: Mutex<FileKeys>,
    rev: AtomicU64,
}

type FileKeys = [(u64, u128); 2];

impl FileWatch {
    fn new(atomic_json: PathBuf) -> Self {
        let style_json = style_json_for(&atomic_json);
        let watch = Self { atomic_json, style_json, seen: Mutex::default(), rev: AtomicU64::new(1) };
        *watch.seen.lock().unwrap() = watch.keys();
        watch
    }

    fn keys(&self) -> FileKeys {
        [recent::file_mtime_key(&self.atomic_json), recent::file_mtime_key(&self.style_json)]
    }

    /// The current revision, after counting any change saved since the last look.
    fn check(&self) -> u64 {
        let mut seen = self.seen.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = self.keys();
        if *seen != now {
            *seen = now;
            self.rev.fetch_add(1, Ordering::AcqRel);
        }
        self.rev.load(Ordering::Acquire)
    }
}

fn accept_loop(
    listener: TcpListener,
    port: u16,
    stop: Arc<AtomicBool>,
    watch: Arc<FileWatch>,
    config: Arc<ServerConfig>,
) {
    let active_conns = Arc::new(AtomicUsize::new(0));
    let active_sse = Arc::new(AtomicUsize::new(0));
    for incoming in listener.incoming() {
        if stop.load(Ordering::Acquire) {
            break;
        }
        let Ok(mut stream) = incoming else {
            continue;
        };
        let Some(conn_guard) = try_acquire_conn(&active_conns, MAX_ACTIVE_CONNS) else {
            let _ = write_http_response(
                &mut stream,
                "503 Service Unavailable",
                "text/plain; charset=utf-8",
                b"Service Unavailable: too many concurrent preview connections",
                false,
            );
            continue;
        };
        let stop = Arc::clone(&stop);
        let watch = Arc::clone(&watch);
        let config = Arc::clone(&config);
        let active_sse = Arc::clone(&active_sse);
        let _ = thread::Builder::new()
            .name("atomic-preview-conn".into())
            .spawn(move || {
                let _guard = conn_guard;
                handle_connection(stream, port, stop, watch, config, active_sse);
            });
    }
}

struct ParsedRequest {
    method: String,
    target: String,
    host: Option<String>,
    origin: Option<String>,
    sec_fetch_site: Option<String>,
}

enum RequestError {
    Empty,
    BadRequest(&'static str),
}

fn read_http_request(stream: &TcpStream) -> Result<ParsedRequest, RequestError> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut limited = stream.take(MAX_REQUEST_BYTES as u64);
    let mut reader = BufReader::new(&mut limited);
    let mut request_line = String::new();
    let n = reader
        .read_line(&mut request_line)
        .map_err(|_| RequestError::Empty)?;
    if n == 0 {
        return Err(RequestError::Empty);
    }
    let mut total_bytes = n;
    let mut parts = request_line.trim().split_whitespace();
    let method = parts
        .next()
        .ok_or(RequestError::BadRequest("missing HTTP method"))?
        .to_owned();
    let target = parts
        .next()
        .ok_or(RequestError::BadRequest("missing HTTP target"))?
        .to_owned();

    let mut host: Option<String> = None;
    let mut origin: Option<String> = None;
    let mut sec_fetch_site: Option<String> = None;
    let mut header_count = 0usize;
    let mut ended = false;
    loop {
        let mut line = String::new();
        let read = reader
            .read_line(&mut line)
            .map_err(|_| RequestError::BadRequest("malformed HTTP header"))?;
        total_bytes += read;
        if read == 0 {
            break;
        }
        if line == "\r\n" || line == "\n" {
            ended = true;
            break;
        }
        header_count += 1;
        if header_count > 64 {
            return Err(RequestError::BadRequest("too many HTTP headers"));
        }
        if let Some((name, value)) = line.split_once(':') {
            let key = name.trim();
            let val = value.trim();
            if key.eq_ignore_ascii_case("host") {
                if host.is_some() {
                    return Err(RequestError::BadRequest("duplicate Host header"));
                }
                host = Some(val.to_owned());
            } else if key.eq_ignore_ascii_case("origin") {
                if origin.is_some() {
                    return Err(RequestError::BadRequest("duplicate Origin header"));
                }
                origin = Some(val.to_owned());
            } else if key.eq_ignore_ascii_case("sec-fetch-site") {
                sec_fetch_site = Some(val.to_owned());
            } else if key.eq_ignore_ascii_case("transfer-encoding") {
                return Err(RequestError::BadRequest("Transfer-Encoding not allowed"));
            } else if key.eq_ignore_ascii_case("content-length") {
                let len: u64 = val
                    .parse()
                    .map_err(|_| RequestError::BadRequest("invalid Content-Length"))?;
                if len > 0 {
                    return Err(RequestError::BadRequest("request body not allowed"));
                }
            }
        }
    }
    if !ended && total_bytes >= MAX_REQUEST_BYTES {
        return Err(RequestError::BadRequest("HTTP headers exceed size limit"));
    }

    Ok(ParsedRequest {
        method,
        target,
        host,
        origin,
        sec_fetch_site,
    })
}

/// Validates the HTTP `Host` header strictly against `127.0.0.1:<port>` or `localhost:<port>`.
fn is_valid_loopback_host(host: Option<&str>, port: u16) -> bool {
    let Some(raw) = host else {
        return false;
    };
    let trimmed = raw.trim();
    let expected_ip = format!("127.0.0.1:{port}");
    let expected_local = format!("localhost:{port}");
    trimmed == expected_ip || trimmed.eq_ignore_ascii_case(&expected_local)
}

/// Validates an optional `Origin` header strictly against `http://127.0.0.1:<port>` or
/// `http://localhost:<port>`.
fn is_valid_loopback_origin(origin: &str, port: u16) -> bool {
    let trimmed = origin.trim();
    let expected_ip = format!("http://127.0.0.1:{port}");
    let expected_local = format!("http://localhost:{port}");
    trimmed == expected_ip || trimmed.eq_ignore_ascii_case(&expected_local)
}

fn handle_connection(
    mut stream: TcpStream,
    port: u16,
    stop: Arc<AtomicBool>,
    watch: Arc<FileWatch>,
    config: Arc<ServerConfig>,
    active_sse: Arc<AtomicUsize>,
) {
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let req = match read_http_request(&stream) {
        Ok(r) => r,
        Err(RequestError::Empty) => return,
        Err(RequestError::BadRequest(msg)) => {
            let _ = write_http_response(
                &mut stream,
                "400 Bad Request",
                "text/plain; charset=utf-8",
                msg.as_bytes(),
                false,
            );
            return;
        }
    };

    if !is_valid_loopback_host(req.host.as_deref(), port) {
        let _ = write_http_response(
            &mut stream,
            "403 Forbidden",
            "text/plain; charset=utf-8",
            b"Forbidden: non-loopback Host header",
            req.method == "HEAD",
        );
        return;
    }

    if let Some(ref origin) = req.origin
        && !is_valid_loopback_origin(origin, port)
    {
        let _ = write_http_response(
            &mut stream,
            "403 Forbidden",
            "text/plain; charset=utf-8",
            b"Forbidden: cross-origin request rejected",
            req.method == "HEAD",
        );
        return;
    }

    if let Some(ref fetch_site) = req.sec_fetch_site
        && fetch_site.eq_ignore_ascii_case("cross-site")
    {
        let _ = write_http_response(
            &mut stream,
            "403 Forbidden",
            "text/plain; charset=utf-8",
            b"Forbidden: cross-site request rejected",
            req.method == "HEAD",
        );
        return;
    }

    if req.method != "GET" && req.method != "HEAD" {
        let _ = write_http_response(
            &mut stream,
            "405 Method Not Allowed",
            "text/plain; charset=utf-8",
            b"Method Not Allowed",
            false,
        );
        return;
    }

    let head_only = req.method == "HEAD";
    let (path, query_str) = req
        .target
        .split_once('?')
        .unwrap_or((req.target.as_str(), ""));
    let params = parse_query_params(query_str);

    match path {
        "/" | "/index.html" => {
            let want_flow = params
                .get("flow")
                .map(|v| matches!(v.as_str(), "1" | "true" | "yes"))
                .unwrap_or(config.flow_mode);
            if want_flow {
                match render_flow_html(&config.atomic_json) {
                    Ok(html) => {
                        let _ = write_http_response(
                            &mut stream,
                            "200 OK",
                            "text/html; charset=utf-8",
                            html.as_bytes(),
                            head_only,
                        );
                    }
                    Err(err) => {
                        let body = format!(
                            "<!doctype html><html><body style=\"font-family:system-ui;background:#111318;color:#e6edf3;padding:24px\"><h2>Flow Preview Unavailable</h2><p>{}</p><p><a href=\"/\" style=\"color:#63b6ff\">Back to Component Workbench</a></p></body></html>",
                            escape_html(&err)
                        );
                        let _ = write_http_response(
                            &mut stream,
                            "200 OK",
                            "text/html; charset=utf-8",
                            body.as_bytes(),
                            head_only,
                        );
                    }
                }
            } else {
                let root = project_root_for_atomic(&config.atomic_json);
                let html = workbench_html_for_project(&root);
                let _ = write_http_response(
                    &mut stream,
                    "200 OK",
                    "text/html; charset=utf-8",
                    html.as_bytes(),
                    head_only,
                );
            }
        }
        "/api/preview.json" => {
            let comp_override = params
                .get("component")
                .map(String::as_str)
                .or(config.default_component_id.as_deref());
            let mode_override = params.get("mode").map(String::as_str);
            let props_override = params
                .get("props")
                .and_then(|raw| serde_json::from_str::<BTreeMap<String, PropValue>>(raw).ok());
            match build_preview_snapshot(
                &config.atomic_json,
                watch.check(),
                comp_override,
                mode_override,
                props_override.as_ref(),
            ) {
                Ok(snapshot) => {
                    let body = serde_json::to_vec(&snapshot).unwrap_or_else(|_| b"{}".to_vec());
                    let _ = write_http_response(
                        &mut stream,
                        "200 OK",
                        "application/json; charset=utf-8",
                        &body,
                        head_only,
                    );
                }
                Err(err) => {
                    let body = serde_json::to_vec(&json!({ "error": err }))
                        .unwrap_or_else(|_| b"{\"error\":\"snapshot failed\"}".to_vec());
                    let _ = write_http_response(
                        &mut stream,
                        "500 Internal Server Error",
                        "application/json; charset=utf-8",
                        &body,
                        head_only,
                    );
                }
            }
        }
        "/events" => {
            if head_only {
                let _ = write_http_response(
                    &mut stream,
                    "200 OK",
                    "text/event-stream",
                    b"",
                    true,
                );
                return;
            }
            let Some(_sse_guard) = try_acquire_conn(&active_sse, MAX_SSE_CONNS) else {
                let _ = write_http_response(
                    &mut stream,
                    "503 Service Unavailable",
                    "text/plain; charset=utf-8",
                    b"Service Unavailable: too many SSE listeners",
                    false,
                );
                return;
            };
            serve_sse(&mut stream, &stop, &watch);
        }
        p if p.starts_with("/fonts/") => {
            serve_project_font(
                &mut stream,
                &config.atomic_json,
                &p["/fonts/".len()..],
                head_only,
            );
        }
        _ => {
            let _ = write_http_response(
                &mut stream,
                "404 Not Found",
                "text/plain; charset=utf-8",
                b"Not Found",
                head_only,
            );
        }
    }
}

fn percent_decode_path_segment(input: &str) -> Result<String, ()> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err(());
            }
            let hi = (bytes[i + 1] as char).to_digit(16).ok_or(())?;
            let lo = (bytes[i + 2] as char).to_digit(16).ok_or(())?;
            out.push(((hi << 4) | lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| ())
}

fn is_safe_font_filename(raw: &str, decoded: &str) -> bool {
    if raw.is_empty() || decoded.is_empty() {
        return false;
    }
    for s in [raw, decoded] {
        if s.contains("..") || s.contains('/') || s.contains('\\') || s.contains('\0') {
            return false;
        }
    }
    if decoded.starts_with('.') {
        return false;
    }
    true
}

fn serve_project_font(
    stream: &mut TcpStream,
    atomic_json: &Path,
    raw_filename: &str,
    head_only: bool,
) {
    let Ok(decoded) = percent_decode_path_segment(raw_filename) else {
        let _ = write_http_response(
            stream,
            "400 Bad Request",
            "text/plain; charset=utf-8",
            b"Bad Request: invalid font path encoding",
            head_only,
        );
        return;
    };
    if !is_safe_font_filename(raw_filename, &decoded) {
        let _ = write_http_response(
            stream,
            "403 Forbidden",
            "text/plain; charset=utf-8",
            b"Forbidden: invalid font filename",
            head_only,
        );
        return;
    }
    let Some((mime, _)) = font_mime_and_format(&decoded) else {
        let _ = write_http_response(
            stream,
            "403 Forbidden",
            "text/plain; charset=utf-8",
            b"Forbidden: unsupported font extension",
            head_only,
        );
        return;
    };
    let fonts_dir = project_root_for_atomic(atomic_json).join("fonts");
    let Ok(dir_meta) = fs::symlink_metadata(&fonts_dir) else {
        let _ = write_http_response(
            stream,
            "404 Not Found",
            "text/plain; charset=utf-8",
            b"Not Found",
            head_only,
        );
        return;
    };
    if dir_meta.is_symlink() || !dir_meta.is_dir() {
        let _ = write_http_response(
            stream,
            "403 Forbidden",
            "text/plain; charset=utf-8",
            b"Forbidden: invalid fonts directory",
            head_only,
        );
        return;
    }
    let font_path = fonts_dir.join(&decoded);
    let Ok(meta) = fs::symlink_metadata(&font_path) else {
        let _ = write_http_response(
            stream,
            "404 Not Found",
            "text/plain; charset=utf-8",
            b"Not Found",
            head_only,
        );
        return;
    };
    if meta.is_symlink() || !meta.is_file() {
        let _ = write_http_response(
            stream,
            "403 Forbidden",
            "text/plain; charset=utf-8",
            b"Forbidden: invalid font target",
            head_only,
        );
        return;
    }
    if meta.len() > MAX_FONT_BYTES {
        let _ = write_http_response(
            stream,
            "413 Payload Too Large",
            "text/plain; charset=utf-8",
            b"Payload Too Large: font exceeds 16 MiB limit",
            head_only,
        );
        return;
    }
    let (Ok(canon_dir), Ok(canon_font)) =
        (fs::canonicalize(&fonts_dir), fs::canonicalize(&font_path))
    else {
        let _ = write_http_response(
            stream,
            "403 Forbidden",
            "text/plain; charset=utf-8",
            b"Forbidden: could not verify font path",
            head_only,
        );
        return;
    };
    if !canon_font.starts_with(&canon_dir) {
        let _ = write_http_response(
            stream,
            "403 Forbidden",
            "text/plain; charset=utf-8",
            b"Forbidden: font escapes project fonts directory",
            head_only,
        );
        return;
    }
    let Ok(bytes) = fs::read(&canon_font) else {
        let _ = write_http_response(
            stream,
            "404 Not Found",
            "text/plain; charset=utf-8",
            b"Not Found",
            head_only,
        );
        return;
    };
    let _ = write_http_response_with_cache(stream, "200 OK", mime, "no-cache", &bytes, head_only);
}

fn write_http_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
    head_only: bool,
) -> std::io::Result<()> {
    write_http_response_with_cache(stream, status, content_type, "no-store", body, head_only)
}

fn write_http_response_with_cache(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    cache_control: &str,
    body: &[u8],
    head_only: bool,
) -> std::io::Result<()> {
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let csp_header = if content_type.starts_with("text/html") {
        "Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; font-src 'self'; connect-src 'self'; img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'\r\n"
    } else {
        ""
    };
    let header = format!(
        "HTTP/1.1 {status}\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {}\r\n\
         Cache-Control: {cache_control}\r\n\
         X-Content-Type-Options: nosniff\r\n\
         X-Frame-Options: DENY\r\n\
         Cross-Origin-Resource-Policy: same-origin\r\n\
         Referrer-Policy: no-referrer\r\n\
         {csp_header}\
         Connection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    if !head_only && !body.is_empty() {
        stream.write_all(body)?;
    }
    stream.flush()
}

fn serve_sse(stream: &mut TcpStream, stop: &AtomicBool, watch: &FileWatch) {
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let headers = "HTTP/1.1 200 OK\r\n\
                   Content-Type: text/event-stream\r\n\
                   Cache-Control: no-cache\r\n\
                   X-Content-Type-Options: nosniff\r\n\
                   X-Frame-Options: DENY\r\n\
                   Cross-Origin-Resource-Policy: same-origin\r\n\
                   Referrer-Policy: no-referrer\r\n\
                   Connection: keep-alive\r\n\
                   X-Accel-Buffering: no\r\n\r\n";
    if stream.write_all(headers.as_bytes()).is_err() {
        return;
    }

    let mut last_rev = watch.check();
    let initial = format!("event: rev\ndata: {{\"rev\":{last_rev}}}\n\n");
    if stream.write_all(initial.as_bytes()).is_err() || stream.flush().is_err() {
        return;
    }

    let mut last_ping = Instant::now();
    while !stop.load(Ordering::Acquire) {
        thread::sleep(Duration::from_millis(WATCH_POLL_MS));
        if stop.load(Ordering::Acquire) {
            break;
        }
        let mut current_rev = watch.check();
        if current_rev != last_rev {
            // Let a save that writes both files finish before the page reloads.
            thread::sleep(Duration::from_millis(WATCH_DEBOUNCE_MS));
            current_rev = watch.check();
            last_rev = current_rev;
            let msg = format!("event: rev\ndata: {{\"rev\":{current_rev}}}\n\n");
            if stream.write_all(msg.as_bytes()).is_err() || stream.flush().is_err() {
                break;
            }
            last_ping = Instant::now();
        } else if last_ping.elapsed() >= Duration::from_secs(SSE_KEEPALIVE_SECS) {
            if stream.write_all(b": keepalive\n\n").is_err() || stream.flush().is_err() {
                break;
            }
            last_ping = Instant::now();
        }
    }
}

const PAGE_SCOPE_SENTINEL: &str = "__page__";

// ---------------------------------------------------------------------------------------------
// Multi-framework code generation (Components + Full Pages / Landing-Page Vessels)
// ---------------------------------------------------------------------------------------------

/// Target UI framework for live code generation & preview adaptation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum FrameworkTarget {
    HtmlCss,
    ReactTailwind,
    ReactTokens,
    SwiftUI,
    Svelte,
    ThreeJs,
}

impl FrameworkTarget {
    #[allow(dead_code)]
    pub(crate) const ALL: [FrameworkTarget; 6] = [
        FrameworkTarget::HtmlCss,
        FrameworkTarget::ReactTailwind,
        FrameworkTarget::ReactTokens,
        FrameworkTarget::SwiftUI,
        FrameworkTarget::Svelte,
        FrameworkTarget::ThreeJs,
    ];

    #[allow(dead_code)]
    pub(crate) fn id(self) -> &'static str {
        match self {
            FrameworkTarget::HtmlCss => "html_css",
            FrameworkTarget::ReactTailwind => "react_tailwind",
            FrameworkTarget::ReactTokens => "react_tokens",
            FrameworkTarget::SwiftUI => "swiftui",
            FrameworkTarget::Svelte => "svelte",
            FrameworkTarget::ThreeJs => "three-js",
        }
    }

    #[allow(dead_code)]
    pub(crate) fn label(self) -> &'static str {
        match self {
            FrameworkTarget::HtmlCss => "HTML/CSS",
            FrameworkTarget::ReactTailwind => "React + Tailwind",
            FrameworkTarget::ReactTokens => "React + Tokens",
            FrameworkTarget::SwiftUI => "SwiftUI",
            FrameworkTarget::Svelte => "Svelte",
            FrameworkTarget::ThreeJs => "Three.js",
        }
    }

    #[allow(dead_code)]
    pub(crate) fn filename(self) -> &'static str {
        match self {
            FrameworkTarget::HtmlCss => "page.html",
            FrameworkTarget::ReactTailwind => "Page.tailwind.tsx",
            FrameworkTarget::ReactTokens => "Page.tokens.tsx",
            FrameworkTarget::SwiftUI => "Page.swift",
            FrameworkTarget::Svelte => "Page.svelte",
            FrameworkTarget::ThreeJs => "Scene.three.js",
        }
    }
}

struct ExportSpec {
    id: String,
    pascal_name: String,
    is_page: bool,
    props: Vec<PropDef>,
    slot_ids: Vec<String>,
    roots: Vec<ExportNode>,
}

struct ExportNode {
    id: String,
    name: String,
    is_frame: bool,
    vessel_id: Option<String>,
    slot_id: Option<String>,
    bound_text_prop: Option<String>,
    fill_hex: String,
    fill_token: Option<&'static str>,
    corner_radius: Option<f64>,
    stroke: Option<(String, Option<&'static str>, f64)>,
    flow: Option<Flow>,
    text: Option<(String, String)>,
    type_style: Option<TypeStyle>,
    /// Drawn size in px. Zero when the layer has no geometry.
    size: (f64, f64),
    /// Offset from a parent that has no auto layout. `None` means the parent places it.
    pos: Option<(f64, f64)>,
    /// The auto layout this node sits in.
    parent_flow: Option<Flow>,
    clip: bool,
    /// Project-relative image path, e.g. `images/0a0c.png`.
    image: Option<String>,
    /// SVG path data and view box, for shapes that aren't rectangles.
    shape: Option<(String, String)>,
    /// The layer on the canvas. `None` for a component's parts.
    source: Option<Id>,
    /// A picture of the layer's own surface, for a finish that code can't draw. It replaces the
    /// fill, stroke, opacity and shape.
    still: Option<Still>,
    /// CSS name of the still's blend mode, for a layer without children.
    blend: Option<String>,
    /// A still inside reaches past this frame, and the frame doesn't clip.
    open: bool,
    children: Vec<ExportNode>,
}

/// Type settings as drawn: the role's values with the layer's own overrides applied.
struct TypeStyle {
    family: String,
    size_px: f64,
    weight: i64,
    line_height: f64,
    tracking_em: f64,
    align: crate::lettering::TextAlign,
    decoration: crate::lettering::TextDecoration,
    /// Fixed wrapping width. `None` for text that never wraps.
    width: Option<f64>,
}

impl ExportNode {
    /// A frame whose children keep the positions they were drawn at.
    fn is_free(&self) -> bool {
        self.is_frame && self.flow.is_none() && !self.children.is_empty()
    }

    fn adopt(&mut self, mut child: ExportNode, offset: (f64, f64)) {
        child.parent_flow = self.flow;
        if self.is_frame && self.flow.is_none() {
            child.pos = Some(offset);
        }
        self.children.push(child);
    }

    /// Whether the exported frame cuts off what its children draw outside it.
    fn cuts(&self) -> bool {
        self.is_frame && !self.open && (self.corner_radius.unwrap_or(0.0) > 0.0 || self.clip)
    }

    /// Swaps the drawn surface for its picture. A layer without children becomes the picture.
    fn use_still(&mut self, still: &Still, blend: &str) {
        self.stroke = None;
        self.shape = None;
        self.fill_token = None;
        self.fill_hex = "transparent".into();
        if !self.is_frame {
            let [t, r, b, l] = still.outset;
            self.size = (self.size.0 + l + r, self.size.1 + t + b);
            self.corner_radius = None;
            self.image = Some(still.path.clone());
            self.blend = (blend != "normal").then(|| blend.to_owned());
        }
        self.still = Some(still.clone());
    }

    /// `border-image` value after the URL. It paints under the children, stretches with the frame,
    /// and may reach past it even when the frame clips.
    fn still_border(&self) -> Option<(&str, String)> {
        let still = self.still.as_ref().filter(|_| self.is_frame)?;
        Some((&still.path, format!("0 fill / 0 / {} stretch", still.outset.map(fmt_px).join(" "))))
    }

    fn alt(&self) -> &str {
        if self.is_frame || self.still.is_some() { "" } else { &self.name }
    }
}

fn bounds_offset(child: &Node, parent: &Node) -> (f64, f64) {
    let (p, c) = (parent.bounds(), child.bounds());
    // Text is placed by its line box, which starts at the node origin.
    if child.text.is_some() {
        (child.x - p.x0, child.y - p.y0)
    } else {
        (c.x0 - p.x0, c.y0 - p.y0)
    }
}

/// Accepts only plain project-relative paths to image files. Exported code imports them, so a
/// script named as an image would run.
fn export_image_path(raw: &str) -> Option<String> {
    let lower = raw.to_ascii_lowercase();
    let ok = [".png", ".jpg", ".jpeg", ".webp", ".gif"].iter().any(|ext| lower.ends_with(ext))
        && raw.split('/').all(|p| !p.is_empty() && p != "." && p != "..")
        && !raw.chars().any(|c| c.is_control() || matches!(c, '?' | '#' | '\\' | ':' | '"' | '\'' | '<' | '>' | '`'));
    ok.then(|| raw.to_owned())
}

/// Images used by visible exported layers, in drawing order, without repeats.
pub(crate) fn export_image_paths(scene: &Scene, pack: &StylePack) -> Vec<String> {
    image_imports(&build_page_export_spec(scene, pack)).into_iter().map(|(p, _)| p).collect()
}

/// Every canvas layer in the page export, in drawing order.
pub(crate) fn exported_layers(scene: &Scene, pack: &StylePack) -> Vec<Id> {
    fn walk(node: &ExportNode, out: &mut Vec<Id>) {
        out.extend(node.source);
        node.children.iter().for_each(|c| walk(c, out));
    }
    let mut out = Vec::new();
    build_page_export_spec(scene, pack).roots.iter().for_each(|n| walk(n, &mut out));
    out
}

/// `(path, import name)` for every image in the export.
fn image_imports(spec: &ExportSpec) -> Vec<(String, String)> {
    fn walk(node: &ExportNode, out: &mut Vec<(String, String)>) {
        if let Some(path) = node.image.as_ref().or(node.still.as_ref().map(|s| &s.path))
            && !out.iter().any(|(p, _)| p == path)
        {
            let pascal = sanitize_code_ident(&pascal_case(&node.name), "Image");
            let mut name = pascal[..1].to_ascii_lowercase() + &pascal[1..];
            if !name.to_ascii_lowercase().ends_with("image") && !name.to_ascii_lowercase().ends_with("art") {
                name.push_str("Image");
            }
            if out.iter().any(|(_, n)| *n == name) {
                name = format!("{name}{}", out.len() + 1);
            }
            out.push((path.clone(), name));
        }
        node.children.iter().for_each(|c| walk(c, out));
    }
    let mut out = Vec::new();
    spec.roots.iter().for_each(|n| walk(n, &mut out));
    out
}

fn image_import_lines(images: &[(String, String)], indent: &str) -> String {
    images
        .iter()
        .map(|(p, n)| format!("{indent}import {n} from {};\n", js_string_literal(&format!("./{p}"))))
        .collect()
}

fn image_ident<'a>(images: &'a [(String, String)], path: &str) -> &'a str {
    images.iter().find(|(p, _)| p == path).map_or("undefined", |(_, n)| n.as_str())
}

/// Generates idiomatic code for `target` from either a specific component (`component_id_opt`)
/// or the full scene/page (including multi-frame Landing-Page Vessels).
pub(crate) fn export_for_framework(
    target: FrameworkTarget,
    scene: &Scene,
    pack: &StylePack,
    component_id_opt: Option<&str>,
) -> String {
    export_for_framework_with_fonts(target, scene, pack, component_id_opt, None, "./fonts")
}

/// The page export with its shader layers drawn as `stills`.
pub(crate) fn export_page_with_stills(
    target: FrameworkTarget,
    scene: &Scene,
    pack: &StylePack,
    root: Option<&Path>,
    font_url_prefix: &str,
    stills: &HashMap<Id, Still>,
) -> String {
    export_spec(target, build_page_spec_with_stills(scene, pack, stills), scene, pack, root, font_url_prefix)
}

/// Generates idiomatic code for `target`, optionally injecting `@font-face` rules from
/// `<root>/fonts/` into `FrameworkTarget::HtmlCss` using `font_url_prefix`.
pub(crate) fn export_for_framework_with_fonts(
    target: FrameworkTarget,
    scene: &Scene,
    pack: &StylePack,
    component_id_opt: Option<&str>,
    root: Option<&Path>,
    font_url_prefix: &str,
) -> String {
    let selected_def = component_id_opt
        .filter(|id| !id.is_empty() && *id != PAGE_SCOPE_SENTINEL)
        .and_then(|id| components::find_component(scene, id));

    if target == FrameworkTarget::ReactTokens
        && let Some(def) = selected_def
    {
        return export_tsx(def, pack);
    }

    let spec = match selected_def {
        Some(def) => build_component_export_spec(def, pack),
        None => build_page_export_spec(scene, pack),
    };
    export_spec(target, spec, scene, pack, root, font_url_prefix)
}

fn export_spec(
    target: FrameworkTarget,
    spec: ExportSpec,
    scene: &Scene,
    pack: &StylePack,
    root: Option<&Path>,
    font_url_prefix: &str,
) -> String {
    let font_css = root
        .filter(|_| target == FrameworkTarget::HtmlCss)
        .map(|r| font_face_css(r, font_url_prefix))
        .unwrap_or_default();

    match target {
        FrameworkTarget::HtmlCss => {
            let base = font_url_prefix.trim_end_matches('/');
            render_html_css(&spec, pack, &font_css, base.strip_suffix("fonts").unwrap_or("./"))
        }
        FrameworkTarget::ReactTailwind => render_react_tailwind(&spec, pack),
        FrameworkTarget::ReactTokens => render_react_tokens_page(&spec, pack),
        FrameworkTarget::SwiftUI => render_swiftui(&spec, pack),
        FrameworkTarget::Svelte => render_svelte(&spec, pack),
        FrameworkTarget::ThreeJs => render_three_js(&spec, scene, pack),
    }
}

fn build_component_export_spec(def: &ComponentDef, pack: &StylePack) -> ExportSpec {
    let raw_name = def
        .code_link
        .as_ref()
        .map(|l| l.export_name.as_str())
        .unwrap_or(&def.name);
    let pascal_name = pascal_case(raw_name);
    let slot_ids = def.slots.iter().map(|s| s.id.clone()).collect();

    let roots = if def.template.is_empty() {
        Vec::new()
    } else {
        let mut by_parent: BTreeMap<Option<String>, Vec<usize>> = BTreeMap::new();
        for (idx, part) in def.template.iter().enumerate() {
            let parent_key = if idx == 0 {
                None
            } else {
                Some(
                    part.parent_part_id
                        .clone()
                        .unwrap_or_else(|| def.template[0].part_id.clone()),
                )
            };
            by_parent.entry(parent_key).or_default().push(idx);
        }

        fn build_part(
            idx: usize,
            def: &ComponentDef,
            pack: &StylePack,
            by_parent: &BTreeMap<Option<String>, Vec<usize>>,
            depth: usize,
        ) -> ExportNode {
            let part = &def.template[idx];
            let slot_id = def
                .slots
                .iter()
                .find(|s| s.part_id == part.part_id)
                .map(|s| s.id.clone());
            let bound_text_prop = def
                .props
                .iter()
                .find(|p| {
                    p.bind.as_ref().is_some_and(|b| {
                        b.part_id == part.part_id && b.field == PropField::TextContent
                    })
                })
                .map(|p| p.name.clone());
            let mut node =
                export_node_from_scene_node(&part.part_id, &part.node, pack, slot_id, bound_text_prop);
            if depth < 16
                && let Some(kids) = by_parent.get(&Some(part.part_id.clone()))
            {
                for &kidx in kids {
                    if kidx != idx {
                        let kid = build_part(kidx, def, pack, by_parent, depth + 1);
                        let offset = bounds_offset(&def.template[kidx].node, &part.node);
                        node.adopt(kid, offset);
                    }
                }
            }
            node
        }

        vec![build_part(0, def, pack, &by_parent, 0)]
    };

    ExportSpec {
        id: def.id.clone(),
        pascal_name,
        is_page: false,
        props: def.props.clone(),
        slot_ids,
        roots,
    }
}

fn build_page_export_spec(scene: &Scene, pack: &StylePack) -> ExportSpec {
    build_page_spec_with_stills(scene, pack, &HashMap::new())
}

fn build_page_spec_with_stills(scene: &Scene, pack: &StylePack, stills: &HashMap<Id, Still>) -> ExportSpec {
    let mut children_by_parent: BTreeMap<Id, Vec<Id>> = BTreeMap::new();
    for &id in &scene.order {
        let Some(node) = scene.nodes.get(id) else {
            continue;
        };
        if node.hidden {
            continue;
        }
        if let Some(pid) = node.parent {
            children_by_parent.entry(pid).or_default().push(id);
        }
    }

    fn build_scene_node(
        id: Id,
        scene: &Scene,
        pack: &StylePack,
        children_by_parent: &BTreeMap<Id, Vec<Id>>,
        stills: &HashMap<Id, Still>,
        depth: usize,
    ) -> Option<ExportNode> {
        let node = scene.nodes.get(id)?;
        if node.hidden {
            return None;
        }
        let slug = kebab_case(node.frame_title.as_deref().unwrap_or(&node.name));
        let mut out = export_node_from_scene_node(&slug, node, pack, None, None);
        out.source = Some(id);
        if let Some(still) = stills.get(&id) {
            out.use_still(still, &node.blend);
        }
        if depth < 16
            && let Some(kids) = children_by_parent.get(&id)
        {
            for &kid in kids {
                if let Some(child) = build_scene_node(kid, scene, pack, children_by_parent, stills, depth + 1)
                {
                    let (mut x, mut y) = bounds_offset(&scene.nodes[kid], node);
                    if let Some(still) = &child.still {
                        let [t, r, b, l] = still.outset;
                        let (w, h) = scene.nodes[kid].bounds().size().into();
                        let past = x < l || y < t || x + w + r > out.size.0 || y + h + b > out.size.1;
                        out.open |= past && still.outset.iter().any(|o| *o >= 1.0);
                        if !child.is_frame {
                            (x, y) = (x - l, y - t);
                        }
                    }
                    out.open |= child.open;
                    out.open &= !node.clip_content;
                    out.adopt(child, (x, y));
                }
            }
        }
        Some(out)
    }

    let ordered_frames = prototype::ordered_frames(scene);
    let roots: Vec<ExportNode> = if !ordered_frames.is_empty() {
        ordered_frames
            .iter()
            .filter_map(|&fid| build_scene_node(fid, scene, pack, &children_by_parent, stills, 0))
            .collect()
    } else {
        scene
            .order
            .iter()
            .filter_map(|&id| {
                let n = scene.nodes.get(id)?;
                if n.parent.is_none() && !n.hidden {
                    build_scene_node(id, scene, pack, &children_by_parent, stills, 0)
                } else {
                    None
                }
            })
            .collect()
    };

    let raw_name = if roots.len() == 1 {
        roots[0].name.as_str()
    } else if !pack.name.is_empty() {
        pack.name.as_str()
    } else {
        "AtomicPage"
    };
    let mut pascal_name = pascal_case(raw_name);
    if roots.len() != 1 && !pascal_name.ends_with("Page") {
        pascal_name.push_str("Page");
    }

    ExportSpec {
        id: kebab_case(&pascal_name),
        pascal_name,
        is_page: true,
        props: Vec::new(),
        slot_ids: Vec::new(),
        roots,
    }
}

fn export_node_from_scene_node(
    id: &str,
    node: &Node,
    pack: &StylePack,
    slot_id: Option<String>,
    bound_text_prop: Option<String>,
) -> ExportNode {
    let fallback_fill = if node.text.is_some() {
        pack.palette.ink.as_str()
    } else if node.frame {
        pack.palette.surface.as_str()
    } else {
        pack.palette.accent.as_str()
    };
    let fill_token = palette_token_name(&node.fill, pack);
    let fill_hex = resolve_color_hex(&node.fill, pack, fallback_fill);
    let stroke = node.stroke.as_ref().map(|s| {
        let tok = palette_token_name(&s.color, pack);
        let hex = resolve_color_hex(&s.color, pack, &pack.palette.border);
        (hex, tok, s.width)
    });
    let text = node.text.as_ref().map(|t| {
        let resolved = resolve_token_placeholders(&t.content, pack);
        let cased = crate::lettering::transform_case(&resolved, t.overrides_or_default().case);
        (cased.into_owned(), t.role.clone())
    });
    let type_style = node.text.as_ref().map(|t| {
        let role = type_role_for(&t.role, pack);
        let ov = t.overrides_or_default();
        let pick = |over: Option<f32>, base: &serde_json::Number| over.map_or(pack::num(base), f64::from);
        TypeStyle {
            family: t.family.clone().unwrap_or_else(|| role.family.clone()),
            size_px: pick(ov.size_px, &role.size_px),
            weight: pick(ov.weight, &role.weight).round() as i64,
            line_height: pick(ov.line_height, &role.line_height),
            tracking_em: pick(ov.letter_spacing, &role.tracking),
            align: ov.align,
            decoration: ov.decoration,
            width: match ov.box_mode {
                crate::lettering::TextBoxMode::AutoWidth => None,
                _ => ov.max_width.map(f64::from),
            },
        }
    });
    let bounds = node.bounds();
    let local = node.local_bounds();
    let image = node.active_image_fill().and_then(|(path, _)| export_image_path(path));
    let shape = (!node.is_frame()
        && node.text.is_none()
        && image.is_none()
        && local.area() > 0.0
        && !node.supports_corner_radius()
        && node.d.chars().all(|c| c.is_ascii_alphanumeric() || " .,+-\n".contains(c)))
    .then(|| {
        let view = [local.x0, local.y0, local.width(), local.height()].map(fmt_num).join(" ");
        (node.d.clone(), view)
    });
    let name = node
        .frame_title
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| node.name.clone());

    ExportNode {
        id: id.to_owned(),
        name,
        is_frame: node.is_frame(),
        vessel_id: node.vessel_id.clone(),
        slot_id,
        bound_text_prop,
        fill_hex,
        fill_token,
        corner_radius: node.corner_radius,
        stroke,
        flow: node.flow,
        text,
        type_style,
        size: (bounds.width(), bounds.height()),
        pos: None,
        parent_flow: None,
        clip: node.clip_content,
        image,
        shape,
        source: None,
        still: None,
        blend: None,
        open: false,
        children: Vec::new(),
    }
}

fn pascal_case(raw: &str) -> String {
    let mut out = String::new();
    for word in raw.split(|c: char| !c.is_ascii_alphanumeric()) {
        if word.is_empty() {
            continue;
        }
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            out.push(first.to_ascii_uppercase());
            for ch in chars {
                out.push(ch);
            }
        }
    }
    if out.is_empty() {
        "AtomicView".into()
    } else if out.as_bytes()[0].is_ascii_digit() {
        format!("Atomic{out}")
    } else {
        out
    }
}

fn kebab_case(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = true;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            if ch.is_ascii_uppercase() && !prev_dash && !out.is_empty() {
                out.push('-');
            }
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "node".into()
    } else {
        out
    }
}

fn palette_token_name(raw: &str, pack: &StylePack) -> Option<&'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let pairs: [(&str, &str); 8] = [
        ("bg", pack.palette.bg.as_str()),
        ("surface", pack.palette.surface.as_str()),
        ("ink", pack.palette.ink.as_str()),
        ("muted", pack.palette.muted.as_str()),
        ("accent", pack.palette.accent.as_str()),
        ("on_accent", pack.palette.on_accent.as_str()),
        ("border", pack.palette.border.as_str()),
        ("danger", pack.palette.danger.as_str()),
    ];
    for (name, hex) in pairs {
        if trimmed.eq_ignore_ascii_case(name) || trimmed.eq_ignore_ascii_case(hex) {
            return Some(name);
        }
    }
    None
}

fn resolve_color_hex(raw: &str, pack: &StylePack, fallback: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return fallback.to_owned();
    }
    // "none" paints nothing on the canvas, so it must not export as the fallback color.
    if trimmed.eq_ignore_ascii_case("none") {
        return "transparent".to_owned();
    }
    if let Some(hex) = pack.palette.get(trimmed) {
        return hex.to_owned();
    }
    trimmed.to_owned()
}

fn css_kit_var(token: &str) -> &'static str {
    match token {
        "bg" => "var(--kit-bg)",
        "surface" => "var(--kit-surface)",
        "ink" => "var(--kit-ink)",
        "muted" => "var(--kit-muted)",
        "accent" => "var(--kit-accent)",
        "on_accent" => "var(--kit-on-accent)",
        "border" => "var(--kit-border)",
        "danger" => "var(--kit-danger)",
        _ => "var(--kit-surface)",
    }
}

/// Strictly validates a CSS hex color (`#RGB`, `#RRGGBB`, or `#RRGGBBAA`) before
/// interpolating it into CSS/HTML/Tailwind/Swift/JS output. Rejects anything else to
/// prevent CSS breakout, `url(...)` exfiltration, or code injection.
fn sanitize_css_color(raw: &str, fallback: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("transparent") {
        return "transparent".to_owned();
    }
    let bytes = trimmed.as_bytes();
    if matches!(bytes.len(), 4 | 7 | 9)
        && bytes[0] == b'#'
        && bytes[1..].iter().all(u8::is_ascii_hexdigit)
    {
        trimmed.to_owned()
    } else {
        fallback.to_owned()
    }
}

/// Sanitizes an untrusted identifier into a safe ASCII `[A-Za-z_][A-Za-z0-9_]*`
/// identifier for TypeScript, JavaScript, Svelte, and Swift code generation.
fn sanitize_code_ident(raw: &str, fallback: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(64));
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch);
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_');
    let mut ident = if trimmed.is_empty() {
        fallback.to_owned()
    } else if trimmed.as_bytes()[0].is_ascii_digit() {
        format!("_{trimmed}")
    } else {
        trimmed.to_owned()
    };
    const RESERVED: &[&str] = &[
        "async", "await", "break", "case", "catch", "class", "const", "continue", "debugger",
        "default", "delete", "do", "else", "enum", "export", "extends", "false", "finally", "for",
        "func", "function", "if", "implements", "import", "in", "init", "instanceof", "interface",
        "let", "new", "nil", "null", "of", "package", "private", "protected", "public", "return",
        "self", "Self", "static", "struct", "super", "switch", "this", "throw", "true", "try",
        "type", "typeof", "undefined", "var", "void", "while", "with", "yield",
    ];
    if RESERVED.contains(&ident.as_str()) {
        ident.push('_');
    }
    ident
}

fn sanitize_single_line_comment(raw: &str) -> String {
    raw.chars()
        // JavaScript also ends a line at U+2028 and U+2029.
        .map(|c| if matches!(c, '\r' | '\n' | '\0' | '\u{2028}' | '\u{2029}') { ' ' } else { c })
        .collect()
}

fn js_string_literal(raw: &str) -> String {
    let json = serde_json::to_string(raw).unwrap_or_else(|_| "\"\"".to_owned());
    crate::encoding::escape_script_json(&json)
}

fn css_color_expr(hex: &str, token: Option<&'static str>) -> String {
    match token {
        Some(t) => css_kit_var(t).to_owned(),
        None => sanitize_css_color(hex, "#000000"),
    }
}

fn type_role_for<'a>(role: &str, pack: &'a StylePack) -> &'a TypeRole {
    match role {
        "display" => &pack.typography.display,
        "headline" => &pack.typography.headline,
        "lower_third" => &pack.typography.lower_third,
        "caption" => &pack.typography.caption,
        "mono" => &pack.typography.mono,
        _ => &pack.typography.body,
    }
}

fn html_tag_for_role(role: &str) -> &'static str {
    match role {
        "display" => "h1",
        "headline" => "h2",
        "lower_third" => "h3",
        "caption" => "small",
        "mono" => "code",
        _ => "p",
    }
}

fn fmt_px(v: f64) -> String {
    if (v - v.round()).abs() < 0.01 {
        format!("{}px", v.round() as i64)
    } else {
        format!("{v:.1}px")
    }
}

fn fmt_em(v: f64) -> String {
    format!("{}em", (v * 1000.0).round() / 1000.0)
}

fn fmt_num(v: f64) -> String {
    if (v - v.round()).abs() < 0.01 {
        format!("{}", v.round() as i64)
    } else {
        format!("{v:.2}")
    }
}

fn escape_jsx_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '{' => out.push_str("&#123;"),
            '}' => out.push_str("&#125;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            _ => out.push(ch),
        }
    }
    out
}

fn escape_swift_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' | '\0' => {}
            _ => out.push(ch),
        }
    }
    out
}

fn ts_prop_type(kind: &PropKind) -> String {
    match kind {
        PropKind::Text | PropKind::Color | PropKind::Finish => "string".into(),
        PropKind::Bool => "boolean".into(),
        PropKind::Enum { options } => options
            .iter()
            .map(|o| js_string_literal(o))
            .collect::<Vec<_>>()
            .join(" | "),
    }
}

fn ts_prop_default(val: &PropValue) -> String {
    match val {
        PropValue::Bool(b) => if *b { "true" } else { "false" }.into(),
        PropValue::Text(s) => js_string_literal(s),
    }
}

/// One CSS property and its value.
type Decl = (&'static str, String);

fn css_flow_decls(flow: Flow) -> Vec<Decl> {
    let dir = match flow.axis {
        Axis::Horizontal => "row",
        Axis::Vertical => "column",
    };
    let align = match flow.align {
        Cross::Start => "flex-start",
        Cross::Center => "center",
        Cross::End => "flex-end",
        Cross::Stretch => "stretch",
    };
    let justify = match flow.justify {
        Justify::Start => "flex-start",
        Justify::Center => "center",
        Justify::End => "flex-end",
        Justify::SpaceBetween => "space-between",
    };
    let pad = if let Some([t, r, b, l]) = flow.padding_sides {
        format!("{} {} {} {}", fmt_px(t), fmt_px(r), fmt_px(b), fmt_px(l))
    } else {
        fmt_px(flow.padding)
    };
    let mut out = vec![
        ("display", "flex".to_owned()),
        ("flex-direction", dir.to_owned()),
        ("gap", fmt_px(flow.gap)),
        ("padding", pad),
        ("align-items", align.to_owned()),
        ("justify-content", justify.to_owned()),
    ];
    if flow.wrap {
        out.push(("flex-wrap", "wrap".to_owned()));
    }
    out
}

/// Where a node sits and how big it is, shared by every web stack.
fn layout_decls(node: &ExportNode) -> Vec<Decl> {
    let mut out: Vec<Decl> = Vec::new();
    let (w, h) = node.size;
    if let Some((x, y)) = node.pos {
        out.push(("position", "absolute".into()));
        out.push(("left", fmt_px(x)));
        out.push(("top", fmt_px(y)));
    } else if node.is_free() || (node.is_frame && node.image.is_some()) {
        out.push(("position", "relative".into()));
    }
    if let (Some(ts), Some((content, _))) = (&node.type_style, &node.text) {
        if let Some(width) = ts.width {
            out.push(("width", fmt_px(width)));
        }
        if node.pos.is_some() && ts.width.is_none() {
            out.push(("white-space", "pre".into()));
        } else if content.contains('\n') {
            out.push(("white-space", "pre-wrap".into()));
        }
        return out;
    }
    // A picture that reaches past its layer must not push its neighbours.
    let outset = node.still.as_ref().filter(|_| !node.is_frame).map_or([0.0; 4], |s| s.outset);
    let spills = outset.iter().any(|o| *o > 0.0);
    if spills && node.pos.is_none() {
        out.push(("margin", outset.map(|o| fmt_px(-o)).join(" ")));
    }
    let hugs = node.flow.is_some_and(|f| f.hug) && !node.children.is_empty();
    if w <= 0.0 || h <= 0.0 || hugs {
        return out;
    }
    if node.pos.is_some() {
        out.push(("width", fmt_px(w)));
        out.push(("height", fmt_px(h)));
    } else if node.flow.is_some() && node.parent_flow.is_none() {
        // A top-level auto layout frame may shrink on a narrow page.
        out.push(("width", "100%".into()));
        out.push(("max-width", fmt_px(w)));
        out.push(("min-height", fmt_px(h)));
    } else {
        let stretch = node.parent_flow.filter(|f| f.align == Cross::Stretch).map(|f| f.axis);
        if stretch == Some(Axis::Vertical) {
            if node.image.is_some() && !node.is_frame {
                let wide = fmt_px(outset[1] + outset[3]);
                out.push(("width", if spills { format!("calc(100% + {wide})") } else { "100%".into() }));
            }
        } else {
            out.push(("width", fmt_px(w)));
        }
        if stretch != Some(Axis::Horizontal) {
            out.push((if node.flow.is_some() { "min-height" } else { "height" }, fmt_px(h)));
        }
        out.push(("flex-shrink", "0".into()));
    }
    if node.flow.is_some() || node.stroke.is_some() {
        out.push(("box-sizing", "border-box".into()));
    }
    out
}

fn text_decls(node: &ExportNode, ts: &TypeStyle) -> Vec<Decl> {
    use crate::lettering::{TextAlign, TextDecoration};
    let mut out = vec![
        ("margin", "0".to_owned()),
        ("color", css_color_expr(&node.fill_hex, node.fill_token)),
        ("font-family", format!("'{}', sans-serif", escape_css_string(&ts.family))),
        ("font-size", fmt_px(ts.size_px)),
        ("font-weight", ts.weight.to_string()),
        ("line-height", fmt_num(ts.line_height)),
    ];
    if ts.tracking_em.abs() > 0.0005 {
        out.push(("letter-spacing", fmt_em(ts.tracking_em)));
    }
    match ts.align {
        TextAlign::Left => {}
        TextAlign::Center => out.push(("text-align", "center".into())),
        TextAlign::Right => out.push(("text-align", "right".into())),
        TextAlign::Justify => out.push(("text-align", "justify".into())),
    }
    match ts.decoration {
        TextDecoration::None => {}
        TextDecoration::Underline => out.push(("text-decoration", "underline".into())),
        TextDecoration::Strike => out.push(("text-decoration", "line-through".into())),
    }
    out.extend(layout_decls(node));
    out
}

/// Styles for a frame or a rectangle.
fn box_decls(node: &ExportNode) -> Vec<Decl> {
    let mut out = node.flow.map(css_flow_decls).unwrap_or_default();
    out.push(("background", css_color_expr(&node.fill_hex, node.fill_token)));
    let radius = node.corner_radius.unwrap_or(0.0);
    if radius > 0.0 || node.is_frame {
        out.push(("border-radius", fmt_px(radius)));
    }
    if node.cuts() {
        out.push(("overflow", "hidden".into()));
    } else if node.open {
        out.push(("overflow", "visible".into()));
    }
    if node.is_frame && (radius > 0.0 || node.clip || node.image.is_some()) {
        out.push(("isolation", "isolate".into()));
    }
    if let Some((ref hex, token, w)) = node.stroke {
        let line = format!("{} solid {}", fmt_px(w), css_color_expr(hex, token));
        if node.is_free() {
            // A border would push positioned children in by its width.
            out.push(("outline", line));
            out.push(("outline-offset", fmt_px(-w / 2.0)));
        } else {
            out.push(("border", line));
        }
    }
    out.extend(layout_decls(node));
    out
}

fn image_decls(node: &ExportNode) -> Vec<Decl> {
    let mut out = vec![("display", "block".to_owned()), ("object-fit", "cover".to_owned())];
    if node.is_frame {
        // An image-filled frame draws it behind its children.
        for (k, v) in [("position", "absolute"), ("inset", "0"), ("width", "100%"), ("height", "100%"), ("z-index", "-1")] {
            out.push((k, v.into()));
        }
        return out;
    }
    if let Some(r) = node.corner_radius.filter(|r| *r > 0.0) {
        out.push(("border-radius", fmt_px(r)));
    }
    if let Some(blend) = &node.blend {
        out.push(("mix-blend-mode", blend.clone()));
    }
    out.extend(layout_decls(node));
    out
}

fn shape_decls(node: &ExportNode) -> Vec<Decl> {
    let mut out = vec![
        ("display", "block".to_owned()),
        ("overflow", "visible".to_owned()),
        ("fill", css_color_expr(&node.fill_hex, node.fill_token)),
    ];
    if let Some((ref hex, token, w)) = node.stroke {
        out.push(("stroke", css_color_expr(hex, token)));
        out.push(("stroke-width", fmt_num(w)));
    }
    out.extend(layout_decls(node));
    out
}

fn css_text(decls: &[Decl]) -> String {
    decls.iter().map(|(k, v)| format!("{k}: {v};")).collect::<Vec<_>>().join(" ")
}

/// `{ fontSize: 34, color: "var(--kit-ink)" }`
fn jsx_style(decls: &[Decl]) -> String {
    let fields = decls.iter().map(|(k, v)| {
        let mut key = String::new();
        let mut up = false;
        for c in k.chars() {
            if c == '-' {
                up = true;
            } else {
                key.push(if up { c.to_ascii_uppercase() } else { c });
                up = false;
            }
        }
        let value = match v.strip_suffix("px").unwrap_or(v).parse::<f64>() {
            Ok(n) => format!("{n}"),
            Err(_) => js_string_literal(v),
        };
        format!("{key}: {value}")
    });
    format!("{{ {} }}", fields.collect::<Vec<_>>().join(", "))
}

/// Tailwind classes for a node's place, size and image fit.
fn tailwind_layout(decls: &[Decl]) -> Vec<String> {
    decls
        .iter()
        .filter_map(|(k, v)| {
            let arb = v.replace(' ', "_");
            Some(match (*k, v.as_str()) {
                ("box-sizing", _) => return None,
                ("position", _) | ("display", _) => v.clone(),
                ("width", "100%") => "w-full".into(),
                ("height", "100%") => "h-full".into(),
                ("inset", _) => "inset-0".into(),
                ("z-index", _) => "-z-10".into(),
                ("flex-shrink", _) => "shrink-0".into(),
                ("object-fit", _) => "object-cover".into(),
                ("overflow", _) => format!("overflow-{v}"),
                ("white-space", _) => format!("whitespace-{v}"),
                ("left", _) => format!("left-[{arb}]"),
                ("top", _) => format!("top-[{arb}]"),
                ("width", _) => format!("w-[{arb}]"),
                ("height", _) => format!("h-[{arb}]"),
                ("max-width", _) => format!("max-w-[{arb}]"),
                ("min-height", _) => format!("min-h-[{arb}]"),
                ("border-radius", _) => format!("rounded-[{arb}]"),
                _ => format!("[{k}:{arb}]"),
            })
        })
        .collect()
}

fn kit_root_css_vars(pack: &StylePack) -> String {
    let radius = fmt_px(pack::num(&pack.layout.radius_px));
    let pad = fmt_px(pack::num(&pack.layout.pad_px));
    let stroke = fmt_px(pack::num(&pack.layout.stroke_px));
    let (spring_linear, spring_ms) = bake_css_spring_linear(
        pack::num(&pack.motion.spring_stiffness),
        pack::num(&pack.motion.spring_damping),
    );
    format!(
        "  --kit-bg: {};\n\
         \x20 --kit-surface: {};\n\
         \x20 --kit-ink: {};\n\
         \x20 --kit-muted: {};\n\
         \x20 --kit-accent: {};\n\
         \x20 --kit-on-accent: {};\n\
         \x20 --kit-border: {};\n\
         \x20 --kit-danger: {};\n\
         \x20 --kit-radius: {radius};\n\
         \x20 --kit-pad: {pad};\n\
         \x20 --kit-stroke: {stroke};\n\
         \x20 --kit-font-display: \"{}\", system-ui, sans-serif;\n\
         \x20 --kit-font-body: \"{}\", system-ui, sans-serif;\n\
         \x20 --kit-font-mono: \"{}\", ui-monospace, monospace;\n\
         \x20 --kit-spring-fallback: cubic-bezier(0.22, 1, 0.36, 1);\n\
         \x20 --kit-spring-ms: {spring_ms}ms;\n\
         \x20 --kit-spring: {spring_linear};\n",
        sanitize_css_color(&pack.palette.bg, "#0f131a"),
        sanitize_css_color(&pack.palette.surface, "#171d27"),
        sanitize_css_color(&pack.palette.ink, "#e8eef6"),
        sanitize_css_color(&pack.palette.muted, "#8b9bb0"),
        sanitize_css_color(&pack.palette.accent, "#4c9aff"),
        sanitize_css_color(&pack.palette.on_accent, "#09111c"),
        sanitize_css_color(&pack.palette.border, "#2a3444"),
        sanitize_css_color(&pack.palette.danger, "#f06470"),
        escape_css_string(&pack.typography.display.family),
        escape_css_string(&pack.typography.body.family),
        escape_css_string(&pack.typography.mono.family),
    )
}

// ---------------------------------------------------------------------------------------------
// 1) HTML / CSS
// ---------------------------------------------------------------------------------------------

fn render_html_css(spec: &ExportSpec, pack: &StylePack, font_css: &str, asset_base: &str) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "<!doctype html>");
    let _ = writeln!(out, "<html lang=\"en\">");
    let _ = writeln!(out, "<head>");
    let _ = writeln!(out, "  <meta charset=\"utf-8\" />");
    let _ = writeln!(
        out,
        "  <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\" />"
    );
    let _ = writeln!(out, "  <title>{}</title>", escape_html(&spec.pascal_name));
    let _ = writeln!(out, "  <style>");
    if !font_css.trim().is_empty() {
        for line in font_css.lines() {
            let _ = writeln!(out, "    {line}");
        }
    }
    let _ = writeln!(out, "    :root {{");
    for line in kit_root_css_vars(pack).lines() {
        let _ = writeln!(out, "    {line}");
    }
    let _ = writeln!(out, "    }}");
    let _ = writeln!(out, "    * {{ box-sizing: border-box; }}");
    let _ = writeln!(
        out,
        "    body {{ margin: 0; background: var(--kit-bg); color: var(--kit-ink); font-family: var(--kit-font-body); -webkit-font-smoothing: antialiased; box-sizing: border-box; }}"
    );
    // Wide artboards keep their drawn width.
    let page_pad = 2.0 * pack::num(&pack.layout.pad_px);
    let max_width = fmt_px(spec.roots.iter().map(|n| n.size.0 + page_pad).fold(1200.0, f64::max));
    let _ = writeln!(
        out,
        "    .kit-page {{ display: flex; flex-direction: column; gap: var(--kit-pad); max-width: {max_width}; margin: 0 auto; padding: var(--kit-pad); }}"
    );
    let _ = writeln!(
        out,
        "    .kit-frame {{ border-radius: var(--kit-radius); overflow: hidden; isolation: isolate; transition-property: transform, background-color; transition-duration: var(--kit-spring-ms); transition-timing-function: cubic-bezier(0.22, 1, 0.36, 1); transition-timing-function: var(--kit-spring); }}"
    );
    let _ = writeln!(
        out,
        "    .kit-glass {{ -webkit-backdrop-filter: blur(12px); backdrop-filter: blur(12px); }}"
    );
    let _ = writeln!(
        out,
        "    @media (prefers-reduced-motion: reduce) {{ .kit-frame {{ transition: none; }} }}"
    );
    let _ = writeln!(out, "  </style>");
    let _ = writeln!(out, "</head>");
    let _ = writeln!(out, "<body>");
    if spec.is_page {
        let _ = writeln!(out, "  <main class=\"kit-page\" data-atomic-page=\"{}\">", escape_html(&spec.id));
        if spec.roots.is_empty() {
            let _ = writeln!(
                out,
                "    <section class=\"kit-frame\" style=\"background: var(--kit-surface); padding: var(--kit-pad);\">"
            );
            let _ = writeln!(out, "      <p>{}</p>", escape_html(&spec.pascal_name));
            let _ = writeln!(out, "    </section>");
        } else {
            for node in &spec.roots {
                write_html_node(&mut out, node, asset_base, 4, true);
            }
        }
        let _ = writeln!(out, "  </main>");
    } else {
        for node in &spec.roots {
            write_html_node(&mut out, node, asset_base, 2, false);
        }
    }
    let _ = writeln!(out, "</body>");
    let _ = writeln!(out, "</html>");
    out
}

fn write_html_node(
    out: &mut String,
    node: &ExportNode,
    asset_base: &str,
    indent: usize,
    is_top_section: bool,
) {
    let pad = " ".repeat(indent);
    if let Some(slot_id) = &node.slot_id {
        let safe_comment = escape_html(slot_id).replace("--", "-");
        let _ = writeln!(
            out,
            "{pad}<div data-slot=\"{}\"><!-- {safe_comment} slot --></div>",
            escape_html(slot_id),
        );
        return;
    }
    if let (Some((content, role)), Some(ts)) = (&node.text, &node.type_style) {
        let tag = html_tag_for_role(role);
        let _ = writeln!(
            out,
            "{pad}<{tag} style=\"{}\">{}</{tag}>",
            escape_html(&css_text(&text_decls(node, ts))).replace("&#39;", "'"),
            escape_html(content),
        );
        return;
    }
    let img = |pad: &str| {
        node.image.as_ref().map(|path| {
            let url: Vec<String> = path.split('/').map(encode_css_url_segment).collect();
            format!(
                "{pad}<img src=\"{}{}\" alt=\"{}\" style=\"{}\" />\n",
                escape_html(asset_base),
                url.join("/"),
                escape_html(node.alt()),
                css_text(&image_decls(node)),
            )
        })
    };
    if !node.is_frame && let Some(line) = img(&pad) {
        out.push_str(&line);
        return;
    }
    if let Some((d, view)) = &node.shape {
        let _ = writeln!(
            out,
            "{pad}<svg data-node=\"{}\" viewBox=\"{view}\" aria-hidden=\"true\" style=\"{}\"><path d=\"{d}\" /></svg>",
            escape_html(&node.id),
            css_text(&shape_decls(node)),
        );
        return;
    }

    let tag = if is_top_section && node.is_frame { "section" } else { "div" };
    let vessel_attr = node
        .vessel_id
        .as_deref()
        .map(|v| format!(" data-vessel=\"{}\"", escape_html(v)))
        .unwrap_or_default();
    let class_attr = if node.is_frame { " class=\"kit-frame\"" } else { "" };
    let _ = writeln!(
        out,
        "{pad}<{tag}{class_attr} data-node=\"{}\"{vessel_attr} style=\"{}{}\">",
        escape_html(&node.id),
        css_text(&box_decls(node)),
        // Still paths are plain ASCII made by `still::render`.
        node.still_border()
            .map(|(path, fit)| format!(" border-image: url('{}{path}') {fit};", escape_html(asset_base)))
            .unwrap_or_default(),
    );
    if let Some(line) = img(&format!("{pad}  ")) {
        out.push_str(&line);
    }
    for child in &node.children {
        write_html_node(out, child, asset_base, indent + 2, false);
    }
    let _ = writeln!(out, "{pad}</{tag}>");
}

// ---------------------------------------------------------------------------------------------
// 2) React + Tailwind
// ---------------------------------------------------------------------------------------------

fn render_react_tailwind(spec: &ExportSpec, pack: &StylePack) -> String {
    let comp_name = sanitize_code_ident(&spec.pascal_name, "AtomicComponent");
    let bg_hex = sanitize_css_color(&pack.palette.bg, "#0f131a");
    let ink_hex = sanitize_css_color(&pack.palette.ink, "#e8eef6");
    let surface_hex = sanitize_css_color(&pack.palette.surface, "#171d27");
    let mut out = String::new();
    let images = image_imports(spec);
    if !spec.slot_ids.is_empty() {
        let _ = writeln!(out, "import type {{ ReactNode }} from \"react\";");
    }
    // tokens.css carries the @font-face rules.
    let _ = writeln!(out, "import \"./tokens.css\";\n{}", image_import_lines(&images, ""));
    let _ = writeln!(out, "export interface {comp_name}Props {{");
    for p in &spec.props {
        let prop_ident = sanitize_code_ident(&p.name, "prop");
        let _ = writeln!(out, "  {prop_ident}?: {};", ts_prop_type(&p.kind));
    }
    for slot in &spec.slot_ids {
        let slot_ident = sanitize_code_ident(slot, "slot");
        let _ = writeln!(out, "  {slot_ident}?: ReactNode;");
    }
    let _ = writeln!(out, "  className?: string;");
    let _ = writeln!(out, "}}\n");

    let mut params = Vec::new();
    for p in &spec.props {
        let prop_ident = sanitize_code_ident(&p.name, "prop");
        params.push(format!("{prop_ident} = {}", ts_prop_default(&p.default)));
    }
    for slot in &spec.slot_ids {
        params.push(sanitize_code_ident(slot, "slot"));
    }
    params.push("className = \"\"".into());

    let _ = writeln!(
        out,
        "export function {comp_name}({{ {} }}: {comp_name}Props) {{",
        params.join(", "),
    );
    let _ = writeln!(out, "  return (");
    if spec.is_page {
        let pad_px = fmt_px(pack::num(&pack.layout.pad_px));
        let _ = writeln!(
            out,
            "    <main className={{`min-h-screen flex flex-col gap-[{pad_px}] p-[{pad_px}] bg-[{bg_hex}] text-[{ink_hex}] ${{className}}`}}>"
        );
        if spec.roots.is_empty() {
            let radius = fmt_px(pack::num(&pack.layout.radius_px));
            let _ = writeln!(
                out,
                "      <section className=\"rounded-[{radius}] bg-[{surface_hex}] p-[{pad_px}]\">"
            );
            let _ = writeln!(
                out,
                "        <p className=\"text-[{ink_hex}]\">{}</p>",
                escape_jsx_text(&spec.pascal_name)
            );
            let _ = writeln!(out, "      </section>");
        } else {
            for node in &spec.roots {
                write_react_tw_node(&mut out, node, &images, 6, true, false);
            }
        }
        let _ = writeln!(out, "    </main>");
    } else if let Some(root) = spec.roots.first() {
        write_react_tw_node(&mut out, root, &images, 4, false, true);
    } else {
        let _ = writeln!(out, "    <div className={{className}} />");
    }
    let _ = writeln!(out, "  );");
    let _ = writeln!(out, "}}");
    out
}

fn tailwind_flow_classes(flow: Flow) -> Vec<String> {
    let mut cls = vec![
        "flex".into(),
        match flow.axis {
            Axis::Horizontal => "flex-row".into(),
            Axis::Vertical => "flex-col".into(),
        },
        format!("gap-[{}]", fmt_px(flow.gap)),
    ];
    if let Some([t, r, b, l]) = flow.padding_sides {
        cls.push(format!("pt-[{}]", fmt_px(t)));
        cls.push(format!("pr-[{}]", fmt_px(r)));
        cls.push(format!("pb-[{}]", fmt_px(b)));
        cls.push(format!("pl-[{}]", fmt_px(l)));
    } else if flow.padding > 0.0 {
        cls.push(format!("p-[{}]", fmt_px(flow.padding)));
    }
    cls.push(
        match flow.align {
            Cross::Start => "items-start",
            Cross::Center => "items-center",
            Cross::End => "items-end",
            Cross::Stretch => "items-stretch",
        }
        .into(),
    );
    cls.push(
        match flow.justify {
            Justify::Start => "justify-start",
            Justify::Center => "justify-center",
            Justify::End => "justify-end",
            Justify::SpaceBetween => "justify-between",
        }
        .into(),
    );
    if flow.wrap {
        cls.push("flex-wrap".into());
    }
    cls
}

fn write_react_tw_node(
    out: &mut String,
    node: &ExportNode,
    images: &[(String, String)],
    indent: usize,
    is_top_section: bool,
    append_class_prop: bool,
) {
    use crate::lettering::{TextAlign, TextDecoration};
    let pad = " ".repeat(indent);
    if let Some(slot_id) = &node.slot_id {
        let slot_ident = sanitize_code_ident(slot_id, "slot");
        let _ = writeln!(
            out,
            "{pad}<div data-slot=\"{}\">{{{slot_ident}}}</div>",
            escape_html(slot_id)
        );
        return;
    }
    if let (Some((content, role)), Some(ts)) = (&node.text, &node.type_style) {
        let tag = html_tag_for_role(role);
        let mut classes = vec![format!("text-[{}]", sanitize_css_color(&node.fill_hex, "#e8eef6"))];
        if ts.family.chars().all(|c| c.is_ascii_alphanumeric() || " -".contains(c)) {
            classes.push(format!("font-['{}']", ts.family.trim().replace(' ', "_")));
        }
        classes.push(format!("text-[{}]", fmt_px(ts.size_px)));
        classes.push(format!("font-[{}]", ts.weight));
        classes.push(format!("leading-[{}]", fmt_num(ts.line_height)));
        if ts.tracking_em.abs() > 0.0005 {
            classes.push(format!("tracking-[{}]", fmt_em(ts.tracking_em)));
        }
        match ts.align {
            TextAlign::Left => {}
            TextAlign::Center => classes.push("text-center".into()),
            TextAlign::Right => classes.push("text-right".into()),
            TextAlign::Justify => classes.push("text-justify".into()),
        }
        match ts.decoration {
            TextDecoration::None => {}
            TextDecoration::Underline => classes.push("underline".into()),
            TextDecoration::Strike => classes.push("line-through".into()),
        }
        classes.extend(tailwind_layout(&layout_decls(node)));
        let body = match &node.bound_text_prop {
            Some(prop) => format!("{{{}}}", sanitize_code_ident(prop, "prop")),
            None => escape_jsx_text(content),
        };
        let _ = writeln!(out, "{pad}<{tag} className=\"{}\">{body}</{tag}>", classes.join(" "));
        return;
    }
    let img = |pad: &str| {
        node.image.as_ref().map(|path| {
            format!(
                "{pad}<img src={{{}}} alt=\"{}\" className=\"{}\" />\n",
                image_ident(images, path),
                escape_html(node.alt()),
                tailwind_layout(&image_decls(node)).join(" "),
            )
        })
    };
    if !node.is_frame && let Some(line) = img(&pad) {
        out.push_str(&line);
        return;
    }
    if let Some((d, view)) = &node.shape {
        let mut classes = tailwind_layout(&layout_decls(node));
        classes.push("overflow-visible".into());
        classes.push(format!("fill-[{}]", sanitize_css_color(&node.fill_hex, "#171d27")));
        if let Some((ref hex, _, w)) = node.stroke {
            classes.push(format!("stroke-[{}]", sanitize_css_color(hex, "#2a3444")));
            classes.push(format!("stroke-[{}]", fmt_px(w)));
        }
        let _ = writeln!(
            out,
            "{pad}<svg viewBox=\"{view}\" aria-hidden=\"true\" className=\"{}\"><path d=\"{d}\" /></svg>",
            classes.join(" "),
        );
        return;
    }

    let mut classes = node.flow.map_or_else(Vec::new, tailwind_flow_classes);
    let fill = sanitize_css_color(&node.fill_hex, "#171d27");
    if fill != "transparent" {
        classes.push(format!("bg-[{fill}]"));
    }
    let radius = node.corner_radius.unwrap_or(0.0);
    if radius > 0.0 {
        classes.push(format!("rounded-[{}]", fmt_px(radius)));
    }
    if node.cuts() {
        classes.push("overflow-hidden".into());
    }
    if node.is_frame && node.image.is_some() {
        classes.push("isolate".into());
    }
    if let Some((ref shex, _, sw)) = node.stroke {
        let color = sanitize_css_color(shex, "#2a3444");
        if node.is_free() {
            classes.push(format!("[outline:{}_solid_{color}]", fmt_px(sw)));
            classes.push(format!("[outline-offset:{}]", fmt_px(-sw / 2.0)));
        } else {
            classes.push(format!("border-[{}]", fmt_px(sw)));
            classes.push(format!("border-[{color}]"));
        }
    }
    classes.extend(tailwind_layout(&layout_decls(node)));

    let tag = if is_top_section && node.is_frame { "section" } else { "div" };
    let class_str = classes.join(" ");
    let class_attr = if append_class_prop {
        format!("className={{`{class_str} ${{className}}`}}")
    } else {
        format!("className=\"{class_str}\"")
    };
    let vessel_attr = node
        .vessel_id
        .as_deref()
        .map(|v| format!(" data-vessel=\"{}\"", escape_html(v)))
        .unwrap_or_default();
    let still_attr = node
        .still_border()
        .map(|(path, fit)| format!(" style={{{{ borderImage: `url(\"${{{}}}\") {fit}` }}}}", image_ident(images, path)))
        .unwrap_or_default();
    let _ = writeln!(
        out,
        "{pad}<{tag} data-atomic-node=\"{}\"{vessel_attr} {class_attr}{still_attr}>",
        escape_html(&node.id)
    );
    if let Some(line) = img(&format!("{pad}  ")) {
        out.push_str(&line);
    }
    for child in &node.children {
        write_react_tw_node(out, child, images, indent + 2, false, false);
    }
    let _ = writeln!(out, "{pad}</{tag}>");
}

// ---------------------------------------------------------------------------------------------
// 3) React + Tokens (full-page generator; component mode delegates directly to export_tsx)
// ---------------------------------------------------------------------------------------------

fn render_react_tokens_page(spec: &ExportSpec, pack: &StylePack) -> String {
    let comp_name = sanitize_code_ident(&spec.pascal_name, "AtomicPage");
    let mut out = String::new();
    let _ = writeln!(out, "import type {{ CSSProperties }} from \"react\";");
    let images = image_imports(spec);
    let _ = writeln!(out, "import \"./tokens.css\";\n{}", image_import_lines(&images, ""));
    let _ = writeln!(out, "export interface {comp_name}Props {{");
    let _ = writeln!(out, "  className?: string;");
    let _ = writeln!(out, "  style?: CSSProperties;");
    let _ = writeln!(out, "}}\n");
    let _ = writeln!(
        out,
        "export function {comp_name}({{ className, style }}: {comp_name}Props) {{",
    );
    let pad_px = pack::num(&pack.layout.pad_px);
    let _ = writeln!(out, "  return (");
    let _ = writeln!(out, "    <main");
    let _ = writeln!(out, "      className={{className}}");
    let _ = writeln!(out, "      data-atomic-page=\"{}\"", escape_html(&spec.id));
    let _ = writeln!(out, "      style={{{{");
    let _ = writeln!(out, "        display: \"flex\",");
    let _ = writeln!(out, "        flexDirection: \"column\",");
    let _ = writeln!(out, "        gap: {pad_px},");
    let _ = writeln!(out, "        padding: {pad_px},");
    let _ = writeln!(out, "        background: \"var(--kit-bg)\",");
    let _ = writeln!(out, "        color: \"var(--kit-ink)\",");
    let _ = writeln!(out, "        ...style,");
    let _ = writeln!(out, "      }}}}");
    let _ = writeln!(out, "    >");
    if spec.roots.is_empty() {
        let radius = pack::num(&pack.layout.radius_px);
        let _ = writeln!(
            out,
            "      <section style={{{{ background: \"var(--kit-surface)\", padding: {pad_px}, borderRadius: {radius} }}}}>"
        );
        let _ = writeln!(out, "        <p>{}</p>", escape_jsx_text(&spec.pascal_name));
        let _ = writeln!(out, "      </section>");
    } else {
        for node in &spec.roots {
            write_react_tokens_node(&mut out, node, &images, 6, true);
        }
    }
    let _ = writeln!(out, "    </main>");
    let _ = writeln!(out, "  );");
    let _ = writeln!(out, "}}");
    out
}

fn write_react_tokens_node(
    out: &mut String,
    node: &ExportNode,
    images: &[(String, String)],
    indent: usize,
    is_top_section: bool,
) {
    let pad = " ".repeat(indent);
    if let (Some((content, role)), Some(ts)) = (&node.text, &node.type_style) {
        let tag = html_tag_for_role(role);
        let _ = writeln!(
            out,
            "{pad}<{tag} style={{{}}}>{}</{tag}>",
            jsx_style(&text_decls(node, ts)),
            escape_jsx_text(content),
        );
        return;
    }
    let img = |pad: &str| {
        node.image.as_ref().map(|path| {
            format!(
                "{pad}<img src={{{}}} alt=\"{}\" style={{{}}} />\n",
                image_ident(images, path),
                escape_html(node.alt()),
                jsx_style(&image_decls(node)),
            )
        })
    };
    if !node.is_frame && let Some(line) = img(&pad) {
        out.push_str(&line);
        return;
    }
    if let Some((d, view)) = &node.shape {
        let _ = writeln!(
            out,
            "{pad}<svg viewBox=\"{view}\" aria-hidden=\"true\" style={{{}}}><path d=\"{d}\" /></svg>",
            jsx_style(&shape_decls(node)),
        );
        return;
    }
    let tag = if is_top_section && node.is_frame { "section" } else { "div" };
    let vessel_attr = node
        .vessel_id
        .as_deref()
        .map(|v| format!(" data-vessel=\"{}\"", escape_html(v)))
        .unwrap_or_default();
    let mut style = jsx_style(&box_decls(node));
    if let Some((path, fit)) = node.still_border() {
        style.truncate(style.len() - 2);
        let _ = write!(style, ", borderImage: `url(\"${{{}}}\") {fit}` }}", image_ident(images, path));
    }
    let _ = writeln!(
        out,
        "{pad}<{tag} data-atomic-node=\"{}\"{vessel_attr} style={{{style}}}>",
        escape_html(&node.id),
    );
    if let Some(line) = img(&format!("{pad}  ")) {
        out.push_str(&line);
    }
    for child in &node.children {
        write_react_tokens_node(out, child, images, indent + 2, false);
    }
    let _ = writeln!(out, "{pad}</{tag}>");
}

// ---------------------------------------------------------------------------------------------
// 4) SwiftUI (idiomatic Crest / iOS / macOS View)
// ---------------------------------------------------------------------------------------------

fn swift_color_expr(hex: &str, token: Option<&'static str>) -> String {
    match token {
        Some("bg") => "KitTokens.bg".into(),
        Some("surface") => "KitTokens.surface".into(),
        Some("ink") => "KitTokens.ink".into(),
        Some("muted") => "KitTokens.muted".into(),
        Some("accent") => "KitTokens.accent".into(),
        Some("on_accent") => "KitTokens.onAccent".into(),
        Some("border") => "KitTokens.border".into(),
        Some("danger") => "KitTokens.danger".into(),
        _ => format!(
            "Color(hex: \"{}\")",
            sanitize_css_color(hex, "#000000")
        ),
    }
}

fn swift_font_weight(weight: i64) -> &'static str {
    if weight >= 700 {
        ".bold"
    } else if weight >= 600 {
        ".semibold"
    } else if weight >= 500 {
        ".medium"
    } else {
        ".regular"
    }
}

fn render_swiftui(spec: &ExportSpec, pack: &StylePack) -> String {
    let view_name = sanitize_code_ident(&spec.pascal_name, "AtomicView");
    let mut out = String::new();
    let _ = writeln!(out, "import SwiftUI\n");
    let _ = writeln!(out, "enum KitTokens {{");
    let _ = writeln!(
        out,
        "    static let bg = Color(hex: \"{}\")",
        sanitize_css_color(&pack.palette.bg, "#0f131a")
    );
    let _ = writeln!(
        out,
        "    static let surface = Color(hex: \"{}\")",
        sanitize_css_color(&pack.palette.surface, "#171d27")
    );
    let _ = writeln!(
        out,
        "    static let ink = Color(hex: \"{}\")",
        sanitize_css_color(&pack.palette.ink, "#e8eef6")
    );
    let _ = writeln!(
        out,
        "    static let muted = Color(hex: \"{}\")",
        sanitize_css_color(&pack.palette.muted, "#8b9bb0")
    );
    let _ = writeln!(
        out,
        "    static let accent = Color(hex: \"{}\")",
        sanitize_css_color(&pack.palette.accent, "#4c9aff")
    );
    let _ = writeln!(
        out,
        "    static let onAccent = Color(hex: \"{}\")",
        sanitize_css_color(&pack.palette.on_accent, "#09111c")
    );
    let _ = writeln!(
        out,
        "    static let border = Color(hex: \"{}\")",
        sanitize_css_color(&pack.palette.border, "#2a3444")
    );
    let _ = writeln!(
        out,
        "    static let danger = Color(hex: \"{}\")",
        sanitize_css_color(&pack.palette.danger, "#f06470")
    );
    let _ = writeln!(
        out,
        "    static let radius: CGFloat = {}",
        fmt_num(pack::num(&pack.layout.radius_px))
    );
    let _ = writeln!(
        out,
        "    static let pad: CGFloat = {}",
        fmt_num(pack::num(&pack.layout.pad_px))
    );
    let _ = writeln!(out, "}}\n");

    let _ = writeln!(out, "struct {view_name}: View {{");
    for p in &spec.props {
        let prop_ident = sanitize_code_ident(&p.name, "prop");
        match (&p.kind, &p.default) {
            (PropKind::Bool, PropValue::Bool(b)) => {
                let _ = writeln!(out, "    var {prop_ident}: Bool = {b}");
            }
            (_, PropValue::Text(s)) => {
                let _ = writeln!(
                    out,
                    "    var {prop_ident}: String = \"{}\"",
                    escape_swift_string(s)
                );
            }
            _ => {
                let _ = writeln!(out, "    var {prop_ident}: String = \"\"");
            }
        }
    }
    if !spec.props.is_empty() {
        let _ = writeln!(out);
    }
    let _ = writeln!(out, "    var body: some View {{");
    if spec.is_page {
        let _ = writeln!(out, "        ScrollView {{");
        let _ = writeln!(
            out,
            "            VStack(alignment: .leading, spacing: KitTokens.pad) {{"
        );
        if spec.roots.is_empty() {
            let _ = writeln!(
                out,
                "                Text(\"{}\")",
                escape_swift_string(&spec.pascal_name)
            );
            let _ = writeln!(out, "                    .foregroundStyle(KitTokens.ink)");
        } else {
            for node in &spec.roots {
                write_swiftui_node(&mut out, node, 16);
            }
        }
        let _ = writeln!(out, "            }}");
        let _ = writeln!(out, "            .padding(KitTokens.pad)");
        let _ = writeln!(out, "        }}");
        let _ = writeln!(out, "        .background(KitTokens.bg)");
    } else if let Some(root) = spec.roots.first() {
        write_swiftui_node(&mut out, root, 8);
    } else {
        let _ = writeln!(
            out,
            "        Text(\"{}\").foregroundStyle(KitTokens.ink)",
            escape_swift_string(&spec.pascal_name)
        );
    }
    let _ = writeln!(out, "    }}");
    let _ = writeln!(out, "}}\n");

    let _ = writeln!(out, "private extension Color {{");
    let _ = writeln!(out, "    init(hex: String) {{");
    let _ = writeln!(
        out,
        "        let cleaned = hex.trimmingCharacters(in: CharacterSet.alphanumerics.inverted)"
    );
    let _ = writeln!(out, "        var int: UInt64 = 0");
    let _ = writeln!(out, "        Scanner(string: cleaned).scanHexInt64(&int)");
    let _ = writeln!(
        out,
        "        let r = Double((int >> 16) & 0xFF) / 255.0"
    );
    let _ = writeln!(
        out,
        "        let g = Double((int >> 8) & 0xFF) / 255.0"
    );
    let _ = writeln!(out, "        let b = Double(int & 0xFF) / 255.0");
    let _ = writeln!(out, "        self.init(red: r, green: g, blue: b)");
    let _ = writeln!(out, "    }}");
    let _ = writeln!(out, "}}");
    out
}

/// SwiftUI drawing commands for SVG path data, scaled to the layer's drawn size.
fn swift_path_body(d: &str, view: &str, size: (f64, f64)) -> Option<String> {
    use kurbo::PathEl;
    let v: Vec<f64> = view.split(' ').filter_map(|n| n.parse().ok()).collect();
    let [x0, y0, w, h] = v[..] else { return None };
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let at = |p: kurbo::Point| {
        format!("CGPoint(x: {}, y: {})", fmt_num((p.x - x0) * size.0 / w), fmt_num((p.y - y0) * size.1 / h))
    };
    let path = kurbo::BezPath::from_svg(d).ok()?;
    let steps = path.elements().iter().map(|el| match *el {
        PathEl::MoveTo(p) => format!("p.move(to: {})", at(p)),
        PathEl::LineTo(p) => format!("p.addLine(to: {})", at(p)),
        PathEl::QuadTo(c, p) => format!("p.addQuadCurve(to: {}, control: {})", at(p), at(c)),
        PathEl::CurveTo(a, b, p) => format!("p.addCurve(to: {}, control1: {}, control2: {})", at(p), at(a), at(b)),
        PathEl::ClosePath => "p.closeSubpath()".into(),
    });
    Some(steps.collect::<Vec<_>>().join("\n"))
}

fn swift_frame_alignment(flow: Flow) -> &'static str {
    let main = match flow.justify {
        Justify::Center => 1,
        Justify::End => 2,
        Justify::Start | Justify::SpaceBetween => 0,
    };
    let cross = match flow.align {
        Cross::Center => 1,
        Cross::End => 2,
        Cross::Start | Cross::Stretch => 0,
    };
    let (x, y) = if flow.axis == Axis::Horizontal { (main, cross) } else { (cross, main) };
    [
        [".topLeading", ".top", ".topTrailing"],
        [".leading", ".center", ".trailing"],
        [".bottomLeading", ".bottom", ".bottomTrailing"],
    ][y][x]
}

/// Negative padding that lets a picture reach past its layer.
fn swift_outset(outset: [f64; 4]) -> String {
    let [t, r, b, l] = outset.map(|o| fmt_num(-o));
    format!("EdgeInsets(top: {t}, leading: {l}, bottom: {b}, trailing: {r})")
}

fn write_swiftui_node(out: &mut String, node: &ExportNode, indent: usize) {
    use crate::lettering::{TextAlign, TextDecoration};
    let pad = " ".repeat(indent);
    let offset = |out: &mut String, pad: &str| {
        if let Some((x, y)) = node.pos {
            let _ = writeln!(out, "{pad}.offset(x: {}, y: {})", fmt_num(x), fmt_num(y));
        }
    };
    if let Some(slot_id) = &node.slot_id {
        let _ = writeln!(out, "{pad}// Slot: {}", sanitize_single_line_comment(slot_id));
        let _ = writeln!(out, "{pad}EmptyView()");
        return;
    }
    if let (Some((content, _)), Some(ts)) = (&node.text, &node.type_style) {
        if let Some(prop_name) = &node.bound_text_prop {
            let _ = writeln!(out, "{pad}Text({})", sanitize_code_ident(prop_name, "prop"));
        } else {
            let _ = writeln!(out, "{pad}Text(\"{}\")", escape_swift_string(content));
        }
        let _ = writeln!(
            out,
            "{pad}    .font(.custom(\"{}\", size: {}))",
            escape_swift_string(&ts.family),
            fmt_num(ts.size_px)
        );
        if ts.weight >= 500 {
            let _ = writeln!(out, "{pad}    .fontWeight({})", swift_font_weight(ts.weight));
        }
        if ts.tracking_em.abs() > 0.0005 {
            let _ = writeln!(out, "{pad}    .tracking({})", fmt_num(ts.tracking_em * ts.size_px));
        }
        match ts.decoration {
            TextDecoration::None => {}
            TextDecoration::Underline => { let _ = writeln!(out, "{pad}    .underline()"); }
            TextDecoration::Strike => { let _ = writeln!(out, "{pad}    .strikethrough()"); }
        }
        let _ = writeln!(
            out,
            "{pad}    .foregroundStyle({})",
            swift_color_expr(&node.fill_hex, node.fill_token)
        );
        if let Some(w) = ts.width {
            let (text, frame) = match ts.align {
                TextAlign::Center => (".center", ".center"),
                TextAlign::Right => (".trailing", ".trailing"),
                TextAlign::Left | TextAlign::Justify => (".leading", ".leading"),
            };
            let _ = writeln!(out, "{pad}    .multilineTextAlignment({text})");
            let _ = writeln!(out, "{pad}    .frame(width: {}, alignment: {frame})", fmt_num(w));
        } else if node.pos.is_some() {
            let _ = writeln!(out, "{pad}    .fixedSize()");
        }
        offset(out, &format!("{pad}    "));
        return;
    }

    let (w, h) = node.size;
    let sized = w > 0.0 && h > 0.0;
    let frame = format!(".frame(width: {}, height: {})", fmt_num(w), fmt_num(h));
    let radius = node.corner_radius.unwrap_or(0.0);
    let color = swift_color_expr(&node.fill_hex, node.fill_token);
    let clear = node.fill_token.is_none() && node.fill_hex.trim().eq_ignore_ascii_case("transparent");
    let image = node.image.as_deref().map(|path| {
        // Add the exported image to the asset catalog under this name.
        let stem = Path::new(path).file_stem().and_then(|s| s.to_str()).unwrap_or("image");
        format!("Image(\"{}\")", escape_swift_string(stem))
    });

    if !node.is_frame && let Some(image) = &image {
        let _ = writeln!(out, "{pad}{image}");
        let _ = writeln!(out, "{pad}    .resizable()");
        let _ = writeln!(out, "{pad}    .scaledToFill()");
        if sized {
            let _ = writeln!(out, "{pad}    {frame}");
        }
        if radius > 0.0 {
            let _ = writeln!(out, "{pad}    .cornerRadius({})", fmt_num(radius));
        } else {
            let _ = writeln!(out, "{pad}    .clipped()");
        }
        if let Some(still) = &node.still {
            let _ = writeln!(out, "{pad}    .accessibilityHidden(true)");
            if let Some(blend) = &node.blend {
                let blend = if blend == "soft-light" { "softLight" } else { blend };
                let _ = writeln!(out, "{pad}    .blendMode(.{blend})");
            }
            if node.pos.is_none() && still.outset.iter().any(|o| *o > 0.0) {
                let _ = writeln!(out, "{pad}    .padding({})", swift_outset(still.outset));
            }
        } else {
            let _ = writeln!(out, "{pad}    .accessibilityLabel(\"{}\")", escape_swift_string(&node.name));
        }
        offset(out, &format!("{pad}    "));
        return;
    }
    if !node.is_frame && node.children.is_empty() {
        match node.shape.as_ref().and_then(|(d, v)| swift_path_body(d, v, node.size)) {
            Some(body) => {
                let _ = writeln!(out, "{pad}Path {{ p in");
                for line in body.lines() {
                    let _ = writeln!(out, "{pad}    {line}");
                }
                let _ = writeln!(out, "{pad}}}");
            }
            None => { let _ = writeln!(out, "{pad}Rectangle()"); }
        }
        let fill = if clear { "Color.clear".to_owned() } else { color };
        let _ = writeln!(out, "{pad}    .fill({fill})");
        if sized {
            let _ = writeln!(out, "{pad}    {frame}");
        }
        if radius > 0.0 {
            let _ = writeln!(out, "{pad}    .cornerRadius({})", fmt_num(radius));
        }
        if let Some((ref shex, stok, sw)) = node.stroke && node.shape.is_none() {
            let _ = writeln!(
                out,
                "{pad}    .overlay(RoundedRectangle(cornerRadius: {}).stroke({}, lineWidth: {}))",
                fmt_num(radius),
                swift_color_expr(shex, stok),
                fmt_num(sw)
            );
        }
        offset(out, &format!("{pad}    "));
        return;
    }

    let between = node.flow.is_some_and(|f| f.justify == Justify::SpaceBetween) && node.children.len() > 1;
    let stack_decl = match node.flow {
        Some(flow) => {
            // Spacers between children carry the gap when they are spread apart.
            let spacing = if between { "0".to_owned() } else { fmt_num(flow.gap) };
            match flow.axis {
                Axis::Horizontal => {
                    let align = match flow.align {
                        Cross::Start => ".top",
                        Cross::End => ".bottom",
                        Cross::Center | Cross::Stretch => ".center",
                    };
                    format!("HStack(alignment: {align}, spacing: {spacing})")
                }
                Axis::Vertical => {
                    let align = match flow.align {
                        Cross::Start | Cross::Stretch => ".leading",
                        Cross::End => ".trailing",
                        Cross::Center => ".center",
                    };
                    format!("VStack(alignment: {align}, spacing: {spacing})")
                }
            }
        }
        None => "ZStack(alignment: .topLeading)".into(),
    };
    if node.children.is_empty() {
        let _ = writeln!(out, "{pad}Color.clear");
    } else {
        let _ = writeln!(out, "{pad}{stack_decl} {{");
        for (i, child) in node.children.iter().enumerate() {
            if between && i > 0 {
                let gap = node.flow.map_or(0.0, |f| f.gap);
                let _ = writeln!(out, "{pad}    Spacer(minLength: {})", fmt_num(gap));
            }
            write_swiftui_node(out, child, indent + 4);
        }
        let _ = writeln!(out, "{pad}}}");
    }
    if let Some(flow) = node.flow {
        if let Some([t, r, b, l]) = flow.padding_sides {
            let _ = writeln!(
                out,
                "{pad}.padding(EdgeInsets(top: {}, leading: {}, bottom: {}, trailing: {}))",
                fmt_num(t), fmt_num(l), fmt_num(b), fmt_num(r)
            );
        } else if flow.padding > 0.0 {
            let _ = writeln!(out, "{pad}.padding({})", fmt_num(flow.padding));
        }
    }
    if sized && !(node.flow.is_some_and(|f| f.hug) && !node.children.is_empty()) {
        let _ = writeln!(
            out,
            "{pad}.frame(width: {}, height: {}, alignment: {})",
            fmt_num(w),
            fmt_num(h),
            node.flow.map_or(".topLeading", swift_frame_alignment)
        );
    }
    if let Some(image) = &image {
        let _ = writeln!(out, "{pad}.background({image}.resizable().scaledToFill())");
    } else if !clear && node.open && radius > 0.0 {
        let _ = writeln!(out, "{pad}.background({color}, in: RoundedRectangle(cornerRadius: {}))", fmt_num(radius));
    } else if !clear {
        let _ = writeln!(out, "{pad}.background({color})");
    }
    if node.open {
        // A picture inside reaches past this frame.
    } else if radius > 0.0 {
        let _ = writeln!(out, "{pad}.cornerRadius({})", fmt_num(radius));
    } else if node.clip {
        let _ = writeln!(out, "{pad}.clipped()");
    }
    if let Some(still) = &node.still {
        // After the clip, so a shadow or glow stays whole.
        let stem = Path::new(&still.path).file_stem().and_then(|s| s.to_str()).unwrap_or("still");
        let _ = writeln!(
            out,
            "{pad}.background(Image(\"{}\").resizable().padding({}).accessibilityHidden(true))",
            escape_swift_string(stem),
            swift_outset(still.outset)
        );
    }
    if let Some((ref shex, stok, sw)) = node.stroke {
        let _ = writeln!(
            out,
            "{pad}.overlay(RoundedRectangle(cornerRadius: {}).stroke({}, lineWidth: {}))",
            fmt_num(radius),
            swift_color_expr(shex, stok),
            fmt_num(sw)
        );
    }
    offset(out, &pad);
}

// ---------------------------------------------------------------------------------------------
// 5) Svelte 5 SFC
// ---------------------------------------------------------------------------------------------

fn render_svelte(spec: &ExportSpec, pack: &StylePack) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "<script lang=\"ts\">");
    let images = image_imports(spec);
    // tokens.css carries the @font-face rules.
    let _ = writeln!(out, "  import \"./tokens.css\";");
    out.push_str(&image_import_lines(&images, "  "));
    if !spec.slot_ids.is_empty() {
        let _ = writeln!(out, "  import type {{ Snippet }} from \"svelte\";\n");
    }
    if !spec.props.is_empty() || !spec.slot_ids.is_empty() {
        let _ = writeln!(out, "  interface Props {{");
        for p in &spec.props {
            let prop_ident = sanitize_code_ident(&p.name, "prop");
            let _ = writeln!(out, "    {prop_ident}?: {};", ts_prop_type(&p.kind));
        }
        for slot in &spec.slot_ids {
            let slot_ident = sanitize_code_ident(slot, "slot");
            let _ = writeln!(out, "    {slot_ident}?: Snippet;");
        }
        let _ = writeln!(out, "  }}\n");
        let mut binds = Vec::new();
        for p in &spec.props {
            let prop_ident = sanitize_code_ident(&p.name, "prop");
            binds.push(format!("{prop_ident} = {}", ts_prop_default(&p.default)));
        }
        for slot in &spec.slot_ids {
            binds.push(sanitize_code_ident(slot, "slot"));
        }
        let _ = writeln!(out, "  let {{ {} }}: Props = $props();", binds.join(", "));
    } else {
        let _ = writeln!(out, "  const pageTitle = {};", js_string_literal(&spec.pascal_name));
    }
    let _ = writeln!(out, "</script>\n");

    if spec.is_page {
        let _ = writeln!(
            out,
            "<main class=\"kit-page\" data-atomic-page=\"{}\" aria-label={{pageTitle}}>",
            escape_svelte_attr(&spec.id)
        );
        if spec.roots.is_empty() {
            let _ = writeln!(out, "  <section class=\"kit-frame\">");
            let _ = writeln!(out, "    <p>{{pageTitle}}</p>");
            let _ = writeln!(out, "  </section>");
        } else {
            for node in &spec.roots {
                write_svelte_node(&mut out, node, &images, 2, true);
            }
        }
        let _ = writeln!(out, "</main>\n");
    } else {
        for node in &spec.roots {
            write_svelte_node(&mut out, node, &images, 0, false);
        }
        let _ = writeln!(out);
    }

    let _ = writeln!(out, "<style>");
    let _ = writeln!(out, "  :global(:root) {{");
    for line in kit_root_css_vars(pack).lines() {
        let _ = writeln!(out, "  {line}");
    }
    let _ = writeln!(out, "  }}");
    let _ = writeln!(
        out,
        "  .kit-page {{ display: flex; flex-direction: column; gap: var(--kit-pad); padding: var(--kit-pad); background: var(--kit-bg); color: var(--kit-ink); font-family: var(--kit-font-body); -webkit-font-smoothing: antialiased; box-sizing: border-box; }}"
    );
    let _ = writeln!(
        out,
        "  .kit-frame {{ border-radius: var(--kit-radius); overflow: hidden; isolation: isolate; transition-property: transform, background-color; transition-duration: var(--kit-spring-ms); transition-timing-function: cubic-bezier(0.22, 1, 0.36, 1); transition-timing-function: var(--kit-spring); }}"
    );
    let _ = writeln!(
        out,
        "  .kit-glass {{ -webkit-backdrop-filter: blur(12px); backdrop-filter: blur(12px); }}"
    );
    let _ = writeln!(
        out,
        "  @media (prefers-reduced-motion: reduce) {{ .kit-frame {{ transition: none; }} }}"
    );
    let _ = writeln!(out, "</style>");
    out
}

fn write_svelte_node(
    out: &mut String,
    node: &ExportNode,
    images: &[(String, String)],
    indent: usize,
    is_top_section: bool,
) {
    let pad = " ".repeat(indent);
    if let Some(slot_id) = &node.slot_id {
        let slot_ident = sanitize_code_ident(slot_id, "slot");
        let _ = writeln!(
            out,
            "{pad}<div data-slot=\"{}\">{{@render {slot_ident}?.()}}</div>",
            escape_svelte_attr(slot_id),
        );
        return;
    }
    if let (Some((content, role)), Some(ts)) = (&node.text, &node.type_style) {
        let tag = html_tag_for_role(role);
        let style = escape_svelte_attr(&css_text(&text_decls(node, ts))).replace("&#39;", "'");
        let body = match &node.bound_text_prop {
            Some(prop) => format!("{{{}}}", sanitize_code_ident(prop, "prop")),
            None => escape_jsx_text(content),
        };
        let _ = writeln!(out, "{pad}<{tag} style=\"{style}\">{body}</{tag}>");
        return;
    }
    let img = |pad: &str| {
        node.image.as_ref().map(|path| {
            format!(
                "{pad}<img src={{{}}} alt=\"{}\" style=\"{}\" />\n",
                image_ident(images, path),
                escape_jsx_text(node.alt()).replace('"', "&quot;"),
                css_text(&image_decls(node)),
            )
        })
    };
    if !node.is_frame && let Some(line) = img(&pad) {
        out.push_str(&line);
        return;
    }
    if let Some((d, view)) = &node.shape {
        let _ = writeln!(
            out,
            "{pad}<svg viewBox=\"{view}\" aria-hidden=\"true\" style=\"{}\"><path d=\"{d}\" /></svg>",
            css_text(&shape_decls(node)),
        );
        return;
    }
    let tag = if is_top_section && node.is_frame { "section" } else { "div" };
    let class_attr = if node.is_frame { " class=\"kit-frame\"" } else { "" };
    let vessel_attr = node
        .vessel_id
        .as_deref()
        .map(|v| format!(" data-vessel=\"{}\"", escape_svelte_attr(v)))
        .unwrap_or_default();
    let _ = writeln!(
        out,
        "{pad}<{tag}{class_attr} data-atomic-node=\"{}\"{vessel_attr} style=\"{}{}\">",
        escape_svelte_attr(&node.id),
        css_text(&box_decls(node)),
        node.still_border()
            .map(|(path, fit)| format!(" border-image: url('{{{}}}') {fit};", image_ident(images, path)))
            .unwrap_or_default(),
    );
    if let Some(line) = img(&format!("{pad}  ")) {
        out.push_str(&line);
    }
    for child in &node.children {
        write_svelte_node(out, child, images, indent + 2, false);
    }
    let _ = writeln!(out, "{pad}</{tag}>");
}

// ---------------------------------------------------------------------------------------------
// 6) Three.js ES Module & Shader Bridge
// ---------------------------------------------------------------------------------------------

fn three_fragment_shader_for_preset(preset: pack::ShaderPreset) -> &'static str {
    match preset {
        pack::ShaderPreset::FilmHalation => {
            r#"precision highp float;
uniform vec3 uBg;
uniform vec3 uSurface;
uniform vec3 uAccent;
uniform vec3 uTint;
uniform float uIntensity;
uniform float uScale;
uniform float uTime;
uniform vec2 uPointer;
varying vec2 vUv;

float hash21(vec2 p) {
  p = fract(p * vec2(123.34, 456.21));
  p += dot(p, p + 45.32);
  return fract(p.x * p.y);
}

void main() {
  vec2 uv = vUv;
  vec2 focus = vec2(0.5) + uPointer * 0.14;
  float dist = length(uv - focus);
  vec3 base = mix(uSurface, uBg, smoothstep(0.08, 0.88, dist));
  float core = exp(-dist * dist * (4.5 * max(0.25, uScale)));
  float halo = exp(-dist * dist * (1.7 * max(0.25, uScale))) * (0.45 + 0.55 * uIntensity);
  vec3 warmHalo = mix(uAccent, uTint, 0.55) * halo * 0.72;
  float grain = (hash21(floor(uv * 360.0 * max(0.5, uScale)) + floor(uTime * 24.0)) - 0.5) * 0.06 * uIntensity;
  float vignette = 1.0 - smoothstep(0.45, 0.98, length(uv - 0.5)) * 0.28;
  vec3 col = (base + uAccent * core * 0.35 + warmHalo) * vignette + grain;
  gl_FragColor = vec4(clamp(col, 0.0, 1.0), 1.0);
}"#
        }
        pack::ShaderPreset::Risograph => {
            r#"precision highp float;
uniform vec3 uBg;
uniform vec3 uSurface;
uniform vec3 uAccent;
uniform vec3 uTint;
uniform float uIntensity;
uniform float uScale;
uniform float uTime;
uniform vec2 uPointer;
varying vec2 vUv;

float halftone(vec2 uv, float angle, float density) {
  float c = cos(angle);
  float s = sin(angle);
  vec2 rot = mat2(c, -s, s, c) * uv * density;
  vec2 cell = fract(rot) - 0.5;
  return 1.0 - smoothstep(0.18, 0.42, length(cell));
}

void main() {
  vec2 uv = vUv;
  float density = 42.0 * max(0.4, uScale);
  vec2 shift = vec2(0.004, -0.003) * (1.0 + uIntensity) + uPointer * 0.006;
  float grad = clamp(1.0 - length(uv - (vec2(0.48, 0.46) + uPointer * 0.1)), 0.0, 1.0);
  float inkA = halftone(uv, 0.26, density) * smoothstep(0.18, 0.85, grad);
  float inkB = halftone(uv + shift, -0.52, density * 0.92) * smoothstep(0.25, 0.92, 1.0 - uv.y + sin(uTime * 0.4) * 0.04);
  vec3 paper = mix(uBg, uSurface, 0.45);
  vec3 col = mix(paper, uAccent, inkA * (0.45 + 0.45 * uIntensity));
  col = mix(col, uTint, inkB * 0.38 * uIntensity);
  gl_FragColor = vec4(clamp(col, 0.0, 1.0), 1.0);
}"#
        }
        pack::ShaderPreset::CrtScan => {
            r#"precision highp float;
uniform vec3 uBg;
uniform vec3 uSurface;
uniform vec3 uAccent;
uniform vec3 uTint;
uniform float uIntensity;
uniform float uScale;
uniform float uTime;
uniform vec2 uPointer;
varying vec2 vUv;

void main() {
  vec2 centered = vUv * 2.0 - 1.0;
  centered *= 1.0 + dot(centered, centered) * (0.06 * uIntensity);
  vec2 uv = centered * 0.5 + 0.5;
  float scan = 0.86 + 0.14 * sin((uv.y * 240.0 * max(0.5, uScale)) + uTime * 2.5);
  float phosphor = 0.94 + 0.06 * cos(uv.x * 360.0 * max(0.5, uScale));
  float glow = exp(-length(uv - (vec2(0.5) + uPointer * 0.12)) * 2.4);
  vec3 base = mix(uBg, uSurface, 0.55) + mix(uAccent, uTint, 0.35) * glow * (0.42 + 0.35 * uIntensity);
  vec3 col = base * mix(1.0, scan * phosphor, clamp(uIntensity, 0.15, 1.0));
  float edgeMask = step(0.0, uv.x) * step(uv.x, 1.0) * step(0.0, uv.y) * step(uv.y, 1.0);
  gl_FragColor = vec4(clamp(col * edgeMask, 0.0, 1.0), 1.0);
}"#
        }
        pack::ShaderPreset::InkWash => {
            r#"precision highp float;
uniform vec3 uBg;
uniform vec3 uSurface;
uniform vec3 uAccent;
uniform vec3 uTint;
uniform float uIntensity;
uniform float uScale;
uniform float uTime;
uniform vec2 uPointer;
varying vec2 vUv;

float hash(vec2 p) {
  return fract(sin(dot(p, vec2(127.1, 311.7))) * 43758.5453123);
}

float noise(vec2 p) {
  vec2 i = floor(p);
  vec2 f = fract(p);
  vec2 u = f * f * (3.0 - 2.0 * f);
  return mix(
    mix(hash(i), hash(i + vec2(1.0, 0.0)), u.x),
    mix(hash(i + vec2(0.0, 1.0)), hash(i + vec2(1.0, 1.0)), u.x),
    u.y
  );
}

float fbm(vec2 p) {
  float v = 0.0;
  float a = 0.5;
  for (int i = 0; i < 4; i++) {
    v += a * noise(p);
    p *= 2.03;
    a *= 0.5;
  }
  return v;
}

void main() {
  vec2 uv = vUv;
  float s = 3.2 * max(0.35, uScale);
  float n1 = fbm(uv * s + uPointer * 0.35 + vec2(uTime * 0.06, -uTime * 0.04));
  float n2 = fbm(uv * s * 1.9 + vec2(n1 * 1.35));
  float wash = smoothstep(0.22, 0.82, n2);
  vec3 col = mix(uBg, uSurface, 0.35 + 0.55 * n1);
  col = mix(col, mix(uAccent, uTint, 0.3), wash * (0.3 + 0.5 * uIntensity));
  gl_FragColor = vec4(clamp(col, 0.0, 1.0), 1.0);
}"#
        }
        pack::ShaderPreset::DitherBayer => {
            r#"precision highp float;
uniform vec3 uBg;
uniform vec3 uSurface;
uniform vec3 uAccent;
uniform vec3 uTint;
uniform float uIntensity;
uniform float uScale;
uniform float uTime;
uniform vec2 uPointer;
varying vec2 vUv;

float bayer4(vec2 p) {
  vec2 m = mod(floor(p), 4.0);
  int x = int(m.x);
  int y = int(m.y);
  int idx = y * 4 + x;
  if (idx == 0) return 0.0 / 16.0;
  if (idx == 1) return 8.0 / 16.0;
  if (idx == 2) return 2.0 / 16.0;
  if (idx == 3) return 10.0 / 16.0;
  if (idx == 4) return 12.0 / 16.0;
  if (idx == 5) return 4.0 / 16.0;
  if (idx == 6) return 14.0 / 16.0;
  if (idx == 7) return 6.0 / 16.0;
  if (idx == 8) return 3.0 / 16.0;
  if (idx == 9) return 11.0 / 16.0;
  if (idx == 10) return 1.0 / 16.0;
  if (idx == 11) return 9.0 / 16.0;
  if (idx == 12) return 15.0 / 16.0;
  if (idx == 13) return 7.0 / 16.0;
  if (idx == 14) return 13.0 / 16.0;
  return 5.0 / 16.0;
}

void main() {
  vec2 uv = vUv;
  float px = 128.0 * max(0.35, uScale);
  float threshold = bayer4(uv * px);
  float field = clamp(1.0 - length(uv - (vec2(0.5) + uPointer * 0.14)) * 1.15 + sin(uTime * 0.6) * 0.03, 0.0, 1.0);
  float band = step(threshold, field * (0.75 + 0.35 * uIntensity));
  float accentBand = step(threshold, smoothstep(0.55, 0.98, field) * uIntensity);
  vec3 col = mix(uBg, uSurface, band);
  col = mix(col, mix(uAccent, uTint, 0.25), accentBand);
  gl_FragColor = vec4(clamp(col, 0.0, 1.0), 1.0);
}"#
        }
        pack::ShaderPreset::None => {
            r#"precision highp float;
uniform vec3 uBg;
uniform vec3 uSurface;
uniform vec3 uAccent;
uniform vec3 uTint;
uniform float uIntensity;
uniform float uScale;
uniform float uTime;
uniform vec2 uPointer;
varying vec2 vUv;

void main() {
  vec2 uv = vUv;
  vec2 centered = uv - 0.5;
  vec2 focus = uPointer * 0.16;
  float r = length(centered - focus);
  float fresnel = pow(clamp(1.0 - abs(centered.x * 1.25) - abs(centered.y * 0.85), 0.0, 1.0), 2.0);
  float disp = (0.012 + 0.018 * uIntensity) / max(0.35, uScale);
  float waveR = sin((uv.x + disp + uTime * 0.12) * 6.28318 * max(0.5, uScale)) * 0.5 + 0.5;
  float waveB = cos((uv.y - disp - uTime * 0.09) * 6.28318 * max(0.5, uScale)) * 0.5 + 0.5;
  vec3 glass = mix(uBg, uSurface, smoothstep(0.85, 0.05, r));
  vec3 chroma = vec3(uAccent.r * waveR, mix(uAccent.g, uTint.g, 0.5), uTint.b * waveB);
  vec3 col = mix(glass, chroma, (0.16 + 0.28 * uIntensity) * (0.35 + 0.65 * fresnel));
  gl_FragColor = vec4(clamp(col, 0.0, 1.0), 1.0);
}"#
        }
    }
}

struct ThreeLayerShader {
    label: String,
    shader: String,
    finish: crate::finish::Finish,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    area: f64,
    intensity: f32,
    scale: f32,
    angle_deg: f32,
    phase: f32,
    tint: String,
}

fn finish_three_shader_name(finish: crate::finish::Finish) -> String {
    use crate::finish::Finish;
    match finish {
        Finish::ChromaticGlass => "chromatic-glass".to_owned(),
        Finish::Prism => "prism".to_owned(),
        Finish::Flare => "flare".to_owned(),
        Finish::Ember => "ember".to_owned(),
        Finish::GrainGradient => "grain-gradient".to_owned(),
        Finish::MeshGradient | Finish::StaticMeshGradient => "mesh-gradient".to_owned(),
        Finish::Alloy => "alloy".to_owned(),
        Finish::PaperTexture => "paper-texture".to_owned(),
        Finish::BayerDither | Finish::Dithering | Finish::ImageDithering => "bayer-dither".to_owned(),
        Finish::Risograph => "risograph".to_owned(),
        Finish::Scanlines => "crt-scanlines".to_owned(),
        other => other.name().to_ascii_lowercase().replace(' ', "-"),
    }
}

fn finish_to_three_preset(finish: crate::finish::Finish) -> pack::ShaderPreset {
    use crate::finish::Finish;
    match finish {
        Finish::Flare | Finish::Ember | Finish::GrainGradient => pack::ShaderPreset::FilmHalation,
        Finish::Risograph | Finish::HalftoneDots | Finish::HalftoneCmyk => pack::ShaderPreset::Risograph,
        Finish::Scanlines => pack::ShaderPreset::CrtScan,
        Finish::PaperTexture | Finish::MeshGradient | Finish::StaticMeshGradient => pack::ShaderPreset::InkWash,
        Finish::BayerDither | Finish::Dithering | Finish::ImageDithering => pack::ShaderPreset::DitherBayer,
        Finish::ChromaticGlass | Finish::Prism | Finish::Alloy | _ => pack::ShaderPreset::None,
    }
}

fn resolve_shader_tint(tint: Option<&str>, pack: &StylePack) -> String {
    match tint.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => pack
            .palette
            .get(raw)
            .map(str::to_owned)
            .unwrap_or_else(|| raw.to_owned()),
        None => pack.palette.accent.clone(),
    }
}

fn collect_three_layer_shaders(scene: &Scene, pack: &StylePack) -> Vec<ThreeLayerShader> {
    let mut scene_bounds: Option<kurbo::Rect> = None;
    for &id in &scene.order {
        let Some(node) = scene.nodes.get(id) else {
            continue;
        };
        if node.hidden {
            continue;
        }
        let b = node.bounds().abs();
        if b.width() <= 0.0 && b.height() <= 0.0 {
            continue;
        }
        scene_bounds = Some(match scene_bounds {
            Some(acc) => acc.union(b),
            None => b,
        });
    }
    let sb = scene_bounds.unwrap_or_else(|| kurbo::Rect::new(0.0, 0.0, 1.0, 1.0));
    let sb_w = sb.width().max(1.0);
    let sb_h = sb.height().max(1.0);

    let mut out = Vec::new();
    for &id in &scene.order {
        let Some(node) = scene.nodes.get(id) else {
            continue;
        };
        if node.hidden {
            continue;
        }
        let (finish, params) = if !node.finish.flat() {
            (node.finish, node.shader_params.clone())
        } else if let Some((f, p)) = node.fills.iter().find_map(|layer| {
            if !layer.visible {
                return None;
            }
            match &layer.kind {
                crate::scene::FillKind::Shader { finish, params } if !finish.flat() => {
                    Some((*finish, params.clone()))
                }
                _ => None,
            }
        }) {
            (f, p)
        } else {
            continue;
        };

        let b = node.bounds().abs();
        let norm_x = ((b.x0 - sb.x0) / sb_w).clamp(0.0, 1.0);
        let norm_y = ((b.y0 - sb.y0) / sb_h).clamp(0.0, 1.0);
        let norm_w = (b.width() / sb_w).clamp(0.0, 1.0);
        let norm_h = (b.height() / sb_h).clamp(0.0, 1.0);
        let area = b.width().max(0.0) * b.height().max(0.0);
        let label = if let Some(title) = node
            .frame_title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            title.to_owned()
        } else if !node.name.trim().is_empty() {
            node.name.trim().to_owned()
        } else {
            "Layer".to_owned()
        };
        out.push(ThreeLayerShader {
            label,
            shader: finish_three_shader_name(finish),
            finish,
            x: norm_x,
            y: norm_y,
            width: norm_w,
            height: norm_h,
            area,
            intensity: params.intensity,
            scale: params.scale,
            angle_deg: params.angle_deg,
            phase: params.phase,
            tint: resolve_shader_tint(params.tint.as_deref(), pack),
        });
    }
    out
}

fn render_three_js(spec: &ExportSpec, scene: &Scene, pack: &StylePack) -> String {
    let layer_shaders = collect_three_layer_shaders(scene, pack);
    let hero_layer = layer_shaders
        .iter()
        .max_by(|a, b| a.area.total_cmp(&b.area));

    let pack_shader_explicit = pack
        .shader
        .as_ref()
        .is_some_and(|s| s.preset != pack::ShaderPreset::None);
    let shader = pack.shader.clone().unwrap_or_default();
    let (preset, preset_str, intensity_num, scale_num, tint) = if pack_shader_explicit {
        (
            shader.preset,
            shader.preset.as_str().to_owned(),
            pack::num(&shader.intensity),
            pack::num(&shader.scale),
            shader.tint.clone(),
        )
    } else if let Some(hero) = hero_layer {
        (
            finish_to_three_preset(hero.finish),
            hero.shader.clone(),
            f64::from(hero.intensity),
            f64::from(hero.scale),
            hero.tint.clone(),
        )
    } else {
        (
            pack::ShaderPreset::None,
            "chromatic-glass".to_owned(),
            pack::num(&shader.intensity),
            pack::num(&shader.scale),
            shader.tint.clone(),
        )
    };
    let intensity = fmt_num(intensity_num);
    let scale = fmt_num(scale_num);
    let animate = if shader.animate { "true" } else { "false" };
    let key_temp_k = fmt_num(pack::num(&pack.scene3d.key_temp_k));
    let roughness_base = fmt_num(pack::num(&pack.scene3d.roughness_base));
    let world_bg = &pack.scene3d.world_bg;
    let frag = three_fragment_shader_for_preset(preset);

    let mut out = String::new();
    let _ = writeln!(
        out,
        "// Atomic Three.js Export — {} ({})",
        sanitize_single_line_comment(&spec.pascal_name),
        sanitize_single_line_comment(&preset_str)
    );
    let _ = writeln!(out, "import * as THREE from 'three';\n");
    let _ = writeln!(out, "export const ATOMIC_STYLE_TOKENS = {{");
    let _ = writeln!(out, "  palette: {{");
    let _ = writeln!(
        out,
        "    bg: {},",
        js_string_literal(&sanitize_css_color(&pack.palette.bg, "#0f131a"))
    );
    let _ = writeln!(
        out,
        "    surface: {},",
        js_string_literal(&sanitize_css_color(&pack.palette.surface, "#171d27"))
    );
    let _ = writeln!(
        out,
        "    ink: {},",
        js_string_literal(&sanitize_css_color(&pack.palette.ink, "#e8eef6"))
    );
    let _ = writeln!(
        out,
        "    accent: {},",
        js_string_literal(&sanitize_css_color(&pack.palette.accent, "#4c9aff"))
    );
    let _ = writeln!(
        out,
        "    border: {},",
        js_string_literal(&sanitize_css_color(&pack.palette.border, "#2a3444"))
    );
    let _ = writeln!(out, "  }},");
    let _ = writeln!(out, "  shader: {{");
    let _ = writeln!(out, "    preset: {},", js_string_literal(&preset_str));
    let _ = writeln!(out, "    intensity: {intensity},");
    let _ = writeln!(out, "    scale: {scale},");
    let _ = writeln!(
        out,
        "    tint: {},",
        js_string_literal(&sanitize_css_color(&tint, "#ffffff"))
    );
    let _ = writeln!(out, "    animate: {animate},");
    let _ = writeln!(out, "  }},");
    let _ = writeln!(out, "  scene3d: {{");
    let _ = writeln!(out, "    key_temp_k: {key_temp_k},");
    let _ = writeln!(out, "    roughness_base: {roughness_base},");
    let _ = writeln!(
        out,
        "    world_bg: {},",
        js_string_literal(&sanitize_css_color(world_bg, "#0f131a"))
    );
    let _ = writeln!(out, "  }},");
    let _ = writeln!(out, "}};\n");

    let _ = writeln!(out, "export const ATOMIC_LAYER_SHADERS = [");
    for layer in &layer_shaders {
        let _ = writeln!(out, "  {{");
        let _ = writeln!(out, "    label: {},", js_string_literal(&layer.label));
        let _ = writeln!(out, "    shader: {},", js_string_literal(&layer.shader));
        let _ = writeln!(
            out,
            "    bounds: {{ x: {}, y: {}, width: {}, height: {} }},",
            fmt_num(layer.x),
            fmt_num(layer.y),
            fmt_num(layer.width),
            fmt_num(layer.height),
        );
        let _ = writeln!(out, "    shaderParams: {{");
        let _ = writeln!(out, "      intensity: {},", fmt_num(f64::from(layer.intensity)));
        let _ = writeln!(out, "      scale: {},", fmt_num(f64::from(layer.scale)));
        let _ = writeln!(out, "      angleDeg: {},", fmt_num(f64::from(layer.angle_deg)));
        let _ = writeln!(out, "      phase: {},", fmt_num(f64::from(layer.phase)));
        let _ = writeln!(
            out,
            "      tint: {},",
            js_string_literal(&sanitize_css_color(&layer.tint, "#ffffff"))
        );
        let _ = writeln!(out, "    }},");
        let _ = writeln!(out, "  }},");
    }
    let _ = writeln!(out, "];\n");

    let _ = writeln!(out, "const VERTEX_SHADER = /* glsl */ `");
    let _ = writeln!(out, "varying vec2 vUv;");
    let _ = writeln!(out, "void main() {{");
    let _ = writeln!(out, "  vUv = uv;");
    let _ = writeln!(out, "  gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);");
    let _ = writeln!(out, "}}`;\n");

    let _ = writeln!(out, "const FRAGMENT_SHADER = /* glsl */ `");
    let _ = writeln!(out, "{frag}`;");
    let _ = writeln!(out);

    let _ = writeln!(out, "function kelvinToColor(kelvin) {{");
    let _ = writeln!(out, "  const temp = Math.max(1000, Math.min(40000, kelvin)) / 100;");
    let _ = writeln!(out, "  const r = temp <= 66 ? 255 : 329.698727446 * Math.pow(temp - 60, -0.1332047592);");
    let _ = writeln!(out, "  const g = temp <= 66");
    let _ = writeln!(out, "    ? 99.4708025861 * Math.log(temp) - 161.1195681661");
    let _ = writeln!(out, "    : 288.1221695283 * Math.pow(temp - 60, -0.0755148492);");
    let _ = writeln!(out, "  const b = temp >= 66 ? 255 : temp <= 19 ? 0 : 138.5177312231 * Math.log(temp - 10) - 305.0447927307;");
    let _ = writeln!(out, "  const clamp01 = (v) => Math.max(0, Math.min(255, v)) / 255;");
    let _ = writeln!(out, "  return new THREE.Color(clamp01(r), clamp01(g), clamp01(b));");
    let _ = writeln!(out, "}}\n");

    let _ = writeln!(out, "export function createAtomicShaderMaterial(overrides = {{}}) {{");
    let _ = writeln!(out, "  const uniforms = {{");
    let _ = writeln!(out, "    uBg: {{ value: new THREE.Color(overrides.bg ?? ATOMIC_STYLE_TOKENS.palette.bg) }},");
    let _ = writeln!(out, "    uSurface: {{ value: new THREE.Color(overrides.surface ?? ATOMIC_STYLE_TOKENS.palette.surface) }},");
    let _ = writeln!(out, "    uAccent: {{ value: new THREE.Color(overrides.accent ?? ATOMIC_STYLE_TOKENS.palette.accent) }},");
    let _ = writeln!(out, "    uTint: {{ value: new THREE.Color(overrides.tint ?? ATOMIC_STYLE_TOKENS.shader.tint) }},");
    let _ = writeln!(out, "    uIntensity: {{ value: overrides.intensity ?? ATOMIC_STYLE_TOKENS.shader.intensity }},");
    let _ = writeln!(out, "    uScale: {{ value: overrides.scale ?? ATOMIC_STYLE_TOKENS.shader.scale }},");
    let _ = writeln!(out, "    uTime: {{ value: 0 }},");
    let _ = writeln!(out, "    uPointer: {{ value: new THREE.Vector2(0, 0) }},");
    let _ = writeln!(out, "  }};");
    let _ = writeln!(out, "  return new THREE.ShaderMaterial({{");
    let _ = writeln!(out, "    uniforms,");
    let _ = writeln!(out, "    vertexShader: VERTEX_SHADER,");
    let _ = writeln!(out, "    fragmentShader: FRAGMENT_SHADER,");
    let _ = writeln!(out, "    depthWrite: true,");
    let _ = writeln!(out, "  }});");
    let _ = writeln!(out, "}}\n");

    let _ = writeln!(out, "export function mountAtomicStage(container, {{ interactive = true }} = {{}}) {{");
    let _ = writeln!(out, "  const reducedMotion = typeof window !== 'undefined'");
    let _ = writeln!(out, "    && typeof window.matchMedia === 'function'");
    let _ = writeln!(out, "    && window.matchMedia('(prefers-reduced-motion: reduce)').matches;");
    let _ = writeln!(out, "  const scene = new THREE.Scene();");
    let _ = writeln!(out, "  scene.background = new THREE.Color(ATOMIC_STYLE_TOKENS.scene3d.world_bg);");
    let _ = writeln!(out, "  const width = Math.max(1, container.clientWidth || 640);");
    let _ = writeln!(out, "  const height = Math.max(1, container.clientHeight || 400);");
    let _ = writeln!(out, "  const camera = new THREE.PerspectiveCamera(42, width / height, 0.1, 100);");
    let _ = writeln!(out, "  camera.position.set(0, 0, 3.2);");
    let _ = writeln!(out, "  const renderer = new THREE.WebGLRenderer({{ antialias: true, alpha: false }});");
    let _ = writeln!(out, "  renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));");
    let _ = writeln!(out, "  renderer.setSize(width, height);");
    let _ = writeln!(out, "  container.appendChild(renderer.domElement);");
    let _ = writeln!(out);
    let _ = writeln!(out, "  const keyLight = new THREE.DirectionalLight(kelvinToColor(ATOMIC_STYLE_TOKENS.scene3d.key_temp_k), 1.4);");
    let _ = writeln!(out, "  keyLight.position.set(2.5, 3.0, 4.0);");
    let _ = writeln!(out, "  scene.add(keyLight);");
    let _ = writeln!(out, "  scene.add(new THREE.AmbientLight(ATOMIC_STYLE_TOKENS.palette.surface, 0.45));");
    let _ = writeln!(out);
    let _ = writeln!(out, "  const material = createAtomicShaderMaterial();");
    let _ = writeln!(out, "  const geometry = new THREE.PlaneGeometry(2.6, 1.65, 1, 1);");
    let _ = writeln!(out, "  const mesh = new THREE.Mesh(geometry, material);");
    let _ = writeln!(out, "  const frameGeo = new THREE.BoxGeometry(2.68, 1.73, 0.08);");
    let _ = writeln!(out, "  const frameMat = new THREE.MeshStandardMaterial({{");
    let _ = writeln!(out, "    color: new THREE.Color(ATOMIC_STYLE_TOKENS.palette.border),");
    let _ = writeln!(out, "    roughness: ATOMIC_STYLE_TOKENS.scene3d.roughness_base,");
    let _ = writeln!(out, "    metalness: 0.12,");
    let _ = writeln!(out, "  }});");
    let _ = writeln!(out, "  const frameMesh = new THREE.Mesh(frameGeo, frameMat);");
    let _ = writeln!(out, "  frameMesh.position.z = -0.05;");
    let _ = writeln!(out, "  const stageGroup = new THREE.Group();");
    let _ = writeln!(out, "  stageGroup.add(frameMesh);");
    let _ = writeln!(out, "  stageGroup.add(mesh);");
    let _ = writeln!(out, "  scene.add(stageGroup);");
    let _ = writeln!(out);
    let _ = writeln!(out, "  const targetPointer = new THREE.Vector2(0, 0);");
    let _ = writeln!(out, "  const currentPointer = new THREE.Vector2(0, 0);");
    let _ = writeln!(out, "  const onPointerMove = (event) => {{");
    let _ = writeln!(out, "    const rect = container.getBoundingClientRect();");
    let _ = writeln!(out, "    if (rect.width <= 0 || rect.height <= 0) return;");
    let _ = writeln!(out, "    targetPointer.x = ((event.clientX - rect.left) / rect.width) * 2 - 1;");
    let _ = writeln!(out, "    targetPointer.y = -(((event.clientY - rect.top) / rect.height) * 2 - 1);");
    let _ = writeln!(out, "  }};");
    let _ = writeln!(out, "  const onPointerLeave = () => targetPointer.set(0, 0);");
    let _ = writeln!(out, "  if (interactive && !reducedMotion) {{");
    let _ = writeln!(out, "    container.addEventListener('pointermove', onPointerMove);");
    let _ = writeln!(out, "    container.addEventListener('pointerleave', onPointerLeave);");
    let _ = writeln!(out, "  }}");
    let _ = writeln!(out);
    let _ = writeln!(out, "  const resizeObserver = typeof ResizeObserver === 'function' ? new ResizeObserver(() => {{");
    let _ = writeln!(out, "    const w = Math.max(1, container.clientWidth || 1);");
    let _ = writeln!(out, "    const h = Math.max(1, container.clientHeight || 1);");
    let _ = writeln!(out, "    camera.aspect = w / h;");
    let _ = writeln!(out, "    camera.updateProjectionMatrix();");
    let _ = writeln!(out, "    renderer.setSize(w, h);");
    let _ = writeln!(out, "    renderer.render(scene, camera);");
    let _ = writeln!(out, "  }}) : null;");
    let _ = writeln!(out, "  resizeObserver?.observe(container);");
    let _ = writeln!(out);
    let _ = writeln!(out, "  let rafId = 0;");
    let _ = writeln!(out, "  const start = performance.now();");
    let _ = writeln!(out, "  const renderFrame = (now) => {{");
    let _ = writeln!(out, "    if (!reducedMotion && ATOMIC_STYLE_TOKENS.shader.animate) {{");
    let _ = writeln!(out, "      material.uniforms.uTime.value = (now - start) * 0.001;");
    let _ = writeln!(out, "    }}");
    let _ = writeln!(out, "    if (interactive && !reducedMotion) {{");
    let _ = writeln!(out, "      currentPointer.lerp(targetPointer, 0.08);");
    let _ = writeln!(out, "      material.uniforms.uPointer.value.copy(currentPointer);");
    let _ = writeln!(out, "      stageGroup.rotation.y = currentPointer.x * 0.14;");
    let _ = writeln!(out, "      stageGroup.rotation.x = -currentPointer.y * 0.1;");
    let _ = writeln!(out, "    }}");
    let _ = writeln!(out, "    renderer.render(scene, camera);");
    let _ = writeln!(out, "    if (!reducedMotion && (interactive || ATOMIC_STYLE_TOKENS.shader.animate)) {{");
    let _ = writeln!(out, "      rafId = requestAnimationFrame(renderFrame);");
    let _ = writeln!(out, "    }}");
    let _ = writeln!(out, "  }};");
    let _ = writeln!(out, "  renderFrame(start);");
    let _ = writeln!(out);
    let _ = writeln!(out, "  return {{");
    let _ = writeln!(out, "    scene,");
    let _ = writeln!(out, "    camera,");
    let _ = writeln!(out, "    renderer,");
    let _ = writeln!(out, "    material,");
    let _ = writeln!(out, "    mesh,");
    let _ = writeln!(out, "    dispose() {{");
    let _ = writeln!(out, "      if (rafId) cancelAnimationFrame(rafId);");
    let _ = writeln!(out, "      resizeObserver?.disconnect();");
    let _ = writeln!(out, "      container.removeEventListener('pointermove', onPointerMove);");
    let _ = writeln!(out, "      container.removeEventListener('pointerleave', onPointerLeave);");
    let _ = writeln!(out, "      geometry.dispose();");
    let _ = writeln!(out, "      frameGeo.dispose();");
    let _ = writeln!(out, "      material.dispose();");
    let _ = writeln!(out, "      frameMat.dispose();");
    let _ = writeln!(out, "      renderer.dispose();");
    let _ = writeln!(out, "      renderer.domElement.remove();");
    let _ = writeln!(out, "    }},");
    let _ = writeln!(out, "  }};");
    let _ = writeln!(out, "}}");
    out
}

fn palette_tokens_json(pack: &StylePack) -> Value {
    let mut map = Map::new();
    map.insert("bg".into(), Value::String(pack.palette.bg.clone()));
    map.insert("surface".into(), Value::String(pack.palette.surface.clone()));
    map.insert("ink".into(), Value::String(pack.palette.ink.clone()));
    map.insert("muted".into(), Value::String(pack.palette.muted.clone()));
    map.insert("accent".into(), Value::String(pack.palette.accent.clone()));
    map.insert(
        "on_accent".into(),
        Value::String(pack.palette.on_accent.clone()),
    );
    map.insert("border".into(), Value::String(pack.palette.border.clone()));
    map.insert("danger".into(), Value::String(pack.palette.danger.clone()));
    for (k, v) in &pack.palette.extra {
        map.insert(k.clone(), v.clone());
    }
    Value::Object(map)
}

fn render_component_svg(
    def: &ComponentDef,
    pack: &StylePack,
    props_override: Option<&BTreeMap<String, PropValue>>,
) -> String {
    let mut props = BTreeMap::new();
    for p in &def.props {
        props.insert(p.name.clone(), p.default.clone());
    }
    if let Some(ov) = props_override {
        for (k, v) in ov {
            props.insert(k.clone(), v.clone());
        }
    }
    let mut sim = Scene::default();
    sim.components.push(def.clone());
    if components::insert_instance(&mut sim, &def.id, 0.0, 0.0, None, props, pack).is_ok() {
        sim.svg(&pack.palette)
    } else {
        String::new()
    }
}

/// Live preview code has no picture files, so it names the finishes it leaves flat.
fn flat_finish_note(scene: &Scene, pack: &StylePack, def: Option<&ComponentDef>) -> Option<String> {
    let names: Vec<&str> = match def {
        Some(d) => d.template.iter().map(|p| &p.node).filter(|n| crate::still::paints_shader(n)).map(Node::label).collect(),
        None => exported_layers(scene, pack)
            .into_iter()
            .map(|id| &scene.nodes[id])
            .filter(|n| crate::still::paints_shader(n))
            .map(Node::label)
            .collect(),
    };
    (!names.is_empty()).then(|| {
        let names = names.join(", ").replace(['<', '>'], " ").replace("--", "- -");
        format!(
            "Atomic: finishes show as flat fills here: {}. A handoff export draws page layers as pictures.",
            sanitize_single_line_comment(&names)
        )
    })
}

fn build_preview_snapshot(
    atomic_json: &Path,
    rev: u64,
    component_override: Option<&str>,
    mode_override: Option<&str>,
    props_override: Option<&BTreeMap<String, PropValue>>,
) -> Result<Value, String> {
    let (scene, doc) = crate::mcp::load_project(atomic_json)?;
    let base_pack = &doc.pack;

    let mut modes = system_tokens::modes(base_pack);
    let default_mode = system_tokens::active(base_pack);
    if modes.is_empty() {
        modes.push(default_mode.clone());
    }
    let active_mode = mode_override
        .filter(|m| modes.iter().any(|x| x == m))
        .unwrap_or(&default_mode)
        .to_owned();
    let active_pack = system_tokens::switch(base_pack, &active_mode)
        .unwrap_or_else(|_| base_pack.clone());

    let mut mode_tokens = Map::new();
    for m in &modes {
        let mp = system_tokens::switch(base_pack, m).unwrap_or_else(|_| base_pack.clone());
        mode_tokens.insert(m.clone(), palette_tokens_json(&mp));
    }

    let explicit_page = component_override == Some(PAGE_SCOPE_SENTINEL);
    let selected_def = if explicit_page {
        None
    } else {
        component_override
            .and_then(|id| components::find_component(&scene, id))
            .or_else(|| scene.components.first())
    };

    let component_name = selected_def
        .map(|d| d.name.clone())
        .or_else(|| {
            atomic_json
                .parent()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "Atomic Preview".into());

    let component_id = selected_def.map(|d| d.id.clone());
    let props = selected_def
        .map(|d| serde_json::to_value(&d.props).unwrap_or(Value::Array(Vec::new())))
        .unwrap_or(Value::Array(Vec::new()));
    let variants = selected_def
        .map(|d| serde_json::to_value(&d.variants).unwrap_or(Value::Array(Vec::new())))
        .unwrap_or(Value::Array(Vec::new()));
    let target_comp_id = component_id.as_deref();
    let root = project_root_for_atomic(atomic_json);
    let frameworks = json!({
        "html_css": export_for_framework_with_fonts(FrameworkTarget::HtmlCss, &scene, &active_pack, target_comp_id, Some(&root), "/fonts"),
        "react_tailwind": export_for_framework(FrameworkTarget::ReactTailwind, &scene, &active_pack, target_comp_id),
        "react_tokens": export_for_framework(FrameworkTarget::ReactTokens, &scene, &active_pack, target_comp_id),
        "swiftui": export_for_framework(FrameworkTarget::SwiftUI, &scene, &active_pack, target_comp_id),
        "svelte": export_for_framework(FrameworkTarget::Svelte, &scene, &active_pack, target_comp_id),
        "three-js": export_for_framework(FrameworkTarget::ThreeJs, &scene, &active_pack, target_comp_id),
    });
    let mut frameworks = frameworks;
    if let Some(note) = flat_finish_note(&scene, base_pack, selected_def) {
        for (key, open, close) in [
            ("html_css", "<!-- ", " -->"),
            ("svelte", "<!-- ", " -->"),
            ("react_tailwind", "// ", ""),
            ("react_tokens", "// ", ""),
            ("swiftui", "// ", ""),
        ] {
            if let Some(Value::String(code)) = frameworks.get_mut(key) {
                code.insert_str(0, &format!("{open}{note}{close}\n"));
            }
        }
    }
    let tsx = selected_def
        .map(|d| export_tsx(d, &active_pack))
        .unwrap_or_default();
    let svg = match selected_def {
        Some(def) => render_component_svg(def, &active_pack, props_override),
        None => scene.svg(&active_pack.palette),
    };

    let matrix_lint = lint_component_matrix(&scene, base_pack, &LintOptions::default());

    let stiffness = pack::num(&active_pack.motion.spring_stiffness);
    let damping = pack::num(&active_pack.motion.spring_damping);
    let (spring_linear, spring_ms) = bake_css_spring_linear(stiffness, damping);

    let component_list: Vec<Value> = scene
        .components
        .iter()
        .map(|c| json!({ "id": c.id, "name": c.name, "rev": c.rev }))
        .collect();
    let has_frames = !prototype::ordered_frames(&scene).is_empty();

    Ok(json!({
        "rev": rev,
        "componentName": component_name,
        "componentId": component_id,
        "components": component_list,
        "modes": modes,
        "activeMode": active_mode,
        "tokens": palette_tokens_json(&active_pack),
        "modeTokens": mode_tokens,
        "spring": {
            "stiffness": stiffness,
            "damping": damping,
            "linear": spring_linear,
            "durationMs": spring_ms,
        },
        "props": props,
        "variants": variants,
        "matrixLint": matrix_lint,
        "tsx": tsx,
        "frameworks": frameworks,
        "svg": svg,
        "hasFrames": has_frames,
    }))
}

const FLOW_SSE_SNIPPET: &str = r#"<script>(function(){if(!window.EventSource)return;var lastRev=null;var es=new EventSource('/events');es.addEventListener('rev',function(ev){try{var d=JSON.parse(ev.data);if(lastRev!==null&&d.rev!==lastRev){location.reload();}lastRev=d.rev;}catch(_){}});})();</script>"#;

fn inject_sse_before_body_end(html: &str) -> String {
    if let Some(idx) = html.rfind("</body>") {
        let mut out = String::with_capacity(html.len() + FLOW_SSE_SNIPPET.len());
        out.push_str(&html[..idx]);
        out.push_str(FLOW_SSE_SNIPPET);
        out.push_str(&html[idx..]);
        out
    } else {
        format!("{html}{FLOW_SSE_SNIPPET}")
    }
}

fn render_flow_html(atomic_json: &Path) -> Result<String, String> {
    let (scene, doc) = crate::mcp::load_project(atomic_json)?;
    prototype::render_prototype_html(&scene, &doc.pack)
        .map(|html| inject_sse_before_body_end(&html))
}

fn parse_query_params(query: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for pair in query.split('&').filter(|s| !s.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if let (Ok(kd), Ok(vd)) = (percent_decode_query(k), percent_decode_query(v)) {
            out.insert(kd, vd);
        }
    }
    out
}

fn percent_decode_query(input: &str) -> Result<String, ()> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hi = (bytes[i + 1] as char).to_digit(16).ok_or(())?;
                let lo = (bytes[i + 2] as char).to_digit(16).ok_or(())?;
                out.push(((hi << 4) | lo) as u8);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).map_err(|_| ())
}

/// Svelte runs `{...}` inside quoted attributes, so braces are escaped too.
fn escape_svelte_attr(s: &str) -> String {
    escape_html(s).replace('{', "&#123;").replace('}', "&#125;")
}

fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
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

fn workbench_html_for_project(root: &Path) -> String {
    let base = workbench_html();
    let faces = font_face_css(root, "/fonts");
    if faces.is_empty() {
        return base.to_owned();
    }
    if let Some(idx) = base.find("<style>") {
        let insert_at = idx + "<style>".len();
        let mut out = String::with_capacity(base.len() + faces.len() + 2);
        out.push_str(&base[..insert_at]);
        out.push('\n');
        out.push_str(&faces);
        out.push_str(&base[insert_at..]);
        out
    } else {
        base.to_owned()
    }
}

fn workbench_html() -> &'static str {
    r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Atomic Live Preview Workbench</title>
<style>
  :root {
    --bg: #0f131a;
    --surface: #171d27;
    --ink: #e8eef6;
    --muted: #8b9bb0;
    --accent: #4c9aff;
    --on-accent: #09111c;
    --border: #2a3444;
    --danger: #f06470;
    --ok: #38d399;
    --spring-fallback: cubic-bezier(0.22, 1, 0.36, 1);
    --spring: linear(0, 1);
    --spring-ms: 320ms;
  }
  * { box-sizing: border-box; }
  body {
    margin: 0;
    font-family: ui-sans-serif, -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
    -webkit-font-smoothing: antialiased;
    box-sizing: border-box;
    background: var(--bg);
    color: var(--ink);
    min-height: 100vh;
    display: flex;
    flex-direction: column;
    transition: background var(--spring-ms) var(--spring-fallback), color var(--spring-ms) var(--spring-fallback);
    transition-timing-function: cubic-bezier(0.22, 1, 0.36, 1);
    transition-timing-function: var(--spring);
  }
  header {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 12px 18px;
    background: var(--surface);
    border-bottom: 1px solid var(--border);
    flex-wrap: wrap;
  }
  .title { font-weight: 650; font-size: 14px; letter-spacing: 0.01em; }
  .pill {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 4px 10px;
    border-radius: 999px;
    font-size: 12px;
    border: 1px solid var(--border);
    background: color-mix(in srgb, var(--surface) 70%, var(--bg));
    color: var(--ink);
  }
  .pill.ok { border-color: var(--ok); color: var(--ok); }
  .pill.fail { border-color: var(--danger); color: var(--danger); }
  .spacer { flex: 1; }
  .seg { display: inline-flex; gap: 4px; background: var(--bg); padding: 3px; border-radius: 8px; border: 1px solid var(--border); }
  .seg button, .btn {
    border: 1px solid transparent;
    background: transparent;
    color: var(--muted);
    padding: 5px 10px;
    border-radius: 6px;
    font-size: 12px;
    cursor: pointer;
    transition: transform var(--spring-ms) var(--spring-fallback), background var(--spring-ms) var(--spring-fallback), color var(--spring-ms) var(--spring-fallback);
    transition-timing-function: cubic-bezier(0.22, 1, 0.36, 1);
    transition-timing-function: var(--spring);
  }
  .seg button.active {
    background: var(--accent);
    color: var(--on-accent);
    font-weight: 600;
  }
  .btn {
    border-color: var(--border);
    color: var(--ink);
    background: var(--surface);
  }
  .btn:hover { transform: translateY(-1px); border-color: var(--accent); }
  main {
    flex: 1;
    display: grid;
    grid-template-columns: 1fr 340px;
    min-height: 0;
  }
  @media (max-width: 900px) { main { grid-template-columns: 1fr; } }
  .stage-wrap {
    padding: 24px;
    display: flex;
    flex-direction: column;
    gap: 18px;
    align-items: center;
    justify-content: flex-start;
  }
  .stage {
    width: 100%;
    max-width: 960px;
    min-height: 360px;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 32px;
    border-radius: 14px;
    border: 1px solid var(--border);
    background: var(--surface);
    box-shadow: 0 18px 40px rgba(0, 0, 0, 0.25);
    transition: transform var(--spring-ms) var(--spring-fallback), background var(--spring-ms) var(--spring-fallback), border-color var(--spring-ms) var(--spring-fallback);
    transition-timing-function: cubic-bezier(0.22, 1, 0.36, 1);
    transition-timing-function: var(--spring);
  }
  .stage.pulse { transform: scale(0.992); }
  .stage svg { max-width: 100%; height: auto; display: block; }
  aside {
    border-left: 1px solid var(--border);
    background: var(--surface);
    padding: 16px;
    display: flex;
    flex-direction: column;
    gap: 16px;
    overflow-y: auto;
  }
  section h3 {
    margin: 0 0 8px;
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.08em;
    color: var(--muted);
  }
  .prop-row {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin-bottom: 10px;
  }
  .prop-row label { font-size: 12px; color: var(--muted); }
  .prop-row input[type="text"], .prop-row select {
    background: var(--bg);
    color: var(--ink);
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 6px 8px;
    font-size: 12px;
  }
  .toggle { display: inline-flex; align-items: center; gap: 8px; font-size: 12px; cursor: pointer; }
  .matrix-grid { display: flex; flex-direction: column; gap: 6px; }
  .matrix-cell {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 6px 8px;
    border-radius: 7px;
    border: 1px solid var(--border);
    background: var(--bg);
    font-size: 11.5px;
  }
  .badge { padding: 2px 7px; border-radius: 999px; font-size: 10.5px; font-weight: 600; }
  .badge.ok { background: rgba(56, 211, 153, 0.16); color: var(--ok); }
  .badge.fail { background: rgba(240, 100, 112, 0.18); color: var(--danger); }
  .drawer {
    width: 100%;
    max-width: 960px;
    border: 1px solid var(--border);
    border-radius: 12px;
    background: var(--surface);
    overflow: hidden;
    isolation: isolate;
  }
  .drawer-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
    padding: 10px 14px;
    border-bottom: 1px solid var(--border);
    font-size: 12px;
    font-weight: 600;
  }
  .fw-switcher {
    display: inline-flex;
    flex-wrap: wrap;
    gap: 4px;
    background: var(--bg);
    padding: 3px;
    border-radius: 8px;
    border: 1px solid var(--border);
  }
  .fw-switcher button {
    border: 1px solid transparent;
    background: transparent;
    color: var(--muted);
    padding: 4px 9px;
    border-radius: 6px;
    font-size: 11.5px;
    cursor: pointer;
    transition: background var(--spring-ms) var(--spring-fallback), color var(--spring-ms) var(--spring-fallback);
    transition-timing-function: cubic-bezier(0.22, 1, 0.36, 1);
    transition-timing-function: var(--spring);
  }
  .fw-switcher button.active {
    background: var(--accent);
    color: var(--on-accent);
    font-weight: 600;
  }
  pre.tsx {
    margin: 0;
    padding: 14px;
    overflow-x: auto;
    font-size: 12px;
    line-height: 1.5;
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    background: var(--bg);
    color: var(--ink);
    max-height: 360px;
  }
  .swatches { display: grid; grid-template-columns: repeat(4, 1fr); gap: 6px; }
  .swatch {
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 4px;
    font-size: 10px;
    text-align: center;
    background: var(--bg);
  }
  .swatch i { display: block; height: 18px; border-radius: 4px; margin-bottom: 3px; }
</style>
</head>
<body>
<header>
  <span class="title" id="comp-title">Atomic Preview</span>
  <select id="comp-select" class="btn" style="display:none" aria-label="Component"></select>
  <div class="seg" id="mode-switcher" role="group" aria-label="Theme mode"></div>
  <span class="pill" id="lint-summary">Matrix: …</span>
  <span class="pill" id="live-status">Live · rev 0</span>
  <span class="spacer"></span>
  <a class="btn" id="flow-link" href="/?flow=1" style="display:none;text-decoration:none">Flow Preview</a>
  <button class="btn" id="toggle-tsx" type="button">Code &amp; Export</button>
</header>
<main>
  <div class="stage-wrap">
    <div class="stage" id="stage">Loading preview…</div>
    <div class="drawer" id="tsx-drawer" style="display:none">
      <div class="drawer-head">
        <span>Code &amp; Export</span>
        <div class="fw-switcher" id="fw-switcher" role="group" aria-label="Framework Switcher"></div>
        <button class="btn" id="copy-tsx" type="button">Copy Code</button>
      </div>
      <pre class="tsx" id="tsx-code"></pre>
    </div>
  </div>
  <aside>
    <section>
      <h3>Props &amp; Variants</h3>
      <div id="props-panel"></div>
    </section>
    <section>
      <h3>Style Tokens</h3>
      <div class="swatches" id="token-swatches"></div>
    </section>
    <section>
      <h3>Matrix Lint</h3>
      <div class="matrix-grid" id="matrix-grid"></div>
    </section>
  </aside>
</main>
<script>
(function() {
  const FRAMEWORKS = [
    { key: 'html_css', label: 'HTML/CSS' },
    { key: 'react_tailwind', label: 'React + Tailwind' },
    { key: 'react_tokens', label: 'React + Tokens' },
    { key: 'swiftui', label: 'SwiftUI' },
    { key: 'svelte', label: 'Svelte' },
    { key: 'three-js', label: 'Three.js' },
  ];

  const state = {
    componentId: null,
    mode: null,
    props: {},
    tsxOpen: false,
    lastRev: null,
    latestTsx: "",
    frameworks: {},
    activeFramework: 'react_tokens',
  };

  function currentFrameworkCode() {
    if (state.frameworks && state.frameworks[state.activeFramework]) {
      return state.frameworks[state.activeFramework];
    }
    return state.latestTsx || '// No code generated';
  }

  function currentFrameworkLabel() {
    const found = FRAMEWORKS.find((f) => f.key === state.activeFramework);
    return found ? found.label : 'Code';
  }

  function renderFrameworkDrawer() {
    const sw = document.getElementById('fw-switcher');
    sw.innerHTML = '';
    for (const fw of FRAMEWORKS) {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.textContent = fw.label;
      if (fw.key === state.activeFramework) btn.className = 'active';
      btn.onclick = () => {
        state.activeFramework = fw.key;
        renderFrameworkDrawer();
      };
      sw.appendChild(btn);
    }
    document.getElementById('tsx-code').textContent = currentFrameworkCode();
    document.getElementById('copy-tsx').textContent = 'Copy ' + currentFrameworkLabel();
  }

  function applyTokens(tokens, spring) {
    const root = document.documentElement.style;
    if (tokens) {
      if (tokens.bg) root.setProperty('--bg', tokens.bg);
      if (tokens.surface) root.setProperty('--surface', tokens.surface);
      if (tokens.ink) root.setProperty('--ink', tokens.ink);
      if (tokens.muted) root.setProperty('--muted', tokens.muted);
      if (tokens.accent) root.setProperty('--accent', tokens.accent);
      if (tokens.on_accent) root.setProperty('--on-accent', tokens.on_accent);
      if (tokens.border) root.setProperty('--border', tokens.border);
      if (tokens.danger) root.setProperty('--danger', tokens.danger);
    }
    if (spring) {
      if (spring.linear) root.setProperty('--spring', spring.linear);
      if (spring.durationMs) root.setProperty('--spring-ms', spring.durationMs + 'ms');
    }
  }

  function renderData(data, preserveScroll) {
    const scrollY = window.scrollY;
    state.lastRev = data.rev;
    state.latestTsx = data.tsx || "";
    state.frameworks = data.frameworks || {};
    if (!state.mode || (data.modes && !data.modes.includes(state.mode))) {
      state.mode = data.activeMode || (data.modes && data.modes[0]) || "base";
    }
    if (!state.componentId && data.componentId) {
      state.componentId = data.componentId;
    }

    document.getElementById('comp-title').textContent = data.componentName || 'Atomic Preview';
    document.getElementById('live-status').textContent = 'Live · rev ' + data.rev;
    document.getElementById('flow-link').style.display = data.hasFrames ? 'inline-flex' : 'none';

    const compSel = document.getElementById('comp-select');
    const comps = data.components || [];
    if (comps.length > 1 || (comps.length > 0 && data.hasFrames)) {
      compSel.style.display = 'inline-block';
      compSel.innerHTML = '';
      for (const c of comps) {
        const opt = document.createElement('option');
        opt.value = c.id;
        opt.textContent = c.name;
        if (c.id === state.componentId) opt.selected = true;
        compSel.appendChild(opt);
      }
      if (data.hasFrames) {
        const pageOpt = document.createElement('option');
        pageOpt.value = '__page__';
        pageOpt.textContent = 'Full Page';
        if (state.componentId === '__page__' || !data.componentId) pageOpt.selected = true;
        compSel.appendChild(pageOpt);
      }
    } else {
      compSel.style.display = 'none';
    }

    const modeBox = document.getElementById('mode-switcher');
    modeBox.innerHTML = '';
    for (const m of (data.modes || [])) {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.textContent = m;
      if (m === state.mode) btn.className = 'active';
      btn.onclick = () => {
        state.mode = m;
        refresh(true);
      };
      modeBox.appendChild(btn);
    }

    applyTokens(data.tokens, data.spring);

    const stage = document.getElementById('stage');
    stage.classList.add('pulse');
    stage.innerHTML = data.svg || '<span style="color:var(--muted)">No artwork in scene</span>';
    requestAnimationFrame(() => stage.classList.remove('pulse'));

    const propsPanel = document.getElementById('props-panel');
    propsPanel.innerHTML = '';
    const defs = data.props || [];
    if (defs.length === 0) {
      const empty = document.createElement('div');
      empty.style.fontSize = '12px';
      empty.style.color = 'var(--muted)';
      empty.textContent = 'No declared component props.';
      propsPanel.appendChild(empty);
    } else {
      for (const p of defs) {
        if (!(p.name in state.props)) state.props[p.name] = p.default;
        const row = document.createElement('div');
        row.className = 'prop-row';
        const kind = p.kind && p.kind.type ? p.kind.type : 'text';
        if (kind === 'bool') {
          const lbl = document.createElement('label');
          lbl.className = 'toggle';
          const cb = document.createElement('input');
          cb.type = 'checkbox';
          cb.checked = Boolean(state.props[p.name]);
          cb.onchange = () => {
            state.props[p.name] = cb.checked;
            refresh(true);
          };
          lbl.appendChild(cb);
          lbl.appendChild(document.createTextNode(p.name));
          row.appendChild(lbl);
        } else if (kind === 'enum' && Array.isArray(p.kind.options)) {
          const lbl = document.createElement('label');
          lbl.textContent = p.name;
          const sel = document.createElement('select');
          for (const optVal of p.kind.options) {
            const opt = document.createElement('option');
            opt.value = optVal;
            opt.textContent = optVal;
            if (String(state.props[p.name]) === optVal) opt.selected = true;
            sel.appendChild(opt);
          }
          sel.onchange = () => {
            state.props[p.name] = sel.value;
            refresh(true);
          };
          row.appendChild(lbl);
          row.appendChild(sel);
        } else {
          const lbl = document.createElement('label');
          lbl.textContent = p.name;
          const inp = document.createElement('input');
          inp.type = 'text';
          inp.value = state.props[p.name] != null ? String(state.props[p.name]) : '';
          inp.onchange = () => {
            state.props[p.name] = inp.value;
            refresh(true);
          };
          row.appendChild(lbl);
          row.appendChild(inp);
        }
        propsPanel.appendChild(row);
      }
    }

    const swatches = document.getElementById('token-swatches');
    swatches.innerHTML = '';
    for (const key of ['bg', 'surface', 'ink', 'muted', 'accent', 'on_accent', 'border', 'danger']) {
      if (!data.tokens || !data.tokens[key]) continue;
      const el = document.createElement('div');
      el.className = 'swatch';
      const chip = document.createElement('i');
      chip.style.background = data.tokens[key];
      el.appendChild(chip);
      el.appendChild(document.createTextNode(key));
      swatches.appendChild(el);
    }

    const lint = data.matrixLint || { ok: true, combinationsChecked: 0, failedCombinations: 0, cells: [] };
    const summary = document.getElementById('lint-summary');
    summary.textContent = lint.ok
      ? 'Matrix: ' + lint.combinationsChecked + ' pass'
      : 'Matrix: ' + lint.failedCombinations + '/' + lint.combinationsChecked + ' fail';
    summary.className = 'pill ' + (lint.ok ? 'ok' : 'fail');

    const grid = document.getElementById('matrix-grid');
    grid.innerHTML = '';
    for (const cell of (lint.cells || []).slice(0, 32)) {
      const item = document.createElement('div');
      item.className = 'matrix-cell';
      const propLabel = Object.entries(cell.props || {}).map(([k, v]) => k + '=' + v).join(', ') || 'default';
      const left = document.createElement('span');
      left.textContent = cell.mode + ' · ' + propLabel;
      const badge = document.createElement('span');
      badge.className = 'badge ' + (cell.ok ? 'ok' : 'fail');
      badge.textContent = cell.ok ? 'PASS' : (cell.errorCount + ' err');
      item.appendChild(left);
      item.appendChild(badge);
      grid.appendChild(item);
    }

    renderFrameworkDrawer();

    if (preserveScroll) {
      window.scrollTo(0, scrollY);
    }
  }

  async function refresh(preserveScroll) {
    const params = new URLSearchParams();
    if (state.componentId) params.set('component', state.componentId);
    if (state.mode) params.set('mode', state.mode);
    if (Object.keys(state.props).length > 0) params.set('props', JSON.stringify(state.props));
    const qs = params.toString();
    const res = await fetch('/api/preview.json' + (qs ? '?' + qs : ''), { cache: 'no-store' });
    if (!res.ok) return;
    const data = await res.json();
    renderData(data, preserveScroll);
  }

  document.getElementById('comp-select').onchange = (e) => {
    state.componentId = e.target.value;
    state.props = {};
    refresh(true);
  };
  document.getElementById('toggle-tsx').onclick = () => {
    state.tsxOpen = !state.tsxOpen;
    document.getElementById('tsx-drawer').style.display = state.tsxOpen ? 'block' : 'none';
  };
  document.getElementById('copy-tsx').onclick = async () => {
    try {
      await navigator.clipboard.writeText(currentFrameworkCode());
      const btn = document.getElementById('copy-tsx');
      btn.textContent = 'Copied ' + currentFrameworkLabel();
      setTimeout(() => { btn.textContent = 'Copy ' + currentFrameworkLabel(); }, 1400);
    } catch (_) {}
  };

  refresh(false);

  if (window.EventSource) {
    const es = new EventSource('/events');
    es.addEventListener('rev', (ev) => {
      try {
        const d = JSON.parse(ev.data);
        if (state.lastRev !== null && d.rev !== state.lastRev) {
          refresh(true);
        }
      } catch (_) {}
    });
  }
})();
</script>
</body>
</html>
"#
}

// ---------------------------------------------------------------------------------------------
// Safe browser launch (zero shell invocation)
// ---------------------------------------------------------------------------------------------

/// Converts a local filesystem path to a percent-encoded `file:///` URL.
pub(crate) fn path_to_file_url(path: &Path) -> Result<String, String> {
    if !path.is_absolute() {
        return Err(format!(
            "preview HTML path must be absolute: {}",
            path.display()
        ));
    }
    let raw = path.to_string_lossy().replace('\\', "/");
    let mut encoded = String::with_capacity(raw.len() + 16);
    if raw.starts_with('/') {
        encoded.push_str("file://");
    } else {
        encoded.push_str("file:///");
    }
    for b in raw.bytes() {
        let safe = b.is_ascii_alphanumeric()
            || matches!(b, b'/' | b':' | b'-' | b'_' | b'.' | b'~');
        if safe {
            encoded.push(b as char);
        } else {
            use std::fmt::Write as _;
            let _ = write!(encoded, "%{b:02X}");
        }
    }
    validate_preview_url(&encoded)?;
    Ok(encoded)
}

/// Validates that `url` is strictly either `http://127.0.0.1:<port>[/...]` or a local `file://`
/// HTML file URL, with no control characters, whitespace, or shell injection hazards.
pub(crate) fn validate_preview_url(url: &str) -> Result<(), String> {
    if url.is_empty() || url.len() > 4096 {
        return Err("preview URL is empty or too long".into());
    }
    if url
        .bytes()
        .any(|b| b < 0x21 || b == 0x7f || matches!(b, b'"' | b'\'' | b'`' | b'|' | b';' | b'<' | b'>'))
    {
        return Err("preview URL contains disallowed control, whitespace, or shell characters".into());
    }

    if let Some(rest) = url.strip_prefix("http://127.0.0.1:") {
        let (port_str, tail) = match rest.find(['/', '?', '#']) {
            Some(idx) => (&rest[..idx], &rest[idx..]),
            None => (rest, ""),
        };
        let port: u16 = port_str
            .parse()
            .map_err(|_| format!("invalid loopback port in preview URL: {url}"))?;
        if port == 0 {
            return Err("loopback preview port must be non-zero".into());
        }
        if !tail.is_empty() && !tail.starts_with('/') && !tail.starts_with('?') && !tail.starts_with('#') {
            return Err(format!("invalid loopback preview URL path: {url}"));
        }
        return Ok(());
    }

    if url.get(..7).is_some_and(|scheme| scheme.eq_ignore_ascii_case("file://")) {
        if url.contains('\0') {
            return Err("file:// preview URL contains a NUL byte".into());
        }
        let after_scheme = &url[7..];
        let lower_after = after_scheme.to_ascii_lowercase();
        if after_scheme.starts_with("\\\\")
            || after_scheme.starts_with("//")
            || after_scheme.starts_with("/\\\\")
            || after_scheme.starts_with("/\\")
            || lower_after.contains("%5c%5c")
            || after_scheme.contains("\\\\?\\")
            || after_scheme.contains("\\\\.\\")
        {
            return Err(format!(
                "refusing Windows UNC/device file:// preview URL: {url}"
            ));
        }
        let local_path = if let Some(p) = after_scheme.strip_prefix('/') {
            p
        } else if let Some(p) = after_scheme.strip_prefix("localhost/") {
            p
        } else {
            return Err(format!(
                "file:// preview URL must reference a local file: {url}"
            ));
        };
        if local_path.starts_with('/') || local_path.starts_with('\\') {
            return Err(format!(
                "refusing Windows UNC/device file:// preview URL: {url}"
            ));
        }
        let path_only = local_path
            .split(['?', '#'])
            .next()
            .unwrap_or(local_path);
        let lower = path_only.to_ascii_lowercase();
        if !(lower.ends_with(".html") || lower.ends_with(".htm")) {
            return Err(format!(
                "file:// preview URL must point to an HTML file: {url}"
            ));
        }
        return Ok(());
    }

    Err(format!(
        "refusing non-loopback/non-local-HTML preview URL: {url}"
    ))
}

fn is_windows_unc_or_device_path(raw: &str) -> bool {
    raw.starts_with("\\\\")
        || raw.starts_with("//")
        || raw.starts_with("\\\\?\\")
        || raw.starts_with("\\\\.\\")
}

fn validate_custom_browser_path(path: &Path) -> Result<(), String> {
    let raw = path.as_os_str();
    if raw.is_empty() || raw.len() > MAX_CUSTOM_BROWSER_PATH_BYTES {
        return Err("custom preview browser path is empty or too long".into());
    }
    if raw.as_encoded_bytes().contains(&0) {
        return Err("custom preview browser path contains a NUL byte".into());
    }
    let raw_lossy = raw.to_string_lossy();
    if is_windows_unc_or_device_path(&raw_lossy) {
        return Err(format!(
            "custom preview browser path cannot be a UNC or device path: {}",
            path.display()
        ));
    }
    if !path.is_absolute() {
        return Err(format!(
            "custom preview browser path must be absolute: {}",
            path.display()
        ));
    }
    Ok(())
}

/// Safely opens a validated local preview URL (`http://127.0.0.1:<port>/...` or `file://` local
/// HTML) in the user's preferred browser without ever invoking a shell (`cmd /C`, `sh -c`).
pub(crate) fn open_preview_url(url: &str, browser: &PreviewBrowser) -> Result<(), String> {
    validate_preview_url(url)?;
    if let PreviewBrowser::Custom { path } = browser {
        validate_custom_browser_path(path)?;
    }
    open_preview_url_platform(url, browser)
}

/// Opens a public `https://` page in the system browser, never through a shell.
pub(crate) fn open_web_page(url: &str) -> Result<(), String> {
    if !url.starts_with("https://") || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("Only https pages can be opened".into());
    }
    if crate::headless::blocked("open a web page") {
        return Err("Browser disabled".into());
    }
    open_preview_url_platform(url, &PreviewBrowser::SystemDefault)
}

#[cfg(target_os = "windows")]
fn open_preview_url_platform(url: &str, browser: &PreviewBrowser) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    match browser {
        PreviewBrowser::SystemDefault => shell_execute_open_windows(url),
        PreviewBrowser::Safari => Err("Safari is only available on macOS".into()),
        PreviewBrowser::Chrome
        | PreviewBrowser::Edge
        | PreviewBrowser::Arc
        | PreviewBrowser::Firefox => {
            let exe = resolve_windows_browser_exe(browser).ok_or_else(|| {
                format!("could not locate {:?} browser executable on Windows", browser)
            })?;
            std::process::Command::new(exe)
                .arg(url)
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
                .map(|_| ())
                .map_err(|e| format!("failed to launch {:?}: {e}", browser))
        }
        PreviewBrowser::Custom { path } => std::process::Command::new(path)
            .arg(url)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("failed to launch custom browser {}: {e}", path.display())),
    }
}

#[cfg(target_os = "windows")]
fn shell_execute_open_windows(url: &str) -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(
            hwnd: isize,
            lp_operation: *const u16,
            lp_file: *const u16,
            lp_parameters: *const u16,
            lp_directory: *const u16,
            n_show_cmd: i32,
        ) -> isize;
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    let verb = to_wide("open");
    let target = to_wide(url);
    // SW_SHOWNORMAL = 1
    let rc = unsafe {
        ShellExecuteW(
            0,
            verb.as_ptr(),
            target.as_ptr(),
            ptr::null(),
            ptr::null(),
            1,
        )
    };
    if rc > 32 {
        Ok(())
    } else {
        Err(format!("ShellExecuteW failed with code {rc}"))
    }
}

#[cfg(target_os = "windows")]
fn resolve_windows_browser_exe(browser: &PreviewBrowser) -> Option<PathBuf> {
    let rels: &[&str] = match browser {
        PreviewBrowser::Chrome => &[r"Google\Chrome\Application\chrome.exe"],
        PreviewBrowser::Edge => &[r"Microsoft\Edge\Application\msedge.exe"],
        PreviewBrowser::Firefox => &[r"Mozilla Firefox\firefox.exe"],
        PreviewBrowser::Arc => &[
            r"Microsoft\WindowsApps\Arc.exe",
            r"Arc\Application\Arc.exe",
        ],
        _ => &[],
    };
    let roots = [
        std::env::var_os("PROGRAMFILES"),
        std::env::var_os("PROGRAMFILES(X86)"),
        std::env::var_os("LOCALAPPDATA"),
    ];
    for root in roots.into_iter().flatten() {
        let base = PathBuf::from(root);
        for rel in rels {
            let cand = base.join(rel);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn open_preview_url_platform(url: &str, browser: &PreviewBrowser) -> Result<(), String> {
    let mut cmd = std::process::Command::new("/usr/bin/open");
    match browser {
        PreviewBrowser::SystemDefault => {
            cmd.arg(url);
        }
        PreviewBrowser::Chrome => {
            cmd.args(["-b", "com.google.Chrome", url]);
        }
        PreviewBrowser::Edge => {
            cmd.args(["-b", "com.microsoft.edgemac", url]);
        }
        PreviewBrowser::Safari => {
            cmd.args(["-b", "com.apple.Safari", url]);
        }
        PreviewBrowser::Arc => {
            cmd.args(["-b", "company.thebrowser.Browser", url]);
        }
        PreviewBrowser::Firefox => {
            cmd.args(["-b", "org.mozilla.firefox", url]);
        }
        PreviewBrowser::Custom { path } => {
            if path.extension().and_then(|e| e.to_str()) == Some("app") {
                cmd.arg("-a").arg(path).arg(url);
            } else {
                return std::process::Command::new(path)
                    .arg(url)
                    .spawn()
                    .map(|_| ())
                    .map_err(|e| format!("failed to launch custom browser {}: {e}", path.display()));
            }
        }
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("failed to launch preview via /usr/bin/open: {e}"))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn open_preview_url_platform(url: &str, browser: &PreviewBrowser) -> Result<(), String> {
    match browser {
        PreviewBrowser::SystemDefault => std::process::Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("failed to launch xdg-open: {e}")),
        PreviewBrowser::Chrome => {
            for bin in ["google-chrome", "chromium", "chromium-browser"] {
                if std::process::Command::new(bin).arg(url).spawn().is_ok() {
                    return Ok(());
                }
            }
            Err("could not launch Chrome/Chromium".into())
        }
        PreviewBrowser::Edge => std::process::Command::new("microsoft-edge")
            .arg(url)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("failed to launch microsoft-edge: {e}")),
        PreviewBrowser::Firefox => std::process::Command::new("firefox")
            .arg(url)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("failed to launch firefox: {e}")),
        PreviewBrowser::Safari => Err("Safari is only available on macOS".into()),
        PreviewBrowser::Arc => Err("Arc is not available on Linux".into()),
        PreviewBrowser::Custom { path } => std::process::Command::new(path)
            .arg(url)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("failed to launch custom browser {}: {e}", path.display())),
    }
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::{PropDef, PropKind};

    struct TempProject {
        dir: PathBuf,
        atomic_json: PathBuf,
    }

    impl TempProject {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "atomic-preview-test-{label}-{}-{n}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create temp dir");

            let pack = crate::pack::editorial_warm();
            let style_json = dir.join("style.json");
            fs::write(
                &style_json,
                serde_json::to_string_pretty(&pack).expect("serialize pack"),
            )
            .expect("write style.json");

            let mut scene = Scene::default();
            scene.project_id = "0123456789abcdef0123456789abcdef".into();
            let frame_id = scene.add(crate::scene::Node::new("Frame", 0.0, 0.0));
            scene.nodes[frame_id].name = "Hero".into();
            scene.nodes[frame_id].frame = true;

            let mut root_frame = crate::scene::Node::new("Frame", 0.0, 0.0);
            root_frame.name = "Button Root".into();
            root_frame.frame = true;

            scene.components.push(ComponentDef {
                id: "btn_primary".into(),
                name: "Primary Button".into(),
                rev: 1,
                frame_class: None,
                code_link: None,
                disqualifier: None,
                props: vec![
                    PropDef {
                        name: "disabled".into(),
                        kind: PropKind::Bool,
                        default: PropValue::Bool(false),
                        bind: None,
                    },
                    PropDef {
                        name: "tone".into(),
                        kind: PropKind::Enum {
                            options: vec!["accent".into(), "surface".into()],
                        },
                        default: PropValue::Text("accent".into()),
                        bind: None,
                    },
                ],
                variants: Vec::new(),
                slots: Vec::new(),
                transitions: Vec::new(),
                template: vec![crate::components::TemplatePart {
                    part_id: "root".into(),
                    parent_part_id: None,
                    node: root_frame,
                }],
            });

            let atomic_json = dir.join("atomic.json");
            fs::write(
                &atomic_json,
                serde_json::to_string_pretty(&scene).expect("serialize scene"),
            )
            .expect("write atomic.json");

            Self { dir, atomic_json }
        }
    }

    impl Drop for TempProject {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn send_raw_http(port: u16, request: &str) -> (u16, String) {
        let mut stream =
            TcpStream::connect(("127.0.0.1", port)).expect("connect to loopback server");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("set timeout");
        stream
            .write_all(request.as_bytes())
            .expect("write HTTP request");
        stream.flush().expect("flush");
        let mut resp = String::new();
        stream.read_to_string(&mut resp).expect("read HTTP response");
        let status = resp
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|code| code.parse::<u16>().ok())
            .unwrap_or(0);
        let body = resp
            .split_once("\r\n\r\n")
            .map(|(_, b)| b.to_owned())
            .unwrap_or_default();
        (status, body)
    }

    #[test]
    fn loopback_server_serves_workbench_and_preview_json() {
        let proj = TempProject::new("workbench");
        let server = PreviewServer::start(proj.atomic_json.clone(), None, false)
            .expect("start preview server");
        let port = server.port();
        assert!(server.url().starts_with("http://127.0.0.1:"));
        assert_eq!(server.rev(), 1);

        // GET / with 127.0.0.1:<port> Host header.
        let (status, html) = send_raw_http(
            port,
            &format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"),
        );
        assert_eq!(status, 200);
        assert!(html.contains("Atomic Live Preview Workbench"));
        assert!(html.contains("EventSource('/events')"));

        // GET /api/preview.json with localhost:<port> Host header.
        let (status, body) = send_raw_http(
            port,
            &format!("GET /api/preview.json HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n"),
        );
        assert_eq!(status, 200, "body: {body}");
        let parsed: Value = serde_json::from_str(&body).expect("valid JSON snapshot");
        assert_eq!(parsed["rev"], 1);
        assert_eq!(parsed["componentName"], "Primary Button");
        assert!(parsed["modes"].as_array().is_some_and(|m| !m.is_empty()));
        assert!(parsed["tokens"]["bg"].is_string());
        assert_eq!(parsed["props"].as_array().map(Vec::len), Some(2));
        assert!(parsed["variants"].is_array());
        assert!(parsed["matrixLint"]["combinationsChecked"].is_number());
        assert!(parsed["tsx"].as_str().is_some_and(|s| s.contains("PrimaryButton")));
        assert!(
            parsed["spring"]["linear"]
                .as_str()
                .is_some_and(|s| s.starts_with("linear(0"))
        );

        drop(server);
    }

    #[test]
    fn dns_rebinding_non_loopback_host_is_rejected() {
        let proj = TempProject::new("rebinding");
        let server = PreviewServer::start(proj.atomic_json.clone(), None, false)
            .expect("start preview server");
        let port = server.port();

        for bad_req in [
            "GET / HTTP/1.1\r\nHost: evil.com\r\n\r\n".to_string(),
            format!("GET /api/preview.json HTTP/1.1\r\nHost: evil.com:{port}\r\n\r\n"),
            format!("GET / HTTP/1.1\r\nHost: 127.0.0.1.evil.com:{port}\r\n\r\n"),
            format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n", port.wrapping_add(1)),
            "GET / HTTP/1.1\r\n\r\n".to_string(),
        ] {
            let (status, body) = send_raw_http(port, &bad_req);
            assert_eq!(status, 403, "expected 403 for request: {bad_req:?}");
            assert!(body.contains("Forbidden"));
        }
    }

    #[test]
    fn preview_server_rests_until_a_browser_connects_then_reports_saves() {
        let proj = TempProject::new("rest");
        let server = PreviewServer::start(proj.atomic_json.clone(), None, false).expect("start preview server");
        let port = server.port();
        let save = |name: &str| {
            let mut scene: Value = serde_json::from_slice(&fs::read(&proj.atomic_json).unwrap()).unwrap();
            scene["note"] = json!(name);
            fs::write(&proj.atomic_json, scene.to_string()).unwrap();
        };

        // With no browser open, a save is not even looked at.
        save("one");
        thread::sleep(Duration::from_millis(1500));
        assert_eq!(server.rev(), 1);

        // A page that opens later still starts from the latest save.
        let (_, body) = send_raw_http(port, &format!("GET /api/preview.json HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"));
        assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["rev"], 2);

        let mut events = TcpStream::connect(("127.0.0.1", port)).unwrap();
        events.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        events.write_all(format!("GET /events HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n").as_bytes()).unwrap();
        let mut lines = BufReader::new(events).lines();
        let mut next = || lines.by_ref().map(Result::unwrap).find(|l| l.starts_with("data:")).unwrap();
        assert_eq!(next(), "data: {\"rev\":2}");
        save("a longer second save");
        assert_eq!(next(), "data: {\"rev\":3}");
    }

    #[test]
    fn flow_preview_injects_sse_reload_snippet() {
        let proj = TempProject::new("flow");
        let server = PreviewServer::start(proj.atomic_json.clone(), None, true)
            .expect("start flow preview server");
        let port = server.port();

        let (status, html) = send_raw_http(
            port,
            &format!("GET /?flow=1 HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"),
        );
        assert_eq!(status, 200);
        assert!(html.contains("EventSource('/events')"), "SSE snippet missing");
        assert!(
            html.contains("EventSource('/events')") && html.contains("</body>"),
            "SSE snippet should be injected before </body>"
        );
    }

    #[test]
    fn open_preview_url_rejects_non_loopback_and_malicious_urls() {
        // Valid loopback and local HTML URLs pass validation.
        for ok_url in [
            "http://127.0.0.1:43210/",
            "http://127.0.0.1:8080/?flow=1",
            "http://127.0.0.1:9999/index.html#section",
            "file:///tmp/prototype.html",
            "file:///C:/Users/demo/prototype.htm",
            "file://localhost/tmp/prototype.html",
        ] {
            assert!(
                validate_preview_url(ok_url).is_ok(),
                "expected valid URL to pass: {ok_url}"
            );
        }

        // Non-loopback, remote file://, non-HTML file://, and injection URLs are rejected.
        for bad_url in [
            "",
            "https://example.com/",
            "http://evil.com:8080/",
            "http://127.0.0.1.evil.com:8080/",
            "http://localhost:8080/",
            "http://127.0.0.1:0/",
            "http://127.0.0.1:99999/",
            "javascript:alert(1)",
            "file://evil.com/share/prototype.html",
            "file:///etc/passwd",
            "http://127.0.0.1:8080/ & calc.exe",
            "http://127.0.0.1:8080/\r\nX-Injected: 1",
            "http://127.0.0.1:8080/\"`whoami`",
        ] {
            assert!(
                open_preview_url(bad_url, &PreviewBrowser::SystemDefault).is_err(),
                "expected malicious/non-loopback URL to be rejected: {bad_url}"
            );
        }
    }

    #[test]
    fn multiframework_preview_emits_all_five_targets_for_components_and_pages() {
        let pack = crate::pack::editorial_warm();

        // Build a rich scene with BOTH a component AND a multi-frame Landing-Page Vessel.
        let mut scene = Scene::default();
        scene.project_id = "abcdef0123456789abcdef0123456789".into();

        // 1) Multi-frame landing page (Hero + Pricing)
        let mut hero = Node::new("Frame", 0.0, 0.0);
        hero.name = "Landing Hero".into();
        hero.frame = true;
        hero.vessel_id = Some("vessel-landing-hero".into());
        hero.fill = pack.palette.surface.clone();
        hero.corner_radius = Some(16.0);
        hero.flow = Some(Flow {
            axis: Axis::Vertical,
            gap: 20.0,
            padding: 32.0,
            align: Cross::Start,
            hug: false,
            justify: Justify::Start,
            wrap: false,
            padding_sides: None,
        });
        let hero_id = scene.add(hero);

        let mut headline = Node::new("Rect", 32.0, 32.0);
        headline.name = "Hero Headline".into();
        headline.parent = Some(hero_id);
        headline.fill = pack.palette.ink.clone();
        headline.text = Some(crate::lettering::Text {
            content: "Design once, ship everywhere.".into(),
            role: "display".into(),
            family: None,
            overrides: None,
        });
        scene.add(headline);

        let mut pricing = Node::new("Frame", 0.0, 520.0);
        pricing.name = "Pricing Section".into();
        pricing.frame = true;
        pricing.vessel_id = Some("vessel-landing-pricing".into());
        pricing.fill = pack.palette.bg.clone();
        pricing.corner_radius = Some(12.0);
        pricing.flow = Some(Flow {
            axis: Axis::Horizontal,
            gap: 16.0,
            padding: 24.0,
            align: Cross::Center,
            hug: false,
            justify: Justify::SpaceBetween,
            wrap: true,
            padding_sides: None,
        });
        let pricing_id = scene.add(pricing);

        let mut price_copy = Node::new("Rect", 24.0, 544.0);
        price_copy.name = "Tier Copy".into();
        price_copy.parent = Some(pricing_id);
        price_copy.fill = pack.palette.accent.clone();
        price_copy.text = Some(crate::lettering::Text {
            content: "Pro Plan · $29/mo".into(),
            role: "headline".into(),
            family: None,
            overrides: None,
        });
        scene.add(price_copy);

        // 2) Component with props, flow auto-layout, and bound text layer
        let mut btn_root = Node::new("Frame", 0.0, 0.0);
        btn_root.name = "Primary Button".into();
        btn_root.frame = true;
        btn_root.fill = "accent".into();
        btn_root.corner_radius = Some(10.0);
        btn_root.flow = Some(Flow {
            axis: Axis::Horizontal,
            gap: 8.0,
            padding: 14.0,
            align: Cross::Center,
            hug: true,
            justify: Justify::Center,
            wrap: false,
            padding_sides: None,
        });

        let mut btn_label = Node::new("Rect", 14.0, 14.0);
        btn_label.name = "Label".into();
        btn_label.fill = "on_accent".into();
        btn_label.text = Some(crate::lettering::Text {
            content: "Get Started".into(),
            role: "body".into(),
            family: None,
            overrides: None,
        });

        scene.components.push(ComponentDef {
            id: "btn_cta".into(),
            name: "Action Button".into(),
            rev: 1,
            frame_class: None,
            code_link: None,
            disqualifier: None,
            props: vec![
                PropDef {
                    name: "label".into(),
                    kind: PropKind::Text,
                    default: PropValue::Text("Get Started".into()),
                    bind: Some(crate::components::PropTarget {
                        part_id: "label".into(),
                        field: PropField::TextContent,
                    }),
                },
                PropDef {
                    name: "disabled".into(),
                    kind: PropKind::Bool,
                    default: PropValue::Bool(false),
                    bind: None,
                },
            ],
            variants: Vec::new(),
            slots: Vec::new(),
            transitions: Vec::new(),
            template: vec![
                crate::components::TemplatePart {
                    part_id: "root".into(),
                    parent_part_id: None,
                    node: btn_root,
                },
                crate::components::TemplatePart {
                    part_id: "label".into(),
                    parent_part_id: Some("root".into()),
                    node: btn_label,
                },
            ],
        });

        // Verify all 5 targets for the component
        let comp_html =
            export_for_framework(FrameworkTarget::HtmlCss, &scene, &pack, Some("btn_cta"));
        let comp_tw =
            export_for_framework(FrameworkTarget::ReactTailwind, &scene, &pack, Some("btn_cta"));
        let comp_tok =
            export_for_framework(FrameworkTarget::ReactTokens, &scene, &pack, Some("btn_cta"));
        let comp_swift =
            export_for_framework(FrameworkTarget::SwiftUI, &scene, &pack, Some("btn_cta"));
        let comp_svelte =
            export_for_framework(FrameworkTarget::Svelte, &scene, &pack, Some("btn_cta"));

        for (label, code) in [
            ("component html_css", &comp_html),
            ("component react_tailwind", &comp_tw),
            ("component react_tokens", &comp_tok),
            ("component swiftui", &comp_swift),
            ("component svelte", &comp_svelte),
        ] {
            assert!(!code.trim().is_empty(), "{label} should be non-empty");
        }
        assert!(comp_html.contains("<!doctype html>") && comp_html.contains("--kit-accent"));
        assert!(
            comp_tw.contains("export function ActionButton")
                && comp_tw.contains("flex-row")
                && comp_tw.contains("rounded-[10px]")
                && comp_tw.contains("bg-[#")
        );
        assert!(
            comp_tok.contains("export function ActionButton")
                && comp_tok.contains("import \"./tokens.css\";")
                && comp_tok.contains("var(--kit-action-primary")
        );
        assert!(
            comp_swift.contains("import SwiftUI")
                && comp_swift.contains("struct ActionButton: View")
                && comp_swift.contains("HStack(")
                && comp_swift.contains("Color(hex:")
                && comp_swift.contains(".cornerRadius(10)")
                && comp_swift.contains("Text(label)")
        );
        assert!(
            comp_svelte.contains("<script lang=\"ts\">")
                && comp_svelte.contains("$props()")
                && comp_svelte.contains("<style>")
                && comp_svelte.contains("--kit-bg")
        );

        // Verify all 5 targets for the multi-frame landing page (component_id_opt = None)
        let page_html = export_for_framework(FrameworkTarget::HtmlCss, &scene, &pack, None);
        let page_tw = export_for_framework(FrameworkTarget::ReactTailwind, &scene, &pack, None);
        let page_tok = export_for_framework(FrameworkTarget::ReactTokens, &scene, &pack, None);
        let page_swift = export_for_framework(FrameworkTarget::SwiftUI, &scene, &pack, None);
        let page_svelte = export_for_framework(FrameworkTarget::Svelte, &scene, &pack, None);

        for (label, code) in [
            ("page html_css", &page_html),
            ("page react_tailwind", &page_tw),
            ("page react_tokens", &page_tok),
            ("page swiftui", &page_swift),
            ("page svelte", &page_svelte),
        ] {
            assert!(!code.trim().is_empty(), "{label} should be non-empty");
            assert!(
                code.contains("Design once, ship everywhere.")
                    && code.contains("Pro Plan · $29/mo"),
                "{label} should include both landing page frame texts"
            );
        }
        assert!(
            page_html.contains("<!doctype html>")
                && page_html.contains("vessel-landing-hero")
                && page_html.contains("vessel-landing-pricing")
                && page_html.contains("--kit-bg")
        );
        assert!(
            page_tw.contains("<main")
                && page_tw.contains("<section")
                && page_tw.contains("flex-col")
                && page_tw.contains("flex-row")
                && page_tw.contains("rounded-[16px]")
        );
        assert!(
            page_tok.contains("import \"./tokens.css\";")
                && page_tok.contains("var(--kit-bg)")
                && page_tok.contains("var(--kit-surface)")
                && page_tok.contains("<section")
        );
        assert!(
            page_swift.contains("import SwiftUI")
                && page_swift.contains(": View")
                && page_swift.contains("ScrollView")
                && page_swift.contains("VStack(")
                && page_swift.contains("HStack(")
                && page_swift.contains("Color(hex:")
        );
        assert!(
            page_svelte.contains("<script lang=\"ts\">")
                && page_svelte.contains("<main")
                && page_svelte.contains("<section")
                && page_svelte.contains("<style>")
                && page_svelte.contains("--kit-surface")
        );

        // Verify live HTTP endpoints (/ and /api/preview.json) expose all 5 frameworks + switcher
        let proj = TempProject::new("multiframework");
        fs::write(
            &proj.atomic_json,
            serde_json::to_string_pretty(&scene).expect("serialize scene"),
        )
        .expect("write scene");

        let server = PreviewServer::start(proj.atomic_json.clone(), None, false)
            .expect("start preview server");
        let port = server.port();

        let (status, html) = send_raw_http(
            port,
            &format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"),
        );
        assert_eq!(status, 200);
        for label in [
            "HTML/CSS",
            "React + Tailwind",
            "React + Tokens",
            "SwiftUI",
            "Svelte",
            "Three.js",
        ] {
            assert!(
                html.contains(label),
                "workbench HTML missing framework switcher label: {label}"
            );
        }

        for qs in ["", "?component=__page__"] {
            let (status, body) = send_raw_http(
                port,
                &format!("GET /api/preview.json{qs} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"),
            );
            assert_eq!(status, 200, "body: {body}");
            let parsed: Value = serde_json::from_str(&body).expect("valid JSON");
            for key in [
                "html_css",
                "react_tailwind",
                "react_tokens",
                "swiftui",
                "svelte",
                "three-js",
            ] {
                assert!(
                    parsed["frameworks"][key]
                        .as_str()
                        .is_some_and(|s| !s.trim().is_empty()),
                    "missing or empty frameworks.{key} for query {qs:?}"
                );
            }
        }
    }

    fn send_raw_http_full(port: u16, request: &str) -> (u16, String, Vec<u8>) {
        let mut stream =
            TcpStream::connect(("127.0.0.1", port)).expect("connect to loopback server");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("set timeout");
        stream
            .write_all(request.as_bytes())
            .expect("write HTTP request");
        stream.flush().expect("flush");
        let mut resp = Vec::new();
        stream.read_to_end(&mut resp).expect("read HTTP response");
        let split = resp
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("HTTP header separator");
        let headers = String::from_utf8_lossy(&resp[..split]).into_owned();
        let body = resp[split + 4..].to_vec();
        let status = headers
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|code| code.parse::<u16>().ok())
            .unwrap_or(0);
        (status, headers, body)
    }

    #[test]
    fn local_fonts_served_and_traversal_rejected_and_tokens_css_emits_font_face() {
        let proj = TempProject::new("local-fonts");
        let fonts_dir = proj.dir.join("fonts");
        fs::create_dir_all(&fonts_dir).expect("create fonts dir");
        let fake_ttf: &[u8] = b"\x00\x01\x00\x00FAKE_TTF_FONT_BYTES";
        let fake_woff2: &[u8] = b"wOF2FAKE_WOFF2";
        fs::write(fonts_dir.join("Custom.ttf"), fake_ttf).expect("write Custom.ttf");
        fs::write(fonts_dir.join("Brand-Bold.woff2"), fake_woff2).expect("write Brand-Bold.woff2");
        // Unsupported file in fonts/ must be ignored by project_font_files.
        fs::write(fonts_dir.join("README.txt"), b"ignore me").expect("write README.txt");

        let found = project_font_files(&proj.dir);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].0, "Brand");
        assert_eq!(found[0].1, "Brand-Bold.woff2");
        assert_eq!(found[1].0, "Custom");
        assert_eq!(found[1].1, "Custom.ttf");

        // (c) export_tokens_css emits @font-face (./fonts) + --kit-* tokens + baked linear() spring.
        let pack = crate::pack::editorial_warm();
        let tokens_css = export_tokens_css(&proj.dir, &pack);
        assert!(
            tokens_css.contains("@font-face")
                && tokens_css.contains("font-family: 'Custom';")
                && tokens_css.contains("url('./fonts/Custom.ttf') format('truetype')")
                && tokens_css.contains("url('./fonts/Brand-Bold.woff2') format('woff2')")
                && tokens_css.contains("font-display: swap;"),
            "tokens.css missing @font-face rules:\n{tokens_css}"
        );
        for var in [
            "--kit-bg:",
            "--kit-surface:",
            "--kit-ink:",
            "--kit-muted:",
            "--kit-accent:",
            "--kit-on-accent:",
            "--kit-border:",
            "--kit-danger:",
            "--kit-radius:",
            "--kit-pad:",
            "--kit-stroke:",
            "--kit-font-display:",
            "--kit-font-body:",
            "--kit-font-mono:",
            "--kit-spring:",
            "linear(0",
        ] {
            assert!(
                tokens_css.contains(var),
                "tokens.css missing {var}:\n{tokens_css}"
            );
        }

        let server = PreviewServer::start(proj.atomic_json.clone(), None, false)
            .expect("start preview server");
        let port = server.port();

        // (a) GET /fonts/Custom.ttf serves exact bytes with Content-Type: font/ttf and Cache-Control: no-cache.
        let (status, headers, body) = send_raw_http_full(
            port,
            &format!("GET /fonts/Custom.ttf HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"),
        );
        assert_eq!(status, 200, "headers: {headers}");
        assert!(
            headers.contains("Content-Type: font/ttf"),
            "missing font/ttf Content-Type: {headers}"
        );
        assert!(
            headers.contains("Cache-Control: no-cache"),
            "missing no-cache Cache-Control: {headers}"
        );
        assert_eq!(body, fake_ttf);

        // Live workbench HTML & HtmlCss export include @font-face rules.
        let (status, html) = send_raw_http(
            port,
            &format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"),
        );
        assert_eq!(status, 200);
        assert!(
            html.contains("@font-face") && html.contains("url('/fonts/Custom.ttf') format('truetype')"),
            "workbench HTML missing @font-face injection"
        );
        let (status, snap_body) = send_raw_http(
            port,
            &format!("GET /api/preview.json HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"),
        );
        assert_eq!(status, 200);
        let snap: Value = serde_json::from_str(&snap_body).expect("valid snapshot json");
        let html_css = snap["frameworks"]["html_css"].as_str().unwrap_or_default();
        assert!(
            html_css.contains("@font-face") && html_css.contains("Custom.ttf"),
            "HtmlCss export missing @font-face"
        );

        // (b) Path traversal and unsupported extensions are rejected with 400/403/404.
        for bad_path in [
            "/fonts/../style.json",
            "/fonts/..%2Fstyle.json",
            "/fonts/..%5Cstyle.json",
            "/fonts/sub/Custom.ttf",
            "/fonts/README.txt",
            "/fonts/Missing.ttf",
        ] {
            let (status, _, _) = send_raw_http_full(
                port,
                &format!("GET {bad_path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"),
            );
            assert!(
                matches!(status, 400 | 403 | 404),
                "expected 400/403/404 for {bad_path}, got {status}"
            );
        }
    }

    #[test]
    fn three_js_export_shader_bridge_and_baseline_css_fallbacks() {
        assert_eq!(FrameworkTarget::ALL.len(), 6);
        assert_eq!(FrameworkTarget::ThreeJs.id(), "three-js");
        assert_eq!(FrameworkTarget::ThreeJs.label(), "Three.js");
        assert_eq!(FrameworkTarget::ThreeJs.filename(), "Scene.three.js");

        let scene = Scene::default();
        let mut pack = crate::pack::editorial_warm();

        // Default (None -> chromatic-glass) and each explicit shader preset emit valid Three.js ES modules.
        for (preset, expected_tag, glsl_marker) in [
            (crate::pack::ShaderPreset::None, "chromatic-glass", "fresnel"),
            (crate::pack::ShaderPreset::FilmHalation, "film-halation", "warmHalo"),
            (crate::pack::ShaderPreset::Risograph, "risograph", "halftone"),
            (crate::pack::ShaderPreset::CrtScan, "crt-scan", "phosphor"),
            (crate::pack::ShaderPreset::InkWash, "ink-wash", "fbm("),
            (crate::pack::ShaderPreset::DitherBayer, "dither-bayer", "bayer4("),
        ] {
            pack.shader = Some(crate::pack::ShaderConfig {
                preset,
                animate: true,
                ..Default::default()
            });
            let js = export_for_framework(FrameworkTarget::ThreeJs, &scene, &pack, None);
            assert!(js.contains("import * as THREE from 'three';"));
            assert!(js.contains(expected_tag), "missing preset tag {expected_tag}");
            assert!(js.contains(glsl_marker), "missing GLSL marker {glsl_marker}");
            for token in [
                "uBg",
                "uSurface",
                "uAccent",
                "uTint",
                "uIntensity",
                "uScale",
                "uTime",
                "uPointer",
                "key_temp_k",
                "roughness_base",
                "world_bg",
                "export function createAtomicShaderMaterial",
                "export function mountAtomicStage",
                "ResizeObserver",
                "prefers-reduced-motion: reduce",
            ] {
                assert!(js.contains(token), "Three.js export missing `{token}`");
            }
        }

        // Cross-browser baseline CSS fallbacks in HTML/CSS, Svelte, and tokens.css.
        let html = export_for_framework(FrameworkTarget::HtmlCss, &scene, &pack, None);
        let svelte = export_for_framework(FrameworkTarget::Svelte, &scene, &pack, None);
        for (name, css_doc) in [("html_css", &html), ("svelte", &svelte)] {
            for needle in [
                "--kit-spring-fallback: cubic-bezier(0.22, 1, 0.36, 1);",
                "transition-timing-function: cubic-bezier(0.22, 1, 0.36, 1); transition-timing-function: var(--kit-spring);",
                "-webkit-backdrop-filter: blur(12px); backdrop-filter: blur(12px);",
                "overflow: hidden; isolation: isolate;",
                "-webkit-font-smoothing: antialiased; box-sizing: border-box;",
            ] {
                assert!(css_doc.contains(needle), "{name} missing baseline CSS `{needle}`");
            }
        }
    }

    #[test]
    fn live_preview_names_finishes_it_leaves_flat() {
        let pack = crate::pack::studio_slate();
        let mut scene = Scene::default();
        let mut n = Node::new("Orb --> x\u{2028}run()", 0.0, 0.0);
        let plain = scene.add(n.clone());
        assert_eq!(flat_finish_note(&scene, &pack, None), None);
        n.finish = crate::finish::Finish::Alloy;
        scene.nodes[plain] = n;
        let note = flat_finish_note(&scene, &pack, None).unwrap();
        assert!(note.contains("Orb") && !note.contains("--") && !note.contains('>') && !note.contains(['\n', '\u{2028}']), "{note}");
    }

    #[test]
    fn three_js_exports_per_layer_shaders_and_selects_hero_glsl() {
        let mut scene = Scene::default();
        let mut bg = crate::scene::Node::new("Frame", 0.0, 0.0);
        bg.name = "Stage".into();
        bg.d = "M0 0 H1000 V600 H0 Z".into();
        scene.add(bg);

        let mut badge = crate::scene::Node::new("Rect", 40.0, 40.0);
        badge.name = "Prism Badge".into();
        badge.d = "M0 0 H120 V120 H0 Z".into();
        badge.set_finish(crate::finish::Finish::ChromaticGlass);
        badge.shader_params.intensity = 0.72;
        badge.shader_params.scale = 1.1;
        badge.shader_params.angle_deg = 25.0;
        badge.shader_params.phase = 0.25;
        badge.shader_params.tint = Some("accent".into());
        scene.add(badge);

        let mut hero = crate::scene::Node::new("Rect", 100.0, 60.0);
        hero.name = "Hero Flare".into();
        hero.d = "M0 0 H800 V480 H0 Z".into();
        hero.set_finish(crate::finish::Finish::Flare);
        hero.shader_params.intensity = 0.84;
        hero.shader_params.scale = 1.3;
        hero.shader_params.angle_deg = 45.0;
        hero.shader_params.phase = 0.5;
        hero.shader_params.tint = Some("#FF7A45".into());
        scene.add(hero);

        let mut poster = crate::scene::Node::new("Frame", 0.0, 0.0);
        poster.frame_title = Some("Hero Poster".into());
        poster.d = "M0 0 H300 V200 H0 Z".into();
        poster.set_finish(crate::finish::Finish::Prism);
        scene.add(poster);

        let mut pack = crate::pack::editorial_warm();
        pack.shader = None;

        let js = export_for_framework(FrameworkTarget::ThreeJs, &scene, &pack, None);
        assert!(js.contains("export const ATOMIC_LAYER_SHADERS = ["));
        assert!(js.contains("label: \"Hero Poster\""));
        assert!(js.contains("label: \"Prism Badge\""));
        assert!(js.contains("shader: \"chromatic-glass\""));
        assert!(js.contains("label: \"Hero Flare\""));
        assert!(js.contains("shader: \"flare\""));
        assert!(js.contains("angleDeg: 45"));
        assert!(js.contains("phase: 0.5"));
        assert!(js.contains("tint: \"#FF7A45\""));
        // Hero layer (largest area = Hero Flare) auto-selects flare preset & FilmHalation warmHalo GLSL.
        assert!(js.contains("preset: \"flare\""), "expected hero preset flare in:\n{js}");
        assert!(js.contains("warmHalo"), "expected matching flare GLSL marker");
    }

    #[test]
    fn a_fill_of_none_exports_as_see_through() {
        let pack = crate::pack::editorial_warm();
        let scene_with = |fill: &str| {
            let mut scene = Scene::default();
            let mut row = Node::new("Frame", 0.0, 0.0);
            row.name = "Row".into();
            row.frame = true;
            row.fill = fill.into();
            let row_id = scene.add(row);
            let mut dot = Node::new("Rect", 8.0, 8.0);
            dot.name = "Dot".into();
            dot.parent = Some(row_id);
            dot.fill = fill.into();
            scene.add(dot);
            scene
        };
        for target in [
            FrameworkTarget::HtmlCss,
            FrameworkTarget::ReactTailwind,
            FrameworkTarget::Svelte,
            FrameworkTarget::SwiftUI,
        ] {
            let export = |fill: &str| export_for_framework(target, &scene_with(fill), &pack, None);
            let none = export("none");
            assert_eq!(none, export("transparent"));
            assert_eq!(none, export("None"));
            assert_ne!(none, export("surface"));
        }
    }

    #[test]
    fn css_and_exporters_block_style_breakout_and_code_injection() {
        let mut pack = crate::pack::editorial_warm();
        pack.palette.bg =
            "#000; } body{background:url(https://evil.test/x)} </style><script>alert(1)</script>"
                .into();
        pack.typography.display.family = "Inter\";}</style><script>alert(2)</script>".into();

        let escaped = escape_css_string("Inter</style><script>alert(0)</script>");
        assert!(!escaped.contains("</style>"));
        assert!(!escaped.contains("<script>"));

        let html = export_for_framework(FrameworkTarget::HtmlCss, &Scene::default(), &pack, None);
        assert!(!html.contains("<script>alert("));
        assert!(!html.contains("evil.test"));

        let tw =
            export_for_framework(FrameworkTarget::ReactTailwind, &Scene::default(), &pack, None);
        assert!(!tw.contains("evil.test"));
        assert!(!tw.contains("<script>alert("));

        let svelte = export_for_framework(FrameworkTarget::Svelte, &Scene::default(), &pack, None);
        assert!(!svelte.contains("evil.test"));
        assert!(!svelte.contains("<script>alert("));

        let swift = export_for_framework(FrameworkTarget::SwiftUI, &Scene::default(), &pack, None);
        assert!(!swift.contains("evil.test"));
    }

    #[test]
    fn loopback_server_enforces_host_origin_fetch_site_and_security_headers() {
        let proj = TempProject::new("sec-headers");
        let server = PreviewServer::start(proj.atomic_json.clone(), None, false).unwrap();
        let port = server.port();

        let send_raw = |raw: &str| -> String {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
            s.write_all(raw.as_bytes()).unwrap();
            let mut resp = String::new();
            let _ = s.read_to_string(&mut resp);
            resp
        };

        // 1. Duplicate Host header -> 400 Bad Request
        let dup = send_raw(&format!(
            "GET / HTTP/1.1\r\nHost: evil.example\r\nHost: 127.0.0.1:{port}\r\n\r\n"
        ));
        assert!(dup.starts_with("HTTP/1.1 400"), "expected 400, got: {dup}");

        // 2. Trailing-dot localhost. -> 403 Forbidden
        let dot = send_raw(&format!(
            "GET / HTTP/1.1\r\nHost: localhost.:{port}\r\n\r\n"
        ));
        assert!(dot.starts_with("HTTP/1.1 403"), "expected 403, got: {dot}");

        // 3. Cross-origin Origin header -> 403 Forbidden
        let bad_origin = send_raw(&format!(
            "GET /api/preview.json HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: https://evil.example\r\n\r\n"
        ));
        assert!(
            bad_origin.starts_with("HTTP/1.1 403"),
            "expected 403, got: {bad_origin}"
        );

        // 4. Sec-Fetch-Site: cross-site -> 403 Forbidden
        let cross_site = send_raw(&format!(
            "GET /api/preview.json HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nSec-Fetch-Site: cross-site\r\n\r\n"
        ));
        assert!(
            cross_site.starts_with("HTTP/1.1 403"),
            "expected 403, got: {cross_site}"
        );

        // 5. Valid loopback GET / -> 200 OK with full security headers
        let ok = send_raw(&format!(
            "GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nSec-Fetch-Site: same-origin\r\n\r\n"
        ));
        assert!(ok.starts_with("HTTP/1.1 200"), "expected 200, got: {ok}");
        assert!(ok.contains("X-Content-Type-Options: nosniff"));
        assert!(ok.contains("X-Frame-Options: DENY"));
        assert!(ok.contains("Cross-Origin-Resource-Policy: same-origin"));
        assert!(ok.contains("Referrer-Policy: no-referrer"));
        assert!(ok.contains("Content-Security-Policy: default-src 'none'"));
    }

    #[test]
    fn browser_launcher_rejects_unc_and_device_paths() {
        assert!(validate_custom_browser_path(Path::new(r"\\attacker\share\browser.exe")).is_err());
        assert!(validate_custom_browser_path(Path::new("//attacker/share/browser")).is_err());
        assert!(validate_custom_browser_path(Path::new(r"\\?\C:\browser.exe")).is_err());
        assert!(validate_custom_browser_path(Path::new(r"\\.\pipe\evil")).is_err());
        assert!(validate_preview_url("file:////attacker/share/index.html").is_err());
        assert!(validate_preview_url(r"file:///\\attacker\share\index.html").is_err());
        assert!(validate_preview_url("file:///tmp/safe.html\0.png").is_err());
    }
}
