//! First-launch 4-step native onboarding modal overlay.
//! Detached from any personal workflow or external account requirement.

use super::*;
use crate::recent::DecisionComputeMode;

pub(crate) const MCP_STDIO_SNIPPET: &str =
    r#"{"command": "atomic", "args": ["--mcp", "/path/to/project"]}"#;

const AGENT_PRESETS: &[(&str, &str)] = &[
    (
        "Claude Code",
        "claude mcp add atomic -- atomic --mcp /path/to/project",
    ),
    (
        "Cursor",
        r#"{"mcpServers":{"atomic":{"command":"atomic","args":["--mcp","/path/to/project"]}}}"#,
    ),
    (
        "Codex",
        "codex mcp add atomic -- atomic --mcp /path/to/project",
    ),
    (
        "T3 Code",
        r#"{"command":"atomic","args":["--mcp","/path/to/project"]}"#,
    ),
    ("Stdio JSON", MCP_STDIO_SNIPPET),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OnboardingSkillToggle {
    pub id: String,
    pub title: String,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OnboardingState {
    pub open: bool,
    pub step: u8,
    pub selected_preset: String,
    pub selected_agent: usize,
    pub mcp_copied: bool,
    pub skills: Vec<OnboardingSkillToggle>,
    pub skills_dir_display: String,
}

impl Default for OnboardingState {
    fn default() -> Self {
        Self {
            open: false,
            step: 0,
            selected_preset: "slate".into(),
            selected_agent: 0,
            mcp_copied: false,
            skills: default_bundled_toggles(),
            skills_dir_display: "Atomic/skills".into(),
        }
    }
}

fn default_bundled_toggles() -> Vec<OnboardingSkillToggle> {
    crate::skills::BUNDLED_SKILLS
        .iter()
        .map(|s| OnboardingSkillToggle {
            id: s.id.to_owned(),
            title: s.title.to_owned(),
            enabled: true,
        })
        .collect()
}

fn load_bundled_skill_toggles() -> (Vec<OnboardingSkillToggle>, String) {
    let dir_display = crate::skills::skills_dir()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "Atomic/skills".into());
    match crate::skills::list_skills() {
        Ok(list) => {
            let bundled: Vec<OnboardingSkillToggle> = list
                .into_iter()
                .filter(|s| s.source == crate::skills::SkillSource::Bundled)
                .map(|s| OnboardingSkillToggle {
                    id: s.id,
                    title: s.title,
                    enabled: s.enabled,
                })
                .collect();
            if bundled.is_empty() {
                (default_bundled_toggles(), dir_display)
            } else {
                (bundled, dir_display)
            }
        }
        Err(_) => (default_bundled_toggles(), dir_display),
    }
}

/// Opens the onboarding flow at Step 1 and syncs the selected theme preset and skill toggles.
pub(crate) fn start(s: &mut State) {
    let active = chrome::active_user_theme()
        .preset
        .unwrap_or_else(|| "slate".into());
    let (skills, skills_dir_display) = load_bundled_skill_toggles();
    s.shell.onboarding = OnboardingState {
        open: true,
        step: 0,
        selected_preset: active,
        selected_agent: 0,
        mcp_copied: false,
        skills,
        skills_dir_display,
    };
    s.shell.popup = None;
    s.shell.palette.close();
}

/// Advances `0 -> 1 -> 2 -> 3 -> finish`.
pub(crate) fn next_step(s: &mut State) {
    if s.shell.onboarding.step >= 3 {
        finish(s);
    } else {
        s.shell.onboarding.step += 1;
    }
}

/// Moves back one step (`3 -> 2 -> 1 -> 0`).
pub(crate) fn prev_step(s: &mut State) {
    s.shell.onboarding.step = s.shell.onboarding.step.saturating_sub(1);
}

/// Completes onboarding and persists `prefs.onboarding_done = true`.
pub(crate) fn finish(s: &mut State) {
    s.shell.onboarding.open = false;
    s.shell.onboarding.step = 0;
    s.shell.prefs.onboarding_done = true;
    navigation::write_prefs(s);
}

/// Skips and dismisses onboarding while persisting `prefs.onboarding_done = true`.
pub(crate) fn skip(s: &mut State) {
    s.shell.onboarding.open = false;
    s.shell.onboarding.step = 0;
    s.shell.prefs.onboarding_done = true;
    navigation::write_prefs(s);
}

/// Toggles a bundled skill live and persists it to `skills.json`.
pub(crate) fn toggle_skill(s: &mut State, id: &str) {
    let mut next_val = true;
    for item in &mut s.shell.onboarding.skills {
        if item.id == id {
            item.enabled = !item.enabled;
            next_val = item.enabled;
            break;
        }
    }
    match crate::skills::set_skill_enabled(id, next_val) {
        Ok(()) => {
            s.status = format!(
                "{} skill {}",
                if next_val { "Enabled" } else { "Disabled" },
                id
            );
            s.tone = Tone::Good;
        }
        Err(err) => {
            s.status = format!("Could not save skill toggle: {err}");
            s.tone = Tone::Bad;
        }
    }
}

/// Switches the Decision Compute mode live and persists `preferences.json`.
pub(crate) fn set_decision_mode(s: &mut State, mode: DecisionComputeMode) {
    s.shell.prefs.decision_mode = mode;
    navigation::write_prefs(s);
    s.status = format!("Decision mode set to {}", mode.label());
    s.tone = Tone::Good;
}

/// Toggles opt-in telemetry live and persists `preferences.json`.
pub(crate) fn toggle_telemetry_opt_in(s: &mut State) {
    s.shell.prefs.telemetry_enabled = !s.shell.prefs.telemetry_enabled;
    navigation::write_prefs(s);
    s.status = if s.shell.prefs.telemetry_enabled {
        "Local diagnostic log enabled".into()
    } else {
        "Local diagnostic log disabled".into()
    };
    s.tone = Tone::Good;
}

/// Applies one of the neutral built-in presets (`"slate"`, `"paper"`, `"midnight"`) live.
pub(crate) fn select_preset(s: &mut State, preset: &str) {
    match chrome::apply_user_theme_preset(preset) {
        Ok(theme) => {
            s.shell.onboarding.selected_preset =
                theme.preset.unwrap_or_else(|| preset.to_owned());
            s.status = format!("Applied {} theme", preset_label(preset));
            s.tone = Tone::Good;
        }
        Err(err) => {
            s.status = format!("Could not save theme: {err}");
            s.tone = Tone::Bad;
        }
    }
}

fn preset_label(id: &str) -> &'static str {
    match id {
        "paper" => "Paper",
        "midnight" => "Midnight",
        _ => "Slate",
    }
}

