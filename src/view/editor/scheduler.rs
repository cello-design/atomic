//! Centralized frame & wake scheduler for Atomic's window.
//!
//! Replaces scattered per-surface `tx.wake_after(...)` calls with a single owner/region
//! scheduler that:
//! - tracks every scheduled wake by `(Owner, Region, WakeReason)` with an optional deadline;
//! - suppresses offscreen, hidden, unfocused, reduced-motion, and settled decorative work;
//! - retains slower background checks for parked tabs' external edits and active async jobs;
//! - measures redraw requests independently of `view()` construction.

use super::super::{State, chrome, workspace};
use rune::Tx;
use std::time::{Duration, Instant};

/// Default preview window for Home's decorative backdrop shader before settling to static.
pub(in crate::view) const HOME_PREVIEW_DURATION: Duration = Duration::from_secs(3);

/// Slower external-edit poll cadence for parked (offscreen) tabs.
pub(in crate::view) const PARKED_EXTERNAL_POLL_SECS: f64 = 1.5;

/// Throttled audit check cadence when the active canvas is already settled/clean.
pub(in crate::view) const IDLE_AUDIT_POLL_SECS: f64 = 1.0;

/// Who owns a scheduled animation, job, or background poll.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::view) enum Owner {
    /// Home first-screen overlay.
    Home,
    /// A specific project tab identified by `State::tab_id`.
    Tab(u64),
    /// Window-wide shell chrome (command palette/picker warm index, updater).
    Shell,
}

/// Which logical region of the window a scheduled task targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::view) enum Region {
    /// Home screen ambient backdrop surface.
    HomeBackdrop,
    /// Active project canvas viewport (camera glide, LOD settle, timeline, live motion, horizon).
    Canvas,
    /// Active project Moodboard surface.
    Moodboard,
    /// Active project Flows surface.
    Flows,
    /// Active project idle lint/audit indicator.
    Audit,
    /// Header, tab strip, status line, and notifications (export completion, agent ready, remote edit).
    Chrome,
}

/// Why a task is requesting a future wake or a redraw.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::view) enum WakeReason {
    /// Bounded decorative ambient motion (e.g. Home backdrop shader preview).
    Decorative,
    /// User-driven or timeline animation (camera glide, LOD settle, sequence playback, live motion).
    ActiveAnimation,
    /// In-flight async job (export, agent worker, Tabor publish, thumbnail decode, picker warm-up).
    BackgroundJob,
    /// Periodic external-change check (disk sync, remote session/peer, presence, idle audit).
    ExternalPoll,
}

/// Hard deadline after which a bounded task settles and stops requesting frames.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::view) enum Deadline {
    /// Poll-clock deadline in seconds (`t`).
    Seconds(f64),
    /// Monotonic wall-clock deadline (`Instant`).
    Instant(Instant),
}

impl Deadline {
    pub(in crate::view) fn remaining(self, t: f64, now: Instant) -> Duration {
        match self {
            Self::Seconds(at) => Duration::from_secs_f64((at - t).max(0.0)),
            Self::Instant(at) => at.saturating_duration_since(now),
        }
    }

    pub(in crate::view) fn is_expired(self, t: f64, now: Instant) -> bool {
        self.remaining(t, now).is_zero()
    }
}

/// A single registered wake request owned by a surface/region.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::view) struct ScheduledTask {
    pub(in crate::view) owner: Owner,
    pub(in crate::view) region: Region,
    pub(in crate::view) reason: WakeReason,
    /// Next poll-clock timestamp (`t` in seconds) at which this task wants to run.
    pub(in crate::view) next_wake_at: f64,
    /// Optional deadline; decorative tasks automatically expire once reached.
    pub(in crate::view) deadline: Option<Deadline>,
}

/// Snapshot of which regions are currently visible on screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::view) struct Visibility {
    pub(in crate::view) window_visible: bool,
    pub(in crate::view) window_focused: bool,
    pub(in crate::view) keep_gpu_in_background: bool,
    pub(in crate::view) reduce_motion: bool,
    pub(in crate::view) gaming_sleep: bool,
    pub(in crate::view) home_open: bool,
    pub(in crate::view) no_tabs: bool,
    pub(in crate::view) styles_open: bool,
    pub(in crate::view) active_tab_id: u64,
    pub(in crate::view) active_workspace: workspace::Tab,
}

