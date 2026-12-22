//! FigJam-style whiteboard for the Moodboard / References workspace, stored as
//! `<project>/board.json` next to `atomic.json`.
//!
//! The board never owns reference bytes: `placements` only map a reference file name
//! (`<sha256>.<ext>`, see `crate::references`) to where it sits on the infinite canvas.
//! Stickies, sections, connectors and freehand pen strokes live only here. Every field is `#[serde(default)]`
//! so older and newer files load both ways.
use crate::pack::atomic_write;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::Path};

pub const FILE: &str = "board.json";
pub const STICKY_COLORS: [&str; 5] = ["#FFB84D", "#34E89E", "#2E90FF", "#FF6B6B", "#252A36"];
pub const SECTION_TINTS: [&str; 4] = ["#2E90FF", "#34E89E", "#FFB84D", "#B38CFF"];
pub const STROKE_COLORS: [&str; 5] = ["#F4F5F7", "#FF6B6B", "#FFB84D", "#34E89E", "#2E90FF"];
/// Pen strokes a board keeps, and points one stroke keeps.
pub const MAX_STROKES: usize = 512;
pub const MAX_POINTS: usize = 512;
/// World-space spacing below which a new pen point is dropped.
pub const MIN_STEP: f32 = 2.5;
const MAX_LABEL: usize = 120;
const MAX_ITEMS: usize = 2048;
const MAX_TEXT: usize = 4000;
const MIN_SIDE: f32 = 40.;
const GAP: f32 = 32.;
pub const IMAGE_W: f32 = 320.;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BoardRect {
    #[serde(default)]
    pub x: f32,
    #[serde(default)]
    pub y: f32,
    #[serde(default)]
    pub w: f32,
    #[serde(default)]
    pub h: f32,
    /// Height already follows the image's aspect ratio (set once its preview is known).
    #[serde(default, skip_serializing_if = "is_false")]
    pub fitted: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BoardSticky {
    pub id: String,
    #[serde(default)]
    pub x: f32,
    #[serde(default)]
    pub y: f32,
    #[serde(default)]
    pub w: f32,
    #[serde(default)]
    pub h: f32,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub color: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BoardSection {
    pub id: String,
    #[serde(default)]
    pub x: f32,
    #[serde(default)]
    pub y: f32,
    #[serde(default)]
    pub w: f32,
    #[serde(default)]
    pub h: f32,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub tint: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardConnector {
    pub id: String,
    pub from_id: String,
    pub to_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// A freehand marker or highlighter line in world coordinates.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BoardStroke {
    pub id: String,
    #[serde(default)]
    pub points: Vec<[f32; 2]>,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub width: f32,
    #[serde(default)]
    pub opacity: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Board {
    #[serde(default)]
    pub version: u32,
    /// Reference file name → freeform rectangle. Ordered for stable diffs.
    #[serde(default)]
    pub placements: BTreeMap<String, BoardRect>,
    #[serde(default)]
    pub stickies: Vec<BoardSticky>,
    #[serde(default)]
    pub sections: Vec<BoardSection>,
    #[serde(default)]
    pub connectors: Vec<BoardConnector>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub strokes: Vec<BoardStroke>,
}

/// Which kind of board item an id names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    Image,
    Sticky,
    Section,
    Stroke,
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn finite(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v.clamp(-1.0e6, 1.0e6) } else { fallback }
}

/// Finite, clamped points with consecutive points at least `min_step` apart (the last point is
/// kept so a stroke ends where the pointer did), capped at `MAX_POINTS` by even resampling.
pub fn decimate(points: &[[f32; 2]], min_step: f32) -> Vec<[f32; 2]> {
    let mut out: Vec<[f32; 2]> = Vec::with_capacity(points.len().min(MAX_POINTS));
    let mut tail: Option<[f32; 2]> = None;
    for p in points {
        if !(p[0].is_finite() && p[1].is_finite()) {
            continue;
        }
        let p = [finite(p[0], 0.), finite(p[1], 0.)];
        match out.last() {
            Some(l) if (p[0] - l[0]).hypot(p[1] - l[1]) < min_step => tail = Some(p),
            _ => {
                out.push(p);
                tail = None;
            }
        }
    }
    if let (Some(t), Some(l)) = (tail, out.last())
        && out.len() >= 2
        && (t[0] - l[0]).hypot(t[1] - l[1]) >= min_step * 0.5
    {
        // Replace rather than append so spacing never drops under `min_step`.
        let n = out.len();
        let prev = out[n - 2];
        if (t[0] - prev[0]).hypot(t[1] - prev[1]) >= min_step {
            out[n - 1] = t;
        }
    } else if let (Some(t), 1) = (tail, out.len())
        && (t[0] - out[0][0]).hypot(t[1] - out[0][1]) >= min_step
    {
        out.push(t);
    }
    if out.len() > MAX_POINTS {
        let n = out.len();
        out = (0..MAX_POINTS)
            .map(|i| out[i * (n - 1) / (MAX_POINTS - 1)])
            .collect();
    }
    out
}

fn color_or(hex: &str, fallback: &str) -> String {
    if crate::pack::parse_hex(hex).is_some() { hex.to_owned() } else { fallback.to_owned() }
}

impl BoardStroke {
    /// Bounding box of the line including half its width.
    pub fn bounds(&self) -> Option<BoardRect> {
        let first = self.points.first()?;
        let (mut x0, mut y0, mut x1, mut y1) = (first[0], first[1], first[0], first[1]);
        for p in &self.points[1..] {
            x0 = x0.min(p[0]);
            y0 = y0.min(p[1]);
            x1 = x1.max(p[0]);
            y1 = y1.max(p[1]);
        }
        let pad = self.width.max(1.) * 0.5;
        Some(BoardRect::new(x0 - pad, y0 - pad, x1 - x0 + pad * 2., y1 - y0 + pad * 2.))
    }

    /// Distance from `pt` to the nearest segment of the line.
    pub fn distance(&self, pt: [f32; 2]) -> f32 {
        let seg = |a: [f32; 2], b: [f32; 2]| {
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let len2 = dx * dx + dy * dy;
            let t = if len2 > 0. { (((pt[0] - a[0]) * dx + (pt[1] - a[1]) * dy) / len2).clamp(0., 1.) } else { 0. };
            (pt[0] - a[0] - dx * t).hypot(pt[1] - a[1] - dy * t)
        };
        match self.points.as_slice() {
            [] => f32::INFINITY,
            [p] => seg(*p, *p),
            ps => ps.windows(2).map(|w| seg(w[0], w[1])).fold(f32::INFINITY, f32::min),
        }
    }

    fn sanitize(&mut self) {
        self.points = decimate(&self.points, 0.);
        self.color = color_or(&self.color, STROKE_COLORS[0]);
        self.width = if self.width.is_finite() && self.width > 0. { self.width.clamp(0.5, 64.) } else { 4. };
        self.opacity = if self.opacity.is_finite() && self.opacity > 0. { self.opacity.clamp(0.05, 1.) } else { 1. };
    }
}

pub fn new_id(prefix: &str) -> String {
    let id = uuid::Uuid::new_v4().simple().to_string();
    format!("{prefix}-{}", &id[..10])
}

impl BoardRect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h, fitted: false }
    }
    pub fn overlaps(&self, o: &BoardRect) -> bool {
        self.x < o.x + o.w && o.x < self.x + self.w && self.y < o.y + o.h && o.y < self.y + self.h
    }
    pub fn contains(&self, o: &BoardRect) -> bool {
        o.x >= self.x && o.y >= self.y && o.x + o.w <= self.x + self.w && o.y + o.h <= self.y + self.h
    }
}

