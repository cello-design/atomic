use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use kurbo::{Affine, BezPath, PathEl, Point, Rect, Shape};

use super::Node;

const LOCAL_MAX_ENTRIES: usize = 4_096;
const LOCAL_MAX_BYTES: usize = 32 * 1024 * 1024;
const LOCAL_MAX_ENTRY_BYTES: usize = 8 * 1024 * 1024;

const RUNE_MAX_ENTRIES: usize = 4_096;
const RUNE_MAX_BYTES: usize = 48 * 1024 * 1024;
const RUNE_MAX_ENTRY_BYTES: usize = 8 * 1024 * 1024;

const RUNE_AREA_MAX_ENTRIES: usize = 2_048;
const RUNE_AREA_MAX_BYTES: usize = 64 * 1024 * 1024;
const RUNE_AREA_MAX_ENTRY_BYTES: usize = 8 * 1024 * 1024;
const MAX_SCALES_PER_PATH: usize = 8;

#[derive(Debug)]
pub(crate) struct LocalGeometry {
    pub(crate) path: BezPath,
    pub(crate) bounds: Rect,
    /// Min/max across all coordinates (including `MoveTo` and Bézier control points)
    /// when `is_finite` is true and at least one coordinate is present.
    coord_extents: Option<(f64, f64, f64, f64)>,
    pub(crate) valid: bool,
    pub(crate) is_finite: bool,
    pub(crate) has_segments: bool,
    pub(crate) is_axis_aligned_rect: bool,
}

fn check_axis_aligned_rect(path: &BezPath) -> bool {
    let mut pts: Vec<Point> = Vec::with_capacity(5);
    let mut closed = false;
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) => {
                if !pts.is_empty() {
                    return false;
                }
                pts.push(p);
            }
            PathEl::LineTo(p) => {
                if pts.last().is_none_or(|prev| prev.distance(p) > 1e-4) {
                    pts.push(p);
                }
            }
            PathEl::ClosePath => closed = true,
            PathEl::QuadTo(..) | PathEl::CurveTo(..) => return false,
        }
    }
    if !closed {
        return false;
    }
    if pts.len() == 5 && pts.first().zip(pts.last()).is_some_and(|(a, b)| a.distance(*b) < 1e-4) {
        pts.pop();
    }
    if pts.len() != 4 {
        return false;
    }
    for i in 0..4 {
        let a = pts[i];
        let b = pts[(i + 1) % 4];
        if (b.x - a.x).abs() > 1e-3 && (b.y - a.y).abs() > 1e-3 {
            return false;
        }
    }
    true
}

impl LocalGeometry {
    fn parse(d: &str) -> Self {
        match BezPath::from_svg(d) {
            Ok(path) => {
                let has_segments = path.segments().next().is_some();
                let bounds = if has_segments {
                    path.bounding_box()
                } else {
                    Rect::ZERO
                };
                let (is_finite, coord_extents) = inspect_path_coords(&path);
                let is_axis_aligned_rect = has_segments && check_axis_aligned_rect(&path);
                Self {
                    path,
                    bounds,
                    coord_extents,
                    valid: true,
                    is_finite,
                    has_segments,
                    is_axis_aligned_rect,
                }
            }
            Err(_) => Self {
                path: BezPath::new(),
                bounds: Rect::ZERO,
                coord_extents: None,
                valid: false,
                is_finite: true,
                has_segments: false,
                is_axis_aligned_rect: false,
            },
        }
    }

    fn estimated_bytes(&self, key_len: usize) -> usize {
        let path_bytes = self
            .path
            .elements()
            .len()
            .saturating_mul(std::mem::size_of::<PathEl>());
        key_len
            .saturating_add(path_bytes)
            .saturating_add(std::mem::size_of::<Self>() + 96)
    }

    pub(crate) fn transformed_path(&self, x: f64, y: f64, scale: f64) -> BezPath {
        if self.path.elements().is_empty() {
            return BezPath::new();
        }
        let mut out = self.path.clone();
        out.apply_affine(Affine::translate((x, y)) * Affine::scale(scale));
        out
    }

    pub(crate) fn transformed_bounds(&self, x: f64, y: f64, scale: f64) -> Rect {
        if !self.has_segments {
            return Rect::ZERO;
        }
        if x.is_finite() && y.is_finite() && scale.is_finite() && self.bounds.is_finite() {
            let x0 = x + scale * self.bounds.x0;
            let y0 = y + scale * self.bounds.y0;
            let x1 = x + scale * self.bounds.x1;
            let y1 = y + scale * self.bounds.y1;
            if x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite() {
                return if scale >= 0.0 {
                    Rect::new(x0, y0, x1, y1)
                } else {
                    Rect::new(x1, y1, x0, y0)
                };
            }
        }
        self.transformed_path(x, y, scale).bounding_box()
    }

    pub(crate) fn is_transformed_finite(&self, x: f64, y: f64, scale: f64) -> bool {
        if !self.is_finite || !x.is_finite() || !y.is_finite() || !scale.is_finite() {
            return false;
        }
        let Some((min_x, min_y, max_x, max_y)) = self.coord_extents else {
            return true;
        };
        (x + scale * min_x).is_finite()
            && (x + scale * max_x).is_finite()
            && (y + scale * min_y).is_finite()
            && (y + scale * max_y).is_finite()
    }

    pub(crate) fn contains_world(&self, x: f64, y: f64, scale: f64, point: Point) -> bool {
        if !self.has_segments {
            return false;
        }
        if scale > 0.0
            && scale.is_finite()
            && x.is_finite()
            && y.is_finite()
            && point.x.is_finite()
            && point.y.is_finite()
            && self.bounds.is_finite()
        {
            let wb = self.transformed_bounds(x, y, scale);
            if wb.is_finite() {
                let eps = 1e-6
                    * (1.0
                        + wb.x0
                            .abs()
                            .max(wb.x1.abs())
                            .max(wb.y0.abs())
                            .max(wb.y1.abs()));
                if point.x < wb.x0 - eps
                    || point.x > wb.x1 + eps
                    || point.y < wb.y0 - eps
                    || point.y > wb.y1 + eps
                {
                    return false;
                }
            }
            let lx = (point.x - x) / scale;
            let ly = (point.y - y) / scale;
            if lx.is_finite() && ly.is_finite() {
                return self.path.contains(Point::new(lx, ly));
            }
        }
        self.transformed_path(x, y, scale).contains(point)
    }
}

