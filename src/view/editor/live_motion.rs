//! Editor-only animation. The directory poll observes samples, the Rune frame clock
//! advances them. Never interpolate a transaction or reconstruct missed focus samples.
use super::*;
use crate::agent_presence::{AgentPresenceRecord as Record, FRESH_MS, PresenceMode, Target};
use std::collections::{HashMap, HashSet};

// Native chrome arrival and local agent travel timings, with the agent cubic ease-out.
const ARRIVAL: f64 = 0.115;
const FLASH: f64 = 0.540;
const MAX_TRAVEL: f64 = 160.;
const MAX_EDGES: usize = 24;

fn ease(t: f64) -> f64 {
    1. - (1. - t.clamp(0., 1.)).powi(3)
}

struct Travel {
    from: [f64; 2],
    to: [f64; 2],
    start: f64,
}

impl Travel {
    fn at(&self, t: f64) -> [f64; 2] {
        let k = ease((t - self.start) / ARRIVAL);
        std::array::from_fn(|i| self.from[i] + (self.to[i] - self.from[i]) * k)
    }
}

fn near(a: [f64; 2], b: [f64; 2], zoom: f32) -> bool {
    let d = (b[0] - a[0]).hypot(b[1] - a[1]);
    d <= MAX_TRAVEL && d * f64::from(zoom) <= MAX_TRAVEL
}

fn travel(a: &Record, b: &Record, now: u64, t: f64, zoom: f32) -> Option<Travel> {
    if !a.actor_key.starts_with("s:")
        || a.actor_key != b.actor_key
        || a.mode != PresenceMode::Working
        || b.mode != a.mode
        || a.project_id != b.project_id
        || a.page_id != b.page_id
        || a.branch_id.is_some()
        || b.branch_id.is_some()
        || a.action != b.action
        || !a.is_valid_at(now)
        || !b.is_valid_at(now)
        || b.updated_at_ms <= a.updated_at_ms
        || now - a.updated_at_ms > FLASH_MS
        || a.targets.len() != 1
        || a.targets != b.targets
    {
        return None;
    }
    let (from, to) = (a.point?, b.point?);
    let [l, top, r, bottom] = a.targets[0].bounds;
    let inside = |[x, y]: [f64; 2]| (l..=r).contains(&x) && (top..=bottom).contains(&y);
    (from != to && inside(from) && inside(to) && near(from, to, zoom)).then_some(Travel {
        from,
        to,
        start: t,
    })
}
const FLASH_MS: u64 = (FLASH * 1000.) as u64;

struct Edge {
    actor: String,
    event: String,
    target: Target,
    start: f64,
    expires: u64,
    ink: u32,
}

#[derive(Default)]
pub(in crate::view) struct LiveMotion {
    pub(in crate::view) next_read: f64,
    pub(in crate::view) refresh: bool,
    scope: Option<(String, String, Option<String>, u8)>,
    since: u64,
    seen: HashMap<String, u64>,
    applied: HashSet<String>,
    stale_focus: HashSet<String>,
    flights: HashMap<String, Travel>,
    edges: Vec<Edge>,
    time: f64,
}

impl LiveMotion {
    pub(in crate::view) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(in crate::view) fn scope_changed(
        &mut self,
        project: &str,
        page: &str,
        branch: Option<&str>,
        mode: u8,
        now: u64,
    ) -> bool {
        if self.scope.as_ref().is_some_and(|(p, q, b, m)| {
            p == project && q == page && b.as_deref() == branch && *m == mode
        }) {
            return false;
        }
        self.reset();
        self.scope = Some((project.into(), page.into(), branch.map(str::to_owned), mode));
        self.since = now;
        true
    }