pub fn load(root: &Path) -> Result<Board, String> {
    let path = root.join(FILE);
    let text = match crate::encoding::read_limited(&path, crate::encoding::MAX_SIDE_FILE_BYTES) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Board::default()),
        Err(e) => return Err(format!("board.json: {e}")),
    };
    let mut board: Board = serde_json::from_slice(&text).map_err(|e| format!("board.json: {e}"))?;
    board.sanitize();
    Ok(board)
}

/// Writes `board.json`. A damaged file is copied to `.atomic-history/damaged/` first, and stays
/// as it is when that copy can't be made.
pub fn save(root: &Path, board: &Board) -> Result<(), String> {
    if load(root).is_err() {
        fs::read(root.join(FILE))
            .and_then(|bytes| crate::reconcile::keep_copy(root, "damaged", "board.json", &bytes))
            .map_err(|e| format!("Board not saved. Could not keep a copy of the damaged board.json: {e}"))?;
    }
    let mut b = board.clone();
    b.version = b.version.max(1);
    b.sanitize();
    let text = serde_json::to_string_pretty(&b).map_err(|e| e.to_string())?;
    atomic_write(&root.join(FILE), (text + "\n").as_bytes()).map_err(|e| e.to_string())
}

/// What [`save_over`] wrote.
pub struct Saved {
    pub board: Board,
    /// The board someone else saved since `base` was read. Its changes are in `board` too.
    pub theirs: Option<Board>,
    /// Both sides changed the same item, so all of `theirs` was kept as a copy.
    pub clash: bool,
}

/// Saves `mine`, which started from `base`, without losing what others saved in between. Where
/// both changed an item mine stays, except the pictures in `placed`, which nobody moved by hand.
pub fn save_over(root: &Path, base: &Board, mine: &Board, placed: &[String]) -> Result<Saved, String> {
    let mut mine = mine.clone();
    let theirs = if root.join(FILE).exists() { load(root).ok().filter(|t| t != base) } else { None };
    let mut clash = false;
    if let Some(theirs) = &theirs {
        for file in placed {
            if let Some(r) = theirs.placements.get(file)
                && base.placements.get(file) != Some(r)
            {
                mine.placements.insert(file.clone(), *r);
            }
        }
        (mine, clash) = merge(base, &mine, theirs);
        if clash {
            fs::read(root.join(FILE))
                .and_then(|bytes| crate::reconcile::keep_copy(root, "conflicts", "board.json", &bytes))
                .map_err(|e| format!("Board not saved. Could not keep a copy of the other version: {e}"))?;
        }
    }
    mine.version = mine.version.max(1);
    mine.sanitize();
    save(root, &mine)?;
    Ok(Saved { board: mine, theirs, clash })
}

/// `theirs` and `mine` both started from `base`. True when something in `theirs` had to give way.
pub fn merge(base: &Board, mine: &Board, theirs: &Board) -> (Board, bool) {
    use crate::reconcile::merge_items;
    let mut mine = mine.clone();
    mine.sanitize();
    let rects = |b: &Board| b.placements.iter().map(|(file, r)| (file.clone(), *r)).collect::<Vec<_>>();
    let (placements, a) = merge_items(&rects(base), &rects(&mine), &rects(theirs), |p| &p.0);
    let (stickies, b) = merge_items(&base.stickies, &mine.stickies, &theirs.stickies, |s| &s.id);
    let (sections, c) = merge_items(&base.sections, &mine.sections, &theirs.sections, |s| &s.id);
    let (connectors, d) = merge_items(&base.connectors, &mine.connectors, &theirs.connectors, |s| &s.id);
    let (strokes, e) = merge_items(&base.strokes, &mine.strokes, &theirs.strokes, |s| &s.id);
    let mut out = Board {
        version: mine.version.max(theirs.version),
        placements: placements.into_iter().collect(),
        stickies,
        sections,
        connectors,
        strokes,
    };
    // An arrow I drew keeps both its ends, even when the other side removed one.
    let ends: Vec<String> = out
        .connectors
        .iter()
        .filter(|c| mine.connectors.contains(c))
        .flat_map(|c| [c.from_id.clone(), c.to_id.clone()])
        .collect();
    let mut restored = false;
    for id in ends {
        if out.kind(&id).is_some() {
            continue;
        }
        if let Some(r) = mine.placements.get(&id) {
            out.placements.insert(id, *r);
        } else if let Some(s) = mine.stickies.iter().find(|s| s.id == id) {
            out.stickies.push(s.clone());
        } else if let Some(s) = mine.sections.iter().find(|s| s.id == id) {
            out.sections.push(s.clone());
        }
        restored = true;
    }
    // Their arrow to something I removed, or items past the board's limit, can't stay.
    let count = |b: &Board| b.stickies.len() + b.sections.len() + b.connectors.len() + b.strokes.len();
    let all = count(&out);
    out.sanitize();
    let clash = a || b || c || d || e || restored || count(&out) < all;
    (out, clash)
}

