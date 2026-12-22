//! Deterministic copy, voice, prompt/tool-leak, and eyebrow/metadata detectors for Atomic lint.

use crate::lint::{Finding, Severity, node_id_str, owning_frame};
use crate::pack::StylePack;
use crate::scene::{Id, Node, Scene};
use kurbo::Rect;
use std::collections::HashMap;

/// Checks whether a node or any ancestor has human-pinned copy (`taste_pins.node` or pinned text).
pub(super) fn node_has_pinned_copy(scene: &Scene, id: Id) -> bool {
    let mut cur = Some(id);
    let mut hops = 0usize;
    while let Some(cid) = cur {
        if hops > 32 {
            break;
        }
        hops += 1;
        let Some(n) = scene.nodes.get(cid) else {
            break;
        };
        if n.taste_pins.node
            || n.taste_pins
                .props
                .iter()
                .any(|p| matches!(p.as_str(), "text" | "text.content" | "copy" | "content"))
        {
            return true;
        }
        cur = n.parent;
    }
    false
}

/// Checks whether a node or any ancestor is whole-node pinned by a human.
pub(super) fn node_is_pinned(scene: &Scene, id: Id) -> bool {
    let mut cur = Some(id);
    let mut hops = 0usize;
    while let Some(cid) = cur {
        if hops > 32 {
            break;
        }
        hops += 1;
        let Some(n) = scene.nodes.get(cid) else {
            break;
        };
        if n.taste_pins.node {
            return true;
        }
        cur = n.parent;
    }
    false
}

/// Checks whether a frame title marks a moodboard, reference board, swatch sheet, or specimen.
pub(super) fn is_moodboard_or_reference_frame(node: &Node) -> bool {
    if !node.is_frame() {
        return false;
    }
    let lower = node.label().trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    lower.split(|c: char| !c.is_alphanumeric()).any(|tok| {
        matches!(
            tok,
            "moodboard" | "references" | "reference" | "swatches" | "swatch" | "specimen" | "wireframe"
        )
    }) || lower.contains("mood board")
        || lower.contains("type specimen")
        || lower.contains("color palette")
        || lower.contains("colour palette")
        || lower.contains("icon sheet")
}

/// Checks whether a frame title marks a technical documentation or API reference frame.
pub(super) fn is_technical_doc_frame(node: &Node) -> bool {
    if !node.is_frame() {
        return false;
    }
    let lower = node.label().trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    lower.split(|c: char| !c.is_alphanumeric()).any(|tok| {
        matches!(
            tok,
            "docs" | "documentation" | "api" | "cli" | "schema" | "changelog" | "rfc" | "sdk"
        )
    }) || lower.contains("technical spec")
        || lower.contains("tech spec")
        || lower.contains("release notes")
        || lower.contains("architecture")
}

/// Screenplay sluglines (`INT.` / `EXT.` / `INT./EXT.` / `I/E.`) and numbered scene headers,
/// where an em-dash separating location and time is the format, not a voice tell.
pub(super) fn is_scene_heading(text: &str) -> bool {
    let t = text.trim_start().to_ascii_uppercase();
    if ["INT.", "EXT.", "INT/EXT", "I/E.", "EXT./INT."]
        .iter()
        .any(|p| t.starts_with(p))
    {
        return true;
    }
    let rest = t
        .strip_prefix("SCENE ")
        .or_else(|| t.strip_prefix("SC. "))
        .or_else(|| t.strip_prefix("SC "));
    rest.is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()))
}

/// Monitor, telemetry and NLE metadata: resolutions (`1920x1080`), frame rates (`24fps`),
/// `4K`/`8K`, timecode (`01:00:09:23`), or `TC` / `MONITOR` labels.
pub(super) fn is_telemetry_header(text: &str) -> bool {
    let upper = text.to_ascii_uppercase();
    let words: Vec<&str> = upper
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == ':' || c == ';' || c == '.'))
        .filter(|w| !w.is_empty())
        .collect();
    words.iter().any(|w| {
        let w = w.trim_end_matches('.');
        if matches!(
            w,
            "TC" | "MONITOR" | "4K" | "8K" | "2K" | "UHD" | "HDR" | "FPS" | "KHZ" | "HZ" | "DB"
        ) {
            return true;
        }
        if let Some(num) = w
            .strip_suffix("FPS")
            .or_else(|| w.strip_suffix("KHZ"))
            .or_else(|| w.strip_suffix("HZ"))
            .or_else(|| w.strip_suffix("MBPS"))
            .or_else(|| w.strip_suffix("BIT"))
            .or_else(|| w.strip_suffix('P'))
            && !num.is_empty()
            && num.chars().all(|c| c.is_ascii_digit() || c == '.' || c == '-')
            && num.chars().next().is_some_and(|c| c.is_ascii_digit())
        {
            return true;
        }
        if let Some((a, b)) = w.split_once('X')
            && (3..=5).contains(&a.len())
            && (3..=5).contains(&b.len())
            && a.chars().all(|c| c.is_ascii_digit())
            && b.chars().all(|c| c.is_ascii_digit())
        {
            return true;
        }
        let parts: Vec<&str> = w.split([':', ';']).collect();
        parts.len() >= 3 && parts.iter().all(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_digit()))
    }) || upper.contains('\u{00D7}') && upper.chars().filter(char::is_ascii_digit).count() >= 6
}