    /// Receipts may arrive before the normal clean reload. Walk backwards only
    /// through revisions leading to these exact loaded bytes. Never replay history.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::view) fn observe(
        &mut self,
        old: &[Record],
        next: &[Record],
        scene: &Scene,
        revision: &str,
        now: u64,
        t: f64,
        zoom: f32,
        animate: bool,
    ) {
        self.seen.retain(|_, until| *until >= now);
        self.applied.clear();
        self.stale_focus.clear();
        self.flights
            .retain(|key, _| next.iter().any(|r| &r.actor_key == key));
        for rec in next {
            if rec.mode == PresenceMode::Working
                && rec.branch_id.is_none()
                && rec
                    .targets
                    .iter()
                    .any(|target| Target::capture(scene, target.id).as_ref() != Some(target))
            {
                // The disk revision can arrive before its receipt. Hide the
                // old focus as a unit, but keep any independent receipts below.
                self.stale_focus.insert(rec.actor_key.clone());
                self.flights.remove(&rec.actor_key);
                continue;
            }
            if let Some(prev) = old.iter().find(|p| p.actor_key == rec.actor_key) {
                if prev.point == rec.point
                    && prev.targets == rec.targets
                    && prev.mode == rec.mode
                    && prev.branch_id == rec.branch_id
                    && prev.action == rec.action
                {
                    continue;
                }
                self.flights.remove(&rec.actor_key);
                if animate && let Some(f) = travel(prev, rec, now, t, zoom) {
                    self.flights.insert(rec.actor_key.clone(), f);
                }
            }
        }

        let mut chain = Vec::new();
        let mut head = revision;
        let mut linked = HashSet::new();
        let events: Vec<_> = next
            .iter()
            .filter(|r| r.actor_key.starts_with("s:"))
            .flat_map(|r| r.receipts.iter().map(move |event| (r, event)))
            .filter(|(_, e)| !e.id.is_empty() && e.at_ms <= now && now < e.expires_ms)
            .collect();
        while let Some(&(rec, event)) = events
            .iter()
            .filter(|(_, e)| e.after == head && !linked.contains(&e.id))
            .max_by_key(|(_, e)| e.at_ms)
        {
            linked.insert(event.id.clone());
            chain.push((rec, event));
            let Some(prev) = event.before.as_deref() else {
                break;
            };
            head = prev;
        }
        self.edges
            .retain(|edge| linked.contains(&edge.event) && edge.expires > now);
        let mut claimed = HashSet::new();
        let mut valid = HashSet::new();
        for (rec, event) in chain {
            let is_new = self
                .seen
                .insert(event.id.clone(), event.at_ms.saturating_add(FRESH_MS))
                .is_none();
            let fresh =
                animate && is_new && event.at_ms > self.since && now - event.at_ms <= FRESH_MS;
            let mut all = !event.targets.is_empty();
            for target in &event.targets {
                if !claimed.insert(target.id)
                    || Target::capture(scene, target.id).as_ref() != Some(target)
                {
                    all = false;
                    continue;
                }
                valid.insert((event.id.as_str(), target.id));
                if fresh {
                    self.edges.push(Edge {
                        actor: rec.actor_key.clone(),
                        event: event.id.clone(),
                        target: target.clone(),
                        start: t,
                        expires: event.expires_ms,
                        ink: rec.color_hex(),
                    });
                }
            }
            if all
                && rec.mode == PresenceMode::MainCommit
                && rec.receipts.first() == Some(event)
                && rec.targets == event.targets
            {
                self.applied.insert(rec.actor_key.clone());
            }
        }
        self.edges
            .retain(|e| valid.contains(&(e.event.as_str(), e.target.id)));
        self.edges.sort_by(|a, b| b.start.total_cmp(&a.start));
        self.edges.truncate(MAX_EDGES);
        if !animate {
            self.edges.clear();
            self.flights.clear();
        }
    }

    pub(in crate::view) fn advance(
        &mut self,
        t: f64,
        now: u64,
        zoom: f32,
        animate: bool,
    ) -> (bool, bool) {
        let active = !self.flights.is_empty() || !self.edges.is_empty();
        self.time = t;
        self.flights
            .retain(|_, f| animate && t - f.start < ARRIVAL && near(f.from, f.to, zoom));
        self.edges
            .retain(|e| animate && t - e.start < FLASH && now < e.expires);
        (active, !self.flights.is_empty() || !self.edges.is_empty())
    }

    pub(super) fn stale_focus(&self, key: &str) -> bool {
        self.stale_focus.contains(key)
    }

    pub(super) fn applied(&self, key: &str) -> bool {
        self.applied.contains(key)
    }

    pub(super) fn point(&self, rec: &Record) -> Option<[f64; 2]> {
        self.flights
            .get(&rec.actor_key)
            .map(|f| f.at(self.time))
            .or_else(|| rec.anchor_world())
    }

    pub(super) fn paint(
        &self,
        mut stage: El,
        at: &impl Fn(f64, f64) -> [f32; 2],
        [w, h]: [f32; 2],
    ) -> El {
        for edge in &self.edges {
            let [x, y, r, b] = edge.target.bounds;
            let [l, top] = at(x, y);
            let [right, bottom] = at(r, b);
            if right < 0.
                || bottom < 0.
                || l > w
                || top > h
                || right - l > 100_000.
                || bottom - top > 100_000.
            {
                continue;
            }
            let k = ease((self.time - edge.start) / FLASH) as f32;
            // Simultaneous fading wash and soft outward edge. Nothing modifies the artwork.
            let pad = 1. + 5. * k;
            let ink = c(edge.ink);
            stage = stage.child(
                el().key(format!("ext-change-{}-{:?}", edge.actor, edge.target.id))
                    .absolute(l - pad, top - pad)
                    .size(right - l + 2. * pad, bottom - top + 2. * pad)
                    .radius(pad)
                    .fill(ink.alpha(0.13 * (1. - k)))
                    .border(2., ink.alpha(0.92 * (1. - k)))
                    .a11y_hidden(),
            );
        }
        stage
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_presence::{PresenceAction, Receipt, SCHEMA_VERSION};
    use rune::{Env, Runtime};

    fn focus(scene: &Scene, id: Id, ms: u64, x: f64) -> Record {
        let target = Target::capture(scene, id).unwrap();
        Record {
            ephemeral: true,
            schema_version: SCHEMA_VERSION,
            actor_key: "s:one:agent".into(),
            actor_id: "run".into(),
            display_name: "Agent".into(),
            color_index: 1,
            project_id: scene.project_id.clone(),
            page_id: "main".into(),
            mode: PresenceMode::Working,
            branch_id: None,
            action: PresenceAction::Select,
            target_ids: vec![crate::lint::node_id_str(id)],
            target_label: None,
            bounds: Some(target.bounds),
            point: Some([x, 35.]),
            added_count: 0,
            changed_count: 0,
            updated_at_ms: ms,
            expires_at_ms: ms + 1500,
            targets: vec![target],
            receipts: vec![],
        }
    }

    #[test]
    fn factual_focus_interpolates_only_compatible_samples_and_stops() {
        let mut scene = Scene::default();
        let id = scene.add(Node::new("Frame", 0., 0.));
        let id2 = scene.add(Node::new("Frame", 500., 0.));
        let a = focus(&scene, id, 100, 10.);
        let b = focus(&scene, id, 180, 90.);
        let mut live = LiveMotion::default();
        live.observe(&[a.clone()], &[b.clone()], &scene, "", 180, 0., 1., true);
        assert_eq!(live.advance(ARRIVAL / 2., 237, 1., true), (true, true));
        assert_eq!(live.point(&b), Some([80., 35.]));
        // A TTL refresh cannot restart the flight.
        let same = focus(&scene, id, 238, 90.);
        live.observe(
            &[b.clone()],
            &[same.clone()],
            &scene,
            "",
            238,
            ARRIVAL / 2.,
            1.,
            true,
        );
        assert_eq!(live.advance(ARRIVAL, 295, 1., true), (true, false));
        assert_eq!(live.point(&same), b.point);
        assert_eq!(live.advance(1., 1200, 1., true), (false, false));
        for incompatible in [
            focus(&scene, id2, 180, 510.),
            focus(&scene, id, 180, 190.),
            focus(&scene, id, 180, -2.),
            focus(&scene, id, 100, 15.),
            Record {
                branch_id: Some("alt".into()),
                ..b.clone()
            },
            Record {
                mode: PresenceMode::MainCommit,
                ..b.clone()
            },
            Record {
                actor_key: "s:two:agent".into(),
                ..b.clone()
            },
            Record {
                page_id: "poster".into(),
                ..b.clone()
            },
            Record {
                action: PresenceAction::Fill,
                ..b.clone()
            },
        ] {
            assert!(travel(&a, &incompatible, 180, 0., 1.).is_none());
        }
        assert!(travel(&a, &b, 800, 0., 1.).is_none());
        assert!(travel(&a, &b, 180, 0., 3.).is_none());
        live.observe(&[a], &[b.clone()], &scene, "", 180, 1., 1., false);
        assert_eq!(live.point(&b), b.point);
        assert_eq!(live.advance(1.01, 190, 1., false), (false, false));
    }

    fn receipt(name: &str, before: &str, after: &str, targets: Vec<Target>) -> Receipt {
        Receipt {
            id: name.into(),
            at_ms: 200,
            expires_ms: 1900,
            before: Some(before.into()),
            after: after.into(),
            targets,
        }
    }

    #[test]
    fn same_millisecond_commits_survive_heartbeat_without_replay_or_speculation() {
        let mut scene = Scene::default();
        let a = scene.add(Node::new("Square", 10., 0.));
        let b = scene.add(Node::new("Square", 160., 0.));
        let mut r = focus(&scene, a, 210, 20.);
        r.receipts = vec![
            receipt(
                "second",
                "v1",
                "v2",
                vec![Target::capture(&scene, b).unwrap()],
            ),
            receipt("first", "base", "v1", r.targets.clone()),
        ];
        let mut live = LiveMotion::default();
        let records = [r];
        live.observe(&[], &records, &scene, "base", 212, 0., 1., true);
        assert!(live.edges.is_empty());
        live.observe(&[], &records, &scene, "v2", 222, 0.01, 1., true);
        assert_eq!(live.edges.len(), 2);
        assert!(live.applied.is_empty());
        live.observe(&records, &records, &scene, "v2", 232, 0.02, 1., true);
        assert_eq!(live.edges.len(), 2);
        assert_eq!(live.advance(0.01 + FLASH, 770, 1., true), (true, false));
        live.observe(&[], &records, &scene, "v2", 780, 0.6, 1., true);
        assert!(live.edges.is_empty());
        for (now, animate) in [(1500, true), (240, false)] {
            live.reset();
            live.observe(&[], &records, &scene, "v2", now, 0., 1., animate);
            assert!(live.edges.is_empty());
        }
        live.scope_changed(&scene.project_id, "main", None, 0, 300);
        live.observe(&[], &records, &scene, "v2", 310, 0., 1., true);
        assert!(live.edges.is_empty(), "opening a page is not a commit");
        live.reset();
        scene.nodes[a].fill = "changed".into();
        live.observe(&[], &records, &scene, "v2", 212, 0., 1., true);
        assert_eq!(live.edges.len(), 1);
        assert_eq!(live.edges[0].target.id, b);
        assert_eq!(live.advance(0.01, 1900, 1., true), (true, false));
    }

    #[test]
    fn strict_rune_frames_follow_focus_and_change_geometry_without_touching_artwork() {
        let mut s = State::new(
            Document::new(std::path::Path::new("style.json"), editorial_warm()),
            true,
        );
        s.editor = Editor {
            file: "test/atomic.json".into(),
            ..Default::default()
        };
        let id = s.editor.scene.add(Node::new("Square", 0., 0.));
        let before = serde_json::to_vec(&s.editor.scene).unwrap();
        let a = focus(&s.editor.scene, id, 110, 20.);
        let b = focus(&s.editor.scene, id, 150, 60.);
        s.editor
            .live_motion
            .observe(&[a], &[b.clone()], &s.editor.scene, "", 150, 0., 1., true);
        s.editor.external_cursors = vec![b.clone()];
        let mut rt = Runtime::new(
            s,
            super::super::super::view,
            (1280., 800.),
            Env {
                system_dark: true,
                scale: 1.,
            },
        );
        rt.verify_memos(rune::memo::MemoVerifyMode::STRICT);
        rt.frame(1. / 60.);
        rt.frame(1. / 60.); // Let the first on_layout fit the scene before setting the camera.
        rt.state.editor.pan = [40., 50.];
        rt.state.editor.z = 1.;
        let sample = |rt: &mut Runtime<State>, t, now| {
            rt.state.editor.live_motion.advance(t, now, 1., true);
            rt.invalidate();
            rt.frame(1. / 60.);
            rt.find("ext-pointer-s:one:agent").unwrap().0
        };
        let start = sample(&mut rt, 0., 150);
        let mid = sample(&mut rt, ARRIVAL / 2., 208);
        let end = sample(&mut rt, ARRIVAL, 265);
        assert!(start < mid && mid < end);
        assert!(
            (end - start - 40. * rt.state.editor.z).abs() < 1.,
            "{start} {mid} {end}"
        );
        assert!((mid - start - 0.875 * (end - start)).abs() < 1.);
        // A writer saved a resize but has not published the matching sidecar.
        // Neither the old box nor its pointer may survive the new artwork.
        let e = &mut rt.state.editor;
        let original_x = e.scene.nodes[id].x;
        e.scene.nodes[id].x += 28.;
        e.live_motion.observe(
            &[],
            &e.external_cursors,
            &e.scene,
            "new",
            270,
            0.12,
            1.,
            true,
        );
        rt.invalidate();
        rt.frame(1. / 60.);
        for key in [
            "ext-cursor-box-s:one:agent-0",
            "ext-cursor-s:one:agent",
            "ext-pointer-s:one:agent",
        ] {
            assert!(rt.find(key).is_none(), "{key}");
        }
        rt.state.editor.scene.nodes[id].x = original_x;
        let mut applied = b.clone();
        applied.mode = PresenceMode::MainCommit;
        applied.point = None;
        applied
            .receipts
            .push(receipt("real", "base", "rev", applied.targets.clone()));
        let e = &mut rt.state.editor;
        e.external_cursors = vec![applied];
        e.live_motion.observe(
            &[b],
            &e.external_cursors,
            &e.scene,
            "rev",
            290,
            0.14,
            1.,
            true,
        );
        let key = format!("ext-change-s:one:agent-{id:?}");
        rt.invalidate();
        rt.frame(1. / 60.);
        let pos = rt.find(&key).unwrap();
        let old_center = rt.state.editor.screen(60., 60.);
        rt.state.editor.pan = [60., 60.];
        rt.state.editor.z = 1.5;
        rt.state.editor.live_motion.advance(0.30, 450, 1.5, true);
        rt.invalidate();
        rt.frame(1. / 60.);
        let moved = rt.find(&key).unwrap();
        let new_center = rt.state.editor.screen(60., 60.);
        assert_ne!(moved, pos);
        assert!(
            (moved.0 - pos.0 - (new_center[0] - old_center[0])).abs() < 1.,
            "{pos:?} {moved:?}"
        );
        assert!((moved.1 - pos.1 - (new_center[1] - old_center[1])).abs() < 1.);
        assert_eq!(serde_json::to_vec(&rt.state.editor.scene).unwrap(), before);
        assert!(rt.state.editor.undo.is_empty());
        rt.set_system_reduced_motion(true);
        rt.invalidate();
        rt.frame(1. / 60.);
        assert!(rt.find(&key).is_none());
        assert!(rt.find("ext-cursor-s:one:agent").is_some());
        rt.set_system_reduced_motion(false);
        rt.state.editor.changed = true;
        rt.invalidate();
        rt.frame(1. / 60.);
        assert!(rt.find(&key).is_none());
        assert!(rt.find("ext-cursor-s:one:agent").is_none());
    }
}