impl Board {
    /// Clamp garbage from hand edits: non-finite numbers, tiny sides, huge text, dangling links.
    pub fn sanitize(&mut self) {
        for r in self.placements.values_mut() {
            r.x = finite(r.x, 0.);
            r.y = finite(r.y, 0.);
            r.w = finite(r.w, IMAGE_W).max(MIN_SIDE);
            r.h = finite(r.h, IMAGE_W * 0.75).max(MIN_SIDE);
        }
        self.stickies.truncate(MAX_ITEMS);
        for s in &mut self.stickies {
            s.x = finite(s.x, 0.);
            s.y = finite(s.y, 0.);
            s.w = finite(s.w, 200.).max(MIN_SIDE);
            s.h = finite(s.h, 200.).max(MIN_SIDE);
            if s.text.len() > MAX_TEXT {
                s.text = s.text.chars().take(MAX_TEXT).collect();
            }
            if crate::pack::parse_hex(&s.color).is_none() {
                s.color = STICKY_COLORS[0].into();
            }
        }
        self.sections.truncate(MAX_ITEMS);
        for s in &mut self.sections {
            s.x = finite(s.x, 0.);
            s.y = finite(s.y, 0.);
            s.w = finite(s.w, 480.).max(MIN_SIDE * 2.);
            s.h = finite(s.h, 320.).max(MIN_SIDE * 2.);
            if s.title.len() > 360 {
                s.title = s.title.chars().take(360).collect();
            }
            if crate::pack::parse_hex(&s.tint).is_none() {
                s.tint = SECTION_TINTS[0].into();
            }
        }
        self.strokes.truncate(MAX_STROKES);
        for s in &mut self.strokes {
            s.sanitize();
        }
        self.strokes.retain(|s| s.points.len() >= 2);
        self.connectors.truncate(MAX_ITEMS);
        for c in &mut self.connectors {
            if let Some(l) = c.label.as_mut() {
                *l = l.chars().take(MAX_LABEL).collect();
            }
        }
        let ids: std::collections::HashSet<String> = self.ids().map(str::to_owned).collect();
        self.connectors
            .retain(|c| c.from_id != c.to_id && ids.contains(&c.from_id) && ids.contains(&c.to_id));
    }

    fn ids(&self) -> impl Iterator<Item = &str> {
        self.placements
            .keys()
            .map(String::as_str)
            .chain(self.stickies.iter().map(|s| s.id.as_str()))
            .chain(self.sections.iter().map(|s| s.id.as_str()))
    }

    pub fn kind(&self, id: &str) -> Option<ItemKind> {
        if self.placements.contains_key(id) {
            Some(ItemKind::Image)
        } else if self.stickies.iter().any(|s| s.id == id) {
            Some(ItemKind::Sticky)
        } else if self.sections.iter().any(|s| s.id == id) {
            Some(ItemKind::Section)
        } else if self.strokes.iter().any(|s| s.id == id) {
            Some(ItemKind::Stroke)
        } else {
            None
        }
    }

    pub fn rect(&self, id: &str) -> Option<BoardRect> {
        if let Some(r) = self.placements.get(id) {
            return Some(*r);
        }
        if let Some(s) = self.stickies.iter().find(|s| s.id == id) {
            return Some(BoardRect::new(s.x, s.y, s.w, s.h));
        }
        if let Some(s) = self.sections.iter().find(|s| s.id == id) {
            return Some(BoardRect::new(s.x, s.y, s.w, s.h));
        }
        self.strokes.iter().find(|s| s.id == id).and_then(BoardStroke::bounds)
    }

    fn set_rect(&mut self, id: &str, r: BoardRect) -> bool {
        if let Some(p) = self.placements.get_mut(id) {
            (p.x, p.y, p.w, p.h) = (r.x, r.y, r.w, r.h);
            return true;
        }
        if let Some(s) = self.stickies.iter_mut().find(|s| s.id == id) {
            (s.x, s.y, s.w, s.h) = (r.x, r.y, r.w, r.h);
            return true;
        }
        if let Some(s) = self.sections.iter_mut().find(|s| s.id == id) {
            (s.x, s.y, s.w, s.h) = (r.x, r.y, r.w, r.h);
            return true;
        }
        // A stroke only moves: its points follow the box's top-left corner.
        if let Some(s) = self.strokes.iter_mut().find(|s| s.id == id)
            && let Some(b) = s.bounds()
        {
            let (dx, dy) = (r.x - b.x, r.y - b.y);
            for p in &mut s.points {
                *p = [finite(p[0] + dx, p[0]), finite(p[1] + dy, p[1])];
            }
            return true;
        }
        false
    }

    /// Every rectangle on the board, sections included (they group but also take space).
    fn occupied(&self, visible_images: Option<&[String]>) -> Vec<BoardRect> {
        let mut out: Vec<BoardRect> = match visible_images {
            Some(files) => files.iter().filter_map(|f| self.placements.get(f).copied()).collect(),
            None => self.placements.values().copied().collect(),
        };
        out.extend(self.stickies.iter().map(|s| BoardRect::new(s.x, s.y, s.w, s.h)));
        out.extend(self.sections.iter().map(|s| BoardRect::new(s.x, s.y, s.w, s.h)));
        out.extend(self.strokes.iter().filter_map(BoardStroke::bounds));
        out
    }

