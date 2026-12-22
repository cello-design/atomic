//! Concise structured review-coverage metadata attached to deterministic lint reports.
//!
//! Makes explicit what local deterministic lint verified, what project evidence was actually
//! present, and what remains unverified outside local lint (never certifying handoff readiness).

use crate::lint::LintOptions;
use crate::pack::StylePack;
use crate::scene::{Id, Scene};
use kurbo::Rect;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReviewEvidence {
    pub references_present: bool,
    pub reference_count: usize,
    pub style_guardrails_present: bool,
    pub voice_policy_configured: bool,
    pub deck_manifest_present: bool,
    pub pinned_node_count: usize,
    pub declared_break_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReviewCoverage {
    pub local_checks: Vec<&'static str>,
    pub evidence: ReviewEvidence,
    pub unverified: Vec<&'static str>,
    pub scope_note: &'static str,
}

impl ReviewCoverage {
    /// Updates review coverage after an explicit MCP boundary runs the offline trusted voice CLI.
    ///
    /// - Full-scene verification (`passed` or `warnings_only` on the entire scene) adds
    ///   `kit_voice_policy` to `local_checks` and leaves `external_voice_policy` out of `unverified`.
    /// - Delta/selection verification records `kit_voice_policy_changed_copy` while keeping
    ///   `external_voice_policy` in `unverified` for untouched copy.
    /// - Without a configured CLI (`ATOMIC_VOICE_CLI`) the voice policy is not mentioned at all.
    /// - Unavailable, malformed, timed-out, failed, or no-copy runs NEVER clear `external_voice_policy`.
    /// - Brief fit, reference comparison, rendered screenshot inspection, and independent design
    ///   audit always remain in `unverified`.
    pub(crate) fn apply_voice_outcome(&mut self, configured: bool, full_scene_verified: bool, delta_verified: bool) {
        if !configured {
            return;
        }
        if !full_scene_verified && !self.unverified.contains(&"external_voice_policy") {
            self.unverified.insert(0, "external_voice_policy");
        }
        if full_scene_verified {
            if !self.local_checks.contains(&"kit_voice_policy") {
                self.local_checks.push("kit_voice_policy");
            }
        } else if delta_verified
            && !self.local_checks.contains(&"kit_voice_policy_changed_copy")
        {
            self.local_checks.push("kit_voice_policy_changed_copy");
        }
    }
}

pub(super) fn build_review_coverage(
    scene: &Scene,
    pack: &StylePack,
    opts: &LintOptions,
    cached_bounds: &[(Id, Rect)],
    run_deck_checks: bool,
) -> ReviewCoverage {
    let mut local_checks = vec![
        "pack_validation",
        "geometry_and_bounds",
        "wcag_contrast",
        "overlap_and_clearance",
        "copy_and_prompt_leaks",
        "interface_narration_advisories",
        "eyebrow_and_metadata_slop",
        "placeholder_panels",
        "layout_and_hierarchy_advisories",
        "brand_token_adherence",
    ];
    if opts.safe_margin_px.is_some_and(|m| m.is_finite() && m > 0.0) {
        local_checks.push("safe_area");
    }
    if opts.aspect.is_some() {
        local_checks.push("aspect_ratio");
    }
    if run_deck_checks {
        local_checks.push("deck_pacing_and_charts");
    }

    let mut pinned_node_count = 0usize;
    let mut declared_break_count = 0usize;
    for &(id, _) in cached_bounds {
        let n = &scene.nodes[id];
        if !n.taste_pins.is_empty() {
            pinned_node_count += 1;
        }
        if n.declared_break
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
        {
            declared_break_count += 1;
        }
    }

    let reference_count = scene.media_refs.len();
    let references_present = reference_count > 0;
    let style_guardrails_present = pack.guardrails.is_some();
    let voice_policy_configured = pack
        .guardrails
        .as_ref()
        .and_then(|g| g.voice_policy.as_deref())
        .is_some_and(|v| !v.trim().is_empty());

    let mut unverified = vec![
        "project_brief_and_brand_fit",
        "visual_reference_comparison",
        "rendered_visual_inspection",
        "independent_design_audit",
    ];
    if !references_present {
        unverified.push("no_visual_references_attached");
    }

    ReviewCoverage {
        local_checks,
        evidence: ReviewEvidence {
            references_present,
            reference_count,
            style_guardrails_present,
            voice_policy_configured,
            deck_manifest_present: scene.deck_manifest.is_some(),
            pinned_node_count,
            declared_break_count,
        },
        unverified,
        scope_note: "Deterministic local checks only; passing lint does not certify visual craft, brief alignment, or handoff readiness.",
    }
}