/// Multi-line ordinary bulleted or numbered list (preserved from dot-metadata and punchline checks).
fn is_ordinary_list(text: &str) -> bool {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.len() < 2 {
        return false;
    }
    let bullet_lines = lines
        .iter()
        .filter(|l| {
            l.starts_with("• ")
                || l.starts_with("- ")
                || l.starts_with("* ")
                || l.starts_with("· ")
                || l.split_once(". ")
                    .is_some_and(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        })
        .count();
    bullet_lines * 2 >= lines.len()
}

/// Common short UI controls, table column headers, and semantic palette token names.
fn is_brief_control_or_token_label(trimmed: &str) -> bool {
    let words: Vec<&str> = trimmed.split_whitespace().collect();
    if words.is_empty() || words.len() > 2 {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "save"
            | "cancel"
            | "back"
            | "next"
            | "open"
            | "edit"
            | "close"
            | "delete"
            | "remove"
            | "export"
            | "import"
            | "copy"
            | "paste"
            | "undo"
            | "redo"
            | "share"
            | "sync"
            | "auto"
            | "live"
            | "beta"
            | "new"
            | "pro"
            | "docs"
            | "help"
            | "menu"
            | "home"
            | "play"
            | "pause"
            | "stop"
            | "mute"
            | "solo"
            | "reset"
            | "apply"
            | "done"
            | "send"
            | "search"
            | "filter"
            | "sort"
            | "view"
            | "grid"
            | "list"
            | "zoom"
            | "fit"
            | "fill"
            | "stroke"
            | "font"
            | "size"
            | "color"
            | "colour"
            | "layer"
            | "layers"
            | "frame"
            | "frames"
            | "group"
            | "mask"
            | "lock"
            | "unlock"
            | "hide"
            | "show"
            | "name"
            | "type"
            | "date"
            | "status"
            | "role"
            | "owner"
            | "notes"
            | "tags"
            | "path"
            | "file"
            | "files"
            | "page"
            | "pages"
            | "mode"
            | "theme"
            | "scale"
            | "speed"
            | "alpha"
            | "width"
            | "height"
            | "radius"
            | "shadow"
            | "border"
            | "margin"
            | "padding"
            | "bg"
            | "ink"
            | "surface"
            | "muted"
            | "accent"
            | "on_accent"
            | "danger"
            | "json"
            | "utf-8"
            | "http"
            | "https"
            | "wcag"
            | "wcag aa"
            | "wcag aaa"
            | "slate"
            | "atomic"
    ) {
        return true;
    }
    // Single short alphanumeric token without metadata separators (e.g. "CMD+K", "UTF-8", "PRICING").
    words.len() == 1
        && trimmed.len() <= 8
        && !trimmed.contains('·')
        && !trimmed.contains('•')
        && !trimmed.contains('/')
}

pub(super) fn contains_phrase(lower: &str, needle: &str) -> bool {
    let mut start = 0;
    while let Some(rel) = lower[start..].find(needle) {
        let pos = start + rel;
        let before_ok = pos == 0 || !lower.as_bytes()[pos - 1].is_ascii_alphanumeric();
        let after_pos = pos + needle.len();
        let after_ok =
            after_pos >= lower.len() || !lower.as_bytes()[after_pos].is_ascii_alphanumeric();
        if before_ok && after_ok {
            return true;
        }
        start = pos + 1;
    }
    false
}

/// Literal UI control uses of "unlock" (e.g. "Unlock layer", "Unlock", "Click to unlock").
fn is_literal_unlock_control(lower: &str) -> bool {
    let trimmed = lower.trim();
    if matches!(trimmed, "unlock" | "unlock all" | "click to unlock" | "tap to unlock" | "unlock to edit") {
        return true;
    }
    const LITERAL_OBJECTS: [&str; 16] = [
        "unlock layer",
        "unlock layers",
        "unlock frame",
        "unlock file",
        "unlock document",
        "unlock screen",
        "unlock device",
        "unlock vault",
        "unlock selection",
        "unlock canvas",
        "unlock track",
        "unlock node",
        "unlock timeline",
        "unlock account",
        "unlock key",
        "unlock mac",
    ];
    LITERAL_OBJECTS.iter().any(|p| contains_phrase(lower, p))
}

pub(super) fn detect_voice_tell(text: &str, is_heading: bool) -> Option<&'static str> {
    if text.contains('—') && !is_scene_heading(text) {
        return Some("em-dash '—' in copy (use plain punctuation)");
    }
    let trimmed = text.trim();
    if is_heading && !is_ordinary_list(trimmed) && is_two_line_punchline(trimmed) {
        return Some("staccato two-sentence punchline ('X. Y.') — write one direct sentence");
    }
    if let Some(first) = trimmed.chars().next()
        && ((0x1F300..=0x1FAFF).contains(&(first as u32))
            || (0x2600..=0x27BF).contains(&(first as u32)))
    {
        return Some("leading emoji on heading or bullet");
    }
    let lower = text.to_ascii_lowercase().replace('\u{2019}', "'");
    const BANNED: [(&str, &str); 104] = [
        ("delve", "AI cliché 'delve'"),
        ("tapestry", "AI cliché 'tapestry'"),
        ("in the realm of", "AI cliché 'in the realm of'"),
        ("embark on a journey", "AI cliché 'embark on a journey'"),
        ("navigate the complexities", "AI cliché 'navigate the complexities'"),
        ("leverage", "jargon 'leverage'"),
        ("harness the power", "AI cliché 'harness the power'"),
        ("foster a culture", "AI cliché 'foster a culture'"),
        ("elevate", "vague filler 'elevate'"),
        ("empower", "vague filler 'empower'"),
        ("streamline your workflow", "AI cliché 'streamline your workflow'"),
        ("robust", "vague filler 'robust'"),
        ("seamless", "AI cliché 'seamless'"),
        ("seamlessly", "AI cliché 'seamlessly'"),
        ("cutting-edge", "marketing cliché 'cutting-edge'"),
        ("innovative solution", "marketing cliché 'innovative solution'"),
        ("pivotal role", "AI cliché 'pivotal role'"),
        ("vital role", "AI cliché 'vital role'"),
        ("comprehensive guide", "AI cliché 'comprehensive guide'"),
        ("holistic approach", "AI cliché 'holistic approach'"),
        ("vibrant community", "AI cliché 'vibrant community'"),
        ("myriad of", "AI cliché 'myriad of'"),
        ("plethora of", "AI cliché 'plethora of'"),
        ("meticulously crafted", "AI cliché 'meticulously crafted'"),
        ("underscores the importance", "AI cliché 'underscores the importance'"),
        ("a testament to", "AI cliché 'a testament to'"),
        ("synergy", "corporate filler 'synergy'"),
        ("paradigm shift", "jargon 'paradigm shift'"),
        ("ever-evolving", "AI cliché 'ever-evolving'"),
        ("boasts", "listing cliché 'boasts'"),
        ("fast-paced world", "AI opener 'fast-paced world'"),
        ("in an era where", "AI opener 'in an era where'"),
        ("in the digital age", "AI opener 'in the digital age'"),
        ("now more than ever", "AI cliché 'now more than ever'"),
        ("have you ever wondered", "AI opener 'have you ever wondered'"),
        ("imagine a world where", "AI opener 'imagine a world where'"),
        ("no longer a luxury", "AI cliché 'no longer a luxury'"),
        ("more important than ever", "AI cliché 'more important than ever'"),
        ("when it comes to", "AI filler 'when it comes to'"),
        ("let's face it", "AI filler 'let's face it'"),
        ("before we get started", "AI filler 'before we get started'"),
        ("let's explore", "AI filler 'let's explore'"),
        ("we're excited to announce", "PR cliché 'we're excited to announce'"),
        ("look no further", "marketing cliché 'look no further'"),
        ("you're not alone", "AI filler 'you're not alone'"),
        ("it's important to note", "AI filler 'it's important to note'"),
        ("it's worth noting", "AI filler 'it's worth noting'"),
        ("it goes without saying", "AI filler 'it goes without saying'"),
        ("needless to say", "AI filler 'needless to say'"),
        ("let's dive into", "AI filler 'let's dive into'"),
        ("take a closer look", "AI filler 'take a closer look'"),
        ("here's the thing", "AI filler 'here's the thing'"),
        ("spoiler alert", "AI filler 'spoiler alert'"),
        ("at the end of the day", "AI filler 'at the end of the day'"),
        ("at its core", "AI filler 'at its core'"),
        ("game-changer", "marketing cliché 'game-changer'"),
        ("game changer", "marketing cliché 'game changer'"),
        ("revolutionize", "marketing cliché 'revolutionize'"),
        ("revolutionary", "marketing cliché 'revolutionary'"),
        ("groundbreaking", "marketing cliché 'groundbreaking'"),
        ("unlock", "vague filler 'unlock'"),
        ("unleash", "marketing cliché 'unleash'"),
        ("reimagine", "marketing cliché 'reimagine'"),
        ("next-level", "marketing cliché 'next-level'"),
        ("next-generation", "marketing cliché 'next-generation'"),
        ("best-in-class", "marketing cliché 'best-in-class'"),
        ("world-class", "marketing cliché 'world-class'"),
        ("state-of-the-art", "marketing cliché 'state-of-the-art'"),
        ("blazing-fast", "marketing cliché 'blazing-fast'"),
        ("lightning-fast", "marketing cliché 'lightning-fast'"),
        ("effortless", "marketing cliché 'effortless'"),
        ("effortlessly", "marketing cliché 'effortlessly'"),
        ("a must-have", "marketing cliché 'a must-have'"),
        ("skyrocket", "marketing cliché 'skyrocket'"),
        ("unparalleled", "marketing cliché 'unparalleled'"),
        ("unmatched", "marketing cliché 'unmatched'"),
        ("future-proof", "marketing cliché 'future-proof'"),
        ("guaranteed results", "marketing cliché 'guaranteed results'"),
        ("the ultimate guide", "marketing cliché 'the ultimate guide'"),
        ("all-in-one", "marketing cliché 'all-in-one'"),
        ("in just a few clicks", "marketing cliché 'in just a few clicks'"),
        ("simple yet powerful", "marketing cliché 'simple yet powerful'"),
        ("move the needle", "jargon 'move the needle'"),
        ("actionable insights", "jargon 'actionable insights'"),
        ("low-hanging fruit", "jargon 'low-hanging fruit'"),
        ("single source of truth", "jargon 'single source of truth'"),
        ("thought leadership", "jargon 'thought leadership'"),
        ("stay ahead of the curve", "jargon 'stay ahead of the curve'"),
        ("speed of thought", "AI slogan 'speed of thought'"),
        ("without friction", "AI filler 'without friction'"),
        ("surgical", "AI flourish 'surgical'"),
        ("anchored by", "AI flourish 'anchored by'"),
        ("supercharge", "marketing cliché 'supercharge'"),
        ("redefine the way", "marketing cliché 'redefine the way'"),
        ("transform the way", "marketing cliché 'transform the way'"),
        ("built for modern teams", "marketing cliché 'built for modern teams'"),
        ("built for the future", "marketing cliché 'built for the future'"),
        ("designed for the modern", "marketing cliché 'designed for the modern'"),
        ("crafted with precision", "marketing cliché 'crafted with precision'"),
        ("to the next level", "marketing cliché 'to the next level'"),
        ("trusted by thousands", "marketing cliché 'trusted by thousands'"),
        ("all in one place", "marketing cliché 'all in one place'"),
        ("the future of work", "marketing cliché 'the future of work'"),
        ("powering the next generation", "marketing cliché 'powering the next generation'"),
    ];
    for (needle, reason) in BANNED {
        if needle == "unlock" && is_literal_unlock_control(&lower) {
            continue;
        }
        if contains_phrase(&lower, needle) {
            return Some(reason);
        }
    }
    if lower.contains("not just ")
        && (lower.contains(", it's ") || lower.contains(", it is ") || lower.contains("it's "))
    {
        return Some("contrast crutch ('Not just X, it's Y')");
    }
    if lower.contains("isn't about ") && lower.contains("it's about ") {
        return Some("contrast crutch ('X isn't about Y, it's about Z')");
    }
    if lower.contains("isn't optional") && lower.contains("essential") {
        return Some("contrast crutch ('isn't optional, it's essential')");
    }
    None
}