impl Visibility {
    pub(in crate::view) fn from_state(s: &State) -> Self {
        Self {
            window_visible: !s.shell.home.hidden,
            window_focused: !s.shell.home.blurred,
            keep_gpu_in_background: s.shell.prefs.keep_gpu_active_in_background,
            reduce_motion: chrome::reduced(s),
            gaming_sleep: s.shell.prefs.gaming_sleep_mode,
            home_open: s.shell.home.open,
            no_tabs: s.shell.no_tabs,
            styles_open: s.editor.styles,
            active_tab_id: s.tab_id,
            active_workspace: s.editor.tab,
        }
    }

    /// Returns whether `(owner, region)` is currently visible on screen.
    pub(in crate::view) fn is_visible(&self, owner: Owner, region: Region) -> bool {
        if !self.window_visible || self.gaming_sleep {
            return false;
        }
        match region {
            Region::HomeBackdrop => self.home_open && owner == Owner::Home,
            Region::Chrome => true,
            Region::Canvas => {
                !self.home_open
                    && !self.no_tabs
                    && !self.styles_open
                    && owner == Owner::Tab(self.active_tab_id)
                    && matches!(
                        self.active_workspace,
                        workspace::Tab::Design
                            | workspace::Tab::Exports
                            | workspace::Tab::Versions
                    )
            }
            Region::Moodboard => {
                !self.home_open
                    && !self.no_tabs
                    && !self.styles_open
                    && owner == Owner::Tab(self.active_tab_id)
                    && self.active_workspace == workspace::Tab::Mood
            }
            Region::Flows => {
                !self.home_open
                    && !self.no_tabs
                    && !self.styles_open
                    && owner == Owner::Tab(self.active_tab_id)
                    && self.active_workspace == workspace::Tab::Flows
            }
            Region::Audit => {
                !self.home_open
                    && !self.no_tabs
                    && !self.styles_open
                    && owner == Owner::Tab(self.active_tab_id)
                    && self.active_workspace == workspace::Tab::Design
            }
        }
    }

    /// Whether window-level focus/visibility/motion settings permit decorative motion
    /// (independent of whether Home is currently open; used for shader preference queries).
    pub(in crate::view) fn allows_decorative_when_open(&self) -> bool {
        self.window_visible
            && !self.gaming_sleep
            && !self.reduce_motion
            && (self.window_focused || self.keep_gpu_in_background)
    }

    /// Whether a specific decorative `(owner, region)` is allowed to animate right now.
    pub(in crate::view) fn allows_decorative_motion(&self, owner: Owner, region: Region) -> bool {
        self.is_visible(owner, region) && self.allows_decorative_when_open()
    }
}

/// Draw-submission and poll counters measured independently of `view()` construction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::view) struct SchedulerMetrics {
    /// Total poll ticks processed by the scheduler.
    pub(in crate::view) poll_ticks: u64,
    /// Poll ticks that actually requested a redraw (independent of `view()` calls).
    pub(in crate::view) redraw_requests: u64,
    /// Redraw requests caused by decorative motion (must stop incrementing after settling).
    pub(in crate::view) decorative_frames: u64,
    /// Redraw requests caused by active animations (camera, timeline, live motion, horizon).
    pub(in crate::view) animation_frames: u64,
    /// Redraw requests caused by background jobs or external edits (export, agent, remote edit).
    pub(in crate::view) background_wakes: u64,
    /// Poll ticks that ran background checks without submitting any redraw.
    pub(in crate::view) quiet_polls: u64,
    /// Decorative or offscreen work suppressed because its region was not visible or settled.
    pub(in crate::view) suppressed_offscreen: u64,
}

/// Centralized window-level frame & wake scheduler owned by `navigation::Shell`.
#[derive(Default)]
pub(in crate::view) struct FrameScheduler {
    tasks: Vec<ScheduledTask>,
    dirty_regions: Vec<(Owner, Region, WakeReason)>,
    metrics: SchedulerMetrics,
    last_wake_delay: Option<Duration>,
    last_wake_reason: Option<WakeReason>,
    #[allow(dead_code)]
    last_visibility: Option<Visibility>,
}