fn inspect_path_coords(path: &BezPath) -> (bool, Option<(f64, f64, f64, f64)>) {
    let mut is_finite = true;
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    let mut any = false;

    let mut visit = |p: Point| {
        any = true;
        if !p.x.is_finite() || !p.y.is_finite() {
            is_finite = false;
        } else {
            min_x = min_x.min(p.x);
            max_x = max_x.max(p.x);
            min_y = min_y.min(p.y);
            max_y = max_y.max(p.y);
        }
    };

    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) | PathEl::LineTo(p) => visit(p),
            PathEl::QuadTo(c, p) => {
                visit(c);
                visit(p);
            }
            PathEl::CurveTo(c1, c2, p) => {
                visit(c1);
                visit(c2);
                visit(p);
            }
            PathEl::ClosePath => {}
        }
    }

    let extents = (any && is_finite).then_some((min_x, min_y, max_x, max_y));
    (is_finite, extents)
}

/// Converts a Kurbo `BezPath` directly into a flattened `rune::Path` with the same command and
/// error-handling semantics as `rune::Path::from_svg(&transformed.to_svg())`, without formatting
/// or re-parsing SVG text.
fn bez_to_rune_path(path: &BezPath, origin_x: f64, origin_y: f64, scale: f64) -> rune::Path {
    let map_pt = |p: Point| -> Option<[f32; 2]> {
        let x = ((p.x - origin_x) * scale) as f32;
        let y = ((p.y - origin_y) * scale) as f32;
        (x.is_finite() && y.is_finite()).then_some([x, y])
    };

    let mut out = rune::Path::new();
    let mut subpath_start = [0.0f32; 2];
    let mut after_close = false;
    let mut started = false;

    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) => {
                let Some(pt) = map_pt(p) else { break };
                out = out.move_to(pt);
                subpath_start = pt;
                after_close = false;
                started = true;
            }
            PathEl::LineTo(p) => {
                if !started {
                    break;
                }
                let Some(pt) = map_pt(p) else { break };
                if after_close {
                    out = out.move_to(subpath_start);
                    after_close = false;
                }
                out = out.line_to(pt);
            }
            PathEl::QuadTo(c, p) => {
                if !started {
                    break;
                }
                let (Some(cp), Some(pt)) = (map_pt(c), map_pt(p)) else {
                    break;
                };
                if after_close {
                    out = out.move_to(subpath_start);
                    after_close = false;
                }
                out = out.quad_to(cp, pt);
            }
            PathEl::CurveTo(c1, c2, p) => {
                if !started {
                    break;
                }
                let (Some(p1), Some(p2), Some(pt)) = (map_pt(c1), map_pt(c2), map_pt(p)) else {
                    break;
                };
                if after_close {
                    out = out.move_to(subpath_start);
                    after_close = false;
                }
                out = out.cubic_to(p1, p2, pt);
            }
            PathEl::ClosePath => {
                if !started {
                    break;
                }
                out = out.close();
                after_close = true;
            }
        }
    }

    out
}

fn estimate_rune_path_bytes(key_len: usize, path: &rune::Path) -> usize {
    key_len
        .saturating_add(path.retained_bytes())
        .saturating_add(std::mem::size_of::<rune::Path>() + 96)
}

fn estimate_rune_area_bytes(key_len: usize, area: &rune::Area) -> usize {
    let contours = area.contours();
    let contours_inner: usize = contours
        .iter()
        .map(|c| c.capacity().saturating_mul(std::mem::size_of::<[f32; 2]>()))
        .sum();
    let (verts, tris) = area.triangles();
    let mesh_bytes = contours
        .len()
        .saturating_mul(std::mem::size_of::<Vec<[f32; 2]>>())
        .saturating_add(contours_inner)
        .saturating_add(verts.len().saturating_mul(std::mem::size_of::<[f32; 2]>()))
        .saturating_add(
            tris.len()
                .saturating_mul(std::mem::size_of::<([usize; 3], u32)>()),
        );
    key_len
        .saturating_add(mesh_bytes)
        .saturating_add(std::mem::size_of::<rune::Area>() + 192)
}

#[inline]
fn canonical_f64_bits(v: f64) -> u64 {
    if v == 0.0 {
        0.0f64.to_bits()
    } else {
        v.to_bits()
    }
}

struct LruNode<K, V> {
    key: K,
    value: V,
    bytes: usize,
    prev: Option<usize>,
    next: Option<usize>,
}

struct LruStore<K, V> {
    slots: Vec<Option<LruNode<K, V>>>,
    free: Vec<usize>,
    head: Option<usize>,
    tail: Option<usize>,
    len: usize,
    bytes: usize,
    max_entries: usize,
    max_bytes: usize,
    max_entry_bytes: usize,
}

impl<K, V> LruStore<K, V> {
    fn new(max_entries: usize, max_bytes: usize, max_entry_bytes: usize) -> Self {
        Self {
            slots: Vec::new(),
            free: Vec::new(),
            head: None,
            tail: None,
            len: 0,
            bytes: 0,
            max_entries,
            max_bytes,
            max_entry_bytes,
        }
    }

    #[inline]
    fn can_fit(&self, entry_bytes: usize) -> bool {
        self.max_entries > 0
            && entry_bytes <= self.max_entry_bytes
            && entry_bytes <= self.max_bytes
    }

    #[inline]
    fn get(&self, idx: usize) -> &LruNode<K, V> {
        self.slots[idx].as_ref().expect("live LRU slot")
    }

    fn move_to_front(&mut self, idx: usize) {
        if self.head == Some(idx) {
            return;
        }
        let (prev, next) = {
            let node = self.slots[idx].as_ref().expect("live LRU slot");
            (node.prev, node.next)
        };
        if let Some(p) = prev {
            self.slots[p].as_mut().expect("live prev slot").next = next;
        }
        if let Some(n) = next {
            self.slots[n].as_mut().expect("live next slot").prev = prev;
        } else {
            self.tail = prev;
        }
        let old_head = self.head;
        {
            let node = self.slots[idx].as_mut().expect("live LRU slot");
            node.prev = None;
            node.next = old_head;
        }
        if let Some(h) = old_head {
            self.slots[h].as_mut().expect("live head slot").prev = Some(idx);
        } else {
            self.tail = Some(idx);
        }
        self.head = Some(idx);
    }

    fn push_front(&mut self, key: K, value: V, bytes: usize) -> usize {
        let old_head = self.head;
        let node = LruNode {
            key,
            value,
            bytes,
            prev: None,
            next: old_head,
        };
        let idx = if let Some(slot) = self.free.pop() {
            self.slots[slot] = Some(node);
            slot
        } else {
            let slot = self.slots.len();
            self.slots.push(Some(node));
            slot
        };
        if let Some(h) = old_head {
            self.slots[h].as_mut().expect("live head slot").prev = Some(idx);
        } else {
            self.tail = Some(idx);
        }
        self.head = Some(idx);
        self.len += 1;
        self.bytes = self.bytes.saturating_add(bytes);
        idx
    }