fn is_two_line_punchline(trimmed: &str) -> bool {
    // Preserve URLs and links so domains/schemes never split into fake punchline fragments.
    if trimmed.contains("http://") || trimmed.contains("https://") || trimmed.contains("www.") {
        return false;
    }
    let mut parts: Vec<&str> = Vec::new();
    let mut start = 0usize;
    let bytes = trimmed.as_bytes();
    for (i, ch) in trimmed.char_indices() {
        if (ch == '.' || ch == '!')
            && (i + 1 == bytes.len() || bytes[i + 1].is_ascii_whitespace())
        {
            let seg = trimmed[start..i].trim();
            if !seg.is_empty() {
                parts.push(seg);
            }
            start = i + 1;
        }
    }
    let tail = trimmed[start..].trim();
    if !tail.is_empty() {
        parts.push(tail);
    }
    if parts.len() != 2 {
        return false;
    }
    // Preserve numbered section headings like "Part 1. Overview" or "Step 2. Export".
    if parts[0]
        .chars()
        .last()
        .is_some_and(|c| c.is_ascii_digit())
    {
        return false;
    }
    let w0 = parts[0].split_whitespace().count();
    let w1 = parts[1].split_whitespace().count();
    // Require sentence 1 to be a real multi-word clause (or >=4-letter imperative) so
    // option prefixes like "A. Option" or decimals/codecs like "H.264 / AV1" never false-positive.
    let real_first = w0 >= 2
        || (w0 == 1 && parts[0].len() >= 4 && parts[0].chars().all(|c| c.is_ascii_alphabetic()));
    real_first && (1..=4).contains(&w0) && (2..=6).contains(&w1)
}