fn preset_caption(id: &str) -> &'static str {
    match id {
        "paper" => "Clean light workspace with calm surfaces",
        "midnight" => "Deep cool surfaces with bright blue focus",
        _ => "Balanced dark neutral for everyday work",
    }
}

fn is_light_bg(rgb: u32) -> bool {
    let r = ((rgb >> 16) & 0xff) as f32;
    let g = ((rgb >> 8) & 0xff) as f32;
    let b = (rgb & 0xff) as f32;
    (0.299 * r + 0.587 * g + 0.114 * b) > 150.0
}

fn theme_card(
    id: &'static str,
    selected: bool,
    modal_border: u32,
    modal_ink: u32,
    modal_dim: u32,
    accent: u32,
) -> El {
    let preview = chrome::UserTheme::preset(id)
        .unwrap_or_default()
        .resolve();
    let card_border = if selected { accent } else { modal_border };
    let card_fill = if selected {
        c(accent).alpha(0.14)
    } else {
        c(preview.panel).alpha(if is_light_bg(preview.bg) { 0.12 } else { 0.45 })
    };

    let swatch = col()
        .w_full()
        .h(74.)
        .px(8.)
        .py(8.)
        .gap(6.)
        .radius(8.)
        .fill(c(preview.bg))
        .border(1., c(modal_border).alpha(0.55))
        .child(
            row()
                .gap(5.)
                .center_y()
                .child(el().size(8., 8.).radius(4.).fill(c(preview.accent)))
                .child(el().w(44.).h(6.).radius(3.).fill(c(preview.ink).alpha(0.85)))
                .child(spacer())
                .child(el().w(20.).h(6.).radius(3.).fill(c(preview.dim).alpha(0.55))),
        )
        .child(
            row()
                .grow(1.)
                .gap(6.)
                .child(
                    el().w(34.)
                        .h_full()
                        .radius(5.)
                        .fill(c(preview.panel))
                        .border(1., c(preview.raised)),
                )
                .child(
                    col()
                        .grow(1.)
                        .h_full()
                        .px(6.)
                        .py(6.)
                        .gap(5.)
                        .radius(5.)
                        .fill(c(preview.surface))
                        .border(1., c(preview.raised))
                        .child(el().w(58.).h(6.).radius(3.).fill(c(preview.ink).alpha(0.75)))
                        .child(el().w(40.).h(5.).radius(3.).fill(c(preview.accent))),
                ),
        );

    col()
        .key(format!("onboarding-theme-{id}"))
        .role("button")
        .label(format!("Theme {}", preset_label(id)))
        .focusable(true)
        .grow(1.)
        .min_w(0.)
        .px(12.)
        .py(12.)
        .gap(10.)
        .radius(10.)
        .continuous_corners()
        .fill(card_fill)
        .border(if selected { 1.5 } else { 1. }, c(card_border))
        .hover(c(accent).alpha(0.18))
        .on_press(move |s: &mut State, tx: &mut Tx| {
            select_preset(s, id);
            tx.instant();
        })
        .child(swatch)
        .child(
            row()
                .center_y()
                .gap(6.)
                .child(label(preset_label(id), 14., 620., modal_ink).grow(1.))
                .children(selected.then(|| {
                    el().size(8., 8.).radius(4.).fill(c(accent))
                })),
        )
        .child(label(preset_caption(id), 12., 440., modal_dim).wrap())
}