impl FrameScheduler {
    /// Starts a poll tick: prunes expired decorative entries and due one-shot timers.
    pub(in crate::view) fn begin_tick(&mut self, t: f64, now: Instant, vis: Visibility) {
        self.metrics.poll_ticks += 1;
        self.dirty_regions.clear();
        self.last_visibility = Some(vis);
        self.tasks.retain(|task| {
            if task.reason == WakeReason::Decorative {
                if !vis.allows_decorative_motion(task.owner, task.region) {
                    return false;
                }
                if task.deadline.is_some_and(|d| d.is_expired(t, now)) {
                    return false;
                }
            }
            if task.reason == WakeReason::ActiveAnimation
                && !vis.is_visible(task.owner, task.region)
            {
                return false;
            }
            // Tasks whose wake time has arrived will re-register if they still need future wakes.
            task.next_wake_at > t
        });
    }

    /// Clears all pending wakes when entering Gaming / Sleep Mode.
    pub(in crate::view) fn clear_for_sleep(&mut self) {
        self.tasks.clear();
        self.dirty_regions.clear();
        self.last_wake_delay = None;
        self.last_wake_reason = None;
    }

    /// Registers or updates a wake request. Returns `false` if suppressed due to visibility/motion rules.
    pub(in crate::view) fn schedule(&mut self, task: ScheduledTask, vis: Visibility) -> bool {
        match task.reason {
            WakeReason::Decorative => {
                if !vis.allows_decorative_motion(task.owner, task.region) {
                    self.metrics.suppressed_offscreen += 1;
                    self.cancel(task.owner, task.region, task.reason);
                    return false;
                }
            }
            WakeReason::ActiveAnimation => {
                if !vis.is_visible(task.owner, task.region) {
                    self.metrics.suppressed_offscreen += 1;
                    self.cancel(task.owner, task.region, task.reason);
                    return false;
                }
            }
            WakeReason::BackgroundJob | WakeReason::ExternalPoll => {}
        }
        if let Some(existing) = self.tasks.iter_mut().find(|e| {
            e.owner == task.owner && e.region == task.region && e.reason == task.reason
        }) {
            if task.next_wake_at < existing.next_wake_at {
                existing.next_wake_at = task.next_wake_at;
            }
            existing.deadline = task.deadline;
        } else {
            self.tasks.push(task);
        }
        true
    }

    /// Cancels a specific `(owner, region, reason)` wake request.
    pub(in crate::view) fn cancel(&mut self, owner: Owner, region: Region, reason: WakeReason) {
        self.tasks.retain(|e| {
            !(e.owner == owner && e.region == region && e.reason == reason)
        });
    }

    /// Cancels all wake requests owned by `owner` (e.g. when a tab is parked or closed).
    pub(in crate::view) fn cancel_owner(&mut self, owner: Owner) {
        self.tasks.retain(|e| e.owner != owner);
    }

    /// Cancels only animation/decorative wake requests owned by `owner`, preserving background polls.
    pub(in crate::view) fn cancel_owner_animations(&mut self, owner: Owner) {
        self.tasks.retain(|e| {
            !(e.owner == owner
                && matches!(e.reason, WakeReason::Decorative | WakeReason::ActiveAnimation))
        });
    }

    /// Records that offscreen decorative or animation work was skipped.
    pub(in crate::view) fn record_suppressed(&mut self) {
        self.metrics.suppressed_offscreen += 1;
    }

    /// Marks `(owner, region)` dirty for this tick if its visibility policy permits a redraw.
    pub(in crate::view) fn mark_dirty(
        &mut self,
        owner: Owner,
        region: Region,
        reason: WakeReason,
        vis: Visibility,
    ) -> bool {
        let allowed = match reason {
            WakeReason::Decorative => vis.allows_decorative_motion(owner, region),
            WakeReason::ActiveAnimation => vis.is_visible(owner, region),
            WakeReason::BackgroundJob | WakeReason::ExternalPoll => {
                vis.window_visible && !vis.gaming_sleep
            }
        };
        if !allowed {
            self.metrics.suppressed_offscreen += 1;
            return false;
        }
        if !self.dirty_regions.contains(&(owner, region, reason)) {
            self.dirty_regions.push((owner, region, reason));
        }
        true
    }

    /// Marks a one-shot settle transition dirty (e.g. Home decorative shader transitioning to static)
    /// whenever the target region is visible, even if focus was lost.
    pub(in crate::view) fn mark_settle_dirty(
        &mut self,
        owner: Owner,
        region: Region,
        vis: Visibility,
    ) -> bool {
        if !vis.is_visible(owner, region) {
            self.metrics.suppressed_offscreen += 1;
            return false;
        }
        let entry = (owner, region, WakeReason::Decorative);
        if !self.dirty_regions.contains(&entry) {
            self.dirty_regions.push(entry);
        }
        true
    }