    /// Bounding box of `ids` (or of everything when `ids` is empty).
    pub fn bounds(&self, visible_images: &[String]) -> Option<BoardRect> {
        let rects = self.occupied(Some(visible_images));
        let first = rects.first()?;
        let (mut x0, mut y0, mut x1, mut y1) = (first.x, first.y, first.x + first.w, first.y + first.h);
        for r in &rects[1..] {
            x0 = x0.min(r.x);
            y0 = y0.min(r.y);
            x1 = x1.max(r.x + r.w);
            y1 = y1.max(r.y + r.h);
        }
        Some(BoardRect::new(x0, y0, x1 - x0, y1 - y0))
    }

    /// Finds a free `w × h` slot in a staggered masonry spread of `columns` columns starting at
    /// `anchor`: each column slides down past whatever it would overlap, and the shortest wins.
    pub fn free_slot(&self, anchor: [f32; 2], w: f32, h: f32, columns: usize, taken: &[BoardRect]) -> [f32; 2] {
        let mut occupied = self.occupied(None);
        occupied.extend_from_slice(taken);
        let mut best: Option<[f32; 2]> = None;
        for col in 0..columns.max(1) {
            let x = anchor[0] + col as f32 * (w + GAP);
            // Stagger alternate columns so the spread reads as masonry, not a grid.
            let mut y = anchor[1] + if col % 2 == 1 { GAP * 1.5 } else { 0. };
            let mut guard = 0;
            loop {
                let probe = BoardRect::new(x - GAP * 0.5, y - GAP * 0.5, w + GAP, h + GAP);
                let blocker = occupied
                    .iter()
                    .filter(|r| r.overlaps(&probe))
                    .map(|r| r.y + r.h)
                    .fold(None, |m: Option<f32>, b| Some(m.map_or(b, |m| m.max(b))));
                match blocker {
                    Some(bottom) if guard < 4096 => {
                        y = bottom + GAP;
                        guard += 1;
                    }
                    _ => break,
                }
            }
            if best.is_none_or(|b| y < b[1]) {
                best = Some([x, y]);
            }
        }
        best.unwrap_or(anchor)
    }

    /// Gives every reference in `files` without a placement a free slot. `aspect` reports the
    /// height/width ratio when a preview is already known. Returns the files it placed.
    pub fn place_missing(
        &mut self,
        files: &[String],
        anchor: Option<[f32; 2]>,
        aspect: impl Fn(&str) -> Option<f32>,
    ) -> Vec<String> {
        let anchor = anchor.unwrap_or_else(|| {
            self.bounds(files)
                .map_or([0., 0.], |b| [b.x, b.y])
        });
        let mut placed = Vec::new();
        for file in files {
            if self.placements.contains_key(file) {
                continue;
            }
            let ratio = aspect(file);
            let h = (IMAGE_W * ratio.unwrap_or(0.75)).clamp(120., 640.);
            let [x, y] = self.free_slot(anchor, IMAGE_W, h, 4, &[]);
            let mut r = BoardRect::new(x, y, IMAGE_W, h);
            r.fitted = ratio.is_some();
            self.placements.insert(file.clone(), r);
            placed.push(file.clone());
        }
        placed
    }

    /// Ids that sit wholly inside a section (moved along with it).
    pub fn enclosed(&self, section_id: &str) -> Vec<String> {
        let Some(sec) = self.sections.iter().find(|s| s.id == section_id) else {
            return Vec::new();
        };
        let area = BoardRect::new(sec.x, sec.y, sec.w, sec.h);
        let mut out: Vec<String> = self
            .placements
            .iter()
            .filter(|(_, r)| area.contains(r))
            .map(|(k, _)| k.clone())
            .collect();
        out.extend(
            self.stickies
                .iter()
                .filter(|s| area.contains(&BoardRect::new(s.x, s.y, s.w, s.h)))
                .map(|s| s.id.clone()),
        );
        out.extend(
            self.sections
                .iter()
                .filter(|s| s.id != section_id && area.contains(&BoardRect::new(s.x, s.y, s.w, s.h)))
                .map(|s| s.id.clone()),
        );
        out
    }

    /// What moves when `id` is dragged: itself and, for a section, what it encloses right now.
    pub fn carried(&self, id: &str) -> Vec<String> {
        let mut ids = vec![id.to_owned()];
        if self.kind(id) == Some(ItemKind::Section) {
            ids.extend(self.enclosed(id));
        }
        ids
    }

    /// Moves every id in `ids` by `[dx, dy]` world units.
    pub fn shift(&mut self, ids: &[String], dx: f32, dy: f32) -> bool {
        let mut any = false;
        for i in ids {
            if let Some(mut r) = self.rect(i) {
                r.x = finite(r.x + dx, r.x);
                r.y = finite(r.y + dy, r.y);
                any |= self.set_rect(i, r);
            }
        }
        any
    }

    /// Moves `id` (and, for a section, what it encloses) by `[dx, dy]` world units.
    pub fn move_by(&mut self, id: &str, dx: f32, dy: f32) -> bool {
        let ids = self.carried(id);
        self.shift(&ids, dx, dy)
    }

    /// The topmost item under a world point: stickies, then images, then the smallest section.
    pub fn hit(&self, visible_images: &[String], pt: [f32; 2]) -> Option<String> {
        let inside = |r: &BoardRect| pt[0] >= r.x && pt[0] <= r.x + r.w && pt[1] >= r.y && pt[1] <= r.y + r.h;
        if let Some(s) = self
            .stickies
            .iter()
            .rev()
            .find(|s| inside(&BoardRect::new(s.x, s.y, s.w, s.h)))
        {
            return Some(s.id.clone());
        }
        if let Some(f) = visible_images
            .iter()
            .rev()
            .find(|f| self.placements.get(*f).is_some_and(inside))
        {
            return Some(f.clone());
        }
        self.sections
            .iter()
            .filter(|s| inside(&BoardRect::new(s.x, s.y, s.w, s.h)))
            .min_by(|a, b| (a.w * a.h).total_cmp(&(b.w * b.h)))
            .map(|s| s.id.clone())
    }