#[allow(clippy::too_many_arguments)]
fn decision_card(
    key: &'static str,
    title: &'static str,
    badge: Option<&'static str>,
    caption: &'static str,
    selected: bool,
    modal_raised: u32,
    modal_border: u32,
    modal_ink: u32,
    modal_dim: u32,
    accent: u32,
    on_pick: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let fill = if selected {
        c(accent).alpha(0.16)
    } else {
        c(modal_raised)
    };
    let border_col = if selected { accent } else { modal_border };

    let mut header = row()
        .center_y()
        .gap(8.)
        .child(label(title, 14., 610., modal_ink));
    if let Some(badge_text) = badge {
        header = header.child(
            row()
                .key("onboarding-full-screenshot-disclosure")
                .h(20.)
                .px(8.)
                .center_y()
                .radius(10.)
                .fill(c(chrome::WARN).alpha(0.22))
                .border(1., c(chrome::WARN).alpha(0.75))
                .child(label(badge_text, 11., 660., chrome::WARN)),
        );
    }
    header = header.child(spacer()).child(
        el().size(14., 14.)
            .radius(7.)
            .border(1.5, c(if selected { accent } else { modal_dim }))
            .center()
            .children(selected.then(|| el().size(6., 6.).radius(3.).fill(c(accent)))),
    );

    col()
        .key(key)
        .role("button")
        .label(title)
        .focusable(true)
        .w_full()
        .px(14.)
        .py(12.)
        .gap(6.)
        .radius(10.)
        .continuous_corners()
        .fill(fill)
        .border(if selected { 1.5 } else { 1. }, c(border_col))
        .hover(c(accent).alpha(0.18))
        .on_press(on_pick)
        .child(header)
        .child(label(caption, 12.5, 440., modal_dim).wrap())
}

#[allow(clippy::too_many_arguments)]
fn toggle_row(
    key: &'static str,
    title: &'static str,
    caption: &'static str,
    active: bool,
    card_raised: u32,
    card_border: u32,
    card_ink: u32,
    card_dim: u32,
    accent: u32,
    accent_hover: u32,
    on_toggle: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let mut switch_track = row()
        .key(key)
        .role("button")
        .label(format!("{title} {}", if active { "On" } else { "Off" }))
        .focusable(true)
        .w(44.)
        .h(25.)
        .px(3.)
        .radius(13.)
        .center_y()
        .fill(c(if active { accent } else { card_border }))
        .hover(c(if active { accent_hover } else { card_dim }))
        .on_press(on_toggle);
    if active {
        switch_track = switch_track.child(spacer());
    }
    switch_track = switch_track.child(el().size(19., 19.).radius(10.).fill(c(0xffffff)));

    row()
        .w_full()
        .px(14.)
        .py(13.)
        .gap(14.)
        .center_y()
        .radius(10.)
        .fill(c(card_raised))
        .border(1., c(card_border))
        .child(
            col()
                .grow(1.)
                .min_w(0.)
                .gap(4.)
                .child(label(title, 14., 600., card_ink))
                .child(label(caption, 12.5, 440., card_dim).wrap()),
        )
        .child(switch_track)
}