    /// Computes the single earliest wake across all registered tasks, forwards it to `tx`,
    /// updates redraw request metrics, and returns whether any visible region needs a redraw.
    pub(in crate::view) fn finish_tick(&mut self, t: f64, now: Instant, tx: &mut Tx) -> bool {
        let earliest = self.earliest_wake(t, now);
        if let Some((delay, reason)) = earliest {
            tx.wake_after(delay);
            self.last_wake_delay = Some(delay);
            self.last_wake_reason = Some(reason);
        } else {
            self.last_wake_delay = None;
            self.last_wake_reason = None;
        }
        let submitted = !self.dirty_regions.is_empty();
        if submitted {
            self.metrics.redraw_requests += 1;
            if self
                .dirty_regions
                .iter()
                .any(|(_, _, r)| *r == WakeReason::Decorative)
            {
                self.metrics.decorative_frames += 1;
            }
            if self
                .dirty_regions
                .iter()
                .any(|(_, _, r)| *r == WakeReason::ActiveAnimation)
            {
                self.metrics.animation_frames += 1;
            }
            if self.dirty_regions.iter().any(|(_, _, r)| {
                matches!(*r, WakeReason::BackgroundJob | WakeReason::ExternalPoll)
            }) {
                self.metrics.background_wakes += 1;
            }
        } else {
            self.metrics.quiet_polls += 1;
        }
        submitted
    }

    /// Pure computation of the earliest next wake across all active tasks.
    pub(in crate::view) fn earliest_wake(&self, t: f64, now: Instant) -> Option<(Duration, WakeReason)> {
        let mut best: Option<(Duration, WakeReason)> = None;
        for task in &self.tasks {
            let mut delay = Duration::from_secs_f64((task.next_wake_at - t).max(0.0));
            if let Some(dl) = task.deadline {
                let rem = dl.remaining(t, now);
                if task.reason == WakeReason::Decorative && rem.is_zero() {
                    continue;
                }
                if rem < delay {
                    delay = rem;
                }
            }
            match best {
                None => best = Some((delay, task.reason)),
                Some((cur, _)) if delay < cur => best = Some((delay, task.reason)),
                _ => {}
            }
        }
        best
    }

    #[allow(dead_code)]
    pub(in crate::view) fn metrics(&self) -> SchedulerMetrics {
        self.metrics
    }

    #[allow(dead_code)]
    pub(in crate::view) fn active_tasks(&self) -> &[ScheduledTask] {
        &self.tasks
    }

    #[allow(dead_code)]
    pub(in crate::view) fn dirty_regions(&self) -> &[(Owner, Region, WakeReason)] {
        &self.dirty_regions
    }

    #[allow(dead_code)]
    pub(in crate::view) fn last_wake_delay(&self) -> Option<Duration> {
        self.last_wake_delay
    }

    #[allow(dead_code)]
    pub(in crate::view) fn last_wake_reason(&self) -> Option<WakeReason> {
        self.last_wake_reason
    }