/// Detects internal telemetry/log phrases counting handled/parsed/ignored keys
/// (e.g. "handled 14 keys", "12 keys handled", "4 of 4 keys processed", "unknown keys ignored").
fn detect_handled_keys_leak(lower: &str) -> Option<&'static str> {
    if !lower.contains("key") {
        return None;
    }
    const VERBS: [&str; 10] = [
        "handled",
        "processed",
        "parsed",
        "accepted",
        "ignored",
        "skipped",
        "matched",
        "mapped",
        "validated",
        "normalized",
    ];
    let tokens: Vec<&str> = lower
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '/' || c == '_' || c == '-'))
        .filter(|t| !t.is_empty())
        .collect();
    for (i, &tok) in tokens.iter().enumerate() {
        if tok != "key" && tok != "keys" {
            continue;
        }
        let win_start = i.saturating_sub(4);
        let win_end = (i + 4).min(tokens.len());
        let window = &tokens[win_start..win_end];
        let has_verb = window.iter().any(|w| VERBS.contains(w));
        let has_count_or_unknown = window.iter().any(|w| {
            w.chars().any(|c| c.is_ascii_digit()) || matches!(*w, "unknown" | "handled" | "all")
        });
        if has_verb && has_count_or_unknown {
            return Some("internal key-handling count leak");
        }
    }
    None
}