    fn remove(&mut self, idx: usize) -> Option<K> {
        let node = self.slots.get_mut(idx)?.take()?;
        if let Some(p) = node.prev {
            self.slots[p].as_mut().expect("live prev slot").next = node.next;
        } else {
            self.head = node.next;
        }
        if let Some(n) = node.next {
            self.slots[n].as_mut().expect("live next slot").prev = node.prev;
        } else {
            self.tail = node.prev;
        }
        self.free.push(idx);
        self.len -= 1;
        self.bytes = self.bytes.saturating_sub(node.bytes);
        Some(node.key)
    }

    fn pop_tail(&mut self) -> Option<K> {
        let idx = self.tail?;
        let node = self.slots[idx].take()?;
        self.tail = node.prev;
        if let Some(p) = node.prev {
            self.slots[p].as_mut().expect("live prev slot").next = None;
        } else {
            self.head = None;
        }
        self.free.push(idx);
        self.len -= 1;
        self.bytes = self.bytes.saturating_sub(node.bytes);
        Some(node.key)
    }

    fn evict_to_fit(&mut self, incoming_bytes: usize, mut on_evict: impl FnMut(K)) {
        while self.len >= self.max_entries
            || (self.len > 0 && self.bytes.saturating_add(incoming_bytes) > self.max_bytes)
        {
            let Some(key) = self.pop_tail() else {
                break;
            };
            on_evict(key);
        }
    }

    #[cfg(test)]
    fn clear(&mut self) {
        self.slots.clear();
        self.free.clear();
        self.head = None;
        self.tail = None;
        self.len = 0;
        self.bytes = 0;
    }
}

struct LocalGeometryCache {
    index: HashMap<Rc<str>, usize>,
    lru: LruStore<Rc<str>, Rc<LocalGeometry>>,
    #[cfg(test)]
    hits: usize,
    #[cfg(test)]
    misses: usize,
}

impl LocalGeometryCache {
    fn new(max_entries: usize, max_bytes: usize, max_entry_bytes: usize) -> Self {
        Self {
            index: HashMap::new(),
            lru: LruStore::new(max_entries, max_bytes, max_entry_bytes),
            #[cfg(test)]
            hits: 0,
            #[cfg(test)]
            misses: 0,
        }
    }

    fn get_or_parse(&mut self, d: &str) -> Rc<LocalGeometry> {
        if let Some(&idx) = self.index.get(d) {
            #[cfg(test)]
            {
                self.hits += 1;
            }
            self.lru.move_to_front(idx);
            return Rc::clone(&self.lru.get(idx).value);
        }
        #[cfg(test)]
        {
            self.misses += 1;
        }
        let geom = Rc::new(LocalGeometry::parse(d));
        let bytes = geom.estimated_bytes(d.len());
        if self.lru.can_fit(bytes) {
            let index = &mut self.index;
            self.lru.evict_to_fit(bytes, |evicted| {
                index.remove(&evicted);
            });
            let key: Rc<str> = Rc::from(d);
            let idx = self.lru.push_front(Rc::clone(&key), Rc::clone(&geom), bytes);
            self.index.insert(key, idx);
        }
        geom
    }

    #[cfg(test)]
    fn clear(&mut self) {
        self.index.clear();
        self.lru.clear();
        self.hits = 0;
        self.misses = 0;
    }
}

enum ScaleSlots {
    One(u64, usize),
    /// MRU-ordered (most recently used at index 0), bounded to `MAX_SCALES_PER_PATH`.
    Many(Vec<(u64, usize)>),
}

impl ScaleSlots {
    #[inline]
    fn get(&mut self, scale_bits: u64) -> Option<usize> {
        match self {
            Self::One(s, idx) => (*s == scale_bits).then_some(*idx),
            Self::Many(entries) => {
                let pos = entries.iter().position(|(s, _)| *s == scale_bits)?;
                let entry = entries[pos];
                if pos > 0 {
                    entries[..=pos].rotate_right(1);
                }
                Some(entry.1)
            }
        }
    }

    #[inline]
    fn contains(&self, scale_bits: u64) -> bool {
        match self {
            Self::One(s, _) => *s == scale_bits,
            Self::Many(entries) => entries.iter().any(|(s, _)| *s == scale_bits),
        }
    }

    /// Pops and returns the least-recently-used slot index when this path already holds at least
    /// `max_scales` zoom tiers (`max_scales >= 2`).
    fn pop_lru_if_full(&mut self, max_scales: usize) -> Option<usize> {
        match self {
            Self::One(_, _) => None,
            Self::Many(entries) => {
                if entries.len() >= max_scales {
                    let (_, evicted_idx) = entries.pop()?;
                    if entries.len() == 1 {
                        let (s, idx) = entries[0];
                        *self = Self::One(s, idx);
                    }
                    Some(evicted_idx)
                } else {
                    None
                }
            }
        }
    }

    fn insert(&mut self, scale_bits: u64, idx: usize) {
        match self {
            Self::One(s, existing) => {
                if *s == scale_bits {
                    *existing = idx;
                } else {
                    let prev = (*s, *existing);
                    *self = Self::Many(vec![(scale_bits, idx), prev]);
                }
            }
            Self::Many(entries) => {
                if let Some(pos) = entries.iter().position(|(s, _)| *s == scale_bits) {
                    entries[pos].1 = idx;
                    if pos > 0 {
                        entries[..=pos].rotate_right(1);
                    }
                } else {
                    entries.insert(0, (scale_bits, idx));
                }
            }
        }
    }

    fn remove(&mut self, scale_bits: u64) -> bool {
        match self {
            Self::One(s, _) => *s == scale_bits,
            Self::Many(entries) => {
                if let Some(pos) = entries.iter().position(|(s, _)| *s == scale_bits) {
                    entries.remove(pos);
                }
                if entries.len() == 1 {
                    let (s, idx) = entries[0];
                    *self = Self::One(s, idx);
                    false
                } else {
                    entries.is_empty()
                }
            }
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        match self {
            Self::One(_, _) => 1,
            Self::Many(entries) => entries.len(),
        }
    }
}

struct ScaledRuneCache<V> {
    by_d: HashMap<Rc<str>, ScaleSlots>,
    lru: LruStore<(Rc<str>, u64), V>,
    max_scales_per_path: usize,
    estimate_bytes: fn(usize, &V) -> usize,
    #[cfg(test)]
    hits: usize,
    #[cfg(test)]
    misses: usize,
}

type RunePathCache = ScaledRuneCache<rune::Path>;
type RuneAreaCache = ScaledRuneCache<rune::Area>;

impl<V: Clone> ScaledRuneCache<V> {
    fn new_with_estimator(
        max_entries: usize,
        max_bytes: usize,
        max_entry_bytes: usize,
        max_scales_per_path: usize,
        estimate_bytes: fn(usize, &V) -> usize,
    ) -> Self {
        Self {
            by_d: HashMap::new(),
            lru: LruStore::new(max_entries, max_bytes, max_entry_bytes),
            max_scales_per_path,
            estimate_bytes,
            #[cfg(test)]
            hits: 0,
            #[cfg(test)]
            misses: 0,
        }
    }

