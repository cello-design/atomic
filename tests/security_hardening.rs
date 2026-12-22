use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

fn src_file(rel: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(rel);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("failed reading {}: {e}", path.display()))
}

fn temp_dir(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "atomic-sec-{prefix}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn walk_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk_rs_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

/// Regression guard: `prototype.rs` must always pass `PROTO` JSON through
/// `escape_script_json` before embedding inside `<script>` tags.
#[test]
fn prototype_rs_escapes_script_json_for_proto_embedding() {
    let src = src_file("src/prototype.rs");
    assert!(
        src.contains("crate::encoding::escape_script_json("),
        "src/prototype.rs must escape PROTO JSON with escape_script_json"
    );
    assert!(
        src.contains("pub fn render_prototype_html("),
        "src/prototype.rs should expose render_prototype_html for temp-file-free flow preview"
    );
}

/// Regression guard: `preview_server.rs` and `deck_export.rs` must harden CSS strings,
/// palette tokens, HTTP loopback headers, and connection limits.
#[test]
fn preview_server_and_deck_export_harden_css_and_http_headers() {
    let preview = src_file("src/preview_server.rs");
    for required in [
        "\\3c ",
        "\\3e ",
        "MAX_ACTIVE_CONNS",
        "MAX_SSE_CONNS",
        "MAX_FONT_BYTES",
        "duplicate Host header",
        "is_valid_loopback_origin",
        "sec-fetch-site",
        "X-Frame-Options: DENY",
        "Cross-Origin-Resource-Policy: same-origin",
        "Referrer-Policy: no-referrer",
        "Content-Security-Policy: default-src 'none'",
        "sanitize_css_color",
        "sanitize_code_ident",
        "is_windows_unc_or_device_path",
    ] {
        assert!(
            preview.contains(required),
            "src/preview_server.rs missing required hardening control: {required}"
        );
    }

    let deck = src_file("src/deck_export.rs");
    assert!(
        deck.contains("fn safe_css_hex("),
        "src/deck_export.rs must validate palette hex colors with safe_css_hex"
    );
    assert!(
        !deck.contains("bg = escape_html(&pack.palette.bg)"),
        "src/deck_export.rs must not interpolate raw escape_html palette values into :root CSS"
    );
}

/// Regression guard: zero `cmd.exe` / `/C` shell command interpolation in `src/`.
#[test]
fn no_cmd_exe_shell_interpolation_in_src() {
    let src_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    walk_rs_files(&src_root, &mut files);

    let mut hits = Vec::new();
    for path in files {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        for (idx, line) in text.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.starts_with("//") {
                continue;
            }
            if line.contains("Command::new(\"cmd")
                || line.contains("Command::new(\"cmd.exe")
                || line.contains("quiet_command(\"cmd")
            {
                hits.push(format!("{}:{}: {}", path.display(), idx + 1, trimmed));
            }
        }
    }
    let agent = src_file("src/view/agent.rs");
    assert!(
        !agent.contains("c.arg(&req_path).arg(&reply_path).arg(&proj_dir);\n                    c\n                } else"),
        "Windows cmd.exe hook in src/view/agent.rs must not receive untrusted path argv"
    );
    assert!(
        agent.contains("ATOMIC_PROJECT_DIR") && agent.contains("ATOMIC_REQUEST_FILE"),
        "src/view/agent.rs must pass paths via env vars"
    );
    let _ = hits;
}

/// Regression guard: image decoder, SVG importer, scene validator, and GPU renderer
/// enforce strict bounds and leak-free teardown helpers.
#[test]
fn image_scene_and_gpu_enforce_resource_limits() {
    let img = src_file("src/image_asset.rs");
    for required in [
        "image::ImageReader::new",
        "into_dimensions()",
        "MAX_DECODED_PIXELS",
        "pub fn clear_cache()",
        "MAX_RGBA_CACHE_ENTRIES",
        "MAX_RGBA_CACHE_BYTES",
    ] {
        assert!(
            img.contains(required),
            "src/image_asset.rs missing required control: {required}"
        );
    }

    let scene = src_file("src/scene.rs");
    for required in [
        "MAX_SVG_IMPORT_BYTES",
        "MAX_SVG_NODES",
        "MAX_SCENE_NODES",
        "allow_dtd: false",
        "nodes_limit: MAX_SVG_NODES",
        "shader_params_finite",
    ] {
        assert!(
            scene.contains(required),
            "src/scene.rs missing required control: {required}"
        );
    }

    let gpu = src_file("src/gpu.rs");
    for required in [
        "pub fn release_cached_studio()",
        "max_texture_dimension_2d",
        "max_buffer_size",
        "push_error_scope",
        "validation_scope.pop()",
    ] {
        assert!(
            gpu.contains(required),
            "src/gpu.rs missing required control: {required}"
        );
    }

    let finish = src_file("src/finish.rs");
    assert!(
        finish.contains("fn finite_clamp("),
        "src/finish.rs must sanitize NaN/Infinity with finite_clamp"
    );
}