fn skill_pill(
    skill: &OnboardingSkillToggle,
    card_raised: u32,
    card_border: u32,
    card_ink: u32,
    card_dim: u32,
    accent: u32,
) -> El {
    let id = skill.id.clone();
    let active = skill.enabled;
    let fill = if active {
        c(accent).alpha(0.18)
    } else {
        c(card_raised)
    };
    let border = if active { accent } else { card_border };
    let text_col = if active { card_ink } else { card_dim };
    let dot_col = if active { accent } else { card_dim };

    row()
        .key(format!("onboarding-skill-{}", skill.id))
        .role("button")
        .label(format!(
            "Skill {} {}",
            skill.title,
            if active { "On" } else { "Off" }
        ))
        .focusable(true)
        .h(30.)
        .px(11.)
        .gap(7.)
        .center_y()
        .radius(15.)
        .fill(fill)
        .border(1., c(border))
        .hover(c(accent).alpha(0.24))
        .on_press(move |s: &mut State, tx: &mut Tx| {
            toggle_skill(s, &id);
            tx.instant();
        })
        .child(el().size(7., 7.).radius(4.).fill(c(dot_col)))
        .child(label(skill.title.clone(), 12., 560., text_col))
}

/// Renders the centered 4-step onboarding modal when `s.shell.onboarding.open` is true.
pub(crate) fn overlay(s: &State, win_w: f32, win_h: f32) -> El {
    let ob = &s.shell.onboarding;
    let theme = chrome::resolved_user_theme();
    let light = is_light_bg(theme.bg);
    let card_bg = theme.surface;
    let card_raised = theme.raised;
    let card_border = if light { 0xd0d7e2 } else { chrome::MODAL_EDGE };
    let card_ink = theme.ink;
    let card_dim = theme.dim;
    let accent = theme.accent;
    let accent_hover = theme.accent_hover;
    let accent_ink = theme.accent_ink;

    let step = ob.step.min(3);
    let step_text = format!("Step {} of 4", step + 1);

    let (headline, body_copy) = match step {
        0 => ("Choose a theme", "Your projects stay in local folders."),
        1 => ("Connect an agent", "Copy the setup for your coding tool."),
        2 => ("Who checks the design?", "Choose how to review screenshots."),
        _ => ("Performance and privacy", "Change these anytime in Settings."),
    };

    let mut dots = row().gap(6.).center_y();
    for idx in 0..4u8 {
        let active = idx == step;
        dots = dots.child(
            el().w(if active { 22. } else { 8. })
                .h(6.)
                .radius(3.)
                .fill(c(if active { accent } else { card_border })),
        );
    }

    let top_row = row()
        .center_y()
        .gap(10.)
        .child(label(step_text, 12.5, 560., card_dim))
        .child(dots)
        .child(spacer())
        .child(
            row()
                .key("onboarding-skip")
                .role("button")
                .label("Skip onboarding")
                .focusable(true)
                .h(28.)
                .px(10.)
                .center_y()
                .radius(6.)
                .hover(c(card_raised))
                .on_press(|s: &mut State, tx: &mut Tx| {
                    skip(s);
                    tx.instant();
                })
                .child(label("Skip", 12.5, 540., card_dim)),
        );

    let step_body = match step {
        0 => {
            let cards = row()
                .gap(12.)
                .child(theme_card(
                    "slate",
                    ob.selected_preset == "slate",
                    card_border,
                    card_ink,
                    card_dim,
                    accent,
                ))
                .child(theme_card(
                    "paper",
                    ob.selected_preset == "paper",
                    card_border,
                    card_ink,
                    card_dim,
                    accent,
                ))
                .child(theme_card(
                    "midnight",
                    ob.selected_preset == "midnight",
                    card_border,
                    card_ink,
                    card_dim,
                    accent,
                ));
            col()
                .gap(12.)
                .child(cards)
                .child(
                    label(
                        "Customize colors in theme.json.",
                        12.,
                        440.,
                        card_dim,
                    )
                    .wrap(),
                )
        }
        1 => {
            let selected_idx = ob.selected_agent.min(AGENT_PRESETS.len() - 1);
            let (agent_name, snippet) = AGENT_PRESETS[selected_idx];

            let mut preset_tabs = row().gap(6.);
            for (idx, (name, _)) in AGENT_PRESETS.iter().enumerate() {
                let active = idx == selected_idx;
                preset_tabs = preset_tabs.child(
                    row()
                        .key(format!("onboarding-agent-{idx}"))
                        .role("button")
                        .label(*name)
                        .focusable(true)
                        .h(28.)
                        .px(10.)
                        .center_y()
                        .radius(7.)
                        .fill(if active {
                            c(accent).alpha(0.20)
                        } else {
                            c(card_raised)
                        })
                        .border(1., c(if active { accent } else { card_border }))
                        .hover(c(accent).alpha(0.24))
                        .on_press(move |s: &mut State, tx: &mut Tx| {
                            s.shell.onboarding.selected_agent = idx;
                            s.shell.onboarding.mcp_copied = false;
                            tx.instant();
                        })
                        .child(label(
                            *name,
                            12.,
                            if active { 620. } else { 520. },
                            if active { card_ink } else { card_dim },
                        )),
                );
            }

            let copy_label = if ob.mcp_copied { "Copied" } else { "Copy" };
            let snippet_box = col()
                .key("onboarding-mcp-snippet")
                .px(12.)
                .py(10.)
                .gap(7.)
                .radius(9.)
                .fill(c(theme.bg))
                .border(1., c(card_border))
                .child(
                    row()
                        .center_y()
                        .child(label(format!("{agent_name} MCP setup"), 12., 560., card_dim).grow(1.))
                        .child(
                            row()
                                .key("onboarding-mcp-copy")
                                .role("button")
                                .label(copy_label)
                                .focusable(true)
                                .h(25.)
                                .px(10.)
                                .center_y()
                                .radius(6.)
                                .fill(c(card_raised))
                                .hover(c(accent).alpha(0.24))
                                .on_press(move |s: &mut State, tx: &mut Tx| {
                                    s.shell.onboarding.mcp_copied = true;
                                    let tab = s.tab_id;
                                    tx.copy_formats_then(
                                        rune::ClipboardOffer::new().text(snippet),
                                        move |s: &mut State, res, _| {
                                            if s.tab_id == tab && res.is_ok() {
                                                s.status = format!("Copied {agent_name} MCP snippet");
                                                s.tone = Tone::Good;
                                            }
                                        },
                                    );
                                    tx.instant();
                                })
                                .child(label(copy_label, 12., 560., card_ink)),
                        ),
                )
                .child(mono(snippet, 11.5, card_ink).wrap());

            // Two balanced rows for the 5 bundled skills so pills never overflow horizontally.
            let mut row1 = row().gap(8.);
            let mut row2 = row().gap(8.);
            for (idx, sk) in ob.skills.iter().enumerate() {
                let pill = skill_pill(sk, card_raised, card_border, card_ink, card_dim, accent);
                if idx < 3 {
                    row1 = row1.child(pill);
                } else {
                    row2 = row2.child(pill);
                }
            }

            let folder_note = format!(
                "Skills folder: {}",
                ob.skills_dir_display
            );

            col()
                .gap(12.)
                .child(preset_tabs)
                .child(snippet_box)
                .child(
                    col()
                        .gap(8.)
                        .child(label("Agent skills", 12.5, 600., card_ink))
                        .child(row1)
                        .child(row2)
                        .child(label(folder_note, 11.5, 440., card_dim).wrap()),
                )
        }
        2 => {
            let mode = s.shell.prefs.decision_mode;
            col()
                .gap(10.)
                .children(navigation::has_hosted_pass(s).then(|| decision_card(
                    "onboarding-decision-hosted",
                    "Managed review",
                    None,
                    "Three months free, then a subscription. Self-hosting is available.",
                    mode == DecisionComputeMode::Hosted,
                    card_raised,
                    card_border,
                    card_ink,
                    card_dim,
                    accent,
                    |s: &mut State, tx: &mut Tx| {
                        set_decision_mode(s, DecisionComputeMode::Hosted);
                        tx.instant();
                    },
                )))
                .child(decision_card(
                    "onboarding-decision-byo",
                    "Use my API key",
                    None,
                    "Your system protects the key. Provider charges may apply.",
                    mode == DecisionComputeMode::ByoKey,
                    card_raised,
                    card_border,
                    card_ink,
                    card_dim,
                    accent,
                    |s: &mut State, tx: &mut Tx| {
                        set_decision_mode(s, DecisionComputeMode::ByoKey);
                        tx.instant();
                    },
                ))
                .child(decision_card(
                    "onboarding-decision-off",
                    "Use my agent",
                    Some("Full screenshots"),
                    "Your agent reviews the image in the current conversation.",
                    mode == DecisionComputeMode::Off,
                    card_raised,
                    card_border,
                    card_ink,
                    card_dim,
                    accent,
                    |s: &mut State, tx: &mut Tx| {
                        set_decision_mode(s, DecisionComputeMode::Off);
                        tx.instant();
                    },
                ))
                .child(
                    label(
                        "You can design offline without connecting an agent.",
                        12.,
                        460.,
                        card_dim,
                    )
                    .wrap(),
                )
        }
        _ => {
            let sleeping = s.shell.prefs.gaming_sleep_mode;
            let telemetry_on = s.shell.prefs.telemetry_enabled;
            col()
                .gap(12.)
                .child(toggle_row(
                    "onboarding-gaming-sleep-toggle",
                    "Gaming / Sleep Mode",
                    "Release GPU memory and pause live shaders until you click Wake.",
                    sleeping,
                    card_raised,
                    card_border,
                    card_ink,
                    card_dim,
                    accent,
                    accent_hover,
                    |s: &mut State, tx: &mut Tx| {
                        if s.shell.prefs.gaming_sleep_mode {
                            navigation::wake_from_gaming_sleep(s);
                        } else {
                            navigation::enter_gaming_sleep(s);
                        }
                        tx.instant();
                    },
                ))
                .child(toggle_row(
                    "onboarding-telemetry-toggle",
                    "Local diagnostic log",
                    "Record errors on this device only.",
                    telemetry_on,
                    card_raised,
                    card_border,
                    card_ink,
                    card_dim,
                    accent,
                    accent_hover,
                    |s: &mut State, tx: &mut Tx| {
                        toggle_telemetry_opt_in(s);
                        tx.instant();
                    },
                ))
        }
    };

    let primary_label = if step >= 3 {
        "Start designing"
    } else {
        "Continue"
    };
    let mut footer = row().center_y().gap(10.).pt(4.);
    if step > 0 {
        footer = footer.child(
            row()
                .key("onboarding-back")
                .role("button")
                .label("Back")
                .focusable(true)
                .h(36.)
                .px(16.)
                .center_y()
                .radius(8.)
                .fill(c(card_raised))
                .border(1., c(card_border))
                .hover(c(accent).alpha(0.18))
                .on_press(|s: &mut State, tx: &mut Tx| {
                    prev_step(s);
                    tx.instant();
                })
                .child(label("Back", 13.5, 560., card_ink)),
        );
    } else {
        footer = footer.child(label("Esc to skip", 12., 440., card_dim));
    }
    footer = footer.child(spacer()).child(
        row()
            .key("onboarding-next")
            .role("button")
            .label(primary_label)
            .focusable(true)
            .h(36.)
            .px(18.)
            .center_y()
            .radius(8.)
            .fill(c(accent))
            .hover(c(accent_hover))
            .on_press(|s: &mut State, tx: &mut Tx| {
                next_step(s);
                tx.instant();
            })
            .child(label(primary_label, 13.5, 620., accent_ink)),
    );

    let modal_w = (win_w - 64.).clamp(520., 680.);
    let card = col()
        .key("onboarding-modal")
        .role("dialog")
        .label("Welcome to Atomic")
        .hit()
        .on_wheel(|_: &mut State, _, _| true)
        .w(modal_w)
        .px(28.)
        .py(24.)
        .gap(16.)
        .radius(14.)
        .continuous_corners()
        .fill(c(card_bg))
        .border(1., c(card_border))
        .shadow(18., 44., Color::BLACK.alpha(0.55))
        .child(top_row)
        .child(
            col()
                .gap(6.)
                .child(label(headline, 23., 650., card_ink).wrap())
                .child(label(body_copy, 13.5, 440., card_dim).wrap()),
        )
        .child(step_body)
        .child(footer);

    el().key("onboarding-backdrop")
        .absolute(0., 0.)
        .size(win_w, win_h)
        .center()
        .fill(Color::BLACK.alpha(0.58))
        .hit()
        .child(card)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    fn test_state() -> State {
        let dir = std::env::temp_dir().join(format!(
            "atomic-onboarding-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = State::new(Document::new(&dir.join("style.json"), editorial_warm()), false);
        s.shell.no_tabs = true;
        s.shell.home.open = true;
        s
    }

    #[test]
    fn four_step_progression_finishes_and_persists_onboarding_done() {
        let mut s = test_state();
        assert!(!s.shell.prefs.onboarding_done);

        start(&mut s);
        assert!(s.shell.onboarding.open);
        assert_eq!(s.shell.onboarding.step, 0);

        next_step(&mut s);
        assert_eq!(s.shell.onboarding.step, 1);
        assert!(s.shell.onboarding.open);

        next_step(&mut s);
        assert_eq!(s.shell.onboarding.step, 2);
        assert!(s.shell.onboarding.open);

        next_step(&mut s);
        assert_eq!(s.shell.onboarding.step, 3);
        assert!(s.shell.onboarding.open);

        prev_step(&mut s);
        assert_eq!(s.shell.onboarding.step, 2);

        next_step(&mut s);
        assert_eq!(s.shell.onboarding.step, 3);

        next_step(&mut s);
        assert!(!s.shell.onboarding.open);
        assert!(s.shell.prefs.onboarding_done);
    }

    #[test]
    fn onboarding_uses_the_logger_setting_without_activating_legacy_opt_ins() {
        let mut s = test_state();
        s.shell.prefs = serde_json::from_str(r#"{"telemetry_opt_in":true}"#).unwrap();
        assert!(!s.shell.prefs.telemetry_enabled);
        toggle_telemetry_opt_in(&mut s);
        let saved = serde_json::to_value(&s.shell.prefs).unwrap();
        assert_eq!(saved["telemetry_enabled"], true);
        assert!(saved.get("telemetry_opt_in").is_none());
        s.shell.prefs = serde_json::from_value(saved).unwrap();
        toggle_telemetry_opt_in(&mut s);
        assert!(!s.shell.prefs.telemetry_enabled);
    }

    #[test]
    fn decision_mode_and_telemetry_opt_in_toggles_work() {
        let mut s = test_state();
        assert!(!s.shell.prefs.telemetry_enabled);
        assert_eq!(s.shell.prefs.decision_mode, DecisionComputeMode::ByoKey);

        set_decision_mode(&mut s, DecisionComputeMode::Hosted);
        assert_eq!(s.shell.prefs.decision_mode, DecisionComputeMode::Hosted);

        set_decision_mode(&mut s, DecisionComputeMode::Off);
        assert_eq!(s.shell.prefs.decision_mode, DecisionComputeMode::Off);

        set_decision_mode(&mut s, DecisionComputeMode::ByoKey);
        assert_eq!(s.shell.prefs.decision_mode, DecisionComputeMode::ByoKey);

        toggle_telemetry_opt_in(&mut s);
        assert!(s.shell.prefs.telemetry_enabled);

        toggle_telemetry_opt_in(&mut s);
        assert!(!s.shell.prefs.telemetry_enabled);
    }

    #[test]
    fn skip_dismisses_and_marks_onboarding_done() {
        let mut s = test_state();
        start(&mut s);
        assert!(s.shell.onboarding.open);

        skip(&mut s);
        assert!(!s.shell.onboarding.open);
        assert!(s.shell.prefs.onboarding_done);
    }

    #[test]
    fn preset_selection_updates_onboarding_and_active_theme() {
        let mut s = test_state();
        start(&mut s);

        select_preset(&mut s, "paper");
        assert_eq!(s.shell.onboarding.selected_preset, "paper");
        assert_eq!(chrome::active_user_theme().preset.as_deref(), Some("paper"));

        select_preset(&mut s, "midnight");
        assert_eq!(s.shell.onboarding.selected_preset, "midnight");
        assert_eq!(
            chrome::active_user_theme().preset.as_deref(),
            Some("midnight")
        );

        select_preset(&mut s, "slate");
        assert_eq!(s.shell.onboarding.selected_preset, "slate");
    }

    #[test]
    fn onboarding_overlay_renders_all_four_steps_and_controls() {
        let mut s = test_state();
        start(&mut s);

        let env = Env {
            system_dark: true,
            scale: 1.0,
        };
        let mut rt = Runtime::new(s, super::view, (1440.0, 900.0), env);
        rt.frame(0.0);

        // Step 1: Theme cards
        assert!(rt.find("onboarding-modal").is_some());
        assert!(rt.find("onboarding-theme-slate").is_some());
        assert!(rt.find("onboarding-theme-paper").is_some());
        assert!(rt.find("onboarding-theme-midnight").is_some());

        // Advance to Step 2: Agent presets + 5 bundled skill pills
        let (nx, ny) = rt.find("onboarding-next").expect("Continue button");
        rt.pointer_down(nx, ny);
        rt.pointer_up(nx, ny);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.shell.onboarding.step, 1);
        assert!(rt.find("onboarding-agent-0").is_some());
        assert!(rt.find("onboarding-mcp-copy").is_some());
        assert!(rt.find("onboarding-skill-onboard-design-system").is_some());
        assert!(rt.find("onboarding-skill-code-handoff").is_some());

        // Advance to Step 3: Decision compute modes + screenshot disclosure
        let (nx, ny) = rt.find("onboarding-next").expect("Continue to step 3");
        rt.pointer_down(nx, ny);
        rt.pointer_up(nx, ny);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.shell.onboarding.step, 2);
        assert!(rt.find("onboarding-decision-hosted").is_none(), "hidden until a pass is set up");
        rt.update(|s, _| s.shell.setup.hosted = true);
        rt.frame(1.0 / 60.0);
        assert!(rt.find("onboarding-decision-hosted").is_some());
        assert!(rt.find("onboarding-decision-byo").is_some());
        assert!(rt.find("onboarding-decision-off").is_some());
        assert!(rt.find("onboarding-full-screenshot-disclosure").is_some());

        // Click Off option
        let (ox, oy) = rt.find("onboarding-decision-off").expect("Off card");
        rt.pointer_down(ox, oy);
        rt.pointer_up(ox, oy);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.shell.prefs.decision_mode, DecisionComputeMode::Off);

        // Advance to Step 4: Gaming / Sleep Mode + Opt-in telemetry
        let (nx, ny) = rt.find("onboarding-next").expect("Continue to step 4");
        rt.pointer_down(nx, ny);
        rt.pointer_up(nx, ny);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.shell.onboarding.step, 3);
        assert!(rt.find("onboarding-gaming-sleep-toggle").is_some());
        assert!(rt.find("onboarding-telemetry-toggle").is_some());
        assert!(!rt.state.shell.prefs.telemetry_enabled);

        // Toggle telemetry on
        let (tx, ty) = rt.find("onboarding-telemetry-toggle").expect("Telemetry toggle");
        rt.pointer_down(tx, ty);
        rt.pointer_up(tx, ty);
        rt.frame(1.0 / 60.0);
        assert!(rt.state.shell.prefs.telemetry_enabled);

        // Finish onboarding
        let (fx, fy) = rt.find("onboarding-next").expect("Start designing");
        rt.pointer_down(fx, fy);
        rt.pointer_up(fx, fy);
        rt.frame(1.0 / 60.0);
        assert!(!rt.state.shell.onboarding.open);
        assert!(rt.state.shell.prefs.onboarding_done);
    }
}
