//! Starter layouts: slot-filled structures for common jobs, created by the `instantiate_vessel` op.
//!
//! A bundled vessel is a fixed 1920x1080 plate. A starter is sized to the request, has several
//! arrangements, and names every slot. It carries hierarchy, proportion and spacing only: colours
//! come from the project's palette, type from its roles. Each layout is solved here with Taffy, then
//! lowered to ordinary `add_frame` / `add_shape` / `add_text` / `import_svg` ops with matching flow.

use crate::pack::{StylePack, contrast_ratio, num, parse_hex};
use crate::scene::{Id, Scene};
use serde_json::{Map, Value, json};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use taffy::prelude::TaffyMaxContent;

struct Starter {
    id: &'static str,
    when: &'static str,
    /// Name, what leads, and the smallest size it holds up at.
    arrangements: &'static [(&'static str, &'static str, (f64, f64))],
    slots: &'static [(&'static str, &'static str)],
}

const STARTERS: [Starter; 5] = [
    Starter {
        id: "brand-kit",
        when: "Logo, type scale, five colours and one component in two states on one sheet.",
        arrangements: &[
            ("mark-led", "logo field on one side, system on the other", (800.0, 560.0)),
            ("type-led", "one large line, ruled type rows, colour ladder below", (800.0, 560.0)),
            ("colour-led", "full-width colour field in unequal shares, details below", (800.0, 560.0)),
        ],
        slots: &[
            ("name", "text"),
            ("tagline", "text"),
            ("logo", "area: '<svg…>' or leave empty and draw into it"),
            ("display", "sample text (falls back to name)"),
            ("headline", "sample text"),
            ("body", "sample text"),
            ("mono", "sample text"),
            ("colors", "1-6 palette token names (default accent, surface, bg, ink, muted)"),
            ("states", "two state names (default Default, Active)"),
            ("component", "{title, value, detail, action}; a two-item array sets one value per state"),
        ],
    },
    Starter {
        id: "app-screen",
        when: "An app screen or tool panel, drawn once or in two states.",
        arrangements: &[
            ("rail", "navigation beside a work area", (320.0, 400.0)),
            ("inspector", "work area with a control column under a toolbar", (320.0, 360.0)),
            ("stack", "single column led by one large readout", (220.0, 360.0)),
        ],
        slots: &[
            ("states", "one or two state names (default Idle, Active); one fills the whole size"),
            ("title", "text"),
            ("context", "text"),
            ("status", "text, or one per state"),
            ("value", "large readout, or one per state (stack only)"),
            ("nav", "1-7 item names (rail only)"),
            ("work", "area: '<svg…>', one per state, or leave empty and draw into it"),
            ("controls", "1-6 of {label, value}; value may be one per state"),
            ("action", "text, or one per state"),
        ],
    },
    Starter {
        id: "settings",
        when: "Settings or a form: 1-10 labelled fields with save and cancel.",
        arrangements: &[
            ("split", "purpose and actions on the left, fields on the right", (640.0, 360.0)),
            ("rows", "ruled rows, label left and control right", (420.0, 360.0)),
        ],
        slots: &[
            ("title", "text"),
            ("intro", "text"),
            ("fields", "1-10 of {label, value, hint?}; true or false draws a switch"),
            ("save", "text"),
            ("cancel", "text"),
        ],
    },
    Starter {
        id: "data-view",
        when: "A chart area with its key figures and the rows behind it.",
        arrangements: &[
            ("chart-led", "wide chart, table below", (560.0, 480.0)),
            ("table-led", "table column beside figures and chart", (680.0, 420.0)),
        ],
        slots: &[
            ("title", "text"),
            ("note", "text: source, period or unit"),
            ("metrics", "1-4 of {label, value}"),
            ("chart", "area: '<svg…>' or leave empty and draw into it"),
            ("columns", "2-5 column names"),
            ("rows", "1-10 arrays of cell text"),
        ],
    },
    Starter {
        id: "poster",
        when: "A poster or cover led by one title.",
        arrangements: &[
            ("title-base", "image above, title across the foot", (400.0, 400.0)),
            ("side-rail", "title at the head, facts in a narrow column, image at the foot", (480.0, 400.0)),
        ],
        slots: &[
            ("title", "text"),
            ("subtitle", "text"),
            ("details", "1-4 short lines"),
            ("art", "area: '<svg…>' or leave empty and draw into it"),
        ],
    },
];

fn names<'a>(it: impl IntoIterator<Item = &'a str>) -> String {
    it.into_iter().collect::<Vec<_>>().join(", ")
}

pub(crate) fn ids() -> Vec<&'static str> {
    STARTERS.iter().map(|s| s.id).collect()
}

pub(crate) fn is_starter(id: &str) -> bool {
    STARTERS.iter().any(|s| s.id == id)
}