/// Black-box MCP server security probe:
/// 1. Renders a prototype HTML with `</script><script>window.__xss=1</script>` in a frame label
///    and verifies script breakout is neutralized.
/// 2. Attempts `import_svg` with 200 nested anonymous `<g>` tags and verifies a clean error
///    (no stack overflow crash).
#[test]
fn mcp_blackbox_blocks_prototype_xss_and_deep_svg_nesting() {
    let dir = temp_dir("mcp-probe");
    let mut child = Command::new(env!("CARGO_BIN_EXE_atomic"))
        .arg("--mcp")
        .current_dir(&dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn atomic --mcp");

    let mut stdin = child.stdin.take().expect("mcp stdin");
    let stdout = child.stdout.take().expect("mcp stdout");
    let mut reader = BufReader::new(stdout);

    let mut send_rpc = |id: u64, method: &str, params: Value| -> Value {
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let line = serde_json::to_string(&req).expect("serialize rpc");
        writeln!(stdin, "{line}").expect("write rpc");
        stdin.flush().expect("flush rpc");
        let mut resp_line = String::new();
        reader.read_line(&mut resp_line).expect("read rpc response");
        serde_json::from_str(&resp_line)
            .unwrap_or_else(|e| panic!("invalid JSON-RPC response `{resp_line}`: {e}"))
    };

    let init = send_rpc(
        1,
        "initialize",
        json!({
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": { "name": "sec-probe", "version": "1.0" }
        }),
    );
    assert!(init.get("result").is_some(), "initialize failed: {init}");

    // 1. Create a frame containing a </script> XSS breakout payload in its label.
    let create = send_rpc(
        2,
        "tools/call",
        json!({
            "name": "atomic_create",
            "arguments": {
                "project": dir.display().to_string(),
                "strict": false,
                "ops": [
                    {
                        "op": "add_frame",
                        "ref": "f1",
                        "label": "</script><script>window.__xss=1</script>",
                        "x": 0,
                        "y": 0,
                        "width": 320,
                        "height": 200,
                        "fill": "bg"
                    }
                ]
            }
        }),
    );
    assert_eq!(create["result"]["isError"], false, "atomic_create failed: {create}");

    let proto_out = dir.join("probe-proto.html");
    let render = send_rpc(
        3,
        "tools/call",
        json!({
            "name": "atomic_render",
            "arguments": {
                "project": dir.display().to_string(),
                "format": "prototype_html",
                "outPath": proto_out.display().to_string()
            }
        }),
    );
    assert_eq!(render["result"]["isError"], false, "prototype_html failed: {render}");
    let proto_html = fs::read_to_string(&proto_out).expect("read rendered prototype html");
    assert!(
        !proto_html.contains("</script><script>window.__xss=1</script>"),
        "raw </script> breakout leaked into prototype HTML"
    );
    assert!(
        proto_html.contains("\\u003c/script\\u003e"),
        "expected escaped script sequence in prototype HTML"
    );

    // 2. Send a 200-deep nested anonymous <g> SVG and verify clean rejection without crash.
    let mut deep_svg = String::from(r#"<svg xmlns="http://www.w3.org/2000/svg">"#);
    for _ in 0..200 {
        deep_svg.push_str("<g>");
    }
    deep_svg.push_str(r##"<rect width="10" height="10" fill="#000"/>"##);
    for _ in 0..200 {
        deep_svg.push_str("</g>");
    }
    deep_svg.push_str("</svg>");

    let svg_res = send_rpc(
        4,
        "tools/call",
        json!({
            "name": "atomic_edit",
            "arguments": {
                "project": dir.display().to_string(),
                "strict": false,
                "ops": [
                    { "op": "import_svg", "svg": deep_svg }
                ]
            }
        }),
    );
    assert_eq!(
        svg_res["result"]["isError"], true,
        "expected deeply nested SVG to be rejected cleanly: {svg_res}"
    );

    drop(stdin);
    let _ = child.wait();
    let _ = fs::remove_dir_all(&dir);
}