    #[allow(dead_code)]
    pub(in crate::view) fn has_decorative_work(&self) -> bool {
        self.tasks
            .iter()
            .any(|task| task.reason == WakeReason::Decorative)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::{home, latency, navigation, project};
    use rune::Env;

    fn sample_visibility() -> Visibility {
        Visibility {
            window_visible: true,
            window_focused: true,
            keep_gpu_in_background: false,
            reduce_motion: false,
            gaming_sleep: false,
            home_open: false,
            no_tabs: false,
            styles_open: false,
            active_tab_id: 1,
            active_workspace: workspace::Tab::Design,
        }
    }

    #[test]
    fn decorative_motion_suppressed_offscreen_unfocused_and_after_deadline() {
        let now = Instant::now();
        let mut sched = FrameScheduler::default();

        // 1. Home closed -> decorative backdrop must be suppressed (no wake, no redraw).
        let closed_vis = sample_visibility();
        sched.begin_tick(1.0, now, closed_vis);
        let scheduled = sched.schedule(
            ScheduledTask {
                owner: Owner::Home,
                region: Region::HomeBackdrop,
                reason: WakeReason::Decorative,
                next_wake_at: 4.0,
                deadline: Some(Deadline::Instant(now + HOME_PREVIEW_DURATION)),
            },
            closed_vis,
        );
        assert!(!scheduled, "closed Home must not schedule decorative wakes");
        assert!(!sched.has_decorative_work());
        assert_eq!(sched.metrics().suppressed_offscreen, 1);
        assert!(sched.earliest_wake(1.0, now).is_none());

        // 2. Home open & focused -> decorative task is accepted with bounded deadline.
        let mut home_vis = sample_visibility();
        home_vis.home_open = true;
        sched.begin_tick(1.1, now, home_vis);
        assert!(sched.schedule(
            ScheduledTask {
                owner: Owner::Home,
                region: Region::HomeBackdrop,
                reason: WakeReason::Decorative,
                next_wake_at: 4.1,
                deadline: Some(Deadline::Instant(now + Duration::from_secs(3))),
            },
            home_vis,
        ));
        assert!(sched.has_decorative_work());
        assert_eq!(
            sched.earliest_wake(1.1, now).map(|(_, r)| r),
            Some(WakeReason::Decorative)
        );

        // 3. Unfocused without keep_gpu_in_background -> decorative task pruned.
        let mut blurred = home_vis;
        blurred.window_focused = false;
        sched.begin_tick(1.2, now, blurred);
        assert!(!sched.has_decorative_work());
        assert!(sched.earliest_wake(1.2, now).is_none());

        // 4. Expired deadline -> decorative task pruned on next tick.
        sched.begin_tick(1.3, now, home_vis);
        assert!(sched.schedule(
            ScheduledTask {
                owner: Owner::Home,
                region: Region::HomeBackdrop,
                reason: WakeReason::Decorative,
                next_wake_at: 2.0,
                deadline: Some(Deadline::Seconds(1.5)),
            },
            home_vis,
        ));
        sched.begin_tick(1.6, now, home_vis);
        assert!(
            !sched.has_decorative_work(),
            "expired decorative deadline must stop requesting frames"
        );
    }

    #[test]
    fn parked_tab_cannot_schedule_canvas_animations_but_retains_background_polls() {
        let now = Instant::now();
        let vis = sample_visibility(); // active_tab_id = 1
        let parked = Owner::Tab(2);
        let mut sched = FrameScheduler::default();

        sched.begin_tick(2.0, now, vis);
        assert!(
            !sched.schedule(
                ScheduledTask {
                    owner: parked,
                    region: Region::Canvas,
                    reason: WakeReason::ActiveAnimation,
                    next_wake_at: 2.008,
                    deadline: None,
                },
                vis,
            ),
            "parked tab must not schedule offscreen canvas animations"
        );
        assert!(
            !sched.mark_dirty(parked, Region::Canvas, WakeReason::ActiveAnimation, vis),
            "parked tab must not submit offscreen animation redraws"
        );
        assert!(
            sched.schedule(
                ScheduledTask {
                    owner: parked,
                    region: Region::Chrome,
                    reason: WakeReason::ExternalPoll,
                    next_wake_at: 2.0 + PARKED_EXTERNAL_POLL_SECS,
                    deadline: None,
                },
                vis,
            ),
            "parked tab must retain slower background external-edit poll"
        );
        assert!(
            sched.mark_dirty(parked, Region::Chrome, WakeReason::BackgroundJob, vis),
            "finishing export or agent job on parked tab must wake visible Chrome"
        );
        let (delay, reason) = sched.earliest_wake(2.0, now).expect("external poll wake");
        assert_eq!(reason, WakeReason::ExternalPoll);
        assert!(delay >= Duration::from_millis(1400));
    }

    #[test]
    fn idle_home_settles_and_stops_decorative_frames_with_parked_tabs() {
        let mut s = latency::identity();
        let parked1 = latency::identity();
        let parked2 = latency::identity();
        let roots = [&s, &parked1, &parked2]
            .map(|st| st.editor.file.parent().unwrap().to_path_buf());
        s.shell.push_parked_for_test(Box::new(parked1));
        s.shell.push_parked_for_test(Box::new(parked2));
        home::enter(&mut s, false);

        let mut app = crate::native_app(s).into_saved_state_runtime((1280., 820.), Env::new(true, 1.));
        let rt = app.runtime_mut();
        rt.frame(0.0);
        rt.window_focus(true);
        rt.frame(0.05);
        assert!(home::should_animate_backdrop(&rt.state));
        assert!(rt.state.shell.scheduler.has_decorative_work());

        // Force Home's decorative deadline to expire and settle.
        rt.state.shell.home.expire_preview_for_test();
        rt.frame(0.10);
        assert!(!home::should_animate_backdrop(&rt.state));
        assert!(!rt.state.shell.scheduler.has_decorative_work());
        let settled_decorative = rt.state.shell.scheduler.metrics().decorative_frames;

        // Leave idle across several ticks: decorative frame count must not increase.
        for step in 1..=6 {
            rt.frame(0.10 + step as f64 * 0.5);
        }
        assert_eq!(
            rt.state.shell.scheduler.metrics().decorative_frames,
            settled_decorative,
            "decorative frame count must stop after settling"
        );
        assert!(
            rt.state.shell.scheduler.metrics().quiet_polls > 0,
            "idle background polls must not count as draw submissions"
        );

        drop(app);
        for root in roots {
            let _ = std::fs::remove_dir_all(root);
        }
    }

    #[test]
    fn parked_tabs_skip_audit_hashing_and_pace_external_sync() {
        let mut s = latency::identity();
        let parked = latency::identity();
        let roots = [&s, &parked].map(|st| st.editor.file.parent().unwrap().to_path_buf());
        let parked_ver_before = parked.editor.audit_ver;
        s.shell.push_parked_for_test(Box::new(parked));

        let mut app = crate::native_app(s).into_saved_state_runtime((1280., 820.), Env::new(true, 1.));
        let rt = app.runtime_mut();
        rt.frame(0.0);
        rt.frame(0.4);
        rt.frame(1.0);

        // Parked tab must not run idle audit hashing while offscreen.
        assert_eq!(
            rt.state.shell.parked_for_test()[0].editor.audit_ver,
            parked_ver_before,
            "parked tab should not hash its scene for idle audit while offscreen"
        );
        // Parked tab's external sync should be paced to the slower background cadence.
        assert!(
            rt.state.shell.parked_for_test()[0].editor.next_disk_check >= 1.5,
            "parked tab external poll should use slower cadence ({})",
            rt.state.shell.parked_for_test()[0].editor.next_disk_check
        );

        drop(app);
        for root in roots {
            let _ = std::fs::remove_dir_all(root);
        }
    }

    #[test]
    fn finishing_export_and_remote_edit_still_wake_view() {
        let mut s = latency::identity();
        project::save(&mut s).unwrap();
        let root = s.editor.file.parent().unwrap().to_path_buf();

        let mut app = crate::native_app(s).into_saved_state_runtime((1280., 820.), Env::new(true, 1.));
        let rt = app.runtime_mut();
        rt.frame(0.0);
        rt.frame(0.05);

        // 1. Finishing export wakes the view via BackgroundJob.
        let (tx_job, rx_job) = std::sync::mpsc::channel();
        rt.state.editor.job = Some(rx_job);
        let wakes_before = rt.state.shell.scheduler.metrics().background_wakes;
        let _ = tx_job.send(Err("synthetic export test".into()));
        rt.frame(0.2);
        assert!(rt.state.editor.job.is_none());
        assert!(
            rt.state.shell.scheduler.metrics().background_wakes > wakes_before,
            "finishing export must wake the view and record a background wake"
        );

        // 2. Active camera animation on visible canvas still wakes and records animation_frames.
        let anim_before = rt.state.shell.scheduler.metrics().animation_frames;
        rt.update(|st, tx| {
            st.editor.apply_wheel_input(
                0.0,
                120.0,
                400.0,
                300.0,
                rune::Mods {
                    cmd: true,
                    ..rune::Mods::default()
                },
                false,
                true,
                false,
                tx,
            );
        });
        rt.frame(0.25);
        assert!(
            rt.state.shell.scheduler.metrics().animation_frames > anim_before,
            "visible canvas animation must remain active"
        );

        // 3. Cancel active animations on park when switching tabs.
        let second = latency::identity();
        let root2 = second.editor.file.parent().unwrap().to_path_buf();
        let first_id = rt.state.tab_id;
        rt.state.shell.push_parked_for_test(Box::new(second));
        assert!(navigation::activate(&mut rt.state, 1));
        assert!(
            !rt.state
                .shell
                .scheduler
                .active_tasks()
                .iter()
                .any(|t| t.owner == Owner::Tab(first_id)
                    && matches!(t.reason, WakeReason::ActiveAnimation | WakeReason::Decorative)),
            "parking a tab must cancel its canvas/decorative animation tasks"
        );

        drop(app);
        let _ = std::fs::remove_dir_all(root);
        let _ = std::fs::remove_dir_all(root2);
    }
}