    /// Sets the size of `id`, keeping its top-left corner.
    pub fn resize(&mut self, id: &str, w: f32, h: f32) -> bool {
        let Some(mut r) = self.rect(id) else {
            return false;
        };
        if self.kind(id) == Some(ItemKind::Stroke) {
            return false;
        }
        let min = if self.kind(id) == Some(ItemKind::Section) { MIN_SIDE * 2. } else { MIN_SIDE };
        r.w = finite(w, r.w).max(min);
        r.h = finite(h, r.h).max(min);
        self.set_rect(id, r)
    }

    pub fn add_sticky(&mut self, x: f32, y: f32, color: &str) -> String {
        let id = new_id("sticky");
        self.stickies.push(BoardSticky {
            id: id.clone(),
            x,
            y,
            w: 200.,
            h: 200.,
            text: String::new(),
            color: color.into(),
        });
        id
    }

    pub fn add_section(&mut self, x: f32, y: f32, w: f32, h: f32) -> String {
        let id = new_id("section");
        let n = self.sections.len() + 1;
        self.sections.push(BoardSection {
            id: id.clone(),
            x,
            y,
            w: w.max(MIN_SIDE * 2.),
            h: h.max(MIN_SIDE * 2.),
            title: format!("Section {n}"),
            tint: SECTION_TINTS[(n - 1) % SECTION_TINTS.len()].into(),
        });
        id
    }

    /// Sets a sticky's text, a section's title or a connector's label.
    pub fn set_text(&mut self, id: &str, text: &str) -> bool {
        if self.connectors.iter().any(|c| c.id == id) {
            return self.set_label(id, text);
        }
        let text: String = text.chars().take(MAX_TEXT).collect();
        if let Some(s) = self.stickies.iter_mut().find(|s| s.id == id) {
            s.text = text;
            return true;
        }
        if let Some(s) = self.sections.iter_mut().find(|s| s.id == id) {
            s.title = text.chars().take(360).collect();
            return true;
        }
        false
    }

    pub fn text(&self, id: &str) -> Option<&str> {
        if let Some(s) = self.stickies.iter().find(|s| s.id == id) {
            return Some(&s.text);
        }
        if let Some(c) = self.connectors.iter().find(|c| c.id == id) {
            return Some(c.label.as_deref().unwrap_or(""));
        }
        self.sections.iter().find(|s| s.id == id).map(|s| s.title.as_str())
    }

    pub fn set_color(&mut self, id: &str, color: &str) -> bool {
        if let Some(s) = self.stickies.iter_mut().find(|s| s.id == id) {
            s.color = color.into();
            return true;
        }
        if let Some(s) = self.sections.iter_mut().find(|s| s.id == id) {
            s.tint = color.into();
            return true;
        }
        if let Some(s) = self.strokes.iter_mut().find(|s| s.id == id) {
            s.color = color.into();
            return true;
        }
        false
    }

    /// Sets (trimmed, capped) or clears a connector's label. False when no such connector.
    pub fn set_label(&mut self, connector_id: &str, label: &str) -> bool {
        let Some(c) = self.connectors.iter_mut().find(|c| c.id == connector_id) else {
            return false;
        };
        let t: String = label.trim().chars().take(MAX_LABEL).collect();
        c.label = (!t.is_empty()).then_some(t);
        true
    }

    /// Adds a pen stroke from raw pointer points (decimated to `MIN_STEP`). None when the line
    /// is too short or the board already holds `MAX_STROKES`.
    pub fn add_stroke(&mut self, points: &[[f32; 2]], color: &str, width: f32, opacity: f32) -> Option<String> {
        if self.strokes.len() >= MAX_STROKES {
            return None;
        }
        let points = decimate(points, MIN_STEP);
        if points.len() < 2 {
            return None;
        }
        let id = new_id("stroke");
        let mut s = BoardStroke { id: id.clone(), points, color: color.into(), width, opacity };
        s.sanitize();
        self.strokes.push(s);
        Some(id)
    }

    /// The topmost stroke within `tolerance` world units of `pt`.
    pub fn stroke_at(&self, pt: [f32; 2], tolerance: f32) -> Option<&str> {
        self.strokes
            .iter()
            .rev()
            .find(|s| s.distance(pt) <= s.width * 0.5 + tolerance)
            .map(|s| s.id.as_str())
    }

    /// Links two existing, distinct items. Returns the connector id; a repeat returns the old one.
    pub fn connect(&mut self, from: &str, to: &str) -> Option<String> {
        let linkable = |id: &str| matches!(self.kind(id), Some(k) if k != ItemKind::Stroke);
        if from == to || !linkable(from) || !linkable(to) {
            return None;
        }
        if let Some(c) = self.connectors.iter().find(|c| c.from_id == from && c.to_id == to) {
            return Some(c.id.clone());
        }
        let id = new_id("link");
        self.connectors.push(BoardConnector {
            id: id.clone(),
            from_id: from.into(),
            to_id: to.into(),
            label: None,
        });
        Some(id)
    }

    pub fn disconnect(&mut self, connector_id: &str) -> bool {
        let before = self.connectors.len();
        self.connectors.retain(|c| c.id != connector_id);
        before != self.connectors.len()
    }