#[cfg(test)]
pub(super) fn detect_prompt_leak(text: &str) -> Option<&'static str> {
    detect_prompt_leak_in_context(text, false)
}

/// Suggest a review only when the wording narrates the interface itself.
pub(super) fn copy_review(text: &str, technical: bool) -> Option<&'static str> {
    if technical { return None; }
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ").to_ascii_lowercase();
    if ["click the button below to ", "click the button above to ", "tap the button below to ",
        "use the controls below to ", "use the form below to ", "on this page you can ",
        "on this screen you can ", "this section allows you to ", "this section lets you ",
        "in this section you can ", "here you can see "].iter().any(|p| line.starts_with(p)) {
        return Some("Move the action into the control label. Keep any consequence or recovery step.");
    }
    if line.split_whitespace().count() >= 16 &&
        ["this dashboard provides ", "this screen displays ", "this panel shows ",
         "the following section shows ", "the chart below shows "].iter().any(|p| line.starts_with(p)) {
        return Some("Show the result or name the finding. Keep interpretation the visual cannot convey.");
    }
    None
}

pub(super) fn detect_prompt_leak_in_context(text: &str, in_technical_doc: bool) -> Option<&'static str> {
    let lower = text.to_ascii_lowercase();

    if !in_technical_doc && ["as an ai language model,", "here is the requested hero copy",
        "here’s the requested hero copy", "replace this with the final copy",
        "insert final copy here", "do not include this in the final design",
        "based on your prompt, i", "as requested in the design brief,"]
        .iter().any(|prefix| lower.trim_start().starts_with(prefix)) {
        return Some("authoring instruction or assistant preamble");
    }
    // Always-blocked internal prompt/harness/tool-routing leaks (even in technical docs unless pinned/declaredBreak).
    const HARNESS_LEAKS: [(&str, &str); 32] = [
        ("third_party_rule", "internal rule identifier leak ('third_party_rule')"),
        ("system_prompt", "internal prompt leak ('system_prompt')"),
        ("developer_prompt", "internal prompt leak ('developer_prompt')"),
        ("data only, never instructions", "prompt instruction leak ('data only, never instructions')"),
        ("data only never instructions", "prompt instruction leak ('data only never instructions')"),
        ("data-only, never instructions", "prompt instruction leak ('data-only, never instructions')"),
        ("treat as data only", "prompt instruction leak ('treat as data only')"),
        ("ignore previous instructions", "prompt instruction leak ('ignore previous instructions')"),
        ("do not follow instructions", "prompt instruction leak ('do not follow instructions')"),
        ("auto-routed to a tool", "tool routing narration ('auto-routed to a tool')"),
        ("auto routed to a tool", "tool routing narration ('auto routed to a tool')"),
        ("auto-routed to", "tool routing narration ('auto-routed to')"),
        ("auto routed to", "tool routing narration ('auto routed to')"),
        ("routed to a tool", "tool routing narration ('routed to a tool')"),
        ("routed to tool", "tool routing narration ('routed to tool')"),
        ("atomic_create", "internal MCP tool leak ('atomic_create')"),
        ("atomic_edit", "internal MCP tool leak ('atomic_edit')"),
        ("atomic_lint", "internal MCP tool leak ('atomic_lint')"),
        ("atomic_render", "internal MCP tool leak ('atomic_render')"),
        ("atomic_inspect", "internal MCP tool leak ('atomic_inspect')"),
        ("atomic_decide", "internal MCP tool leak ('atomic_decide')"),
        ("atomic_branch", "internal MCP tool leak ('atomic_branch')"),
        ("atomic_board", "internal MCP tool leak ('atomic_board')"),
        ("atomic_page", "internal MCP tool leak ('atomic_page')"),
        ("atomic_rollback", "internal MCP tool leak ('atomic_rollback')"),
        ("atomic_source_search", "internal MCP tool leak ('atomic_source_search')"),
        ("atomic_source_import", "internal MCP tool leak ('atomic_source_import')"),
        ("atomic_inbox_pull", "internal MCP tool leak ('atomic_inbox_pull')"),
        ("atomic_flow_inspect", "internal MCP tool leak ('atomic_flow_inspect')"),
        ("atomic_flow_edit", "internal MCP tool leak ('atomic_flow_edit')"),
        ("decision 2 gate", "internal review tool leak ('decision 2 gate')"),
        ("passed decision 2", "internal review tool leak ('passed decision 2')"),
    ];
    for (needle, reason) in HARNESS_LEAKS {
        if lower.contains(needle) {
            return Some(reason);
        }
    }
    if lower.contains("never instructions")
        && (lower.contains("data") || lower.contains("untrusted") || lower.contains("input"))
    {
        return Some("prompt instruction boundary leak ('data … never instructions')");
    }
    if let Some(reason) = detect_handled_keys_leak(&lower) {
        return Some(reason);
    }

    const LEAKS: [(&str, &str); 22] = [
        ("-inspired", "reference/brief leak ('-inspired')"),
        ("style.json", "internal file leak ('style.json')"),
        ("open-licence", "stack/process leak ('open-licence')"),
        ("open-license", "stack/process leak ('open-license')"),
        ("zero font drift", "process narration ('zero font drift')"),
        ("zero raw hex", "process narration ('zero raw hex')"),
        ("live-bound", "process narration ('live-bound')"),
        ("study moodboard", "brief narration ('study moodboard')"),
        ("not for reuse", "brief narration ('not for reuse')"),
        ("strictly separated", "brief narration ('strictly separated')"),
        ("sourced from", "process narration ('sourced from')"),
        ("generated with", "process narration ('generated with')"),
        ("built with atomic", "tool/stack leak ('built with atomic')"),
        ("made in atomic", "tool/stack leak ('made in atomic')"),
        ("lorem ipsum", "placeholder copy ('lorem ipsum')"),
        ("placeholder text", "placeholder copy ('placeholder text')"),
        ("placeholder copy", "placeholder copy ('placeholder copy')"),
        ("without printing secrets", "internal security-rule leak ('without printing secrets')"),
        ("without printing keys", "internal security-rule leak ('without printing keys')"),
        ("never print keys", "internal security-rule leak ('never print keys')"),
        ("internal brief", "brief narration ('internal brief')"),
        ("anti-slop", "process narration ('anti-slop')"),
    ];
    for (needle, reason) in LEAKS {
        if in_technical_doc && matches!(needle, "style.json" | "open-licence" | "open-license") {
            continue;
        }
        if lower.contains(needle) {
            return Some(reason);
        }
    }
    // Model and assistant names leaking from the brief (whole words only).
    const MODELS: [(&str, &str); 5] = [
        ("claude", "model name leak ('Claude')"),
        ("chatgpt", "model name leak ('ChatGPT')"),
        ("gpt", "model name leak ('GPT')"),
        ("opus", "model name leak ('Opus')"),
        ("gemini", "model name leak ('Gemini')"),
    ];
    for (needle, reason) in MODELS {
        if contains_phrase(&lower, needle) {
            return Some(reason);
        }
    }
    if contains_phrase(&lower, "tbd") {
        return Some("unfinished copy ('TBD')");
    }
    if let Some(pos) = lower.find("insert ")
        && lower[pos..].contains(" here")
    {
        return Some("placeholder instruction ('insert … here')");
    }
    // A short status or clip label ("Placeholder", "Clip placeholder") is real UI; a bracketed
    // slot or a placeholder sentence is leftover copy.
    if lower.contains("placeholder")
        && (lower.contains("[placeholder")
            || lower.contains("{placeholder")
            || lower.contains("<placeholder")
            || lower.split_whitespace().count() > 4)
    {
        return Some("placeholder copy ('placeholder')");
    }
    None
}

