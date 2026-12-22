//! Local, opt-in diagnostics. No frame timer, project data or freeform error strings.
use crate::recent;
use std::time::{Duration, Instant};

const KINDS: [&str; 6] = [
    "ui_error",
    "mcp_error",
    "mcp_blocked",
    "slow_tool",
    "slow_view",
    "frequent_views",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolStatus {
    Ok,
    Blocked,
    Error,
}

fn tool_record(
    name: &str,
    status: ToolStatus,
    code: &'static str,
    elapsed: Duration,
) -> Option<(&'static str, String)> {
    let kind = match status {
        ToolStatus::Error => "mcp_error",
        ToolStatus::Blocked => "mcp_blocked",
        ToolStatus::Ok if elapsed >= Duration::from_secs(2) => "slow_tool",
        ToolStatus::Ok => return None,
    };
    let label = match name {
        "atomic_create"
        | "atomic_edit"
        | "atomic_branch"
        | "atomic_render"
        | "atomic_rollback"
        | "atomic_inspect"
        | "atomic_lint" => name,
        _ => "other",
    };
    let detail = match status {
        ToolStatus::Ok => format!("{label} {}ms", elapsed.as_millis()),
        ToolStatus::Blocked | ToolStatus::Error => {
            format!("{label} {code} {}ms", elapsed.as_millis())
        }
    };
    Some((kind, detail))
}

#[cfg(not(test))]
pub fn tool(name: &str, status: ToolStatus, code: &'static str, elapsed: Duration) {
    let Some((kind, detail)) = tool_record(name, status, code, elapsed) else {
        return;
    };
    if !recent::Preferences::load().is_ok_and(|p| p.telemetry_enabled) {
        return;
    }
    recent::log_telemetry(true, kind, &detail);
}

#[derive(Default)]
struct Views {
    start: Option<Instant>,
    count: u64,
    last: Option<Instant>,
}

impl Views {
    fn sample(&mut self, now: Instant, elapsed: Duration) -> Option<(&'static str, u64)> {
        let window = now.duration_since(*self.start.get_or_insert(now));
        self.count += 1;
        let mut event = None;
        if window >= Duration::from_secs(5) {
            let per_second = self.count * 1000 / window.as_millis() as u64;
            if per_second >= 20 {
                event = Some(("frequent_views", per_second));
            }
            self.count = 0;
            self.start = Some(now);
        }
        if elapsed >= Duration::from_millis(250) {
            event = Some(("slow_view", elapsed.as_millis() as u64));
        }
        if self
            .last
            .is_some_and(|t| now.duration_since(t) < Duration::from_secs(60))
        {
            return None;
        }
        if event.is_some() {
            self.last = Some(now);
        }
        event
    }
}

thread_local! {
    static VIEWS: std::cell::RefCell<Views> = Default::default();
}

pub fn view(start: Instant, home: bool) {
    let now = Instant::now();
    let event = VIEWS.with(|v| v.borrow_mut().sample(now, now.duration_since(start)));
    if let Some((kind, value)) = event {
        let page = if home { "home" } else { "workspace" };
        let unit = if kind == "slow_view" { "ms" } else { "/s" };
        recent::log_telemetry(true, kind, &format!("{page} {value}{unit}"));
    }
}

// Count only known kinds. Even legacy logs and malformed records cannot inject text.
fn summary(bytes: &[u8]) -> String {
    let mut counts = [0u32; KINDS.len()];
    for line in bytes.split(|&b| b == b'\n').filter(|l| l.len() <= 4096) {
        if let Ok(row) = serde_json::from_slice::<serde_json::Value>(line)
            && let Some(index) = KINDS.iter().position(|&k| row["kind"].as_str() == Some(k))
        {
            counts[index] += 1;
        }
    }
    let mut text = format!(
        "Atomic {} · {} {}\nLocal event counts (retained log)\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    for (kind, n) in KINDS.iter().zip(counts) {
        text.push_str(&format!("{kind} {n}\n"));
    }
    text
}

pub fn report() -> Result<String, String> {
    use std::io::Read;
    let path = recent::preferences_path()?.with_file_name("telemetry.jsonl");
    let Ok(meta) = path.symlink_metadata() else {
        return Err("No diagnostic log yet".into());
    };
    if !meta.is_file() {
        return Err("Diagnostic log unavailable".into());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(2 * 1024 * 1024 + 4096).read_to_end(&mut bytes))
        .map_err(|_| "Could not read diagnostic log".to_string())?;
    Ok(summary(&bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_ignores_private_details_and_unknown_keys() {
        let s = summary(
            br#"{"kind":"ui_error","detail":"secret path"}
{"kind":"mcp_error","prompt":"secret"}
{"kind":"mcp_blocked","detail":"atomic_edit TASTE_PINNED 12ms"}
{"kind":"secret"}
garbage"#,
        );
        assert!(
            s.contains("ui_error 1")
                && s.contains("mcp_error 1")
                && s.contains("mcp_blocked 1")
        );
        assert!(!s.contains("secret"));
    }

    #[test]
    fn tool_classification_separates_policy_blocks_errors_and_slow_calls() {
        assert_eq!(
            tool_record("atomic_edit", ToolStatus::Ok, "OK", Duration::from_millis(25)),
            None
        );
        assert_eq!(
            tool_record("atomic_edit", ToolStatus::Ok, "OK", Duration::from_secs(3)),
            Some(("slow_tool", "atomic_edit 3000ms".into()))
        );
        assert_eq!(
            tool_record(
                "atomic_edit",
                ToolStatus::Blocked,
                "TASTE_PINNED",
                Duration::from_millis(12)
            ),
            Some(("mcp_blocked", "atomic_edit TASTE_PINNED 12ms".into()))
        );
        assert_eq!(
            tool_record(
                "atomic_branch",
                ToolStatus::Blocked,
                "CONFLICT",
                Duration::from_millis(8)
            ),
            Some(("mcp_blocked", "atomic_branch CONFLICT 8ms".into()))
        );
        assert_eq!(
            tool_record(
                "atomic_rollback",
                ToolStatus::Error,
                "TARGET_NOT_FOUND",
                Duration::from_millis(4)
            ),
            Some(("mcp_error", "atomic_rollback TARGET_NOT_FOUND 4ms".into()))
        );
        assert_eq!(
            tool_record(
                "PRIVATE_TOOL",
                ToolStatus::Error,
                "UNKNOWN_TOOL",
                Duration::from_millis(1)
            ),
            Some(("mcp_error", "other UNKNOWN_TOOL 1ms".into()))
        );
    }

    #[test]
    fn idle_gaps_are_not_stalls_and_busy_views_are_rate_limited() {
        let mut v = Views::default();
        let t = Instant::now();
        for i in 0..150 {
            assert!(
                v.sample(t + Duration::from_millis(i * 33), Duration::ZERO)
                    .is_none()
            );
        }
        assert_eq!(
            v.sample(t + Duration::from_secs(5), Duration::ZERO),
            Some(("frequent_views", 30))
        );
        assert!(
            v.sample(t + Duration::from_secs(6), Duration::from_secs(1))
                .is_none()
        );
        assert!(
            v.sample(t + Duration::from_secs(600), Duration::ZERO)
                .is_none()
        );
        assert_eq!(
            v.sample(t + Duration::from_secs(601), Duration::from_millis(251)),
            Some(("slow_view", 251))
        );
    }
}