    fn get(&mut self, d: &str, scale_bits: u64) -> Option<V> {
        let idx = self.by_d.get_mut(d)?.get(scale_bits)?;
        #[cfg(test)]
        {
            self.hits += 1;
        }
        self.lru.move_to_front(idx);
        Some(self.lru.get(idx).value.clone())
    }

    fn insert(&mut self, d: &str, scale_bits: u64, value: V) {
        #[cfg(test)]
        {
            self.misses += 1;
        }
        if self.max_scales_per_path == 0 {
            return;
        }
        let bytes = (self.estimate_bytes)(d.len(), &value);
        if !self.lru.can_fit(bytes) {
            return;
        }
        if self.by_d.get(d).is_some_and(|slots| slots.contains(scale_bits)) {
            return;
        }
        if self.max_scales_per_path == 1 {
            if let Some(slots) = self.by_d.remove(d) {
                match slots {
                    ScaleSlots::One(_, evicted_idx) => {
                        self.lru.remove(evicted_idx);
                    }
                    ScaleSlots::Many(entries) => {
                        for (_, evicted_idx) in entries {
                            self.lru.remove(evicted_idx);
                        }
                    }
                }
            }
        } else if let Some(slots) = self.by_d.get_mut(d) {
            while let Some(evicted_idx) = slots.pop_lru_if_full(self.max_scales_per_path) {
                self.lru.remove(evicted_idx);
            }
        }
        let by_d = &mut self.by_d;
        self.lru.evict_to_fit(bytes, |(evicted_d, evicted_scale)| {
            let remove_outer = by_d
                .get_mut(&evicted_d)
                .is_some_and(|slots| slots.remove(evicted_scale));
            if remove_outer {
                by_d.remove(&evicted_d);
            }
        });
        let key_d: Rc<str> = if let Some((existing_d, _)) = self.by_d.get_key_value(d) {
            Rc::clone(existing_d)
        } else {
            Rc::from(d)
        };
        let idx = self
            .lru
            .push_front((Rc::clone(&key_d), scale_bits), value, bytes);
        match self.by_d.get_mut(d) {
            Some(slots) => slots.insert(scale_bits, idx),
            None => {
                self.by_d.insert(key_d, ScaleSlots::One(scale_bits, idx));
            }
        }
    }

