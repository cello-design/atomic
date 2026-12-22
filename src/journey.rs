//! Native lean `JourneyGraph` user flows (lean user flows).
//!
//! Strictly 4 node kinds (`frame`, `capture`, `decision`, `note`), labeled edges (`normal | error`),
//! collapsible `Branch` groups off the happy-path spine, `nodeAliases` deep links, Design-vs-Built
//! light/dark capture slots in gitignored `.atomic-captures/`, and a zero-dependency standalone
//! `journey.html` snapshot exporter for Hive Review Center & phone review.

use crate::pack::{SaveLock, StylePack, atomic_write};
use crate::scene::Scene;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

const FLOW_FILE: &str = "flow.json";
const CAPTURES_DIR: &str = ".atomic-captures";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FlowNodeKind {
    Frame,
    Capture,
    Decision,
    Note,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureSlots {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dark: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowNode {
    pub id: String,
    pub kind: FlowNodeKind,
    #[serde(alias = "label")]
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_uid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<String>,
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    #[serde(default, skip_serializing_if = "CaptureSlots::is_empty")]
    pub captures: CaptureSlots,
}

impl CaptureSlots {
    pub fn is_empty(&self) -> bool {
        self.light.is_none() && self.dark.is_none()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EdgeKind {
    Normal,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowEdge {
    pub id: String,
    pub from: String,
    pub to: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(default = "default_edge_kind")]
    pub kind: EdgeKind,
}

fn default_edge_kind() -> EdgeKind {
    EdgeKind::Normal
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowBranchGroup {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default)]
    pub node_ids: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JourneyGraph {
    pub schema_version: u32,
    pub title: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<FlowNode>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edges: Vec<FlowEdge>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub branches: Vec<FlowBranchGroup>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub node_aliases: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<FlowScript>,
}

impl Default for JourneyGraph {
    fn default() -> Self {
        Self {
            schema_version: 1,
            title: "User Journey".into(),
            nodes: Vec::new(),
            edges: Vec::new(),
            branches: Vec::new(),
            node_aliases: BTreeMap::new(),
            script: None,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Fountain-for-UX: Typed FlowScript -> 1:1 JourneyGraph compiler + Phase 1 Pre-Pixel Flow Lint
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceStates {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub empty: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loading: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowPlace {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub job: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_primary_actions: Option<usize>,
    #[serde(default)]
    pub primary_actions: Vec<String>,
    #[serde(default)]
    pub states: PlaceStates,
    #[serde(default)]
    pub affordances: Vec<String>,
    #[serde(default)]
    pub exits: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowBeat {
    pub id: String,
    pub from_place: String,
    pub user_trigger: String,
    #[serde(default)]
    pub system_feedback: String,
    pub to_place: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo_path: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowScript {
    #[serde(default)]
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_place: Option<String>,
    #[serde(default)]
    pub places: Vec<FlowPlace>,
    #[serde(default)]
    pub flows: Vec<FlowBeat>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowLintFinding {
    pub code: String,
    pub severity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place_id: Option<String>,
    pub message: String,
    pub fix: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowLintReport {
    pub ok: bool,
    pub errors: usize,
    pub warnings: usize,
    pub findings: Vec<FlowLintFinding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scent_check: Option<serde_json::Value>,
}

impl FlowScript {
    /// Lossless 1:1 compilation of a typed Fountain-for-UX `FlowScript` into a `JourneyGraph`.
    pub fn compile_to_journey(&self) -> Result<JourneyGraph, String> {
        if self.places.is_empty() {
            return Err("FlowScript must define at least one place".into());
        }

        let mut place_ids: HashSet<&str> = HashSet::with_capacity(self.places.len());
        for p in &self.places {
            if p.id.trim().is_empty() {
                return Err("FlowPlace id cannot be empty".into());
            }
            if !place_ids.insert(p.id.as_str()) {
                return Err(format!("Duplicate FlowPlace id '{}'", p.id));
            }
        }

        if let Some(entry) = self.entry_place.as_deref().map(str::trim).filter(|s| !s.is_empty())
            && !place_ids.contains(entry)
        {
            return Err(format!("FlowScript entryPlace '{entry}' references unknown place"));
        }

        const COL_STEP: f64 = 320.0;
        const ROW_STEP: f64 = 240.0;
        const MAX_COLS: usize = 5;

        let mut nodes = Vec::with_capacity(self.places.len());
        let mut node_aliases = BTreeMap::new();
        for (i, place) in self.places.iter().enumerate() {
            let col = i % MAX_COLS;
            let row = i / MAX_COLS;
            let title = if place.name.trim().is_empty() {
                place.id.clone()
            } else {
                place.name.clone()
            };
            let subtitle = (!place.job.trim().is_empty()).then(|| place.job.clone());
            nodes.push(FlowNode {
                id: place.id.clone(),
                kind: FlowNodeKind::Frame,
                title,
                subtitle,
                frame_uid: None,
                route: None,
                x: 40.0 + (col as f64) * COL_STEP,
                y: 80.0 + (row as f64) * ROW_STEP,
                captures: CaptureSlots::default(),
            });
            node_aliases.insert(place.id.clone(), place.id.clone());
        }

        let mut edges = Vec::with_capacity(self.flows.len());
        let mut seen_edge_ids: HashSet<String> = HashSet::new();
        for (i, beat) in self.flows.iter().enumerate() {
            if !place_ids.contains(beat.from_place.as_str()) {
                return Err(format!(
                    "FlowBeat '{}' references unknown fromPlace '{}'",
                    beat.id, beat.from_place
                ));
            }
            if !place_ids.contains(beat.to_place.as_str()) {
                return Err(format!(
                    "FlowBeat '{}' references unknown toPlace '{}'",
                    beat.id, beat.to_place
                ));
            }
            let base_id = if beat.id.trim().is_empty() {
                format!("beat-{}", i + 1)
            } else {
                beat.id.clone()
            };
            let edge_id = if seen_edge_ids.insert(base_id.clone()) {
                base_id
            } else {
                let unique = format!("{base_id}-{}", i + 1);
                seen_edge_ids.insert(unique.clone());
                unique
            };
            edges.push(FlowEdge {
                id: edge_id.clone(),
                from: beat.from_place.clone(),
                to: beat.to_place.clone(),
                label: beat.user_trigger.clone(),
                kind: EdgeKind::Normal,
            });

            if let Some(undo_target) = beat
                .undo_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                && place_ids.contains(undo_target)
            {
                let mut undo_id = format!("{edge_id}-undo");
                if !seen_edge_ids.insert(undo_id.clone()) {
                    undo_id = format!("{edge_id}-undo-{}", i + 1);
                    seen_edge_ids.insert(undo_id.clone());
                }
                edges.push(FlowEdge {
                    id: undo_id,
                    from: beat.to_place.clone(),
                    to: undo_target.to_owned(),
                    label: format!("Undo: {}", beat.user_trigger),
                    kind: EdgeKind::Error,
                });
            }
        }

        let title = if self.title.trim().is_empty() {
            "User Journey".into()
        } else {
            self.title.clone()
        };

        let graph = JourneyGraph {
            schema_version: 1,
            title,
            nodes,
            edges,
            branches: Vec::new(),
            node_aliases,
            script: Some(self.clone()),
        };
        graph.validate()?;
        Ok(graph)
    }
}

fn non_empty_opt(s: &Option<String>) -> bool {
    s.as_deref().is_some_and(|v| !v.trim().is_empty())
}

fn is_weak_scent_label(raw: &str) -> bool {
    let norm = raw
        .trim()
        .trim_end_matches(|c: char| matches!(c, '!' | '.' | '?' | '>' | '→' | '…' | ' '))
        .trim_end_matches("->")
        .trim()
        .to_ascii_lowercase();
    matches!(
        norm.as_str(),
        "submit"
            | "click"
            | "click here"
            | "tap here"
            | "ok"
            | "okay"
            | "continue"
            | "next"
            | "learn more"
            | "read more"
            | "more"
            | "go"
            | "done"
            | "yes"
            | "no"
            | "confirm"
            | "proceed"
            | "start"
    )
}

fn finalize_lint_report(findings: Vec<FlowLintFinding>) -> FlowLintReport {
    let errors = findings.iter().filter(|f| f.severity == "error").count();
    let warnings = findings.iter().filter(|f| f.severity == "warn").count();
    FlowLintReport {
        ok: errors == 0,
        errors,
        warnings,
        findings,
        scent_check: None,
    }
}

/// Phase 1 Pre-Pixel Flow Lint for a typed `FlowScript`.
/// Deterministic, zero-pixel structural & information-scent checks.
pub fn lint_flow_script(script: &FlowScript) -> FlowLintReport {
    let mut findings = Vec::new();
    if script.places.is_empty() {
        return finalize_lint_report(findings);
    }

    let place_ids: HashSet<&str> = script.places.iter().map(|p| p.id.as_str()).collect();

    // Build directed adjacency for reachability (flows + undo_path + exits targeting places).
    let mut adj: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut outgoing_flow_places: HashSet<&str> = HashSet::new();
    let mut places_with_undo: HashSet<&str> = HashSet::new();

    for beat in &script.flows {
        outgoing_flow_places.insert(beat.from_place.as_str());
        if place_ids.contains(beat.from_place.as_str()) && place_ids.contains(beat.to_place.as_str()) {
            adj.entry(beat.from_place.as_str())
                .or_default()
                .push(beat.to_place.as_str());
        }
        if let Some(undo) = beat
            .undo_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            places_with_undo.insert(beat.to_place.as_str());
            if place_ids.contains(beat.to_place.as_str()) && place_ids.contains(undo) {
                adj.entry(beat.to_place.as_str()).or_default().push(undo);
            }
        }
    }

    for place in &script.places {
        for exit in &place.exits {
            let ex = exit.trim();
            if place_ids.contains(ex) {
                adj.entry(place.id.as_str()).or_default().push(ex);
            }
        }
    }

    // BFS reachability from entry_place (or places[0]).
    let entry_id = script
        .entry_place
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(script.places[0].id.as_str());
    let mut visited: HashSet<&str> = HashSet::new();
    let mut queue: VecDeque<&str> = VecDeque::new();
    if place_ids.contains(entry_id) {
        visited.insert(entry_id);
        queue.push_back(entry_id);
        while let Some(curr) = queue.pop_front() {
            if let Some(nexts) = adj.get(curr) {
                for &nxt in nexts {
                    if visited.insert(nxt) {
                        queue.push_back(nxt);
                    }
                }
            }
        }
    }

    for place in &script.places {
        // 1. flow_missing_state: empty, loading, error must be declared with non-empty strings.
        let mut missing = Vec::new();
        if !non_empty_opt(&place.states.empty) {
            missing.push("empty");
        }
        if !non_empty_opt(&place.states.loading) {
            missing.push("loading");
        }
        if !non_empty_opt(&place.states.error) {
            missing.push("error");
        }
        if !missing.is_empty() {
            findings.push(FlowLintFinding {
                code: "flow_missing_state".into(),
                severity: "warn".into(),
                place_id: Some(place.id.clone()),
                message: format!(
                    "Place '{}' is missing required state declarations: {}",
                    place.id,
                    missing.join(", ")
                ),
                fix: format!(
                    "Declare non-empty {} descriptions under places[{}].states",
                    missing.join(", "),
                    place.id
                ),
            });
        }

        // 2. flow_orphan_place: unreachable from entry_place via flows/exits.
        if !visited.contains(place.id.as_str()) {
            findings.push(FlowLintFinding {
                code: "flow_orphan_place".into(),
                severity: "error".into(),
                place_id: Some(place.id.clone()),
                message: format!(
                    "Place '{}' is not reachable from entry place '{}'",
                    place.id, entry_id
                ),
                fix: format!(
                    "Add a flow beat or exit leading to '{}' from a reachable place, or remove the orphan place",
                    place.id
                ),
            });
        }

        // 3. flow_dead_end: no outgoing flows, no exits, and no undo_path.
        let has_outgoing_flow = outgoing_flow_places.contains(place.id.as_str());
        let has_exit = place.exits.iter().any(|e| !e.trim().is_empty());
        let has_undo = places_with_undo.contains(place.id.as_str());
        if !has_outgoing_flow && !has_exit && !has_undo {
            findings.push(FlowLintFinding {
                code: "flow_dead_end".into(),
                severity: "error".into(),
                place_id: Some(place.id.clone()),
                message: format!(
                    "Place '{}' is a dead end with no outgoing flows, exits, or undoPath",
                    place.id
                ),
                fix: format!(
                    "Add an outgoing flow beat, an exit (e.g. 'back', 'close', 'done', 'undo', or target placeId), or an undoPath for '{}'",
                    place.id
                ),
            });
        }

        // 4. flow_primary_action_overload: progressive disclosure cap (default 3).
        let max_actions = place.max_primary_actions.unwrap_or(3);
        if place.primary_actions.len() > max_actions {
            findings.push(FlowLintFinding {
                code: "flow_primary_action_overload".into(),
                severity: "warn".into(),
                place_id: Some(place.id.clone()),
                message: format!(
                    "Place '{}' has {} primary actions (limit: {max_actions})",
                    place.id,
                    place.primary_actions.len()
                ),
                fix: format!(
                    "Demote secondary actions into progressive disclosure or raise maxPrimaryActions only with justification (currently {}/{max_actions})",
                    place.primary_actions.len()
                ),
            });
        }

        // 5. flow_weak_scent_cta: vague/generic primary action or affordance labels.
        let mut seen_weak: HashSet<String> = HashSet::new();
        for label in place.primary_actions.iter().chain(place.affordances.iter()) {
            if is_weak_scent_label(label) {
                let key = label.trim().to_ascii_lowercase();
                if seen_weak.insert(key) {
                    findings.push(FlowLintFinding {
                        code: "flow_weak_scent_cta".into(),
                        severity: "warn".into(),
                        place_id: Some(place.id.clone()),
                        message: format!(
                            "Place '{}' uses vague CTA/affordance label '{}'",
                            place.id,
                            label.trim()
                        ),
                        fix: format!(
                            "Replace '{}' with a verb + specific object/outcome label (e.g. 'Save draft', 'Send invite')",
                            label.trim()
                        ),
                    });
                }
            }
        }
    }

    finalize_lint_report(findings)
}

/// Phase 1 Pre-Pixel Flow Lint for a `JourneyGraph`.
/// If the graph retains its source `FlowScript`, runs full `lint_flow_script`; otherwise
/// runs structural reachability, dead-end, and weak-scent edge checks directly on the graph.
pub fn lint_journey_graph(graph: &JourneyGraph) -> FlowLintReport {
    if let Some(ref script) = graph.script {
        return lint_flow_script(script);
    }

    let mut findings = Vec::new();
    let place_nodes: Vec<&FlowNode> = graph
        .nodes
        .iter()
        .filter(|n| n.kind != FlowNodeKind::Note)
        .collect();
    if place_nodes.is_empty() {
        return finalize_lint_report(findings);
    }

    let place_ids: HashSet<&str> = place_nodes.iter().map(|n| n.id.as_str()).collect();
    let mut adj: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut outgoing_count: HashMap<&str, usize> = HashMap::new();
    for e in &graph.edges {
        if place_ids.contains(e.from.as_str()) {
            *outgoing_count.entry(e.from.as_str()).or_insert(0) += 1;
            if place_ids.contains(e.to.as_str()) {
                adj.entry(e.from.as_str()).or_default().push(e.to.as_str());
            }
        }
    }

    let entry_id = place_nodes[0].id.as_str();
    let mut visited: HashSet<&str> = HashSet::new();
    let mut queue: VecDeque<&str> = VecDeque::new();
    visited.insert(entry_id);
    queue.push_back(entry_id);
    while let Some(curr) = queue.pop_front() {
        if let Some(nexts) = adj.get(curr) {
            for &nxt in nexts {
                if visited.insert(nxt) {
                    queue.push_back(nxt);
                }
            }
        }
    }

    for node in &place_nodes {
        if !visited.contains(node.id.as_str()) {
            findings.push(FlowLintFinding {
                code: "flow_orphan_place".into(),
                severity: "error".into(),
                place_id: Some(node.id.clone()),
                message: format!(
                    "Node '{}' is not reachable from entry node '{}'",
                    node.id, entry_id
                ),
                fix: format!("Connect '{}' with an incoming edge from a reachable node", node.id),
            });
        }
        let out_deg = outgoing_count.get(node.id.as_str()).copied().unwrap_or(0);
        if out_deg == 0 {
            let lower = node.title.to_ascii_lowercase();
            let looks_terminal = ["done", "complete", "success", "confirm", "finish", "thank"]
                .iter()
                .any(|kw| lower.contains(kw));
            if node.kind == FlowNodeKind::Decision || !looks_terminal {
                findings.push(FlowLintFinding {
                    code: "flow_dead_end".into(),
                    severity: "error".into(),
                    place_id: Some(node.id.clone()),
                    message: format!("Node '{}' has no outgoing transitions", node.id),
                    fix: format!("Add an outgoing edge from '{}' or mark it as a terminal completion step", node.id),
                });
            }
        }
    }

    for edge in &graph.edges {
        if !edge.label.trim().is_empty() && is_weak_scent_label(&edge.label) {
            findings.push(FlowLintFinding {
                code: "flow_weak_scent_cta".into(),
                severity: "warn".into(),
                place_id: Some(edge.from.clone()),
                message: format!(
                    "Edge '{}' from '{}' uses vague trigger label '{}'",
                    edge.id,
                    edge.from,
                    edge.label.trim()
                ),
                fix: format!(
                    "Replace '{}' with a verb + specific object/outcome label",
                    edge.label.trim()
                ),
            });
        }
    }

    finalize_lint_report(findings)
}

impl JourneyGraph {
    pub fn validate(&self) -> Result<(), String> {
        let mut ids = std::collections::HashSet::new();
        for n in &self.nodes {
            if n.id.trim().is_empty() {
                return Err("Flow node id cannot be empty".into());
            }
            if !ids.insert(n.id.as_str()) {
                return Err(format!("Duplicate flow node id '{}'", n.id));
            }
        }
        for e in &self.edges {
            if !ids.contains(e.from.as_str()) || !ids.contains(e.to.as_str()) {
                return Err(format!(
                    "Flow edge '{}' references missing node ({} -> {})",
                    e.id, e.from, e.to
                ));
            }
        }
        for (alias, target) in &self.node_aliases {
            if !ids.contains(target.as_str()) {
                return Err(format!(
                    "nodeAlias '{alias}' references missing node '{target}'"
                ));
            }
        }
        Ok(())
    }
}

pub(crate) fn flow_path(root: &Path) -> PathBuf {
    root.join(FLOW_FILE)
}

pub(crate) fn load_flow(root: &Path) -> Result<JourneyGraph, String> {
    let p = flow_path(root);
    if !p.is_file() {
        return Ok(JourneyGraph::default());
    }
    let raw = crate::encoding::read_limited(&p, crate::encoding::MAX_SIDE_FILE_BYTES)
        .map_err(|e| format!("Failed reading flow.json: {e}"))?;
    let flow: JourneyGraph =
        serde_json::from_slice(&raw).map_err(|e| format!("Invalid flow.json: {e}"))?;
    flow.validate()?;
    Ok(flow)
}

/// Saves `mine`, which started from `base`, without losing what others saved in between. Returns
/// the flow it wrote, and whether an item both sides changed left a copy of the other version.
pub(crate) fn save_over(root: &Path, base: &JourneyGraph, mine: &JourneyGraph) -> Result<(JourneyGraph, bool), String> {
    let lock = SaveLock::acquire(
        &root.join(".atomic-history"),
        "Flow not saved. Another Atomic window or agent is saving this project. Your next change tries again.",
    )?;
    let path = flow_path(root);
    let (next, clash, folder) = match load_flow(root) {
        Ok(theirs) if path.is_file() && theirs != *base => {
            let (next, clash) = merge(base, mine, &theirs);
            (next, clash, "conflicts")
        }
        Ok(_) => (mine.clone(), false, ""),
        Err(_) => (mine.clone(), false, "damaged"),
    };
    if clash || folder == "damaged" {
        fs::read(&path)
            .and_then(|bytes| crate::reconcile::keep_copy(root, folder, "flow.json", &bytes))
            .map_err(|e| format!("Flow not saved. Could not keep a copy of the flow.json it replaces: {e}"))?;
    }
    save_flow_locked(root, &next, &lock)?;
    Ok((next, clash))
}

/// `theirs` and `mine` both started from `base`. Mine stays where both changed the same item; true
/// when something in `theirs` had to give way.
pub(crate) fn merge(base: &JourneyGraph, mine: &JourneyGraph, theirs: &JourneyGraph) -> (JourneyGraph, bool) {
    use crate::reconcile::{choose, merge_items};
    let mut clash = false;
    let (nodes, a) = merge_items(&base.nodes, &mine.nodes, &theirs.nodes, |n| &n.id);
    let (edges, b) = merge_items(&base.edges, &mine.edges, &theirs.edges, |e| &e.id);
    let (branches, c) = merge_items(&base.branches, &mine.branches, &theirs.branches, |b| &b.id);
    let aliases = |g: &JourneyGraph| g.node_aliases.clone().into_iter().collect::<Vec<_>>();
    let (aliases, d) = merge_items(&aliases(base), &aliases(mine), &aliases(theirs), |a| &a.0);
    let mut out = JourneyGraph {
        schema_version: mine.schema_version.max(theirs.schema_version),
        title: choose(&base.title, &mine.title, &theirs.title)
            .unwrap_or_else(|| {
                clash = true;
                &mine.title
            })
            .clone(),
        nodes,
        edges,
        branches,
        node_aliases: aliases.into_iter().collect(),
        script: choose(&base.script, &mine.script, &theirs.script)
            .unwrap_or_else(|| {
                clash = true;
                &mine.script
            })
            .clone(),
    };
    // A link or alias I made keeps its steps, even when the other side removed one.
    let ends: Vec<String> = out
        .edges
        .iter()
        .filter(|e| mine.edges.contains(e))
        .flat_map(|e| [e.from.clone(), e.to.clone()])
        .chain(out.node_aliases.iter().filter(|(k, v)| mine.node_aliases.get(*k) == Some(v)).map(|(_, v)| v.clone()))
        .collect();
    for id in ends {
        if !out.nodes.iter().any(|n| n.id == id)
            && let Some(node) = mine.nodes.iter().find(|n| n.id == id)
        {
            out.nodes.push(node.clone());
            clash = true;
        }
    }
    // Theirs to a step I removed can't stay.
    let ids: HashSet<&str> = out.nodes.iter().map(|n| n.id.as_str()).collect();
    let all = out.edges.len() + out.node_aliases.len();
    out.edges.retain(|e| ids.contains(e.from.as_str()) && ids.contains(e.to.as_str()));
    out.node_aliases.retain(|_, id| ids.contains(id.as_str()));
    clash |= a || b || c || d || out.edges.len() + out.node_aliases.len() < all;
    (out, clash)
}

#[cfg(test)]
pub(crate) fn save_flow(root: &Path, flow: &JourneyGraph) -> Result<PathBuf, String> {
    let lock = SaveLock::acquire(
        &root.join(".atomic-history"),
        "Another Atomic process is saving flow.json. Retry shortly.",
    )?;
    save_flow_locked(root, flow, &lock)
}

/// For callers that took the lock before they read the flow.
pub(crate) fn save_flow_locked(root: &Path, flow: &JourneyGraph, _lock: &SaveLock) -> Result<PathBuf, String> {
    flow.validate()?;
    let p = flow_path(root);
    let bytes = serde_json::to_vec_pretty(flow).map_err(|e| e.to_string())?;
    atomic_write(&p, &bytes).map_err(|e| format!("Failed writing flow.json: {e}"))?;
    Ok(p)
}

/// Copies a built capture (WebP/PNG/JPG) into gitignored `.atomic-captures/` and links it on `node_id`.
pub(crate) fn attach_capture(
    root: &Path,
    flow: &mut JourneyGraph,
    node_id: &str,
    mode: &str,
    src_path: &Path,
) -> Result<String, String> {
    if crate::encoding::is_unc_or_device_path(src_path) {
        return Err(format!("Capture path rejected: {}", src_path.display()));
    }
    let src_meta = fs::symlink_metadata(src_path)
        .map_err(|_| format!("Capture file not found: {}", src_path.display()))?;
    if src_meta.file_type().is_symlink() || !src_meta.is_file() {
        return Err(format!("Capture must be a regular non-symlink file: {}", src_path.display()));
    }
    let ext = src_path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .filter(|e| matches!(e.as_str(), "webp" | "png" | "jpg" | "jpeg" | "gif"))
        .ok_or_else(|| "Capture must be .webp, .png, .jpg, or .gif".to_string())?;
    let node = flow
        .nodes
        .iter_mut()
        .find(|n| n.id == node_id)
        .ok_or_else(|| format!("Flow node not found: '{node_id}'"))?;

    let cap_dir = crate::encoding::ensure_non_symlink_dir(root, Path::new(CAPTURES_DIR))?;
    let gi = cap_dir.join(".gitignore");
    if fs::symlink_metadata(&gi).is_err() {
        let _ = fs::write(&gi, "*\n!.gitignore\n");
    }

    let safe_id: String = node_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    let norm_mode = match mode.trim().to_ascii_lowercase().as_str() {
        "light" | "base" => "light",
        "dark" | "night" => "dark",
        other => return Err(format!("Unsupported capture mode '{other}' (use 'light' or 'dark')")),
    };
    let rel = format!("{CAPTURES_DIR}/{safe_id}-{norm_mode}.{ext}");
    let dest = root.join(&rel);
    crate::encoding::reject_symlink_chain(root, &dest)?;
    let bytes = crate::encoding::read_file_bounded(src_path, MAX_CAPTURE_BYTES)
        .map_err(|e| format!("Read capture failed: {e}"))?;
    match image::guess_format(&bytes) {
        Ok(
            image::ImageFormat::Png
            | image::ImageFormat::Jpeg
            | image::ImageFormat::WebP
            | image::ImageFormat::Gif,
        ) => {}
        _ => return Err("Capture file is not a valid PNG, JPEG, WebP, or GIF image".into()),
    }
    atomic_write(&dest, &bytes).map_err(|e| format!("Write capture failed: {e}"))?;
    if norm_mode == "light" {
        node.captures.light = Some(rel.clone());
    } else {
        node.captures.dark = Some(rel.clone());
    }
    Ok(rel)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FlowInspectReport {
    pub title: String,
    pub node_count: usize,
    pub edge_count: usize,
    pub branch_count: usize,
    pub aliases: BTreeMap<String, String>,
    pub linked_frames: usize,
    pub missing_frame_links: Vec<String>,
    pub light_captures: usize,
    pub dark_captures: usize,
    pub flow: JourneyGraph,
}

pub(crate) fn inspect_flow(root: &Path, scene: &Scene) -> Result<FlowInspectReport, String> {
    let flow = load_flow(root)?;
    Ok(inspect_flow_graph(flow, scene))
}

pub(crate) fn inspect_flow_graph(flow: JourneyGraph, scene: &Scene) -> FlowInspectReport {
    let uid_to_id: HashMap<&str, crate::scene::Id> = scene
        .nodes
        .iter()
        .filter_map(|(id, n)| n.uid.as_deref().map(|u| (u, id)))
        .collect();
    let mut linked_frames = 0usize;
    let mut missing_frame_links = Vec::new();
    let mut light_captures = 0usize;
    let mut dark_captures = 0usize;
    for n in &flow.nodes {
        if let Some(uid) = n.frame_uid.as_deref() {
            if uid_to_id.contains_key(uid) {
                linked_frames += 1;
            } else {
                missing_frame_links.push(format!("{}:{}", n.id, uid));
            }
        }
        if n.captures.light.is_some() {
            light_captures += 1;
        }
        if n.captures.dark.is_some() {
            dark_captures += 1;
        }
    }
    FlowInspectReport {
        title: flow.title.clone(),
        node_count: flow.nodes.len(),
        edge_count: flow.edges.len(),
        branch_count: flow.branches.len(),
        aliases: flow.node_aliases.clone(),
        linked_frames,
        missing_frame_links,
        light_captures,
        dark_captures,
        flow,
    }
}

pub(crate) const MAX_CAPTURE_BYTES: u64 = 16 * 1024 * 1024;

fn data_uri(root: &Path, rel: &str) -> Option<String> {
    use std::io::Read as _;
    let rel_path = Path::new(rel);
    if rel.trim().is_empty()
        || rel_path.is_absolute()
        || crate::encoding::is_unc_or_device_path(rel_path)
    {
        return None;
    }
    let safe_path = crate::encoding::confine_existing_file(root, rel_path).ok()?;
    let meta = fs::symlink_metadata(&safe_path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_CAPTURE_BYTES {
        return None;
    }
    let file = fs::File::open(&safe_path).ok()?;
    let mut bytes = Vec::with_capacity((meta.len() as usize).min(MAX_CAPTURE_BYTES as usize));
    file.take(MAX_CAPTURE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_CAPTURE_BYTES {
        return None;
    }
    let mime = match image::guess_format(&bytes).ok()? {
        image::ImageFormat::Png => "image/png",
        image::ImageFormat::Jpeg => "image/jpeg",
        image::ImageFormat::WebP => "image/webp",
        image::ImageFormat::Gif => "image/gif",
        _ => return None,
    };
    Some(format!(
        "data:{mime};base64,{}",
        crate::encoding::base64_encode(&bytes)
    ))
}

/// Renders and writes a zero-dependency standalone `journey.html` interactive flow viewer
/// with pan/zoom, collapsible branches, light/dark capture toggle, and Design-vs-Built inspection.
pub(crate) fn write_journey_html(
    root: &Path,
    scene: &Scene,
    pack: &StylePack,
    out_path: &Path,
) -> Result<(PathBuf, usize), String> {
    let flow = load_flow(root)?;
    let uid_to_id: HashMap<&str, crate::scene::Id> = scene
        .nodes
        .iter()
        .filter_map(|(id, n)| n.uid.as_deref().map(|u| (u, id)))
        .collect();
    let mut design_svgs: HashMap<String, String> = HashMap::new();
    let mut capture_uris: HashMap<String, serde_json::Value> = HashMap::new();

    for n in &flow.nodes {
        if let Some(uid) = n.frame_uid.as_deref()
            && let Some(&fid) = uid_to_id.get(uid)
        {
            let b = scene.nodes[fid].bounds();
            design_svgs.insert(n.id.clone(), scene.svg_scope(&[fid], &pack.palette, b));
        }
        let light = n.captures.light.as_deref().and_then(|r| data_uri(root, r));
        let dark = n.captures.dark.as_deref().and_then(|r| data_uri(root, r));
        if light.is_some() || dark.is_some() {
            capture_uris.insert(n.id.clone(), json!({ "light": light, "dark": dark }));
        }
    }

    let model = crate::encoding::escape_script_json(
        &serde_json::to_string(&json!({
            "schemaVersion": 1,
            "flow": flow,
            "designSvgs": design_svgs,
            "captures": capture_uris,
        }))
        .unwrap_or_else(|_| "{}".into()),
    );

    let mut html = String::with_capacity(model.len() + 8192);
    let _ = write!(
        html,
        r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title} · Atomic Journey</title>
<style>
:root {{ --bg:#0f1318; --surface:#171d24; --ink:#f3f5f8; --muted:#8e9aa7; --accent:#5ea2ff; --err:#f06449; --border:#2b3540; }}
body.light {{ --bg:#f5f2eb; --surface:#ffffff; --ink:#1d1a16; --muted:#665e54; --accent:#b4441f; --err:#b42318; --border:#d8d0c4; }}
* {{ box-sizing:border-box; }}
html, body {{ margin:0; height:100%; overflow:hidden; background:var(--bg); color:var(--ink); font-family:-apple-system,BlinkMacSystemFont,"Inter",sans-serif; }}
.bar {{ display:flex; align-items:center; justify-content:space-between; gap:10px; padding:10px 16px; background:var(--surface); border-bottom:1px solid var(--border); font-size:13px; }}
.bar-group {{ display:flex; align-items:center; gap:8px; flex-wrap:wrap; }}
button {{ border:1px solid var(--border); background:var(--bg); color:var(--ink); border-radius:6px; padding:5px 10px; font-size:12px; cursor:pointer; font-weight:600; }}
button.on {{ background:var(--accent); color:#fff; border-color:var(--accent); }}
#viewport {{ position:relative; width:100vw; height:calc(100vh - 49px); overflow:hidden; cursor:grab; }}
#viewport:active {{ cursor:grabbing; }}
#world {{ position:absolute; left:0; top:0; transform-origin:0 0; }}
svg.edges {{ position:absolute; left:0; top:0; overflow:visible; pointer-events:none; }}
.node {{ position:absolute; width:240px; background:var(--surface); border:1.5px solid var(--border); border-radius:10px; padding:10px 12px; cursor:pointer; box-shadow:0 6px 20px rgba(0,0,0,0.22); }}
.node:hover {{ border-color:var(--accent); }}
.node.decision {{ border-style:dashed; border-color:var(--accent); }}
.node.note {{ background:transparent; border-style:dotted; box-shadow:none; }}
.kind {{ font-size:10px; text-transform:uppercase; letter-spacing:0.08em; color:var(--muted); font-family:ui-monospace,monospace; }}
.ntitle {{ font-size:13px; font-weight:650; margin:4px 0 2px; }}
.nsub {{ font-size:11.5px; color:var(--muted); }}
.thumb {{ margin-top:8px; width:100%; max-height:110px; object-fit:cover; border-radius:6px; border:1px solid var(--border); display:block; }}
#modal {{ position:fixed; inset:28px; background:var(--surface); border:1px solid var(--border); border-radius:12px; padding:18px; display:none; flex-direction:column; gap:12px; z-index:40; box-shadow:0 24px 64px rgba(0,0,0,0.45); }}
#modal.open {{ display:flex; }}
.compare {{ display:grid; grid-template-columns:1fr 1fr; gap:14px; flex:1; min-height:0; }}
.pane {{ border:1px solid var(--border); border-radius:8px; padding:10px; overflow:auto; background:var(--bg); display:flex; flex-direction:column; gap:8px; }}
.pane img, .pane svg {{ max-width:100%; height:auto; border-radius:6px; }}
@media (prefers-reduced-motion:reduce) {{ * {{ transition:none !important; }} }}
</style>
</head>
<body>
<header class="bar">
  <div class="bar-group">
    <strong id="jtitle"></strong>
    <span id="jmeta" style="color:var(--muted);font-size:12px"></span>
  </div>
  <div class="bar-group" id="branchBar"></div>
  <div class="bar-group">
    <button id="themeBtn" type="button">Theme: Dark</button>
    <button id="resetBtn" type="button">Reset view</button>
  </div>
</header>
<main id="viewport"><div id="world"><svg id="edges" class="edges" width="4000" height="3000"></svg><div id="nodes"></div></div></main>
<section id="modal" role="dialog" aria-label="Design vs Built Comparison">
  <div style="display:flex;justify-content:space-between;align-items:center">
    <strong id="mTitle"></strong>
    <button id="mClose" type="button">Close (Esc)</button>
  </div>
  <div class="compare">
    <div class="pane"><div class="kind">Designed Frame (Atomic)</div><div id="mDesign"></div></div>
    <div class="pane"><div class="kind">Built Capture (<span id="mMode"></span>)</div><div id="mBuilt"></div></div>
  </div>
</section>
<script id="atomic-journey" type="application/json">{model}</script>
<script>
(() => {{
  const D = JSON.parse(document.getElementById('atomic-journey').textContent);
  const F = D.flow;
  let mode = 'dark';
  let pan = {{ x: 60, y: 60, z: 1 }};
  let collapsed = new Set((F.branches || []).filter(b => b.collapsed).map(b => b.id));
  const world = document.getElementById('world');
  const nodesEl = document.getElementById('nodes');
  const edgesEl = document.getElementById('edges');
  const branchBar = document.getElementById('branchBar');
  const modal = document.getElementById('modal');

  function esc(v) {{ return String(v ?? '').replace(/[&<>"']/g, c => ({{'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}}[c])); }}
  function hiddenIds() {{
    const h = new Set();
    for (const b of (F.branches || [])) if (collapsed.has(b.id)) for (const id of b.nodeIds) h.add(id);
    return h;
  }}
  function applyTransform() {{ world.style.transform = `translate(${{pan.x}}px, ${{pan.y}}px) scale(${{pan.z}})`; }}

  function openNode(n) {{
    document.getElementById('mTitle').textContent = n.title + (n.route ? ' · ' + n.route : '');
    document.getElementById('mMode').textContent = mode;
    document.getElementById('mDesign').innerHTML = D.designSvgs[n.id] || '<p class="nsub">No linked Atomic frame</p>';
    const cap = (D.captures[n.id] && (D.captures[n.id][mode] || D.captures[n.id].light || D.captures[n.id].dark)) || null;
    document.getElementById('mBuilt').innerHTML = cap ? '<img src="' + cap + '" alt="' + esc(n.title) + '">' : '<p class="nsub">No built capture attached yet</p>';
    modal.classList.add('open');
  }}

  function render() {{
    document.getElementById('jtitle').textContent = F.title;
    document.getElementById('jmeta').textContent = `${{F.nodes.length}} nodes · ${{F.edges.length}} edges`;
    branchBar.innerHTML = '';
    for (const b of (F.branches || [])) {{
      const btn = document.createElement('button');
      btn.type = 'button';
      const isCol = collapsed.has(b.id);
      btn.className = isCol ? '' : 'on';
      btn.textContent = (isCol ? '+ ' : '− ') + b.label;
      btn.onclick = () => {{ if (collapsed.has(b.id)) collapsed.delete(b.id); else collapsed.add(b.id); render(); }};
      branchBar.appendChild(btn);
    }}
    const hidden = hiddenIds();
    const byId = new Map(F.nodes.map(n => [n.id, n]));
    nodesEl.innerHTML = '';
    for (const n of F.nodes) {{
      if (hidden.has(n.id)) continue;
      const div = document.createElement('div');
      div.className = 'node ' + n.kind;
      div.style.left = n.x + 'px';
      div.style.top = n.y + 'px';
      const cap = (D.captures[n.id] && (D.captures[n.id][mode] || D.captures[n.id].light || D.captures[n.id].dark)) || null;
      div.innerHTML = '<div class="kind">' + esc(n.kind) + (n.route ? ' · ' + esc(n.route) : '') + '</div>'
        + '<div class="ntitle">' + esc(n.title) + '</div>'
        + (n.subtitle ? '<div class="nsub">' + esc(n.subtitle) + '</div>' : '')
        + (cap ? '<img class="thumb" src="' + cap + '" alt="">' : '');
      div.onclick = () => openNode(n);
      nodesEl.appendChild(div);
    }}
    let svg = '';
    for (const e of F.edges) {{
      if (hidden.has(e.from) || hidden.has(e.to)) continue;
      const a = byId.get(e.from), b = byId.get(e.to);
      if (!a || !b) continue;
      const x1 = a.x + 240, y1 = a.y + 42, x2 = b.x, y2 = b.y + 42;
      const mx = (x1 + x2) / 2;
      const stroke = e.kind === 'error' ? 'var(--err)' : 'var(--accent)';
      const dash = e.kind === 'error' ? ' stroke-dasharray="6 4"' : '';
      svg += `<path d="M${{x1}} ${{y1}} C${{mx}} ${{y1}}, ${{mx}} ${{y2}}, ${{x2}} ${{y2}}" fill="none" stroke="${{stroke}}" stroke-width="2"${{dash}}/>`;
      if (e.label) svg += `<text x="${{mx}}" y="${{(y1+y2)/2 - 6}}" fill="var(--muted)" font-size="11" text-anchor="middle">${{esc(e.label)}}</text>`;
    }}
    edgesEl.innerHTML = svg;
    applyTransform();
  }}

  const vp = document.getElementById('viewport');
  let drag = null;
  vp.onpointerdown = (e) => {{ if (e.target.closest('.node')) return; drag = {{ x: e.clientX - pan.x, y: e.clientY - pan.y }}; }};
  window.onpointermove = (e) => {{ if (!drag) return; pan.x = e.clientX - drag.x; pan.y = e.clientY - drag.y; applyTransform(); }};
  window.onpointerup = () => {{ drag = null; }};
  vp.onwheel = (e) => {{ e.preventDefault(); const f = e.deltaY < 0 ? 1.1 : 0.9; pan.z = Math.max(0.35, Math.min(2.4, pan.z * f)); applyTransform(); }};
  document.getElementById('themeBtn').onclick = () => {{
    mode = mode === 'dark' ? 'light' : 'dark';
    document.body.classList.toggle('light', mode === 'light');
    document.getElementById('themeBtn').textContent = 'Theme: ' + (mode === 'dark' ? 'Dark' : 'Light');
    render();
  }};
  document.getElementById('resetBtn').onclick = () => {{ pan = {{ x: 60, y: 60, z: 1 }}; applyTransform(); }};
  document.getElementById('mClose').onclick = () => modal.classList.remove('open');
  window.addEventListener('keydown', (e) => {{ if (e.key === 'Escape') modal.classList.remove('open'); }});
  render();
  if (location.hash.length > 1) {{
    const key = decodeURIComponent(location.hash.slice(1));
    const nid = (F.nodeAliases && F.nodeAliases[key]) || key;
    const hit = F.nodes.find(n => n.id === nid);
    if (hit) openNode(hit);
  }}
}})();
</script>
</body>
</html>
"##,
        title = crate::encoding::escape_html(&flow.title),
        model = model,
    );

    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Create export dir failed: {e}"))?;
    }
    atomic_write(out_path, html.as_bytes()).map_err(|e| format!("Write journey.html failed: {e}"))?;
    Ok((out_path.to_path_buf(), html.len()))
}

/// Promotes unlinked `FlowNodeKind::Frame` journey steps into real Canvas frames (1440×900)
/// laid out horizontally to the right of existing canvas content, linking each `flow_node.frame_uid`
/// so Design & Prototype mode immediately share the same user journey.
pub(crate) fn promote_flow_to_canvas(
    scene: &mut Scene,
    flow: &mut JourneyGraph,
) -> Result<Vec<crate::scene::Id>, String> {
    let mut next_x = scene
        .nodes
        .values()
        .filter(|n| n.is_frame() && n.parent.is_none())
        .map(|n| n.bounds().x1)
        .fold(0.0_f64, f64::max);
    if next_x > 0.0 {
        next_x += 120.0;
    }
    let mut created = Vec::new();
    for node in &mut flow.nodes {
        if node.kind != FlowNodeKind::Frame {
            continue;
        }
        let already_linked = node
            .frame_uid
            .as_deref()
            .and_then(|uid| scene.find_by_uid(uid))
            .is_some();
        if already_linked {
            continue;
        }
        let mut frame = crate::scene::Node::new("Frame", next_x, 0.0);
        frame.d = "M0 0H1440V900H0Z".into();
        frame.frame_title = Some(node.title.clone());
        let uid = frame.ensure_uid().to_owned();
        let id = scene.add(frame);
        node.frame_uid = Some(uid);
        created.push(id);
        next_x += 1440.0 + 120.0;
    }
    if !created.is_empty() {
        scene.validate()?;
    }
    Ok(created)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn complete_states() -> PlaceStates {
        PlaceStates {
            default: Some("Populated view".into()),
            empty: Some("No items yet — create first item".into()),
            loading: Some("Skeleton cards while fetching".into()),
            error: Some("Inline retry banner on network error".into()),
            edge: Some("Long names truncate cleanly".into()),
        }
    }

    fn clean_script() -> FlowScript {
        FlowScript {
            title: "Invoice Checkout".into(),
            entry_place: Some("cart".into()),
            places: vec![
                FlowPlace {
                    id: "cart".into(),
                    name: "Review Cart".into(),
                    job: "Confirm line items and totals before paying".into(),
                    max_primary_actions: Some(3),
                    primary_actions: vec!["Review payment details".into(), "Save cart draft".into()],
                    states: complete_states(),
                    affordances: vec!["Edit item quantities".into()],
                    exits: vec!["back".into()],
                },
                FlowPlace {
                    id: "payment".into(),
                    name: "Payment Method".into(),
                    job: "Choose saved card or enter billing details".into(),
                    max_primary_actions: None,
                    primary_actions: vec!["Pay $49.00 now".into()],
                    states: complete_states(),
                    affordances: vec!["Switch billing card".into()],
                    exits: vec!["cart".into()],
                },
                FlowPlace {
                    id: "receipt".into(),
                    name: "Payment Receipt".into(),
                    job: "Confirm charge and download PDF invoice".into(),
                    max_primary_actions: Some(2),
                    primary_actions: vec!["Download PDF receipt".into()],
                    states: complete_states(),
                    affordances: vec!["Email receipt copy".into()],
                    exits: vec!["done".into()],
                },
            ],
            flows: vec![
                FlowBeat {
                    id: "b-cart-pay".into(),
                    from_place: "cart".into(),
                    user_trigger: "Review payment details".into(),
                    system_feedback: "Locks cart totals and opens payment form".into(),
                    to_place: "payment".into(),
                    undo_path: Some("cart".into()),
                },
                FlowBeat {
                    id: "b-pay-receipt".into(),
                    from_place: "payment".into(),
                    user_trigger: "Pay $49.00 now".into(),
                    system_feedback: "Charges card and shows confirmation".into(),
                    to_place: "receipt".into(),
                    undo_path: None,
                },
            ],
        }
    }

    #[test]
    fn flows_merge_by_item_and_mine_wins() {
        let node = |id: &str, title: &str| FlowNode {
            id: id.into(), kind: FlowNodeKind::Note, title: title.into(), subtitle: None,
            frame_uid: None, route: None, x: 0., y: 0., captures: CaptureSlots::default(),
        };
        let edge = |id: &str, from: &str, to: &str| FlowEdge {
            id: id.into(), from: from.into(), to: to.into(), label: String::new(), kind: EdgeKind::Normal,
        };
        let mut base = JourneyGraph::default();
        base.nodes = vec![node("a", "a"), node("b", "b"), node("c", "c")];
        let (mut mine, mut theirs) = (base.clone(), base.clone());
        mine.nodes[0].title = "mine".into();
        mine.edges.push(edge("m", "a", "b"));
        theirs.nodes[1].title = "theirs".into();
        theirs.edges.push(edge("t", "b", "c"));
        theirs.node_aliases.insert("start".into(), "b".into());
        theirs.title = "Theirs".into();
        let (out, clash) = merge(&base, &mine, &theirs);
        assert!(!clash && out.validate().is_ok());
        assert_eq!((out.nodes[0].title.as_str(), out.nodes[1].title.as_str()), ("mine", "theirs"));
        assert_eq!((out.edges.len(), out.node_aliases.len(), out.title.as_str()), (2, 1, "Theirs"));

        // I removed a step they linked to, and they removed one I linked to.
        let (mut mine, mut theirs) = (base.clone(), base.clone());
        mine.nodes.retain(|n| n.id != "c");
        mine.edges.push(edge("m", "a", "b"));
        theirs.nodes.retain(|n| n.id != "b");
        theirs.edges.push(edge("t", "a", "c"));
        let (out, clash) = merge(&base, &mine, &theirs);
        assert!(clash && out.validate().is_ok());
        assert_eq!(out.edges, mine.edges);

        // Both changed one step: mine stays and theirs is kept as a copy.
        let root = std::env::temp_dir().join(format!("atomic-flow-save-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let (mut mine, mut theirs) = (base.clone(), base.clone());
        mine.nodes[0].title = "mine".into();
        theirs.nodes[0].title = "theirs".into();
        save_flow(&root, &theirs).unwrap();
        assert!(save_over(&root, &base, &mine).unwrap().1);
        assert_eq!(load_flow(&root).unwrap(), mine);
        let kept = fs::read_dir(root.join(".atomic-history/conflicts")).unwrap().flatten().next().unwrap();
        assert_eq!(serde_json::from_slice::<JourneyGraph>(&fs::read(kept.path()).unwrap()).unwrap(), theirs);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn flow_script_compiles_1_to_1_to_valid_journey_graph() {
        let script = clean_script();
        let graph = script.compile_to_journey().expect("compile valid FlowScript");
        assert!(graph.validate().is_ok());
        assert_eq!(graph.title, "Invoice Checkout");
        assert_eq!(graph.nodes.len(), 3);
        // 2 normal beats + 1 undo edge from payment -> cart.
        assert_eq!(graph.edges.len(), 3);
        assert_eq!(graph.nodes[0].id, "cart");
        assert_eq!(graph.nodes[0].kind, FlowNodeKind::Frame);
        assert_eq!(
            graph.nodes[0].subtitle.as_deref(),
            Some("Confirm line items and totals before paying")
        );
        assert_eq!(graph.nodes[1].x - graph.nodes[0].x, 320.0);
        assert_eq!(graph.node_aliases.get("cart").map(String::as_str), Some("cart"));
        assert_eq!(graph.node_aliases.get("receipt").map(String::as_str), Some("receipt"));
        assert!(graph.edges.iter().any(|e| e.kind == EdgeKind::Error && e.from == "payment" && e.to == "cart"));
        assert_eq!(graph.script.as_ref(), Some(&script));
    }

    #[test]
    fn flow_lint_clean_script_passes_zero_errors_zero_warnings() {
        let report = lint_flow_script(&clean_script());
        assert!(report.ok, "expected clean script to pass: {report:?}");
        assert_eq!(report.errors, 0);
        assert_eq!(report.warnings, 0);
        assert!(report.findings.is_empty());
    }

    #[test]
    fn flow_lint_catches_all_five_phase1_violations() {
        let broken = FlowScript {
            title: "Broken Flow".into(),
            entry_place: Some("home".into()),
            places: vec![
                FlowPlace {
                    id: "home".into(),
                    name: "Home".into(),
                    job: "Start onboarding".into(),
                    max_primary_actions: None, // defaults to 3
                    primary_actions: vec![
                        "Submit".into(),
                        "Create workspace".into(),
                        "Import project".into(),
                        "Invite teammates".into(),
                    ],
                    states: PlaceStates {
                        default: Some("Loaded".into()),
                        empty: None,
                        loading: Some(" ".into()),
                        error: None,
                        edge: None,
                    },
                    affordances: vec!["Click here".into()],
                    exits: vec![],
                },
                FlowPlace {
                    id: "dead".into(),
                    name: "Trapped Screen".into(),
                    job: "Shows confirmation without exit".into(),
                    max_primary_actions: Some(3),
                    primary_actions: vec!["Download invoice PDF".into()],
                    states: complete_states(),
                    affordances: vec![],
                    exits: vec![],
                },
                FlowPlace {
                    id: "orphan".into(),
                    name: "Unreachable Settings".into(),
                    job: "Edit billing preferences".into(),
                    max_primary_actions: Some(3),
                    primary_actions: vec!["Save billing address".into()],
                    states: complete_states(),
                    affordances: vec![],
                    exits: vec!["back".into()],
                },
            ],
            flows: vec![FlowBeat {
                id: "b1".into(),
                from_place: "home".into(),
                user_trigger: "Start".into(),
                system_feedback: "Opens trapped screen".into(),
                to_place: "dead".into(),
                undo_path: None,
            }],
        };

        let report = lint_flow_script(&broken);
        assert!(!report.ok);
        assert!(report.errors >= 2, "expected orphan + dead_end errors: {report:?}");
        assert!(report.warnings >= 3, "expected state + overload + weak scent warnings: {report:?}");

        let codes: HashSet<&str> = report.findings.iter().map(|f| f.code.as_str()).collect();
        assert!(codes.contains("flow_missing_state"), "missing flow_missing_state: {report:?}");
        assert!(codes.contains("flow_orphan_place"), "missing flow_orphan_place: {report:?}");
        assert!(codes.contains("flow_dead_end"), "missing flow_dead_end: {report:?}");
        assert!(
            codes.contains("flow_primary_action_overload"),
            "missing flow_primary_action_overload: {report:?}"
        );
        assert!(codes.contains("flow_weak_scent_cta"), "missing flow_weak_scent_cta: {report:?}");

        // Verify both weak CTA labels ("Submit" and "Click here") were caught on `home`.
        let weak_msgs: Vec<&str> = report
            .findings
            .iter()
            .filter(|f| f.code == "flow_weak_scent_cta")
            .map(|f| f.message.as_str())
            .collect();
        assert!(weak_msgs.iter().any(|m| m.contains("Submit")), "{weak_msgs:?}");
        assert!(weak_msgs.iter().any(|m| m.contains("Click here")), "{weak_msgs:?}");
    }

    #[test]
    fn lint_journey_graph_without_script_checks_structure_and_scent() {
        let graph = JourneyGraph {
            schema_version: 1,
            title: "Manual Flow".into(),
            nodes: vec![
                FlowNode {
                    id: "a".into(),
                    kind: FlowNodeKind::Frame,
                    title: "Sign In".into(),
                    subtitle: None,
                    frame_uid: None,
                    route: None,
                    x: 0.0,
                    y: 0.0,
                    captures: CaptureSlots::default(),
                },
                FlowNode {
                    id: "b".into(),
                    kind: FlowNodeKind::Decision,
                    title: "Check 2FA".into(),
                    subtitle: None,
                    frame_uid: None,
                    route: None,
                    x: 320.0,
                    y: 0.0,
                    captures: CaptureSlots::default(),
                },
                FlowNode {
                    id: "c".into(),
                    kind: FlowNodeKind::Frame,
                    title: "Orphan Modal".into(),
                    subtitle: None,
                    frame_uid: None,
                    route: None,
                    x: 640.0,
                    y: 0.0,
                    captures: CaptureSlots::default(),
                },
            ],
            edges: vec![FlowEdge {
                id: "e1".into(),
                from: "a".into(),
                to: "b".into(),
                label: "Submit".into(),
                kind: EdgeKind::Normal,
            }],
            branches: vec![],
            node_aliases: BTreeMap::new(),
            script: None,
        };

        let report = lint_journey_graph(&graph);
        let codes: HashSet<&str> = report.findings.iter().map(|f| f.code.as_str()).collect();
        assert!(codes.contains("flow_orphan_place"));
        assert!(codes.contains("flow_dead_end"));
        assert!(codes.contains("flow_weak_scent_cta"));
    }
}