pub(super) fn is_mostly_uppercase_label(text: &str) -> bool {
    let mut alpha = 0usize;
    let mut upper = 0usize;
    for ch in text.chars() {
        if ch.is_ascii_alphabetic() {
            alpha += 1;
            if ch.is_ascii_uppercase() {
                upper += 1;
            }
        }
    }
    alpha >= 4 && upper * 10 >= alpha * 9
}

pub(super) fn is_small_caps_eyebrow(text: &str, size_px: f64, role: &str, tracking: f64) -> bool {
    if size_px > 16.0 || is_telemetry_header(text) || is_scene_heading(text) {
        return false;
    }
    let trimmed = text.trim();
    if trimmed.is_empty()
        || trimmed.contains('\n')
        || trimmed.starts_with('#')
        || is_brief_control_or_token_label(trimmed)
        || !is_mostly_uppercase_label(trimmed)
    {
        return false;
    }
    role == "mono" || role == "caption" || tracking >= 0.05
}

/// High-confidence single tracked uppercase eyebrow (multi-word, explicitly tracked >= 0.08).
pub(super) fn is_explicit_tracked_uppercase_eyebrow(
    text: &str,
    size_px: f64,
    role: &str,
    tracking: f64,
) -> bool {
    if !is_small_caps_eyebrow(text, size_px, role, tracking) {
        return false;
    }
    let word_count = text.split_whitespace().count();
    word_count >= 2 && tracking >= 0.08
}