pub(crate) fn catalog() -> Value {
    STARTERS
        .iter()
        .map(|s| {
            json!({
                "id": s.id,
                "when": s.when,
                "arrangements": s.arrangements.iter().map(|(n, d, (w, h))| json!({ "id": n, "leads": d, "minSize": [w, h] })).collect::<Vec<_>>(),
                "slots": s.slots.iter().map(|(n, d)| ((*n).to_owned(), json!(d))).collect::<Map<_, _>>(),
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Slots
// ---------------------------------------------------------------------------------------------

/// Slot values, plus a record of which were read and which had nothing in them.
struct Slots<'a> {
    map: &'a Map<String, Value>,
    used: BTreeSet<String>,
}

/// Text for one slot. `None` means unfilled: it draws as `[name]` and is reported.
type Copy = Option<String>;

fn copy_of(v: Option<&Value>, state: usize) -> Copy {
    match v? {
        Value::Array(a) => copy_of(a.get(state).or_else(|| a.last()), 0),
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

impl<'a> Slots<'a> {
    fn raw(&mut self, key: &str) -> Option<&'a Value> {
        self.used.insert(key.to_owned());
        self.map.get(key).filter(|v| !v.is_null())
    }
    fn text(&mut self, key: &str) -> Copy {
        copy_of(self.raw(key), 0)
    }
    fn per_state(&mut self, key: &str, state: usize) -> Copy {
        copy_of(self.raw(key), state)
    }
    /// A list slot, or `blanks` empty items when it is unfilled.
    fn list(&mut self, key: &str, blanks: usize, max: usize) -> Result<Vec<Value>, String> {
        match self.raw(key) {
            None => Ok(vec![Value::Null; blanks]),
            Some(Value::Array(a)) if (1..=max).contains(&a.len()) => Ok(a.clone()),
            Some(_) => Err(format!("slot '{key}' takes an array of 1-{max} items")),
        }
    }
    fn states(&mut self, defaults: [&str; 2], min: usize) -> Result<Vec<String>, String> {
        let Some(v) = self.raw("states") else {
            return Ok(defaults.map(str::to_owned).to_vec());
        };
        let list: Vec<String> = v.as_array().into_iter().flatten().filter_map(|s| copy_of(Some(s), 0)).collect();
        if list.len() < min || list.len() > 2 {
            return Err(format!("slot 'states' takes {min}-2 names"));
        }
        Ok(list)
    }
}

// ---------------------------------------------------------------------------------------------
// Elements
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Tone {
    Ink,
    Quiet,
}

#[derive(Clone)]
enum Kind {
    Box,
    /// A slot frame the caller draws into. `Some` holds SVG to place now.
    Area(Option<String>),
    Shape,
    Text { content: String, role: &'static str, tone: Tone, hero: bool },
}

#[derive(Clone)]
struct El {
    name: Option<String>,
    kind: Kind,
    row: bool,
    gap: f64,
    pad: [f64; 4],
    align: taffy::AlignItems,
    justify: taffy::JustifyContent,
    /// Fraction of the parent (`0..=1`) or pixels (`> 1`).
    w: Option<f64>,
    h: Option<f64>,
    min_h: f64,
    grow: f64,
    fill: Option<String>,
    stroke: Option<(String, f64)>,
    radius: f64,
    unfilled: bool,
    kids: Vec<El>,
}

impl El {
    fn new(kind: Kind) -> El {
        El {
            name: None,
            kind,
            row: false,
            gap: 0.0,
            pad: [0.0; 4],
            align: taffy::AlignItems::STRETCH,
            justify: taffy::JustifyContent::FLEX_START,
            w: None,
            h: None,
            min_h: 0.0,
            grow: 0.0,
            fill: None,
            stroke: None,
            radius: 0.0,
            unfilled: false,
            kids: Vec::new(),
        }
    }
    fn named(mut self, n: impl Into<String>) -> El {
        self.name = Some(n.into());
        self
    }
    fn pad(mut self, v: f64, h: f64) -> El {
        self.pad = [v, h, v, h];
        self
    }
    fn w(mut self, w: f64) -> El {
        self.w = Some(w);
        self
    }
    fn h(mut self, h: f64) -> El {
        self.h = Some(h);
        self
    }
    fn min_h(mut self, h: f64) -> El {
        self.min_h = h;
        self
    }
    fn grow(mut self, g: f64) -> El {
        self.grow = g;
        self
    }
    fn fill(mut self, f: &str) -> El {
        self.fill = Some(f.to_owned());
        self
    }
    fn stroke(mut self, c: &str, w: f64) -> El {
        self.stroke = Some((c.to_owned(), w));
        self
    }
    fn radius(mut self, r: f64) -> El {
        self.radius = r;
        self
    }
    fn center(mut self) -> El {
        self.align = taffy::AlignItems::CENTER;
        self
    }
    fn between(mut self) -> El {
        self.justify = taffy::JustifyContent::SPACE_BETWEEN;
        self
    }
    fn justify_end(mut self) -> El {
        self.justify = taffy::JustifyContent::FLEX_END;
        self
    }
    fn justify_center(mut self) -> El {
        self.justify = taffy::JustifyContent::CENTER;
        self
    }
    fn is_text(&self) -> bool {
        matches!(self.kind, Kind::Text { .. })
    }
}

fn row(gap: f64, kids: Vec<El>) -> El {
    // Flow packs text at its drawn width, so a text that owns a share of the row gets a cell.
    let kids = kids
        .into_iter()
        .map(|mut k| {
            if !k.is_text() || (k.grow == 0.0 && k.w.is_none()) {
                return k;
            }
            let (grow, w) = (std::mem::take(&mut k.grow), k.w.take());
            El { grow, w, ..col(0.0, vec![k]) }
        })
        .collect();
    El { row: true, gap, kids, ..El::new(Kind::Box) }
}

fn col(gap: f64, kids: Vec<El>) -> El {
    El { gap, kids, ..El::new(Kind::Box) }
}

fn text(name: &str, copy: Copy, role: &'static str, tone: Tone) -> El {
    let unfilled = copy.is_none();
    let content = copy.unwrap_or_else(|| format!("[{}]", name.rsplit('.').next().unwrap_or(name)));
    El { unfilled, ..El::new(Kind::Text { content, role, tone, hero: false }) }.named(name)
}

/// Fixed copy the structure itself needs (a role name, a token name), never a slot.
fn label(content: &str, role: &'static str, tone: Tone) -> El {
    El::new(Kind::Text { content: content.to_owned(), role, tone, hero: false })
}

fn hero(mut el: El) -> El {
    if let Kind::Text { hero, .. } = &mut el.kind {
        *hero = true;
    }
    el
}

fn area(name: &str, svg: Copy) -> Result<El, String> {
    if svg.as_deref().is_some_and(|s| !s.starts_with("<svg")) {
        return Err(format!("slot '{name}' is an area: pass '<svg…>' or omit it and draw into the empty frame"));
    }
    Ok(El { unfilled: svg.is_none(), ..El::new(Kind::Area(svg)) }.named(name))
}

struct Ctx<'a> {
    pack: &'a StylePack,
    slots: Slots<'a>,
    accent: String,
    w: f64,
    h: f64,
    /// Outer margin and the gap derived from it.
    p: f64,
    g: f64,
    radius: f64,
    line: f64,
}

impl Ctx<'_> {
    fn ratio(&self, a: &str, b: &str) -> f64 {
        contrast(self.pack, a, b)
    }
    /// A line colour that shows on `bg`.
    fn edge(&self, bg: &str) -> &'static str {
        if self.ratio("border", bg) >= 1.35 { "border" } else { "muted" }
    }
    fn rule(&self, bg: &str) -> El {
        El::new(Kind::Shape).h(self.line).fill(self.edge(bg))
    }
    fn vrule(&self, bg: &str) -> El {
        El::new(Kind::Shape).w(self.line.max(1.01)).fill(self.edge(bg))
    }
    fn button(&self, name: &str, copy: Copy, solid: bool, bg: &str) -> El {
        let b = row(0.0, vec![text(name, copy, "body", Tone::Ink)])
            .center()
            .justify_center()
            .pad(self.g * 0.4, self.g * 0.8)
            .radius(self.radius)
            .named(format!("{name}-control"));
        if solid { b.fill(&self.accent) } else { b.stroke(self.edge(bg), self.line) }
    }
}

fn contrast(pack: &StylePack, a: &str, b: &str) -> f64 {
    let rgb = |t: &str| parse_hex(pack.palette.get(t).unwrap_or(t)).unwrap_or([0; 3]);
    contrast_ratio(rgb(a), rgb(b))
}

/// The palette colour for text on `bg`; plain black or white when none reads. A coloured block takes
/// the strongest one, so a later change to that token has the most room before contrast fails.
fn text_fill(pack: &StylePack, tone: Tone, bg: &str) -> &'static str {
    if !matches!(bg, "bg" | "surface") {
        let best = ["on_accent", "ink", "bg", "surface"].into_iter().max_by(|a, b| contrast(pack, a, bg).total_cmp(&contrast(pack, b, bg)));
        if let Some(c) = best.filter(|c| contrast(pack, c, bg) >= 4.5) {
            return c;
        }
    }
    let order: [&'static str; 6] = match tone {
        Tone::Ink => ["ink", "on_accent", "bg", "surface", "#000000", "#FFFFFF"],
        Tone::Quiet => ["muted", "ink", "on_accent", "bg", "#000000", "#FFFFFF"],
    };
    order.into_iter().find(|c| contrast(pack, c, bg) >= 4.5).unwrap_or("ink")
}

// ---------------------------------------------------------------------------------------------
// Templates
// ---------------------------------------------------------------------------------------------

fn build(id: &str, arrangement: &str, c: &mut Ctx) -> Result<El, String> {
    match id {
        "brand-kit" => brand_kit(arrangement, c),
        "app-screen" => app_screen(arrangement, c),
        "settings" => settings(arrangement, c),
        "data-view" => data_view(arrangement, c),
        _ => poster(arrangement, c),
    }
}

fn brand_kit(arrangement: &str, c: &mut Ctx) -> Result<El, String> {
    use Tone::{Ink, Quiet};
    let (p, g) = (c.p, c.g);
    let name = c.slots.text("name");
    let tagline = c.slots.text("tagline");
    let logo = area("logo", c.slots.text("logo"))?;
    let shown = c.slots.text("display");
    let own_display = shown.is_some();
    let display = text("display", shown.or_else(|| name.clone()), "display", Ink);
    let samples: Vec<(&str, El)> = [("Headline", "headline"), ("Body", "body"), ("Mono", "mono")]
        .into_iter()
        .map(|(label, role)| (label, text(role, c.slots.text(role), role, Ink)))
        .collect();
    let family = |role: &str| c.pack.typography.role(role).map(|r| r.family.clone()).unwrap_or_default();
    let display_family = family("display");
    // A family is named once, on the first role that uses it.
    let mut named = vec![display_family.clone()];
    let families: Vec<Option<String>> = ["headline", "body", "mono"]
        .map(|r| {
            let f = family(r);
            (!named.contains(&f)).then(|| {
                named.push(f.clone());
                f
            })
        })
        .to_vec();
    let tokens: Vec<String> = match c.slots.raw("colors") {
        None => [c.accent.as_str(), "surface", "bg", "ink", "muted"].map(str::to_owned).to_vec(),
        Some(_) => c.slots.list("colors", 0, 6)?.iter().filter_map(|v| copy_of(Some(v), 0)).collect(),
    };
    for t in &tokens {
        if parse_hex(c.pack.palette.get(t).unwrap_or_default()).is_none() {
            let known = crate::pack::REQUIRED_PALETTE.into_iter().chain(c.pack.palette.extra.keys().map(String::as_str));
            return Err(format!("slot 'colors' has unknown token '{t}'. Palette tokens: {}. Add one with set_token first.", names(known)));
        }
    }
    let states = c.slots.states(["Default", "Active"], 2)?;
    let part = c.slots.raw("component").cloned().unwrap_or(Value::Null);
    if let Some(bad) = part.as_object().and_then(|o| o.keys().find(|k| !["title", "value", "detail", "action"].contains(&k.as_str()))) {
        return Err(format!("slot 'component' has unknown part '{bad}'. Parts: title, value, detail, action"));
    }
    let bit = |i: usize, key: &str, role: &'static str, tone: Tone| {
        text(&format!("state{}.{key}", i + 1), copy_of(part.get(key), i), role, tone)
    };
    let state_name = |i: usize| text(&format!("state{}.name", i + 1), Some(states[i].clone()), "mono", Quiet);
    let hex = |t: &str| label(&format!("{{token.{t}}}"), "mono", Quiet);

    match arrangement {
        "mark-led" => {
            let field = col(g, vec![
                logo.grow(1.0).min_h(80.0),
                text("name", name, "headline", Ink),
                text("tagline", tagline, "body", Quiet),
            ])
            .pad(p, p)
            .fill("surface")
            .named("identity");
            let mut scale = vec![row(g, vec![label("Display", "mono", Quiet).w(0.2), display.grow(1.0)]).center()];
            for (l, s) in samples {
                scale.push(row(g, vec![label(l, "mono", Quiet).w(0.2), s.grow(1.0)]).center());
            }
            let swatches = tokens.iter().map(|t| {
                col(g * 0.3, vec![
                    El::new(Kind::Shape).h(c.h * 0.075).fill(t).stroke(c.edge("bg"), 1.0).radius(c.radius).named(format!("color.{t}")),
                    label(t, "mono", Ink),
                    hex(t),
                ])
                .grow(1.0)
            });
            let swatches = row(g * 0.6, swatches.collect()).named("colors");
            // The active card floods with the accent.
            let cards = (0..2).map(|i| {
                let bg = if i == 1 { c.accent.as_str() } else { "surface" };
                let mut button = c.button(&format!("state{}.action", i + 1), copy_of(part.get("action"), i), false, bg);
                button.stroke = Some((text_fill(c.pack, Ink, bg).to_owned(), c.line));
                col(g * 0.5, vec![
                    state_name(i),
                    bit(i, "title", "body", Ink),
                    bit(i, "value", "headline", Ink),
                    bit(i, "detail", "body", Quiet),
                    button,
                ])
                .pad(g * 0.8, g * 0.8)
                .radius(c.radius)
                .fill(bg)
                .grow(1.0)
                .named(format!("state{}", i + 1))
            });
            let cards = row(g, cards.collect()).named("states");
            let system = col(g, vec![col(g * 0.5, scale).named("type"), swatches, cards]).between().pad(p, p).grow(1.0);
            let portrait = c.w < c.h * 0.95;
            let field = if portrait { field.h(0.34) } else { field.w(0.38) };
            Ok(if portrait { col(0.0, vec![field, system]) } else { row(0.0, vec![field, system]) })
        }
        "type-led" => {
            let mut head = vec![logo.w(c.h * 0.09).h(c.h * 0.09)];
            if own_display {
                head.push(text("name", name, "body", Ink));
            }
            head.push(text("tagline", tagline, "body", Quiet).grow(1.0));
            let mut scale = Vec::new();
            for ((l, s), fam) in samples.into_iter().zip(families) {
                scale.push(c.rule("bg"));
                let mut line = vec![label(l, "mono", Quiet).w(0.14), s.grow(1.0)];
                line.extend(fam.map(|f| label(&f, "mono", Quiet)));
                scale.push(row(g, line).center().pad(g * 0.35, 0.0));
            }
            scale.push(c.rule("bg"));
            let ladder = tokens.iter().map(|t| {
                row(g, vec![label(t, "mono", Ink), hex(t)])
                    .center()
                    .between()
                    .pad(0.0, g * 0.6)
                    .fill(t)
                    .stroke(c.edge("bg"), 1.0)
                    .grow(1.0)
                    .named(format!("color.{t}"))
            });
            let ladder = col(0.0, ladder.collect()).grow(1.0).named("colors");
            // The active card keeps its ground; its edge and action take the accent.
            let cards = (0..2).map(|i| {
                let on = i == 1;
                col(g * 0.4, vec![
                    row(g * 0.5, vec![bit(i, "title", "body", Ink).grow(1.0), state_name(i)]),
                    bit(i, "value", "headline", Ink),
                    bit(i, "detail", "body", Quiet),
                    row(0.0, vec![c.button(&format!("state{}.action", i + 1), copy_of(part.get("action"), i), on, "bg")]),
                ])
                .between()
                .pad(g * 0.8, g * 0.8)
                .radius(c.radius)
                .stroke(if on { &c.accent } else { c.edge("bg") }, if on { c.line * 2.0 } else { c.line })
                .grow(1.0)
                .named(format!("state{}", i + 1))
            });
            let mut foot = vec![ladder];
            foot.extend(cards);
            Ok(col(g, vec![
                row(g, head).center(),
                col(g * 0.2, vec![hero(display), label(&format!("Display: {display_family}"), "mono", Quiet)]),
                col(0.0, scale).named("type"),
                row(g, foot).grow(1.0).named("system"),
            ])
            .pad(p, p))
        }
        _ => {
            let blocks = tokens.iter().enumerate().map(|(i, t)| {
                col(g * 0.2, vec![label(t, "mono", Ink), hex(t)])
                    .justify_end()
                    .pad(g * 0.8, g * 0.6)
                    .fill(t)
                    .grow(if i == 0 { 2.6 } else { 1.0 })
                    .named(format!("color.{t}"))
            });
            let field = row(0.0, blocks.collect()).h(0.36).named("colors");
            let identity = col(g * 0.5, vec![
                logo.grow(1.0).min_h(72.0),
                text("name", name, "headline", Ink),
                text("tagline", tagline, "body", Quiet),
            ])
            .named("identity");
            let step = |s: El, l: &str, fam: Option<String>| {
                let caption = fam.map_or(l.to_owned(), |f| format!("{l}: {f}"));
                col(g * 0.15, vec![s, label(&caption, "mono", Quiet)])
            };
            let mut scale = vec![step(display, "Display", Some(display_family))];
            scale.extend(samples.into_iter().zip(families).map(|((l, s), fam)| step(s, l, fam)));
            let scale = col(g * 0.35, scale).between().named("type");
            // Slim strips; the active one gains a wide accent edge and a surface ground.
            let strips = (0..2).map(|i| {
                let on = i == 1;
                let ground = if on { "surface" } else { "bg" };
                let edge = if on { c.accent.clone() } else { c.edge("bg").to_owned() };
                let body = col(g * 0.3, vec![
                    row(g * 0.5, vec![bit(i, "title", "body", Ink).grow(1.0), state_name(i)]),
                    bit(i, "value", "headline", Ink),
                    row(g * 0.5, vec![
                        bit(i, "detail", "body", Quiet).grow(1.0),
                        c.button(&format!("state{}.action", i + 1), copy_of(part.get("action"), i), on, ground),
                    ])
                    .center(),
                ])
                .between()
                .pad(g * 0.6, g * 0.7)
                .grow(1.0);
                let bar = El::new(Kind::Shape).w(if on { 10.0 } else { 4.0 }).fill(&edge).named(format!("state{}.edge", i + 1));
                row(0.0, vec![bar, body]).fill(ground).grow(1.0).named(format!("state{}", i + 1))
            });
            let strips = col(g, strips.collect()).named("states");
            let body = if c.w < c.h * 0.95 {
                col(p, vec![row(p, vec![identity.w(0.4), strips.grow(1.0)]).grow(1.0), scale])
            } else {
                row(p, vec![identity.w(0.22), scale.grow(1.0), strips.w(0.34)])
            };
            Ok(col(0.0, vec![field, body.pad(p * 0.8, p).grow(1.0)]))
        }
    }
}

fn pair(v: &Value, key: &str, state: usize) -> Copy {
    copy_of(v.get(key), state)
}

fn app_screen(arrangement: &str, c: &mut Ctx) -> Result<El, String> {
    let states = c.slots.states(["Idle", "Active"], 1)?;
    if states.len() == 1 {
        return screen(arrangement, c, 0, false, "");
    }
    let (p, g) = (c.p, c.g);
    // Wide screens stack on a tall board; the narrow readout panel sits side by side.
    let side = c.w >= c.h * if arrangement == "stack" { 0.6 } else { 1.1 };
    // Each screen is half the board, so its own margins come from that half.
    let mut screens = Vec::new();
    for (i, s) in states.iter().enumerate() {
        let prefix = format!("state{}.", i + 1);
        c.p = p * 0.6;
        c.g = g * 0.75;
        let edge = c.edge("bg");
        let body = screen(arrangement, c, i, i == 1, &prefix)?.fill("bg").stroke(edge, 1.0).radius(c.radius).grow(1.0).named(format!("state{}", i + 1));
        screens.push(col(g * 0.4, vec![text(&format!("{prefix}name"), Some(s.clone()), "mono", Tone::Quiet), body]).grow(1.0));
    }
    (c.p, c.g) = (p, g);
    let board = if side { row(p, screens) } else { col(p, screens) };
    Ok(board.pad(p, p))
}

fn screen(arrangement: &str, c: &mut Ctx, i: usize, on: bool, prefix: &str) -> Result<El, String> {
    use Tone::{Ink, Quiet};
    let (p, g) = (c.p, c.g);
    let n = |k: &str| format!("{prefix}{k}");
    let title = text(&n("title"), c.slots.per_state("title", i), "headline", Ink);
    let context = text(&n("context"), c.slots.per_state("context", i), "body", Quiet);
    let status = text(&n("status"), c.slots.per_state("status", i), "mono", if on { Ink } else { Quiet });
    let action = c.slots.per_state("action", i);
    let action = c.button(&n("action"), action, on, "bg");
    let work = area("work", c.slots.per_state("work", i))?.named(n("work")).fill("surface").radius(c.radius).min_h(72.0).grow(1.0);
    let controls = c.slots.list("controls", 3, 6)?;
    let control = |k: usize, v: &Value, stacked: bool| {
        let l = text(&n(&format!("control{}.label", k + 1)), pair(v, "label", i), "body", Quiet);
        let val = text(&n(&format!("control{}.value", k + 1)), pair(v, "value", i), "body", Ink);
        if stacked { col(g * 0.2, vec![l, val]).grow(1.0) } else { row(g * 0.5, vec![l.grow(1.0), val]) }
    };
    let live = |c: &Ctx| El::new(Kind::Shape).h(c.line * 2.0).fill(if on { &c.accent } else { c.edge("bg") });
    Ok(match arrangement {
        "rail" => {
            let nav = c.slots.list("nav", 4, 7)?;
            let mut items = vec![col(0.0, vec![title]).pad(g * 0.3, g * 0.5)];
            for (k, v) in nav.iter().enumerate() {
                let item = row(0.0, vec![text(&n(&format!("nav{}", k + 1)), copy_of(Some(v), 0), "body", if k == 0 { Ink } else { Quiet })])
                    .pad(g * 0.35, g * 0.5)
                    .radius(c.radius);
                items.push(if k == 0 { item.fill("bg") } else { item });
            }
            let nav = col(g * 0.3, items).pad(p, p * 0.6).fill("surface").w(0.3).named(n("nav"));
            let strip = row(g, controls.iter().enumerate().map(|(k, v)| control(k, v, true)).collect()).named(n("controls"));
            let main = col(g, vec![
                row(g, vec![context.grow(1.0), status]),
                live(c),
                work,
                strip,
                row(0.0, vec![action]).justify_end(),
            ])
            .pad(p, p)
            .grow(1.0);
            row(0.0, vec![nav, main])
        }
        "inspector" => {
            let bar = row(g, vec![title.grow(1.0), status, action]).center().pad(p * 0.6, p);
            let mut side = vec![context];
            for (k, v) in controls.iter().enumerate() {
                side.push(c.rule("bg"));
                side.push(control(k, v, true).grow(0.0));
            }
            let side = col(g * 0.6, side).w(0.32).named(n("controls"));
            col(0.0, vec![bar, live(c), row(p, vec![work, side]).pad(p, p).grow(1.0)])
        }
        _ => {
            let value = text(&n("value"), c.slots.per_state("value", i), "display", Ink);
            let rows = controls.iter().enumerate().flat_map(|(k, v)| [c.rule("bg"), control(k, v, false).pad(g * 0.4, 0.0)]);
            let rows = col(0.0, rows.collect()).named(n("controls"));
            col(g, vec![
                row(g, vec![title.grow(1.0), status]).center(),
                live(c),
                col(g * 0.2, vec![value, context]),
                work,
                rows,
                action,
            ])
            .pad(p, p)
        }
    })
}

fn settings(arrangement: &str, c: &mut Ctx) -> Result<El, String> {
    use Tone::{Ink, Quiet};
    let (p, g) = (c.p, c.g);
    let title = text("title", c.slots.text("title"), "headline", Ink);
    let intro = text("intro", c.slots.text("intro"), "body", Quiet);
    let fields = c.slots.list("fields", 3, 10)?;
    let (save, cancel) = (c.slots.text("save"), c.slots.text("cancel"));
    let (save, cancel) = (c.button("save", save, true, "bg"), c.button("cancel", cancel, false, "bg"));
    let control = |k: usize, v: &Value| {
        let name = format!("field{}.value", k + 1);
        if let Some(on) = v.get("value").and_then(Value::as_bool) {
            let knob = El::new(Kind::Shape).w(20.0).h(20.0).radius(10.0);
            let track = row(0.0, vec![knob.fill(if on { text_fill(c.pack, Ink, &c.accent) } else { "muted" })]).center().w(48.0).h(28.0).pad(0.0, 4.0).radius(14.0).named(name);
            return if on { track.fill(&c.accent).justify_end() } else { track.stroke("muted", c.line) };
        }
        row(0.0, vec![text(&name, pair(v, "value", 0), "body", Ink)])
            .center()
            .pad(g * 0.4, g * 0.6)
            .fill("surface")
            .stroke(c.edge("bg"), c.line)
            .radius(c.radius)
            .named(format!("{name}-control"))
    };
    let caption = |k: usize, v: &Value| {
        let mut t = vec![text(&format!("field{}.label", k + 1), pair(v, "label", 0), "body", Ink)];
        if let Some(hint) = pair(v, "hint", 0) {
            t.push(text(&format!("field{}.hint", k + 1), Some(hint), "mono", Quiet));
        }
        col(g * 0.15, t)
    };
    Ok(if arrangement == "split" {
        let left = col(g, vec![col(g * 0.6, vec![title, intro]), col(g * 0.5, vec![save, cancel]).named("actions")]).between().w(0.3);
        let right = fields.iter().enumerate().map(|(k, v)| {
            if v.get("value").is_some_and(Value::is_boolean) {
                row(g, vec![caption(k, v).grow(1.0), control(k, v)]).center()
            } else {
                col(g * 0.3, vec![caption(k, v), control(k, v)])
            }
            .named(format!("field{}", k + 1))
        });
        let right = col(g, right.collect()).pad(0.0, 0.0).grow(1.0).named("fields");
        row(p, vec![left, c.vrule("bg"), right]).pad(p, p)
    } else {
        let mut rows = Vec::new();
        for (k, v) in fields.iter().enumerate() {
            let slot = control(k, v);
            let slot = if v.get("value").is_some_and(Value::is_boolean) { slot } else { slot.w(0.42) };
            rows.push(c.rule("bg"));
            rows.push(row(g, vec![caption(k, v).grow(1.0), slot]).center().pad(g * 0.5, 0.0).named(format!("field{}", k + 1)));
        }
        rows.push(c.rule("bg"));
        col(p * 0.8, vec![
            col(g * 0.4, vec![title, intro]),
            col(0.0, rows).grow(1.0).named("fields"),
            row(g * 0.6, vec![cancel, save]).justify_end().named("actions"),
        ])
        .pad(p, p)
    })
}

fn data_view(arrangement: &str, c: &mut Ctx) -> Result<El, String> {
    use Tone::{Ink, Quiet};
    let (p, g) = (c.p, c.g);
    let title = text("title", c.slots.text("title"), "headline", Ink);
    let note = text("note", c.slots.text("note"), "body", Quiet);
    let chart = area("chart", c.slots.text("chart"))?.min_h(120.0).grow(1.0);
    let metrics = c.slots.list("metrics", 2, 4)?;
    let columns = c.slots.list("columns", 2, 5)?;
    let rows = c.slots.list("rows", 3, 10)?;
    let metrics = row(p, metrics.iter().enumerate().map(|(k, v)| {
        col(g * 0.15, vec![
            text(&format!("metric{}.value", k + 1), pair(v, "value", 0), "headline", Ink),
            text(&format!("metric{}.label", k + 1), pair(v, "label", 0), "body", Quiet),
        ])
    }).collect()).named("metrics");
    // First column reads left, figures align right.
    let line = |cells: Vec<El>| {
        row(g, cells.into_iter().enumerate().map(|(k, t)| {
            let cell = row(0.0, vec![t]).grow(1.0);
            if k == 0 { cell } else { cell.justify_end() }
        }).collect())
        .pad(g * 0.3, 0.0)
    };
    let mut table = vec![line(columns.iter().enumerate().map(|(k, v)| text(&format!("column{}", k + 1), copy_of(Some(v), 0), "body", Quiet)).collect())];
    for (r, v) in rows.iter().enumerate() {
        if v.as_array().is_some_and(|a| a.len() != columns.len()) {
            return Err(format!("slot 'rows' item {} has {} cells for {} columns", r + 1, v.as_array().map_or(0, Vec::len), columns.len()));
        }
        table.push(c.rule("bg"));
        table.push(line((0..columns.len()).map(|k| text(&format!("row{}.cell{}", r + 1, k + 1), copy_of(v.get(k), 0), "body", Ink)).collect()));
    }
    let table = col(0.0, table).named("table");
    Ok(if arrangement == "chart-led" {
        col(p * 0.7, vec![
            row(p, vec![col(g * 0.4, vec![title, note]).grow(1.0), metrics]),
            chart,
            table,
        ])
        .pad(p, p)
    } else {
        let left = col(p * 0.7, vec![col(g * 0.4, vec![title, note]), table]).between().pad(p, p).w(0.4);
        let right = col(p * 0.7, vec![metrics, chart]).pad(p, p).fill("surface").grow(1.0).named("figures");
        row(0.0, vec![left, right])
    })
}

fn poster(arrangement: &str, c: &mut Ctx) -> Result<El, String> {
    use Tone::{Ink, Quiet};
    let (p, g) = (c.p, c.g);
    let title = hero(text("title", c.slots.text("title"), "display", Ink));
    let subtitle = text("subtitle", c.slots.text("subtitle"), "body", Ink);
    let art = area("art", c.slots.text("art"))?.min_h(c.h * 0.3).grow(1.0);
    let details: Vec<El> = c.slots.list("details", 2, 4)?.iter().enumerate()
        .map(|(k, v)| text(&format!("detail{}", k + 1), copy_of(Some(v), 0), "mono", Quiet))
        .collect();
    Ok(if arrangement == "title-base" {
        col(g, vec![art, title, row(p, vec![subtitle.grow(1.2), col(g * 0.3, details).grow(1.0).named("details")])]).pad(p, p)
    } else {
        let rail = col(g, vec![subtitle, col(g * 0.4, details).named("details")]).between().w(0.26);
        col(p, vec![title, row(p, vec![rail, c.vrule("bg"), art]).grow(1.0)]).pad(p, p)
    })
}

// ---------------------------------------------------------------------------------------------
// Layout
// ---------------------------------------------------------------------------------------------

/// Role sizes in use, stepped down together when the pack's own sizes do not fit.
#[derive(Clone, Copy)]
struct Sizes {
    fit: f64,
    hero: f64,
}

type Measured = Result<(f64, f64), String>;

struct Solver<'a> {
    pack: &'a StylePack,
    cache: RefCell<HashMap<(String, &'static str, i64, i64), Measured>>,
}

impl Solver<'_> {
    fn role_px(&self, role: &str) -> f64 {
        self.pack.typography.role(role).map_or(16.0, |r| num(&r.size_px))
    }

    fn px(&self, role: &'static str, hero: bool, s: Sizes) -> f64 {
        let base = self.role_px(role);
        if hero && s.hero > 1.0 {
            return (base * s.hero).round();
        }
        let floor = match role {
            "display" => 34.0,
            "headline" => 21.0,
            "body" => 14.0,
            _ => 12.0,
        };
        if base <= floor || s.fit >= 1.0 { base } else { (floor + (base - floor) * s.fit).round() }
    }

    fn measure(&self, content: &str, role: &'static str, px: f64, width: Option<f64>) -> Measured {
        let key = (content.to_owned(), role, (px * 100.0) as i64, width.map_or(-1, |w| (w * 100.0) as i64));
        if let Some(m) = self.cache.borrow().get(&key) {
            return m.clone();
        }
        // The drawn width leaves out side bearings, so wrapping at exactly that width would break
        // a line that fits.
        if let Some(w) = width
            && let Ok(natural) = self.measure(content, role, px, None)
            && w >= natural.0 - 0.01
        {
            return Ok(natural);
        }
        let overrides = crate::lettering::TextOverrides {
            size_px: Some(px as f32),
            max_width: width.map(|w| w.max(8.0) as f32),
            box_mode: if width.is_some() { crate::lettering::TextBoxMode::AutoHeight } else { Default::default() },
            ..Default::default()
        };
        let t = crate::lettering::Text { content: content.to_owned(), role: role.to_owned(), family: None, overrides: Some(overrides) };
        let m = t.outline_with_box(self.pack).map(|(_, [w, h])| (w, h));
        self.cache.borrow_mut().insert(key, m.clone());
        m
    }

    fn solve(&self, root: &El, w: f64, h: f64, s: Sizes) -> Result<Placed, String> {
        let mut tree: taffy::TaffyTree<(String, &'static str, f64)> = taffy::TaffyTree::new();
        tree.disable_rounding();
        let err = |e| format!("Layout engine error: {e}");
        let id = self.node(&mut tree, root, true, Some((w, h)), s)?;
        tree.compute_layout_with_measure(id, taffy::Size::MAX_CONTENT, |input, _, ctx, style| {
            taffy::compute_leaf_layout(input, style, |_, _| 0.0, |known, avail| {
                let Some((content, role, px)) = ctx else {
                    return taffy::Size::ZERO;
                };
                let width = known.width.or(match avail.width {
                    taffy::AvailableSpace::Definite(v) => Some(v),
                    taffy::AvailableSpace::MinContent => Some(8.0),
                    taffy::AvailableSpace::MaxContent => None,
                });
                let (tw, th) = self.measure(content, role, *px, width.map(f64::from)).unwrap_or((0.0, 0.0));
                taffy::Size {
                    width: known.width.unwrap_or(tw.ceil() as f32),
                    height: known.height.unwrap_or(th.ceil() as f32),
                }
            })
        })
        .map_err(err)?;
        Self::place(&tree, id, root, 0.0, 0.0)
    }

    fn node(
        &self,
        tree: &mut taffy::TaffyTree<(String, &'static str, f64)>,
        el: &El,
        parent_row: bool,
        fixed: Option<(f64, f64)>,
        s: Sizes,
    ) -> Result<taffy::NodeId, String> {
        let dim = |v: Option<f64>| match v {
            None => taffy::Dimension::auto(),
            Some(f) if f <= 1.0 => taffy::Dimension::percent(f as f32),
            Some(v) => taffy::Dimension::length(v as f32),
        };
        let len = |v: f64| taffy::LengthPercentage::length(v as f32);
        let (w, h) = fixed.map_or((el.w, el.h), |(w, h)| (Some(w), Some(h)));
        let main_fixed = if parent_row { w.is_some() } else { h.is_some() };
        // A hairline's height is a pixel length even at 1.
        let h_dim = if matches!(el.kind, Kind::Shape) { h.map_or(taffy::Dimension::auto(), |v| taffy::Dimension::length(v as f32)) } else { dim(h) };
        let style = taffy::Style {
            display: taffy::Display::Flex,
            flex_direction: if el.row { taffy::FlexDirection::Row } else { taffy::FlexDirection::Column },
            align_items: el.align,
            justify_content: el.justify,
            gap: taffy::Size { width: len(el.gap), height: len(el.gap) },
            padding: taffy::Rect { top: len(el.pad[0]), right: len(el.pad[1]), bottom: len(el.pad[2]), left: len(el.pad[3]) },
            size: taffy::Size { width: dim(w), height: h_dim },
            min_size: taffy::Size { width: taffy::LengthPercentageAuto::length(0.0), height: taffy::LengthPercentageAuto::length(el.min_h as f32) },
            flex_grow: el.grow as f32,
            // Growing items share the row by weight; in a column they start from their content.
            flex_basis: if el.grow > 0.0 && parent_row { taffy::Dimension::length(0.0) } else { taffy::Dimension::auto() },
            flex_shrink: if main_fixed || !parent_row { 0.0 } else { 1.0 },
            ..Default::default()
        };
        if let Kind::Text { content, role, hero, .. } = &el.kind {
            let ctx = (content.clone(), *role, self.px(role, *hero, s));
            self.measure(content, role, ctx.2, None)?;
            return tree.new_leaf_with_context(style, ctx).map_err(|e| format!("Layout engine error: {e}"));
        }
        let kids = el.kids.iter().map(|k| self.node(tree, k, el.row, None, s)).collect::<Result<Vec<_>, _>>()?;
        tree.new_with_children(style, &kids).map_err(|e| format!("Layout engine error: {e}"))
    }

    fn place(tree: &taffy::TaffyTree<(String, &'static str, f64)>, id: taffy::NodeId, el: &El, x: f64, y: f64) -> Result<Placed, String> {
        let l = tree.layout(id).map_err(|e| format!("Layout engine error: {e}"))?;
        let (x, y) = (x + f64::from(l.location.x), y + f64::from(l.location.y));
        let ids = tree.children(id).map_err(|e| format!("Layout engine error: {e}"))?;
        let kids = ids.into_iter().zip(&el.kids).map(|(k, e)| Self::place(tree, k, e, x, y)).collect::<Result<_, _>>()?;
        Ok(Placed { x, y, w: f64::from(l.size.width), h: f64::from(l.size.height), kids })
    }

    /// The first element that spills out of its box, by name.
    fn spill(&self, el: &El, at: &Placed, s: Sizes, page_h: f64) -> Option<String> {
        let name = |e: &El| match (&e.name, &e.kind) {
            (Some(n), _) => n.clone(),
            (None, Kind::Text { content, .. }) => content.clone(),
            _ => "layout".into(),
        };
        for (k, p) in el.kids.iter().zip(&at.kids) {
            let inside = p.x >= at.x + el.pad[3] - 0.6
                && p.y >= at.y + el.pad[0] - 0.6
                && p.x + p.w <= at.x + at.w - el.pad[1] + 0.6
                && p.y + p.h <= at.y + at.h - el.pad[2] + 0.6;
            if !inside {
                return Some(name(k));
            }
            if let Kind::Text { content, role, hero, .. } = &k.kind {
                let px = self.px(role, *hero, s);
                let (tw, th) = self.measure(content, role, px, Some(p.w)).unwrap_or((f64::MAX, f64::MAX));
                let lines = th / (px * self.pack.typography.role(role).map_or(1.2, |r| num(&r.line_height)));
                let big = *hero && s.hero > 1.0 && (lines > 3.2 || th > page_h * 0.5);
                if tw > p.w + 0.6 || th > p.h + 1.0 || big || p.w < 1.0 {
                    return Some(name(k));
                }
            }
            if let Some(n) = self.spill(k, p, s, page_h) {
                return Some(n);
            }
        }
        None
    }

    fn fit(&self, root: &El, w: f64, h: f64) -> Result<(Placed, Sizes), String> {
        // A leading line grows first at the role sizes, then with quieter supporting type.
        let grown = [(1.0, 3.0), (1.0, 2.6), (1.0, 2.2), (1.0, 1.9), (1.0, 1.6), (0.5, 2.2), (0.5, 1.9), (0.5, 1.6), (0.5, 1.4), (1.0, 1.2)]
            .map(|(fit, hero)| Sizes { fit, hero });
        let steps = (0..=10).rev().map(|i| Sizes { fit: f64::from(i) / 10.0, hero: 1.0 });
        let has_hero = has_hero(root);
        let mut last = String::new();
        for s in grown.into_iter().filter(|_| has_hero).chain(steps) {
            let at = self.solve(root, w, h, s)?;
            match self.spill(root, &at, s, h) {
                None => return Ok((at, s)),
                Some(n) => last = n,
            }
        }
        Err(format!("content does not fit {w:.0}x{h:.0} even at the smallest type (first at '{last}'). Shorten it, use fewer items, or use a larger size or another arrangement"))
    }
}

fn has_hero(el: &El) -> bool {
    matches!(el.kind, Kind::Text { hero: true, .. }) || el.kids.iter().any(has_hero)
}

struct Placed {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    kids: Vec<Placed>,
}

// ---------------------------------------------------------------------------------------------
// Lowering
// ---------------------------------------------------------------------------------------------

/// What one starter op becomes: ops to run, SVG areas to centre afterwards, and the reply entry.
pub(crate) struct Lowered {
    pub ops: Vec<Value>,
    pub svg_areas: Vec<String>,
    pub report: Value,
    pub warnings: Vec<String>,
}

struct Emit<'a> {
    solver: &'a Solver<'a>,
    sizes: Sizes,
    prefix: String,
    origin: (f64, f64),
    ops: Vec<Value>,
    svg_areas: Vec<String>,
    unfilled: Vec<String>,
    count: usize,
}

fn r2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

impl Emit<'_> {
    fn el(&mut self, el: &El, at: &Placed, parent: &str, parent_w: Option<f64>, ground: &str) {
        self.count += 1;
        let named = el.name.as_ref().map(|n| format!("{}.{n}", self.prefix));
        let key = named.clone().unwrap_or_else(|| format!("{}.part{}", self.prefix, self.count));
        if el.unfilled {
            self.unfilled.push(key.clone());
        }
        let mut op = json!({
            "label": key, "parent": parent, "relative": false,
            "x": r2(self.origin.0 + at.x), "y": r2(self.origin.1 + at.y),
        });
        // Only named parts reach the reply's refs; helpers are still addressable by label.
        if named.is_some() {
            op["ref"] = json!(key);
        }
        if let Some((color, width)) = &el.stroke {
            op["stroke"] = json!({ "color": color, "width": width });
        }
        if let Kind::Text { content, role, tone, hero } = &el.kind {
            op["op"] = json!("add_text");
            op["content"] = json!(content);
            op["role"] = json!(role);
            op["fill"] = json!(text_fill(self.solver.pack, *tone, ground));
            let px = self.solver.px(role, *hero, self.sizes);
            if (px - self.solver.role_px(role)).abs() > 0.01 {
                op["fontSize"] = json!(px);
            }
            // Text that sets its own width in a row stays auto-width; the rest wraps at its column.
            let natural = self.solver.measure(content, role, px, None).map_or(0.0, |m| m.0);
            let snug = |w: f64| w >= natural - 0.6 && w < natural + px * 0.2;
            match parent_w {
                Some(w) if !snug(w) => op["maxWidth"] = json!(r2(w)),
                None if natural > at.w + 0.6 => op["maxWidth"] = json!(r2(at.w)),
                _ => {}
            }
            self.ops.push(op);
            return;
        }
        op["width"] = json!(r2(at.w.max(1.0)));
        op["height"] = json!(r2(at.h.max(1.0)));
        op["fill"] = json!(el.fill.as_deref().unwrap_or("transparent"));
        if el.radius > 0.0 {
            op["cornerRadius"] = json!(el.radius.min(at.w * 0.5).min(at.h * 0.5));
        }
        if matches!(el.kind, Kind::Shape) {
            op["op"] = json!("add_shape");
            self.ops.push(op);
            return;
        }
        op["op"] = json!("add_frame");
        if let Kind::Area(svg) = &el.kind {
            self.ops.push(op);
            if let Some(svg) = svg {
                let inset = if el.fill.is_some() { at.w.min(at.h) * 0.08 } else { 0.0 };
                self.ops.push(json!({
                    "op": "import_svg", "svg": svg, "parent": key, "relative": false, "label": format!("{key}.art"),
                    "x": r2(self.origin.0 + at.x), "y": r2(self.origin.1 + at.y),
                    "width": r2(at.w - inset * 2.0), "height": r2(at.h - inset * 2.0),
                }));
                self.svg_areas.push(key);
            }
            return;
        }
        op["flow"] = flow(el, at);
        self.ops.push(op);
        self.kids(el, at, &key, el.fill.as_deref().unwrap_or(ground));
    }

    fn kids(&mut self, el: &El, at: &Placed, key: &str, ground: &str) {
        for (k, p) in el.kids.iter().zip(&at.kids) {
            let col_w = (!el.row).then_some(at.w - el.pad[1] - el.pad[3]);
            self.el(k, p, key, col_w, ground);
        }
    }
}

fn flow(el: &El, at: &Placed) -> Value {
    use taffy::{AlignItems, JustifyContent};
    // Stretch only where every child already spans the box, so a later reflow keeps set sizes.
    let inner = if el.row { at.h - el.pad[0] - el.pad[2] } else { at.w - el.pad[1] - el.pad[3] };
    let spans = el.kids.iter().zip(&at.kids).all(|(k, p)| k.is_text() || ((if el.row { p.h } else { p.w }) - inner).abs() < 0.6);
    json!({
        "axis": if el.row { "row" } else { "column" },
        "gap": r2(el.gap),
        "paddingSides": el.pad.map(r2),
        "align": match el.align {
            AlignItems::CENTER => "center",
            _ if spans => "stretch",
            _ => "start",
        },
        "justify": match el.justify {
            JustifyContent::SPACE_BETWEEN => "space_between",
            JustifyContent::FLEX_END => "end",
            JustifyContent::CENTER => "center",
            _ => "start",
        },
    })
}

/// Stable text hash (FNV-1a), so the same project keeps its arrangement.
fn hash(parts: &[&str]) -> u64 {
    parts.iter().flat_map(|p| p.bytes().chain([0])).fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// Turns one starter op into ordinary ops. `parent_origin` is added when the op is parent-relative.
pub(crate) fn lower(scene: &Scene, pack: &StylePack, op: &Value, parent_origin: (f64, f64)) -> Result<Lowered, String> {
    let id = op.get("vesselId").or_else(|| op.get("vessel_id")).and_then(Value::as_str).unwrap_or_default();
    let starter = STARTERS.iter().find(|s| s.id == id).ok_or_else(|| format!("Unknown starter '{id}'. Starters: {}", names(ids())))?;
    let at_err = |e: String| format!("{id}: {e}");
    const FIELDS: [&str; 14] = [
        "op", "vesselId", "vessel_id", "arrangement", "x", "y", "width", "height", "slots", "accent", "ref", "label", "parent", "relative",
    ];
    let mut warnings: Vec<String> = Vec::new();
    let unknown: Vec<&str> = op.as_object().into_iter().flat_map(|o| o.keys()).map(String::as_str).filter(|k| !FIELDS.contains(k)).collect();
    if !unknown.is_empty() {
        warnings.push(format!("{id} ignored unrecognized field(s): {}. Copy goes in 'slots'", names(unknown)));
    }

    let dim = |k: &str| op.get(k).and_then(Value::as_f64).filter(|v| v.is_finite() && *v > 0.0 && *v <= 16_384.0);
    let (Some(w), Some(h)) = (dim("width"), dim("height")) else {
        return Err(at_err("needs positive 'width' and 'height'".into()));
    };
    let origin = |k: &str| op.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    let origin = (origin("x") + parent_origin.0, origin("y") + parent_origin.1);
    let empty = Map::new();
    let slots = match op.get("slots") {
        None | Some(Value::Null) => &empty,
        Some(v) => v.as_object().ok_or_else(|| at_err("'slots' must be an object".into()))?,
    };
    let slot_names = || names(starter.slots.iter().map(|s| s.0));
    if let Some(bad) = slots.keys().find(|k| !starter.slots.iter().any(|(n, _)| n == k)) {
        return Err(at_err(format!("unknown slot '{bad}'. Slots: {}", slot_names())));
    }
    let accent = op.get("accent").and_then(Value::as_str).unwrap_or("accent");
    if parse_hex(pack.palette.get(accent).unwrap_or_default()).is_none() {
        return Err(at_err(format!("'accent' must be a palette token name (got '{accent}')")));
    }

    let p = (w.min(h) * 0.055).clamp(14.0, 120.0).round();
    let attempt = |arrangement: &str| -> Result<(El, Vec<String>), String> {
        let mut c = Ctx {
            pack,
            slots: Slots { map: slots, used: BTreeSet::new() },
            accent: accent.to_owned(),
            w,
            h,
            p,
            g: (p * 0.5).round(),
            radius: num(&pack.layout.radius_px).clamp(0.0, 24.0),
            line: num(&pack.layout.stroke_px).clamp(1.0, 2.0),
        };
        let root = build(id, arrangement, &mut c)?;
        let unused = slots.keys().filter(|k| !c.slots.used.contains(*k)).cloned().collect();
        Ok((root, unused))
    };
    let solver = Solver { pack, cache: RefCell::default() };
    let small = |min: (f64, f64)| w < min.0 || h < min.1;
    let asked = op.get("arrangement").and_then(Value::as_str).filter(|a| !a.is_empty());
    let (arrangement, why, root, unused, (at, sizes)) = if let Some(name) = asked {
        let Some(&(name, _, min)) = starter.arrangements.iter().find(|a| a.0 == name) else {
            return Err(at_err(format!("unknown arrangement '{name}'. Arrangements: {}", names(starter.arrangements.iter().map(|a| a.0)))));
        };
        if small(min) {
            return Err(at_err(format!("'{name}' needs at least {:.0}x{:.0}", min.0, min.1)));
        }
        let (root, unused) = attempt(name).map_err(at_err)?;
        let fit = solver.fit(&root, w, h).map_err(at_err)?;
        (name, "requested", root, unused, fit)
    } else {
        // Keep the arrangements that use the most of the content and fit, then let the project decide.
        let mut options = Vec::new();
        let mut error = format!("{w:.0}x{h:.0} is too small. Smallest sizes: {}", starter.arrangements.iter().map(|a| format!("{} {:.0}x{:.0}", a.0, a.2.0, a.2.1)).collect::<Vec<_>>().join(", "));
        for &(name, _, min) in starter.arrangements {
            if small(min) {
                continue;
            }
            match attempt(name).and_then(|(root, unused)| Ok((name, solver.fit(&root, w, h)?, root, unused))) {
                Ok(o) => options.push(o),
                Err(e) => error = e,
            }
        }
        let least = options.iter().map(|o| o.3.len()).min().ok_or_else(|| at_err(error))?;
        options.retain(|o| o.3.len() == least);
        let copy = ["name", "title", "tagline", "subtitle"].map(|k| slots.get(k).and_then(Value::as_str).unwrap_or_default());
        let seed = [pack.name.as_str(), pack.typography.display.family.as_str(), pack.palette.get(accent).unwrap_or_default(), copy[0], copy[1], copy[2], copy[3]];
        let pick = (hash(&seed) >> 16) as usize % options.len();
        let (name, fit, root, unused) = options.swap_remove(pick);
        (name, "chosen from the project's identity and content", root, unused, fit)
    };

    let prefix = match op.get("ref").and_then(Value::as_str).map(str::trim).filter(|r| !r.is_empty()) {
        Some(r) if taken(scene, r) => return Err(at_err(format!("ref '{r}' already names layers on this page. Use another ref"))),
        Some(r) => r.to_owned(),
        None => (1..).map(|n| if n == 1 { id.to_owned() } else { format!("{id}-{n}") }).find(|r| !taken(scene, r)).unwrap_or_default(),
    };
    let mut top = json!({
        "op": "add_frame", "ref": prefix, "label": op.get("label").and_then(Value::as_str).unwrap_or(&prefix), "relative": false,
        "x": origin.0, "y": origin.1, "width": w, "height": h, "fill": "bg", "clipContent": true,
        "frameClass": if id == "poster" { "message" } else { "reading" }, "flow": flow(&root, &at),
    });
    if let Some(parent) = op.get("parent").filter(|p| p.is_string()) {
        top["parent"] = parent.clone();
    }
    let mut e = Emit { solver: &solver, sizes, prefix: prefix.clone(), origin, ops: vec![top], svg_areas: Vec::new(), unfilled: Vec::new(), count: 0 };
    e.kids(&root, &at, &prefix, "bg");

    if !e.unfilled.is_empty() {
        warnings.push(format!("'{prefix}' is not finished: {} unfilled slot(s) show [bracketed] text or an empty frame: {}. Fill, redraw or delete each one.", e.unfilled.len(), names(e.unfilled.iter().map(String::as_str))));
    }
    if !unused.is_empty() {
        warnings.push(format!("'{prefix}' did not draw slot(s) {}: '{arrangement}' has no place for them.", names(unused.iter().map(String::as_str))));
    }
    let mut report = json!({
        "ref": prefix, "starter": id, "arrangement": arrangement, "arrangementReason": why,
        "otherArrangements": starter.arrangements.iter().map(|a| a.0).filter(|a| *a != arrangement).collect::<Vec<_>>(),
        "unfilled": e.unfilled,
    });
    if !unused.is_empty() {
        report["unused"] = json!(unused);
    }
    if sizes.fit < 1.0 {
        let mut px = BTreeMap::new();
        roles(&root, &mut |r| {
            px.insert(r, solver.px(r, false, sizes));
        });
        report["typeSizes"] = json!(px);
        warnings.push(format!("'{prefix}' uses smaller type than the project's roles so it fits {w:.0}x{h:.0} (see typeSizes). To bind type to the roles again, set typography.<role>.size_px to those sizes before this op."));
    }
    Ok(Lowered { ops: e.ops, svg_areas: e.svg_areas, report, warnings })
}

fn roles(el: &El, f: &mut impl FnMut(&'static str)) {
    if let Kind::Text { role, .. } = el.kind {
        f(role);
    }
    el.kids.iter().for_each(|k| roles(k, f));
}

fn taken(scene: &Scene, prefix: &str) -> bool {
    scene.nodes.values().any(|n| n.label().strip_prefix(prefix).is_some_and(|r| r.is_empty() || r.starts_with('.')))
}

/// Centres imported SVG in its slot and swaps fills that match a palette colour for the token.
pub(crate) fn settle_svg(scene: &mut Scene, pack: &StylePack, area: Id, accent: &str) {
    let kids: Vec<Id> = scene.order.iter().copied().filter(|&k| scene.nodes[k].parent == Some(area)).collect();
    let Some(b) = kids.iter().map(|&k| scene.nodes[k].bounds()).reduce(|a, b| a.union(b)) else {
        return;
    };
    let d = scene.nodes[area].bounds().center() - b.center();
    let tokens: Vec<(&str, [u8; 3])> = std::iter::once(accent)
        .chain(crate::pack::REQUIRED_PALETTE)
        .chain(pack.palette.extra.keys().map(String::as_str))
        .filter_map(|t| Some((t, parse_hex(pack.palette.get(t)?)?)))
        .collect();
    let bind = |c: &mut String| {
        if let Some((t, _)) = parse_hex(c).and_then(|rgb| tokens.iter().find(|t| t.1 == rgb)) {
            *c = (*t).to_owned();
        }
    };
    for k in kids {
        let n = &mut scene.nodes[k];
        n.x += d.x;
        n.y += d.y;
        bind(&mut n.fill);
        if let Some(s) = n.stroke.as_mut() {
            bind(&mut s.color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::{editorial_warm, paper_daylight, studio_slate};

    fn filled(id: &str) -> Value {
        let svg = "<svg viewBox='0 0 40 40'><path d='M0 0H40V40H0Z' fill='#112233'/></svg>";
        match id {
            "brand-kit" => json!({ "name": "Kestrel Audio", "tagline": "Monitor calibration hardware", "logo": svg, "display": "Hear the room", "headline": "Flat to 20 hertz", "body": "Measure, correct, listen again.", "mono": "K-20 48 kHz",
                "component": { "title": "Left monitor", "value": ["Not measured", "Measuring"], "detail": "Nearfield, 1.2 m", "action": ["Measure", "Stop"] } }),
            "app-screen" => json!({ "title": "Recorder", "context": "Studio B", "status": ["Ready", "Recording"], "value": ["00:00", "04:12"], "nav": ["Takes", "Inputs", "Export"], "work": svg,
                "controls": [{ "label": "Input", "value": "Mic 1" }, { "label": "Gain", "value": "12 dB" }], "action": ["Record", "Stop"] }),
            "settings" => json!({ "title": "Notifications", "intro": "Choose what reaches you.", "save": "Save", "cancel": "Discard",
                "fields": [{ "label": "Email", "value": "ada@example.com" }, { "label": "Weekly summary", "value": true, "hint": "Mondays" }, { "label": "Sounds", "value": false }] }),
            "data-view" => json!({ "title": "Water use", "note": "Litres per day", "metrics": [{ "label": "Average", "value": "142" }, { "label": "Peak", "value": "210" }], "chart": svg,
                "columns": ["Day", "Litres"], "rows": [["Monday", "131"], ["Tuesday", "142"], ["Wednesday", "210"]] }),
            _ => json!({ "title": "Night Swim", "subtitle": "Open water after dark", "details": ["14 August", "North pier"], "art": svg }),
        }
    }

    fn op(id: &str, arrangement: Option<&str>, size: (f64, f64), slots: Value) -> Value {
        let mut o = json!({ "op": "instantiate_vessel", "vesselId": id, "ref": "s", "width": size.0, "height": size.1, "slots": slots });
        if let Some(a) = arrangement {
            o["arrangement"] = json!(a);
        }
        o
    }

    fn low(pack: &StylePack, o: &Value) -> Result<Lowered, String> {
        lower(&Scene::default(), pack, o, (0.0, 0.0))
    }

    #[test]
    fn every_starter_offers_different_arrangements_that_use_every_slot_between_them() {
        assert!(STARTERS.iter().all(|s| s.arrangements.len() >= if s.id == "brand-kit" { 3 } else { 2 }));
        for s in &STARTERS {
            let mut shapes = BTreeSet::new();
            let mut unused: Option<BTreeSet<String>> = None;
            for (name, ..) in s.arrangements {
                let l = low(&paper_daylight(), &op(s.id, Some(name), (1440.0, 900.0), filled(s.id))).unwrap();
                assert_eq!(l.report["unfilled"], json!([]), "{} {name}", s.id);
                shapes.insert(l.ops.iter().filter(|o| o["op"] == "add_frame").map(|o| format!("{:.0},{:.0};", o["width"].as_f64().unwrap() / 40.0, o["height"].as_f64().unwrap() / 40.0)).collect::<String>());
                let u: BTreeSet<String> = l.report["unused"].as_array().into_iter().flatten().map(|v| v.as_str().unwrap().to_owned()).collect();
                unused = Some(unused.map_or(u.clone(), |a| a.intersection(&u).cloned().collect()));
            }
            assert_eq!(shapes.len(), s.arrangements.len(), "{}", s.id);
            assert!(unused.unwrap().is_empty(), "{} has a slot no arrangement draws", s.id);
        }
    }

    #[test]
    fn colours_are_tokens_and_type_is_role_bound() {
        for pack in [editorial_warm(), paper_daylight(), studio_slate()] {
            for s in &STARTERS {
                for (name, ..) in s.arrangements {
                    let l = low(&pack, &op(s.id, Some(name), (1600.0, 1200.0), filled(s.id))).unwrap();
                    for o in &l.ops {
                        assert!(o.get("gradient").is_none() && o.get("family").is_none());
                        if o["op"] != "import_svg" {
                            let f = o["fill"].as_str().unwrap();
                            assert!(f == "transparent" || pack.palette.get(f).is_some(), "{} {name}: {f}", s.id);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn unfilled_slots_are_bracketed_and_reported() {
        for s in &STARTERS {
            let l = low(&editorial_warm(), &op(s.id, None, (1440.0, 900.0), json!({}))).unwrap();
            let open: Vec<&str> = l.report["unfilled"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
            assert!(open.len() >= 4 && l.warnings[0].contains("not finished"), "{}", s.id);
            for o in l.ops.iter().filter(|o| o["op"] == "add_text" && open.contains(&o["label"].as_str().unwrap())) {
                let t = o["content"].as_str().unwrap();
                assert!(t.starts_with('[') && t.ends_with(']'), "{t}");
            }
        }
    }

    #[test]
    fn bad_names_list_the_valid_ones() {
        let e = |o: Value| low(&editorial_warm(), &o).err().unwrap();
        let size = (1440.0, 900.0);
        assert!(e(op("brand-kit", Some("bento"), size, json!({}))).contains("mark-led, type-led, colour-led"));
        assert!(e(op("poster", None, size, json!({ "headline": "x" }))).contains("title, subtitle, details, art"));
        assert!(e(op("brand-kit", None, size, json!({ "colors": ["brand"] }))).contains("on_accent"));
        assert!(e(op("brand-kit", None, (200.0, 100.0), json!({}))).contains("too small"));
        assert!(e(json!({ "vesselId": "kit" })).contains("data-view"));
        assert!(e(op("poster", Some("side-rail"), (480.0, 400.0), json!({ "title": "incomprehensibilities ".repeat(30) }))).contains("does not fit"));
    }

    #[test]
    fn auto_arrangement_is_stable_varies_by_project_and_follows_content() {
        let pick = |name: &str| {
            let mut p = editorial_warm();
            p.name = name.into();
            low(&p, &op("brand-kit", None, (1440.0, 900.0), json!({}))).unwrap().report["arrangement"].as_str().unwrap().to_owned()
        };
        assert_eq!(pick("Kestrel"), pick("Kestrel"));
        let seen: BTreeSet<String> = ["Kestrel", "Halden", "Plate", "Orrery", "Moss", "Tern", "Quay", "Ibis"].map(pick).into();
        assert_eq!(seen.len(), 3, "{seen:?}");
        let l = low(&editorial_warm(), &op("app-screen", None, (1440.0, 900.0), json!({ "value": "04:12" }))).unwrap();
        assert_eq!(l.report["arrangement"], "stack");
    }
}