    #[cfg(test)]
    fn clear(&mut self) {
        self.by_d.clear();
        self.lru.clear();
        self.hits = 0;
        self.misses = 0;
    }
}

impl RunePathCache {
    fn new(max_entries: usize, max_bytes: usize, max_entry_bytes: usize) -> Self {
        Self::new_with_estimator(
            max_entries,
            max_bytes,
            max_entry_bytes,
            MAX_SCALES_PER_PATH,
            estimate_rune_path_bytes,
        )
    }
}

impl RuneAreaCache {
    fn new(max_entries: usize, max_bytes: usize, max_entry_bytes: usize) -> Self {
        Self::new_with_estimator(
            max_entries,
            max_bytes,
            max_entry_bytes,
            MAX_SCALES_PER_PATH,
            estimate_rune_area_bytes,
        )
    }
}

thread_local! {
    static EMPTY_RUNE_AREA: rune::Area = rune::Area::new(&rune::Path::new(), rune::FillRule::NonZero);
    static LOCAL_CACHE: RefCell<LocalGeometryCache> = RefCell::new(LocalGeometryCache::new(
        LOCAL_MAX_ENTRIES,
        LOCAL_MAX_BYTES,
        LOCAL_MAX_ENTRY_BYTES,
    ));
    static RUNE_CACHE: RefCell<RunePathCache> = RefCell::new(RunePathCache::new(
        RUNE_MAX_ENTRIES,
        RUNE_MAX_BYTES,
        RUNE_MAX_ENTRY_BYTES,
    ));
    static RUNE_AREA_CACHE: RefCell<RuneAreaCache> = RefCell::new(RuneAreaCache::new(
        RUNE_AREA_MAX_ENTRIES,
        RUNE_AREA_MAX_BYTES,
        RUNE_AREA_MAX_ENTRY_BYTES,
    ));
}

#[inline]
fn empty_rune_area() -> rune::Area {
    EMPTY_RUNE_AREA.with(Clone::clone)
}

pub(crate) fn local_geometry(d: &str) -> Rc<LocalGeometry> {
    LOCAL_CACHE.with(|cache| cache.borrow_mut().get_or_parse(d))
}

fn rotation_affine(local: &LocalGeometry, node: &Node) -> Option<Affine> {
    if node.rotation_deg.abs() < 1e-6 || !node.rotation_deg.is_finite() {
        return None;
    }
    let unrotated = local.transformed_bounds(node.x, node.y, node.scale);
    let c = unrotated.center().to_vec2();
    Some(Affine::translate(c) * Affine::rotate(node.rotation_deg.to_radians()) * Affine::translate(-c))
}

pub(crate) fn node_path(node: &Node) -> BezPath {
    let local = local_geometry(&node.d);
    let mut path = local.transformed_path(node.x, node.y, node.scale);
    if let Some(rot) = rotation_affine(&local, node) {
        path.apply_affine(rot);
    }
    path
}

pub(crate) fn node_bounds(node: &Node) -> Rect {
    let local = local_geometry(&node.d);
    if let Some(rot) = rotation_affine(&local, node) {
        let mut path = local.transformed_path(node.x, node.y, node.scale);
        path.apply_affine(rot);
        return path.bounding_box();
    }
    local.transformed_bounds(node.x, node.y, node.scale)
}

pub(crate) fn node_contains(node: &Node, point: Point) -> bool {
    let local = local_geometry(&node.d);
    if let Some(rot) = rotation_affine(&local, node) {
        let inv_pt = rot.inverse() * point;
        return local.contains_world(node.x, node.y, node.scale, inv_pt);
    }
    local.contains_world(node.x, node.y, node.scale, point)
}

pub(crate) fn node_geometry_valid(node: &Node) -> bool {
    let local = local_geometry(&node.d);
    local.valid && local.is_transformed_finite(node.x, node.y, node.scale)
}

pub(crate) fn node_rune_path(node: &Node, zoom: f64) -> rune::Path {
    let local = local_geometry(&node.d);
    if !local.has_segments {
        if local.path.elements().is_empty() {
            return rune::Path::new();
        }
        let mut path = local.transformed_path(node.x, node.y, node.scale);
        path.apply_affine(Affine::scale(zoom));
        return bez_to_rune_path(&path, 0.0, 0.0, 1.0);
    }

    if node.rotation_deg.abs() < 1e-6
        && node.scale > 0.0
        && node.scale.is_finite()
        && zoom > 0.0
        && zoom.is_finite()
        && local.is_finite
        && local.bounds.is_finite()
    {
        let effective_scale = node.scale * zoom;
        if effective_scale > 0.0 && effective_scale.is_finite() {
            let scale_bits = canonical_f64_bits(effective_scale);
            if let Some(hit) = RUNE_CACHE.with(|cache| cache.borrow_mut().get(&node.d, scale_bits))
            {
                return hit;
            }
            let built = bez_to_rune_path(
                &local.path,
                local.bounds.x0,
                local.bounds.y0,
                effective_scale,
            );
            RUNE_CACHE.with(|cache| cache.borrow_mut().insert(&node.d, scale_bits, built.clone()));
            return built;
        }
    }

    // Rotated or fallback path: normalize to rotated bounds origin at `zoom`.
    let mut path = node_path(node);
    let r = path.bounding_box();
    path.apply_affine(Affine::scale(zoom) * Affine::translate((-r.x0, -r.y0)));
    bez_to_rune_path(&path, 0.0, 0.0, 1.0)
}

pub(crate) fn node_rune_area(node: &Node, zoom: f64) -> rune::Area {
    let local = local_geometry(&node.d);
    if !local.has_segments {
        return empty_rune_area();
    }

    if node.rotation_deg.abs() < 1e-6
        && node.scale > 0.0
        && node.scale.is_finite()
        && zoom > 0.0
        && zoom.is_finite()
        && local.is_finite
        && local.bounds.is_finite()
    {
        let effective_scale = node.scale * zoom;
        if effective_scale > 0.0 && effective_scale.is_finite() {
            let scale_bits = canonical_f64_bits(effective_scale);
            if let Some(hit) =
                RUNE_AREA_CACHE.with(|cache| cache.borrow_mut().get(&node.d, scale_bits))
            {
                return hit;
            }
            let built = bez_to_rune_path(
                &local.path,
                local.bounds.x0,
                local.bounds.y0,
                effective_scale,
            );
            let area = rune::Area::new(&built, rune::FillRule::NonZero);
            RUNE_AREA_CACHE
                .with(|cache| cache.borrow_mut().insert(&node.d, scale_bits, area.clone()));
            return area;
        }
    }

    // Rotated or fallback path: match rotated node_path(node) bounds and geometry directly.
    let mut path = node_path(node);
    let r = path.bounding_box();
    path.apply_affine(Affine::scale(zoom) * Affine::translate((-r.x0, -r.y0)));
    let built = bez_to_rune_path(&path, 0.0, 0.0, 1.0);
    rune::Area::new(&built, rune::FillRule::NonZero)
}

impl Node {
    /// Reusable triangulated Rune area normalized to `(0, 0)` at `self.scale * zoom`,
    /// matching `Node::rune_path` under `FillRule::NonZero`.
    pub(crate) fn rune_area(&self, zoom: f64) -> rune::Area {
        node_rune_area(self, zoom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Scene;

    fn reset_thread_caches() {
        LOCAL_CACHE.with(|c| c.borrow_mut().clear());
        RUNE_CACHE.with(|c| c.borrow_mut().clear());
        RUNE_AREA_CACHE.with(|c| c.borrow_mut().clear());
    }

    fn local_stats() -> (usize, usize) {
        LOCAL_CACHE.with(|c| {
            let c = c.borrow();
            (c.hits, c.misses)
        })
    }

    fn rune_stats() -> (usize, usize) {
        RUNE_CACHE.with(|c| {
            let c = c.borrow();
            (c.hits, c.misses)
        })
    }

    fn rune_area_stats() -> (usize, usize) {
        RUNE_AREA_CACHE.with(|c| {
            let c = c.borrow();
            (c.hits, c.misses)
        })
    }

    fn reference_editor_rune_path(node: &Node, zoom: f64) -> rune::Path {
        let raw_path = Affine::translate((node.x, node.y))
            * Affine::scale(node.scale)
            * BezPath::from_svg(&node.d).unwrap_or_default();
        let r = raw_path.bounding_box();
        let stage_path = Affine::scale(zoom) * Affine::translate((-r.x0, -r.y0)) * raw_path;
        rune::Path::from_svg(&stage_path.to_svg())
    }

    fn assert_rect_close(actual: Rect, expected: Rect, eps: f64) {
        assert!(
            (actual.x0 - expected.x0).abs() <= eps
                && (actual.y0 - expected.y0).abs() <= eps
                && (actual.x1 - expected.x1).abs() <= eps
                && (actual.y1 - expected.y1).abs() <= eps,
            "rect mismatch: actual={actual:?} expected={expected:?} eps={eps}"
        );
    }

    fn assert_rune_path_close(actual: &rune::Path, expected: &rune::Path, eps: f32) {
        assert_eq!(actual.is_empty(), expected.is_empty());
        if let (Some(ab), Some(eb)) = (actual.bounds(), expected.bounds()) {
            for i in 0..4 {
                assert!(
                    (ab[i] - eb[i]).abs() <= eps,
                    "rune bounds[{i}] mismatch: actual={ab:?} expected={eb:?} eps={eps}"
                );
            }
        } else {
            assert_eq!(actual.bounds(), expected.bounds());
        }
        assert!(
            (actual.length() - expected.length()).abs() <= eps.max(expected.length() * 1e-4),
            "rune length mismatch: actual={} expected={}",
            actual.length(),
            expected.length()
        );
    }

    #[test]
    fn malformed_svg_never_bypasses_validation_after_cache_warmup() {
        reset_thread_caches();
        for bad in ["Z", "M10", "M0 0 X 10 10", "not-an-svg-path"] {
            let mut scene = Scene::default();
            let mut node = Node::new("Rect", 25.0, 40.0);
            node.d = bad.into();
            let id = scene.add(node);

            // Warm both local and rune caches before validate().
            assert!(scene.nodes[id].path().elements().is_empty());
            assert_eq!(scene.nodes[id].bounds(), Rect::ZERO);
            assert!(scene.nodes[id].rune_path(1.5).is_empty());
            assert_eq!(scene.hit(25.0, 40.0), None);

            // Repeated lookup hits the cache, yet validation must still reject malformed SVG.
            assert!(
                scene.validate().is_err(),
                "malformed SVG '{bad}' must still fail validation"
            );
        }
    }

    #[test]
    fn overflow_transform_still_fails_validation() {
        reset_thread_caches();
        let mut scene = Scene::default();
        let mut node = Node::new("Rect", 0.0, 0.0);
        node.d = "M0 0L1e308 0L1e308 10Z".into();
        node.scale = 10.0;
        scene.add(node);

        assert!(scene.validate().is_err());
    }

    #[test]
    fn stale_safety_on_geometry_and_scale_edits() {
        reset_thread_caches();
        let mut scene = Scene::default();
        let id = scene.add(Node::new("Rect", 10.0, 20.0));

        assert_rect_close(
            scene.nodes[id].bounds(),
            Rect::new(10.0, 20.0, 130.0, 140.0),
            1e-9,
        );
        assert_eq!(scene.hit(50.0, 50.0), Some(id));
        let before_rune = scene.nodes[id].rune_path(1.0);
        assert_eq!(before_rune.bounds(), Some([0.0, 0.0, 120.0, 120.0]));

        // Edit `d` in-place: cached geometry must not be stale.
        scene.nodes[id].d = "M0 0H40V60H0Z".into();
        assert_rect_close(
            scene.nodes[id].bounds(),
            Rect::new(10.0, 20.0, 50.0, 80.0),
            1e-9,
        );
        assert_eq!(scene.hit(80.0, 80.0), None);
        assert_eq!(scene.hit(30.0, 50.0), Some(id));
        let after_d_rune = scene.nodes[id].rune_path(1.0);
        assert_eq!(after_d_rune.bounds(), Some([0.0, 0.0, 40.0, 60.0]));

        // Edit `scale` in-place: bounds, hit, and rune_path must update immediately.
        scene.nodes[id].scale = 2.5;
        assert_rect_close(
            scene.nodes[id].bounds(),
            Rect::new(10.0, 20.0, 110.0, 170.0),
            1e-9,
        );
        assert_eq!(scene.hit(90.0, 150.0), Some(id));
        let after_scale_rune = scene.nodes[id].rune_path(1.0);
        assert_eq!(after_scale_rune.bounds(), Some([0.0, 0.0, 100.0, 150.0]));

        // Edit `d` to malformed SVG: validation must immediately reject.
        scene.nodes[id].d = "M0 0 L".into();
        assert!(scene.validate().is_err());
        assert_eq!(scene.nodes[id].bounds(), Rect::ZERO);
        assert_eq!(scene.hit(30.0, 50.0), None);
    }

    #[test]
    fn rune_path_matches_editor_stage_across_curves_offsets_and_transforms() {
        reset_thread_caches();
        let circle_d = Node::new("Circle", 0.0, 0.0).d;
        let cases = [
            // Non-zero local origin rectangle
            ("M25 40L125 40L125 90L25 90Z", -120.0, 340.5, 1.5, 2.0),
            // Circle with cubic Beziers
            (circle_d.as_str(), 50.0, 75.0, 1.25, 0.75),
            // Quadratic Bezier curve
            ("M10 80Q95 10 180 80T350 80L350 140L10 140Z", 15.0, -30.0, 0.8, 1.5),
            // Compound path with inner hole
            (
                "M0 0H100V100H0ZM25 25V75H75V25Z",
                200.0,
                100.0,
                2.0,
                0.5,
            ),
            // Drawing command immediately following Z (SVG 2 subpath continuation)
            ("M10 10L50 10L50 50ZL0 40L30 40Z", -10.0, 20.0, 1.0, 1.25),
        ];

        for (d, x, y, scale, zoom) in cases {
            let mut node = Node::new("Rect", x, y);
            node.d = d.to_string();
            node.scale = scale;

            let actual = node.rune_path(zoom);
            let expected = reference_editor_rune_path(&node, zoom);
            assert_rune_path_close(&actual, &expected, 1e-2);
        }
    }

    #[test]
    fn rune_cache_is_translation_color_and_scale_factor_independent() {
        reset_thread_caches();
        let mut a = Node::new("Circle", 10.0, 20.0);
        a.scale = 2.0;
        a.fill = "#ff0000".into();

        let p1 = a.rune_path(0.5);
        assert_eq!(rune_stats(), (0, 1));

        // Change translation, color, blend, and name: must be a cache hit and bit-identical.
        a.x = -900.0;
        a.y = 1450.25;
        a.fill = "#00ff88".into();
        a.blend = "multiply".into();
        a.name = "Moved".into();

        let p2 = a.rune_path(0.5);
        assert_eq!(rune_stats(), (1, 1));
        assert!(p1.eq_bits(&p2));

        // Same effective scale (node.scale * zoom = 1.0): still a cache hit.
        a.scale = 1.0;
        let p3 = a.rune_path(1.0);
        assert_eq!(rune_stats(), (2, 1));
        assert!(p1.eq_bits(&p3));

        // Different effective scale misses once, then hits.
        let p4 = a.rune_path(2.0);
        assert_eq!(rune_stats(), (2, 2));
        assert!(!p1.eq_bits(&p4));
        let p5 = a.rune_path(2.0);
        assert_eq!(rune_stats(), (3, 2));
        assert!(p4.eq_bits(&p5));

        // Local geometry cache was only parsed once for this `d`.
        let (local_hits, local_misses) = local_stats();
        assert_eq!(local_misses, 1);
        assert!(local_hits >= 4);
    }

    #[test]
    fn degenerate_and_negative_transforms_match_kurbo_semantics() {
        reset_thread_caches();
        // MoveTo-only path has zero bounds regardless of x/y/scale.
        let mut move_only = Node::new("Rect", 100.0, 200.0);
        move_only.d = "M15 25".into();
        move_only.scale = 3.0;
        assert_eq!(move_only.bounds(), Rect::ZERO);
        assert!(!node_contains(&move_only, Point::new(145.0, 275.0)));

        // Zero scale collapses segments to (x, y).
        let mut zero_scale = Node::new("Rect", 30.0, 40.0);
        zero_scale.scale = 0.0;
        assert_eq!(zero_scale.bounds(), Rect::new(30.0, 40.0, 30.0, 40.0));
        assert!(!node_contains(&zero_scale, Point::new(30.0, 40.0)));

        // Negative scale flips bounds cleanly.
        let mut neg_scale = Node::new("Rect", 100.0, 200.0);
        neg_scale.d = "M10 20H50V80H10Z".into();
        neg_scale.scale = -2.0;
        let expected_bounds = (Affine::translate((neg_scale.x, neg_scale.y))
            * Affine::scale(neg_scale.scale)
            * BezPath::from_svg(&neg_scale.d).unwrap())
        .bounding_box();
        assert_rect_close(neg_scale.bounds(), expected_bounds, 1e-9);
        assert_rune_path_close(
            &neg_scale.rune_path(1.0),
            &reference_editor_rune_path(&neg_scale, 1.0),
            1e-2,
        );

        // Non-finite zoom falls back safely without panicking or poisoning cache.
        let normal = Node::new("Rect", 0.0, 0.0);
        assert!(normal.rune_path(f64::NAN).is_empty());
        assert_eq!(rune_stats(), (0, 0));
    }

    #[test]
    fn bounded_lru_caches_enforce_entry_and_byte_limits() {
        // Entry limit + LRU recency on LocalGeometryCache.
        let mut local = LocalGeometryCache::new(2, 1024 * 1024, 1024 * 1024);
        local.get_or_parse("M0 0H10V10H0Z");
        local.get_or_parse("M0 0H20V20H0Z");
        assert_eq!(local.lru.len, 2);
        // Touch first entry so second becomes LRU.
        local.get_or_parse("M0 0H10V10H0Z");
        local.get_or_parse("M0 0H30V30H0Z");
        assert_eq!(local.lru.len, 2);
        assert!(local.index.contains_key("M0 0H10V10H0Z"));
        assert!(!local.index.contains_key("M0 0H20V20H0Z"));
        assert!(local.index.contains_key("M0 0H30V30H0Z"));

        // Byte limit + oversized entry skip on RunePathCache.
        let sample_d = "M0 0H100V100H0Z";
        let sample_path = rune::Path::from_svg(sample_d);
        let one_bytes = estimate_rune_path_bytes(sample_d.len(), &sample_path);

        let mut rune_cache = RunePathCache::new(16, one_bytes * 2, one_bytes * 2);
        rune_cache.insert(sample_d, canonical_f64_bits(1.0), sample_path.clone());
        rune_cache.insert(sample_d, canonical_f64_bits(2.0), sample_path.clone());
        assert_eq!(rune_cache.lru.len, 2);
        assert!(rune_cache.lru.bytes <= one_bytes * 2);

        // Inserting a third scale must evict the LRU scale to stay within byte budget.
        rune_cache.insert(sample_d, canonical_f64_bits(3.0), sample_path.clone());
        assert_eq!(rune_cache.lru.len, 2);
        assert!(rune_cache.lru.bytes <= one_bytes * 2);
        assert!(rune_cache.get(sample_d, canonical_f64_bits(1.0)).is_none());
        assert!(rune_cache.get(sample_d, canonical_f64_bits(2.0)).is_some());
        assert!(rune_cache.get(sample_d, canonical_f64_bits(3.0)).is_some());

        // Oversized single entry must be skipped without evicting warm entries.
        let mut huge = rune::Path::new().move_to([0.0, 0.0]);
        for i in 1..500 {
            huge = huge.line_to([i as f32, (i % 7) as f32]);
        }
        rune_cache.insert("M0 0L1 1", canonical_f64_bits(1.0), huge);
        assert_eq!(rune_cache.lru.len, 2);
        assert!(rune_cache.get("M0 0L1 1", canonical_f64_bits(1.0)).is_none());
        assert!(rune_cache.get(sample_d, canonical_f64_bits(2.0)).is_some());
    }

    #[test]
    fn rune_area_reuses_triangulation_across_pan_color_and_scale_factor() {
        reset_thread_caches();
        let mut a = Node::new("Circle", 10.0, 20.0);
        a.scale = 2.0;
        a.fill = "#ff0000".into();

        let area1 = a.rune_area(0.5);
        assert_eq!(rune_area_stats(), (0, 1));
        assert!(!area1.is_empty());
        assert_eq!(area1.rule(), rune::FillRule::NonZero);

        // Pan, recolor, blend, and rename: O(1) cache hit sharing the same Arc triangulation.
        a.x = -900.0;
        a.y = 1450.25;
        a.fill = "#00ff88".into();
        a.blend = "multiply".into();
        a.name = "Moved".into();

        let area2 = a.rune_area(0.5);
        assert_eq!(rune_area_stats(), (1, 1));
        assert!(area1.shares(&area2));

        // Same effective scale (node.scale * zoom = 1.0): still shares triangulation.
        a.scale = 1.0;
        let area3 = a.rune_area(1.0);
        assert_eq!(rune_area_stats(), (2, 1));
        assert!(area1.shares(&area3));

        // Different effective scale misses once, then hits and shares.
        let area4 = a.rune_area(2.0);
        assert_eq!(rune_area_stats(), (2, 2));
        assert!(!area1.shares(&area4));
        let area5 = a.rune_area(2.0);
        assert_eq!(rune_area_stats(), (3, 2));
        assert!(area4.shares(&area5));
    }

    #[test]
    fn rune_area_invalidates_on_geometry_and_scale_edits() {
        reset_thread_caches();
        let mut node = Node::new("Rect", 10.0, 20.0);

        let before = node.rune_area(1.0);
        assert_eq!(before.bounds(), Some([0.0, 0.0, 120.0, 120.0]));
        assert!(before.contains([60.0, 60.0]));

        // Edit `d` in-place: must immediately produce updated area.
        node.d = "M0 0H40V60H0Z".into();
        let after_d = node.rune_area(1.0);
        assert!(!before.shares(&after_d));
        assert_eq!(after_d.bounds(), Some([0.0, 0.0, 40.0, 60.0]));
        assert!(after_d.contains([20.0, 30.0]));
        assert!(!after_d.contains([60.0, 60.0]));

        // Edit `scale` in-place: must immediately update effective scale.
        node.scale = 2.5;
        let after_scale = node.rune_area(1.0);
        assert!(!after_d.shares(&after_scale));
        assert_eq!(after_scale.bounds(), Some([0.0, 0.0, 100.0, 150.0]));
        assert!(after_scale.contains([80.0, 120.0]));

        // Malformed SVG produces an empty area without panicking.
        node.d = "M0 0 L".into();
        let malformed = node.rune_area(1.0);
        assert!(malformed.is_empty());
        assert_eq!(malformed.bounds(), None);

        // Non-finite zoom falls back safely without poisoning RUNE_AREA_CACHE.
        let stats_before_nan = rune_area_stats();
        let normal = Node::new("Rect", 0.0, 0.0);
        assert!(normal.rune_area(f64::NAN).is_empty());
        assert_eq!(rune_area_stats(), stats_before_nan);

        // Negative scale matches `Area::new(&node.rune_path(zoom), FillRule::NonZero)`.
        let mut neg = Node::new("Rect", 100.0, 200.0);
        neg.d = "M10 20H50V80H10Z".into();
        neg.scale = -2.0;
        let actual_neg = neg.rune_area(1.0);
        let expected_neg = rune::Area::new(&neg.rune_path(1.0), rune::FillRule::NonZero);
        assert!(!actual_neg.is_empty());
        assert_eq!(actual_neg, expected_neg);
        assert_eq!(actual_neg.bounds(), expected_neg.bounds());
    }

    #[test]
    fn rune_area_matches_compound_fills_and_holes() {
        reset_thread_caches();

        // Outer square CW + opposite-winding inner square CCW cuts a hole under NonZero.
        let mut ring = Node::new("Rect", 200.0, 100.0);
        ring.d = "M0 0H100V100H0ZM25 25V75H75V25Z".into();
        ring.scale = 1.5;

        let ring_area = ring.rune_area(1.0);
        let expected_ring = rune::Area::new(&ring.rune_path(1.0), rune::FillRule::NonZero);
        assert!(!ring_area.is_empty());
        assert_eq!(ring_area, expected_ring);
        assert_eq!(ring_area.bounds(), Some([0.0, 0.0, 150.0, 150.0]));
        assert!(ring_area.contains([15.0, 15.0]));
        assert!(!ring_area.contains([75.0, 75.0]));

        // Multi-island compound path (multiple disjoint subpaths in one `d`, as in orbit layers).
        let mut islands = Node::new("Rect", -40.0, 30.0);
        islands.d = "M0 0H20V20H0ZM40 0H60V20H40ZM80 0H100V20H80Z".into();
        islands.scale = 1.0;

        let islands_area = islands.rune_area(2.0);
        let expected_islands = rune::Area::new(&islands.rune_path(2.0), rune::FillRule::NonZero);
        assert!(!islands_area.is_empty());
        assert_eq!(islands_area, expected_islands);
        assert_eq!(islands_area.triangles().1.len(), expected_islands.triangles().1.len());
        assert!(islands_area.contains([20.0, 20.0]));
        assert!(!islands_area.contains([60.0, 20.0]));
        assert!(islands_area.contains([100.0, 20.0]));
        assert!(islands_area.contains([180.0, 20.0]));
    }

    #[test]
    fn rune_area_cache_enforces_byte_and_per_path_zoom_tier_caps() {
        let sample_d = "M0 0H100V100H0Z";
        let sample_area = rune::Area::new(&rune::Path::from_svg(sample_d), rune::FillRule::NonZero);
        let circle_d = Node::new("Circle", 0.0, 0.0).d;
        let circle_area = rune::Area::new(&rune::Path::from_svg(&circle_d), rune::FillRule::NonZero);
        let rect_bytes = estimate_rune_area_bytes(sample_d.len(), &sample_area);
        let circle_bytes = estimate_rune_area_bytes(circle_d.len(), &circle_area);
        assert!(
            circle_bytes > rect_bytes,
            "retained mesh estimate must reflect triangle/vertex count"
        );

        // Global byte cap + oversized entry skip on RuneAreaCache.
        let mut area_cache = RuneAreaCache::new(16, rect_bytes * 2, rect_bytes * 2);
        area_cache.insert(sample_d, canonical_f64_bits(1.0), sample_area.clone());
        area_cache.insert(sample_d, canonical_f64_bits(2.0), sample_area.clone());
        assert_eq!(area_cache.lru.len, 2);
        assert!(area_cache.lru.bytes <= rect_bytes * 2);

        area_cache.insert(sample_d, canonical_f64_bits(3.0), sample_area.clone());
        assert_eq!(area_cache.lru.len, 2);
        assert!(area_cache.lru.bytes <= rect_bytes * 2);
        assert!(area_cache.get(sample_d, canonical_f64_bits(1.0)).is_none());
        assert!(area_cache.get(sample_d, canonical_f64_bits(2.0)).is_some());
        assert!(area_cache.get(sample_d, canonical_f64_bits(3.0)).is_some());

        // Oversized mesh must be skipped without evicting warm entries.
        let mut tight_cache = RuneAreaCache::new(16, rect_bytes * 2, rect_bytes);
        tight_cache.insert(sample_d, canonical_f64_bits(1.0), sample_area.clone());
        tight_cache.insert(&circle_d, canonical_f64_bits(1.0), circle_area);
        assert_eq!(tight_cache.lru.len, 1);
        assert!(tight_cache.get(&circle_d, canonical_f64_bits(1.0)).is_none());
        assert!(tight_cache.get(sample_d, canonical_f64_bits(1.0)).is_some());

        // Per-path zoom tier cap prevents one path from hoarding unbounded zoom tiers.
        let mut tier_cache = RuneAreaCache::new(64, 64 * 1024 * 1024, 8 * 1024 * 1024);
        let total_scales = MAX_SCALES_PER_PATH + 4;
        for i in 1..=total_scales {
            tier_cache.insert(sample_d, canonical_f64_bits(i as f64), sample_area.clone());
        }
        assert_eq!(tier_cache.lru.len, MAX_SCALES_PER_PATH);
        assert_eq!(
            tier_cache.by_d.get(sample_d).map(ScaleSlots::len),
            Some(MAX_SCALES_PER_PATH)
        );
        for i in 1..=4 {
            assert!(tier_cache.get(sample_d, canonical_f64_bits(i as f64)).is_none());
        }
        // Touch the oldest surviving scale (5.0) so 6.0 becomes the per-path LRU.
        assert!(tier_cache.get(sample_d, canonical_f64_bits(5.0)).is_some());
        tier_cache.insert(
            sample_d,
            canonical_f64_bits((total_scales + 1) as f64),
            sample_area,
        );
        assert_eq!(tier_cache.lru.len, MAX_SCALES_PER_PATH);
        assert!(tier_cache.get(sample_d, canonical_f64_bits(5.0)).is_some());
        assert!(tier_cache.get(sample_d, canonical_f64_bits(6.0)).is_none());
        assert!(
            tier_cache
                .get(sample_d, canonical_f64_bits((total_scales + 1) as f64))
                .is_some()
        );
    }
}