    /// Removes a sticky, section or image placement and every connector touching it.
    pub fn remove(&mut self, id: &str) -> bool {
        let removed = self.placements.remove(id).is_some() || {
            let (s, t, k) = (self.stickies.len(), self.sections.len(), self.strokes.len());
            self.stickies.retain(|x| x.id != id);
            self.sections.retain(|x| x.id != id);
            self.strokes.retain(|x| x.id != id);
            s != self.stickies.len() || t != self.sections.len() || k != self.strokes.len()
        };
        if removed {
            self.connectors.retain(|c| c.from_id != id && c.to_id != id);
        }
        removed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn file(n: u8) -> String {
        format!("{}.png", format!("{n:02x}").repeat(32))
    }

    fn temp() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("atomic-board-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn saving_keeps_what_others_changed() {
        let root = temp();
        let copies = || fs::read_dir(root.join(".atomic-history/conflicts")).map_or(0, |d| d.count());
        let mut base = Board::default();
        let ids: Vec<String> = (0..4).map(|i| base.add_sticky(i as f32 * 300., 0., STICKY_COLORS[0])).collect();
        base.placements.insert(file(1), BoardRect::new(0., 600., 320., 240.));
        save(&root, &base).unwrap();
        let base = load(&root).unwrap();

        // Both sides add, change and remove different items.
        let (mut mine, mut theirs) = (base.clone(), base.clone());
        mine.set_text(&ids[0], "mine");
        mine.remove(&ids[1]);
        let my_section = mine.add_section(0., 900., 400., 300.);
        theirs.set_text(&ids[2], "theirs");
        let stroke = theirs.add_stroke(&[[0., 0.], [50., 50.]], STROKE_COLORS[0], 4., 1.).unwrap();
        let arrow = theirs.connect(&ids[2], &ids[3]).unwrap();
        theirs.shift(&[file(1)], 40., 0.);
        save(&root, &theirs).unwrap();
        let saved = save_over(&root, &base, &mine, &[]).unwrap();
        assert!(!saved.clash && saved.theirs == Some(theirs));
        let disk = load(&root).unwrap();
        assert_eq!(disk, saved.board);
        assert_eq!((disk.text(&ids[0]), disk.text(&ids[2])), (Some("mine"), Some("theirs")));
        assert!(disk.kind(&ids[1]).is_none() && disk.kind(&my_section).is_some() && disk.kind(&stroke).is_some());
        assert!(disk.connectors.iter().any(|c| c.id == arrow));
        assert_eq!(disk.placements[&file(1)].x, 40.);
        assert_eq!(copies(), 0);

        // The same item: mine stays, and all of theirs is kept as a copy.
        let base = disk;
        let (mut mine, mut theirs) = (base.clone(), base.clone());
        mine.set_text(&ids[0], "mine again");
        theirs.set_text(&ids[0], "theirs again");
        save(&root, &theirs).unwrap();
        let bytes = fs::read(root.join(FILE)).unwrap();
        assert!(save_over(&root, &base, &mine, &[]).unwrap().clash);
        assert_eq!(load(&root).unwrap().text(&ids[0]), Some("mine again"));
        let kept = fs::read_dir(root.join(".atomic-history/conflicts")).unwrap().flatten().next().unwrap();
        assert_eq!(fs::read(kept.path()).unwrap(), bytes);

        // Arrows: mine brings its end back, theirs to something I removed is only in the copy.
        let base = load(&root).unwrap();
        let (mut mine, mut theirs) = (base.clone(), base.clone());
        let my_arrow = mine.connect(&ids[0], &ids[3]).unwrap();
        mine.remove(&my_section);
        theirs.remove(&ids[3]);
        let their_arrow = theirs.connect(&ids[0], &my_section).unwrap();
        let (merged, clash) = merge(&base, &mine, &theirs);
        assert!(clash && merged.kind(&ids[3]).is_some());
        assert!(merged.connectors.iter().any(|c| c.id == my_arrow));
        assert!(!merged.connectors.iter().any(|c| c.id == their_arrow));

        // A picture placed by the app gives way to where someone put it.
        let base = load(&root).unwrap();
        let (mut mine, mut theirs) = (base.clone(), base.clone());
        mine.placements.insert(file(2), BoardRect::new(0., 0., 320., 240.));
        theirs.placements.insert(file(2), BoardRect::new(700., 0., 320., 240.));
        save(&root, &theirs).unwrap();
        let saved = save_over(&root, &base, &mine, &[file(2)]).unwrap();
        assert!(!saved.clash && saved.board.placements[&file(2)].x == 700.);

        // A copy that can't be made stops the save.
        let base = load(&root).unwrap();
        let (mut mine, mut theirs) = (base.clone(), base.clone());
        mine.set_text(&ids[0], "a");
        theirs.set_text(&ids[0], "b");
        save(&root, &theirs).unwrap();
        fs::remove_dir_all(root.join(".atomic-history/conflicts")).unwrap();
        fs::write(root.join(".atomic-history/conflicts"), b"in the way").unwrap();
        assert!(save_over(&root, &base, &mine, &[]).is_err());
        assert_eq!(load(&root).unwrap(), theirs);

        // A board that is gone is written again in full.
        fs::remove_file(root.join(FILE)).unwrap();
        assert_eq!(save_over(&root, &base, &mine, &[]).unwrap().board, mine);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn saving_over_a_damaged_board_keeps_its_exact_bytes() {
        let root = temp();
        // Not UTF-8, so only a byte copy can keep it.
        let broken = b"{\"stickies\": [\xff cut off";
        fs::write(root.join(FILE), broken).unwrap();
        save(&root, &Board::default()).unwrap();
        assert_eq!(load(&root).unwrap(), Board { version: 1, ..Default::default() });
        let kept: Vec<_> = fs::read_dir(root.join(".atomic-history/damaged")).unwrap().flatten().collect();
        assert_eq!(kept.len(), 1);
        assert_eq!(fs::read(kept[0].path()).unwrap(), broken);
        // A healthy board is not copied again.
        save(&root, &Board::default()).unwrap();
        assert_eq!(fs::read_dir(root.join(".atomic-history/damaged")).unwrap().count(), 1);

        // No copy, no overwrite.
        fs::write(root.join(FILE), broken).unwrap();
        fs::remove_dir_all(root.join(".atomic-history")).unwrap();
        fs::write(root.join(".atomic-history"), b"in the way").unwrap();
        assert!(save(&root, &Board::default()).unwrap_err().contains("not saved"));
        assert_eq!(fs::read(root.join(FILE)).unwrap(), broken);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn board_json_round_trips_and_tolerates_missing_and_unknown_fields() {
        let root = temp();
        assert_eq!(load(&root).unwrap(), Board::default(), "missing file is an empty board");
        let mut b = Board::default();
        b.place_missing(&[file(1), file(2)], None, |_| Some(0.5));
        let s = b.add_sticky(10., 20., STICKY_COLORS[1]);
        b.set_text(&s, "Onboarding idea\nsecond line");
        let sec = b.add_section(-100., -100., 900., 700.);
        let link = b.connect(&s, &file(1)).unwrap();
        b.connectors.iter_mut().find(|c| c.id == link).unwrap().label = Some("leads to".into());
        b.set_text(&sec, "Flow");
        save(&root, &b).unwrap();
        let mut back = load(&root).unwrap();
        back.version = b.version;
        let mut expect = b.clone();
        expect.version = back.version;
        assert_eq!(back, expect);
        let text = fs::read_to_string(root.join(FILE)).unwrap();
        assert!(text.contains("\"fromId\"") && text.contains("\"placements\""));

        // Old/new files: missing arrays default; unknown keys are ignored.
        fs::write(root.join(FILE), r#"{"stickies":[{"id":"a","text":"hi"}],"future":{"x":1}}"#).unwrap();
        let old = load(&root).unwrap();
        assert_eq!(old.stickies.len(), 1);
        assert_eq!(old.stickies[0].color, STICKY_COLORS[0]);
        assert!(old.stickies[0].w >= MIN_SIDE);
        assert!(old.placements.is_empty() && old.connectors.is_empty());

        fs::write(root.join(FILE), "{ not json").unwrap();
        assert!(load(&root).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn auto_placement_never_overlaps_existing_items() {
        let mut b = Board::default();
        b.add_sticky(0., 0., STICKY_COLORS[0]);
        b.add_section(400., 0., 600., 400.);
        let files: Vec<String> = (1..=12).map(file).collect();
        let placed = b.place_missing(&files, Some([0., 0.]), |f| {
            Some(if f.starts_with("03") { 1.6 } else { 0.66 })
        });
        assert_eq!(placed.len(), 12);
        let mut rects: Vec<BoardRect> = b.placements.values().copied().collect();
        rects.extend(b.stickies.iter().map(|s| BoardRect::new(s.x, s.y, s.w, s.h)));
        rects.extend(b.sections.iter().map(|s| BoardRect::new(s.x, s.y, s.w, s.h)));
        for (i, a) in rects.iter().enumerate() {
            for c in &rects[i + 1..] {
                assert!(!a.overlaps(c), "{a:?} overlaps {c:?}");
            }
        }
        // Spread across columns, not one tall stack.
        let xs: std::collections::HashSet<i32> = b.placements.values().map(|r| r.x as i32).collect();
        assert!(xs.len() >= 3);
        // Already placed refs keep their spot.
        let before = b.placements.clone();
        assert!(b.place_missing(&files, None, |_| None).is_empty());
        assert_eq!(before, b.placements);
        // A later image drops in without overlapping.
        b.place_missing(&[file(40)], None, |_| None);
        let new = b.placements[&file(40)];
        assert!(!new.fitted);
        assert!(b.placements.iter().filter(|(k, _)| **k != file(40)).all(|(_, r)| !r.overlaps(&new)));
    }

    #[test]
    fn move_resize_text_connect_and_delete() {
        let mut b = Board::default();
        b.place_missing(&[file(1)], Some([1000., 1000.]), |_| Some(1.));
        let img = file(1);
        let s = b.add_sticky(50., 60., STICKY_COLORS[2]);
        let sec = b.add_section(0., 0., 400., 400.);

        assert!(b.move_by(&img, 25., -10.));
        assert_eq!(b.rect(&img).unwrap().x, 1025.);
        assert_eq!(b.rect(&img).unwrap().y, 990.);

        // Section drags carry enclosed stickies, not outside images.
        assert_eq!(b.enclosed(&sec), vec![s.clone()]);
        assert!(b.move_by(&sec, 100., 100.));
        assert_eq!(b.rect(&s).unwrap().x, 150.);
        assert_eq!(b.rect(&sec).unwrap().y, 100.);
        assert_eq!(b.rect(&img).unwrap().x, 1025.);

        // A section drag carries only what it held at the start, not what it passes over.
        let carry = b.carried(&sec);
        assert!(b.shift(&carry, 900., 900.));
        assert_eq!(b.rect(&img).unwrap().x, 1025.);
        assert!(b.shift(&carry, -900., -900.));
        assert_eq!(b.hit(&[img.clone()], [1030., 1000.]), Some(img.clone()));
        assert_eq!(b.hit(&[img.clone()], [160., 170.]), Some(s.clone()));
        assert_eq!(b.hit(&[img.clone()], [380., 480.]), Some(sec.clone()));
        assert_eq!(b.hit(&[img.clone()], [-5000., 0.]), None);

        assert!(b.resize(&s, 320., 5.));
        let r = b.rect(&s).unwrap();
        assert_eq!((r.w, r.h), (320., MIN_SIDE));
        assert!(b.resize(&img, 500., 250.));
        assert_eq!(b.rect(&img).unwrap().w, 500.);
        assert!(b.resize(&sec, 10., 10.));
        assert_eq!(b.rect(&sec).unwrap().w, MIN_SIDE * 2.);

        assert!(b.set_text(&s, "Pricing flow"));
        assert_eq!(b.text(&s), Some("Pricing flow"));
        assert!(b.set_text(&sec, "Inspiration"));
        assert_eq!(b.sections[0].title, "Inspiration");
        assert!(b.set_color(&s, STICKY_COLORS[3]));
        assert_eq!(b.stickies[0].color, STICKY_COLORS[3]);

        let l1 = b.connect(&s, &img).unwrap();
        assert_eq!(b.connect(&s, &img).unwrap(), l1, "no duplicate links");
        assert!(b.connect(&s, &s).is_none());
        assert!(b.connect(&s, "nope").is_none());
        let l2 = b.connect(&sec, &s).unwrap();
        assert_eq!(b.connectors.len(), 2);
        assert!(b.disconnect(&l1));
        assert!(!b.disconnect(&l1));
        assert_eq!(b.connectors.len(), 1);

        assert!(b.remove(&s));
        assert!(b.connectors.iter().all(|c| c.id != l2), "deleting an item drops its links");
        assert!(b.kind(&s).is_none());
        assert!(b.remove(&img));
        assert!(b.placements.is_empty());
        assert!(b.remove(&sec));
        assert!(!b.remove(&sec));
    }

    #[test]
    fn strokes_decimate_clamp_round_trip_and_undo() {
        // Dense pointer samples collapse to >= MIN_STEP spacing; garbage points are dropped.
        let raw: Vec<[f32; 2]> = (0..400)
            .map(|i| [i as f32 * 0.5, (i as f32 * 0.05).sin() * 20.])
            .chain([[f32::NAN, 1.], [f32::INFINITY, 0.]])
            .collect();
        let pts = decimate(&raw, MIN_STEP);
        assert!(pts.len() >= 2 && pts.len() < raw.len() / 2, "{}", pts.len());
        for w in pts.windows(2) {
            assert!((w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]) >= MIN_STEP - 1e-4);
        }
        assert_eq!(pts[0], [0., 0.]);
        let huge: Vec<[f32; 2]> = (0..5000).map(|i| [i as f32 * 10., 2.0e9]).collect();
        let capped = decimate(&huge, MIN_STEP);
        assert_eq!(capped.len(), MAX_POINTS);
        assert!(capped.iter().all(|p| p[1] <= 1.0e6), "far points are clamped");
        assert_eq!(capped.last().unwrap()[0], 49990., "resampling keeps the end");

        let mut b = Board::default();
        assert!(b.add_stroke(&[[0., 0.], [1., 0.]], STROKE_COLORS[1], 5., 1.).is_none(), "too short");
        let before = b.clone();
        let id = b.add_stroke(&raw, "#FF6B6B", 500., 7.).unwrap();
        let st = b.strokes[0].clone();
        assert_eq!((st.width, st.opacity), (64., 1.), "width and opacity are clamped");
        assert_eq!(b.kind(&id), Some(ItemKind::Stroke));
        assert!(b.stroke_at([100., (200f32 * 0.05).sin() * 20.], 2.).is_some());
        assert!(b.stroke_at([100., 500.], 2.).is_none());
        let note = b.add_sticky(0., 300., STICKY_COLORS[0]);
        assert!(b.connect(&id, &note).is_none(), "strokes are not linkable");
        b.remove(&note);

        // Moving a stroke shifts every point; resize is refused.
        let r0 = b.rect(&id).unwrap();
        assert!(b.move_by(&id, 10., -5.));
        let r1 = b.rect(&id).unwrap();
        assert!((r1.x - r0.x - 10.).abs() < 1e-3 && (r1.y - r0.y + 5.).abs() < 1e-3);
        assert!(!b.resize(&id, 10., 10.));
        assert!(b.set_color(&id, STROKE_COLORS[3]));

        // Round trip through board.json; older files without strokes still load.
        let root = temp();
        save(&root, &b).unwrap();
        let back = load(&root).unwrap();
        assert_eq!(back.strokes, b.strokes);
        fs::write(root.join(FILE), r#"{"strokes":[{"id":"s","points":[[0,0]]},{"id":"t","points":[[0,0],[9,9]],"width":-1}]}"#).unwrap();
        let odd = load(&root).unwrap();
        assert_eq!(odd.strokes.len(), 1, "one-point strokes are dropped");
        assert_eq!((odd.strokes[0].width, odd.strokes[0].opacity), (4., 1.));
        assert_eq!(odd.strokes[0].color, STROKE_COLORS[0]);
        fs::remove_dir_all(root).unwrap();

        // Undo is a snapshot: restoring `before` drops the stroke; delete removes it too.
        assert_ne!(before, b);
        assert!(b.remove(&id));
        assert!(b.strokes.is_empty());
        let full: Vec<String> = (0..MAX_STROKES).filter_map(|i| b.add_stroke(&[[0., i as f32], [9., i as f32]], "#FFFFFF", 2., 1.)).collect();
        assert_eq!(full.len(), MAX_STROKES);
        assert!(b.add_stroke(&[[0., 0.], [9., 9.]], "#FFFFFF", 2., 1.).is_none(), "capped at MAX_STROKES");
    }

    #[test]
    fn connector_labels_edit_trim_clear_and_persist() {
        let root = temp();
        let mut b = Board::default();
        let a = b.add_sticky(0., 0., STICKY_COLORS[0]);
        let c = b.add_sticky(400., 0., STICKY_COLORS[1]);
        let link = b.connect(&a, &c).unwrap();
        assert_eq!(b.text(&link), Some(""));
        assert!(b.set_text(&link, "  leads to  "));
        assert_eq!(b.connectors[0].label.as_deref(), Some("leads to"));
        assert!(b.set_label(&link, &"x".repeat(500)));
        assert_eq!(b.connectors[0].label.as_ref().unwrap().len(), MAX_LABEL);
        assert!(b.set_label(&link, "then"));
        save(&root, &b).unwrap();
        assert_eq!(load(&root).unwrap().connectors[0].label.as_deref(), Some("then"));
        assert!(b.set_label(&link, "   "));
        assert_eq!(b.connectors[0].label, None, "blank clears the label");
        assert!(!b.set_label("nope", "x"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn sanitize_drops_dangling_links_and_bad_numbers() {
        let mut b = Board::default();
        let s = b.add_sticky(f32::NAN, f32::INFINITY, "nope");
        b.connectors.push(BoardConnector {
            id: "x".into(),
            from_id: s.clone(),
            to_id: "gone".into(),
            label: None,
        });
        b.sanitize();
        assert!(b.connectors.is_empty());
        assert_eq!((b.stickies[0].x, b.stickies[0].y), (0., 0.));
        assert_eq!(b.stickies[0].color, STICKY_COLORS[0]);
    }
}