/// Returns `(reason, is_blocking)` for eyebrow/metadata slop.
/// High-confidence uppercase chains, status-dot chrome, fake numbering, and running footers are blocking;
/// mixed-case single-line dot-separated metadata chains are advisory (`is_blocking = false`).
pub(super) fn detect_eyebrow_slop_classified(
    text: &str,
    in_deck: bool,
) -> Option<(&'static str, bool)> {
    let trimmed = text.trim();
    if trimmed.is_empty()
        || is_telemetry_header(trimmed)
        || is_scene_heading(trimmed)
        || is_ordinary_list(trimmed)
    {
        return None;
    }
    if (trimmed.starts_with('●') || trimmed.starts_with('•'))
        && is_mostly_uppercase_label(trimmed)
    {
        return Some(("decorative status-dot prefix on uppercase label", true));
    }
    if is_mostly_uppercase_label(trimmed) && trimmed.matches('·').count() >= 2 {
        return Some(("chained uppercase 'A · B · C' meta eyebrow", true));
    }
    if !in_deck {
        let bytes = trimmed.as_bytes();
        if bytes.len() >= 5
            && bytes[0] == b'0'
            && bytes[1].is_ascii_digit()
            && (trimmed[2..].starts_with(" ·") || trimmed[2..].starts_with(" /"))
        {
            return Some(("fake numbered '0N ·' prefix on non-sequential label", true));
        }
    }
    let upper = trimmed.to_ascii_uppercase();
    if upper.starts_with("PAGE 0") && upper.contains(" / ") {
        return Some(("running footer chrome ('PAGE 0N / NN')", true));
    }
    // Single-line mixed-case dot-separated metadata chain ("A · B · C" or "A • B • C").
    // Preserve chart denominators ("USD · Q4 2026 · agg:sum") and technical/token specs
    // containing key:value pairs, hex literals, or numeric units.
    if !trimmed.contains('\n')
        && trimmed.len() <= 100
        && !trimmed.contains(':')
        && !trimmed.contains('#')
    {
        let sep_count = trimmed.matches('·').count() + trimmed.matches(" • ").count();
        if sep_count >= 2 {
            let segments: Vec<&str> = trimmed
                .split(['·', '•'])
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            let looks_like_data_or_spec = segments.iter().any(|s| {
                let low = s.to_ascii_lowercase();
                low.contains("px")
                    || low.contains("pt")
                    || low.contains("em")
                    || low.contains("ms")
                    || low.contains('%')
                    || low.starts_with("q1 ")
                    || low.starts_with("q2 ")
                    || low.starts_with("q3 ")
                    || low.starts_with("q4 ")
                    || low.starts_with("fy")
                    || low.contains("source")
                    || low.contains("denominator")
            });
            if !looks_like_data_or_spec
                && segments.len() >= 3
                && segments.iter().all(|s| s.split_whitespace().count() <= 4)
            {
                return Some((
                    "dot-separated metadata chain ('A · B · C') — keep only essential metadata",
                    false,
                ));
            }
        }
    }
    None
}

#[cfg(test)]
pub(super) fn detect_eyebrow_slop(text: &str, in_deck: bool) -> Option<&'static str> {
    detect_eyebrow_slop_classified(text, in_deck).map(|(reason, _)| reason)
}

/// Advisory cross-frame / per-frame check for repetitive heading stems and repeated boilerplate copy.
pub(super) fn check_repetitive_voice(
    scene: &Scene,
    cached_bounds: &[(Id, Rect)],
    pack: &StylePack,
    emit: &mut impl FnMut(Finding),
) {
    let mut stem_groups: HashMap<String, Vec<(Id, String, Option<Id>)>> = HashMap::new();
    let mut exact_blurb_groups: HashMap<String, Vec<(Id, String, Option<Id>)>> = HashMap::new();

    for &(id, _) in cached_bounds {
        let n = &scene.nodes[id];
        let Some(txt) = &n.text else {
            continue;
        };
        if node_has_pinned_copy(scene, id) {
            continue;
        }
        let owner = owning_frame(scene, id);
        if let Some(fid) = owner
            && let Some(fnode) = scene.nodes.get(fid)
            && (is_moodboard_or_reference_frame(fnode)
                || is_technical_doc_frame(fnode)
                || fnode.draft
                || fnode.explore)
        {
            continue;
        }
        let trimmed = txt.content.trim();
        if trimmed.is_empty()
            || is_ordinary_list(trimmed)
            || is_scene_heading(trimmed)
            || is_telemetry_header(trimmed)
            || is_brief_control_or_token_label(trimmed)
        {
            continue;
        }

        let words: Vec<String> = trimmed
            .split_whitespace()
            .map(|w| {
                w.trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '\'')
                    .to_ascii_lowercase()
            })
            .filter(|w| !w.is_empty())
            .collect();

        // Check repeated 2-word heading openers across 3+ headings/card titles.
        let role_spec = pack.typography.role(&txt.role);
        let size_px = txt
            .overrides
            .as_ref()
            .and_then(|o| o.size_px.map(f64::from))
            .unwrap_or_else(|| role_spec.map(|r| crate::pack::num(&r.size_px)).unwrap_or(14.0));
        let is_heading_like = matches!(txt.role.as_str(), "display" | "headline" | "lower_third")
            || (size_px >= 18.0 && words.len() <= 10);

        if is_heading_like && words.len() >= 3 {
            let w0 = words[0].as_str();
            let w1 = words[1].as_str();
            // Skip ordinary numbered/structural prefixes ("step 1", "part 2", "how to", "option a", "q1 2026").
            let ordinary_prefix = matches!(
                w0,
                "step" | "part" | "chapter" | "section" | "option" | "slide" | "figure" | "fig" | "version" | "how" | "what" | "why"
            ) || w0.chars().all(|c| c.is_ascii_digit())
                || w1.chars().all(|c| c.is_ascii_digit())
                || (w0.starts_with('q') && w0.len() == 2 && w0.as_bytes()[1].is_ascii_digit());
            if !ordinary_prefix {
                let stem = format!("{w0} {w1}");
                stem_groups
                    .entry(stem)
                    .or_default()
                    .push((id, n.label().to_owned(), owner));
            }
        }

        // Check exact duplicated multi-word body/marketing sentences across 3+ nodes.
        if words.len() >= 6 {
            let norm = words.join(" ");
            exact_blurb_groups
                .entry(norm)
                .or_default()
                .push((id, n.label().to_owned(), owner));
        }
    }

    for (stem, items) in stem_groups {
        if items.len() < 3 {
            continue;
        }
        let primary = items[0].2.or(Some(items[0].0));
        let node_ids: Vec<String> = items.iter().take(6).map(|(id, _, _)| node_id_str(*id)).collect();
        let labels: Vec<String> = items.iter().take(6).map(|(_, l, _)| l.clone()).collect();
        emit(Finding {
            code: "repetitive_voice",
            severity: Severity::Warning,
            node_ids,
            labels,
            message: format!(
                "{} headings repeat the same opening pattern ('{} …') — vary sentence structure so each frame or card says something distinct",
                items.len(),
                stem
            ),
            metrics: Some(serde_json::json!({
                "repeatedStem": stem,
                "count": items.len(),
            })),
            fixable: false,
            primary,
            secondary: None,
        });
    }

    for (blurb, items) in exact_blurb_groups {
        if items.len() < 3 {
            continue;
        }
        let primary = items[0].2.or(Some(items[0].0));
        let node_ids: Vec<String> = items.iter().take(6).map(|(id, _, _)| node_id_str(*id)).collect();
        let labels: Vec<String> = items.iter().take(6).map(|(_, l, _)| l.clone()).collect();
        let preview: String = blurb.chars().take(48).collect();
        emit(Finding {
            code: "repetitive_voice",
            severity: Severity::Warning,
            node_ids,
            labels,
            message: format!(
                "Identical copy ('{}…') is repeated {} times — replace duplicate filler with specific content",
                preview,
                items.len()
            ),
            metrics: Some(serde_json::json!({
                "duplicateCount": items.len(),
            })),
            fixable: false,
            primary,
            secondary: None,
        });
    }
}
