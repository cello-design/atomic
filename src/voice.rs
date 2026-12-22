//! Bounded, non-blocking voice dictation via the local Hex desktop app (v3.8.1).
//!
//! Spawns the approved desktop Hex binary directly (no shell, no `PATH` lookup)
//! on a background worker thread so the UI thread never blocks on `start`,
//! `stop`, `cancel`, `poll`, `status`, or `Drop`.

use std::io::Read;
#[cfg(any(target_os = "windows", target_os = "macos", test))]
use std::path::{Component, Path};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Hex CLI exit code when no speech was detected (`docs/cli.md`).
const HEX_EXIT_NO_SPEECH: i32 = 4;

const DEFAULT_STATUS_TIMEOUT: Duration = Duration::from_secs(3);
const DEFAULT_CONTROL_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_MAX_RECORDING: Duration = Duration::from_secs(120);
const DEFAULT_TRANSCRIBE_TIMEOUT: Duration = Duration::from_secs(65);
const DEFAULT_CANCEL_TIMEOUT: Duration = Duration::from_secs(3);
const DEFAULT_POLL_INTERVAL: Duration = Duration::from_millis(25);
const DEFAULT_MAX_CONTROL_BYTES: usize = 16 * 1024;
const DEFAULT_MAX_TRANSCRIPT_BYTES: usize = 64 * 1024;

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Starting = 0,
    Listening = 1,
    Transcribing = 2,
    Cancelling = 3,
    Done = 4,
    Cancelled = 5,
    Failed = 6,
}

impl Phase {
    fn as_str(self) -> &'static str {
        match self {
            Phase::Starting => "Starting Hex…",
            Phase::Listening => "Listening",
            Phase::Transcribing => "Transcribing…",
            Phase::Cancelling => "Cancelling…",
            Phase::Done => "Done",
            Phase::Cancelled => "Cancelled",
            Phase::Failed => "Dictation failed",
        }
    }

    fn from_u8(v: u8) -> Self {
        match v {
            0 => Phase::Starting,
            1 => Phase::Listening,
            2 => Phase::Transcribing,
            3 => Phase::Cancelling,
            4 => Phase::Done,
            5 => Phase::Cancelled,
            _ => Phase::Failed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Control {
    Stop,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FlowMode {
    /// Windows (and fallback): `status --json` -> `dictation start --json` -> `dictation stop --print`.
    StartStop,
    /// macOS: `status --json` -> `dictation start --print` (stopped via `dictation stop --json`).
    PrintingStart,
}

#[derive(Debug, Clone, Copy)]
struct Config {
    status_timeout: Duration,
    control_timeout: Duration,
    max_recording_duration: Duration,
    transcribe_timeout: Duration,
    cancel_timeout: Duration,
    poll_interval: Duration,
    max_control_bytes: usize,
    max_transcript_bytes: usize,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            status_timeout: DEFAULT_STATUS_TIMEOUT,
            control_timeout: DEFAULT_CONTROL_TIMEOUT,
            max_recording_duration: DEFAULT_MAX_RECORDING,
            transcribe_timeout: DEFAULT_TRANSCRIBE_TIMEOUT,
            cancel_timeout: DEFAULT_CANCEL_TIMEOUT,
            poll_interval: DEFAULT_POLL_INTERVAL,
            max_control_bytes: DEFAULT_MAX_CONTROL_BYTES,
            max_transcript_bytes: DEFAULT_MAX_TRANSCRIPT_BYTES,
        }
    }
}

/// Handle to an active user-initiated Hex dictation session.
///
/// All methods are non-blocking and safe to call from the UI thread.
/// Dropping the handle never blocks; if this session still owns an active Hex
/// recording, the background worker cancels it with a bounded timeout.
pub(crate) struct Dictation {
    phase: Arc<AtomicU8>,
    cancel_flag: Arc<AtomicBool>,
    control_tx: Option<Sender<Control>>,
    result_rx: Receiver<Result<String, String>>,
    finished: bool,
}

impl Dictation {
    /// Starts a new dictation session after locating an approved Hex binary.
    ///
    /// Returns immediately while Hex status verification and recording startup
    /// proceed on a background thread.
    pub(crate) fn start() -> Result<Self, String> {
        let binary = resolve_hex_binary()?;
        let runner = Box::new(ProcessRunner { binary });
        let flow = if cfg!(target_os = "macos") {
            FlowMode::PrintingStart
        } else {
            FlowMode::StartStop
        };
        Self::start_with_runner(runner, flow, Config::default())
    }

    fn start_with_runner(
        runner: Box<dyn HexRunner>,
        flow: FlowMode,
        config: Config,
    ) -> Result<Self, String> {
        let phase = Arc::new(AtomicU8::new(Phase::Starting as u8));
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let (control_tx, control_rx) = mpsc::channel();
        let (result_tx, result_rx) = mpsc::channel();

        let worker_phase = Arc::clone(&phase);
        let worker_cancel = Arc::clone(&cancel_flag);

        thread::Builder::new()
            .name("atomic-voice".into())
            .spawn(move || {
                let outcome = match flow {
                    FlowMode::StartStop => run_start_stop(
                        runner.as_ref(),
                        config,
                        &worker_phase,
                        &worker_cancel,
                        &control_rx,
                    ),
                    FlowMode::PrintingStart => run_printing_start(
                        runner.as_ref(),
                        config,
                        &worker_phase,
                        &worker_cancel,
                        &control_rx,
                    ),
                };

                let final_phase = match &outcome {
                    Ok(_) => Phase::Done,
                    Err(OutcomeErr::Cancelled) => Phase::Cancelled,
                    Err(OutcomeErr::Message(_)) => Phase::Failed,
                };
                set_phase(&worker_phase, final_phase);

                let result = match outcome {
                    Ok(text) => Ok(text),
                    Err(OutcomeErr::Cancelled) => Err("Dictation cancelled.".into()),
                    Err(OutcomeErr::Message(msg)) => Err(msg),
                };
                let _ = result_tx.send(result);
            })
            .map_err(|_| "Could not start dictation worker thread.".to_string())?;

        Ok(Self {
            phase,
            cancel_flag,
            control_tx: Some(control_tx),
            result_rx,
            finished: false,
        })
    }

    /// Signals Hex to stop recording and transcribe the captured audio.
    pub(crate) fn stop(&mut self) {
        if self.finished {
            return;
        }
        if let Some(tx) = &self.control_tx {
            let _ = tx.send(Control::Stop);
        }
    }

    /// Signals the session to cancel and discard any recording it owns.
    pub(crate) fn cancel(&mut self) {
        if self.finished {
            return;
        }
        self.cancel_flag.store(true, Ordering::Release);
        if let Some(tx) = &self.control_tx {
            let _ = tx.send(Control::Cancel);
        }
    }

    /// Polls for completion without blocking.
    ///
    /// Returns `Some(Ok(transcript))` or `Some(Err(message))` once when done,
    /// and `None` while in progress or after completion has been observed.
    pub(crate) fn poll(&mut self) -> Option<Result<String, String>> {
        if self.finished {
            return None;
        }
        match self.result_rx.try_recv() {
            Ok(res) => {
                self.finished = true;
                self.control_tx = None;
                Some(res)
            }
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.finished = true;
                self.control_tx = None;
                set_phase(&self.phase, Phase::Failed);
                Some(Err("Dictation worker stopped unexpectedly.".into()))
            }
        }
    }

    /// Returns a concise UI-ready status label for the current session phase.
    pub(crate) fn status(&self) -> &'static str {
        Phase::from_u8(self.phase.load(Ordering::Acquire)).as_str()
    }
}

impl Drop for Dictation {
    fn drop(&mut self) {
        if !self.finished {
            self.cancel_flag.store(true, Ordering::Release);
            if let Some(tx) = self.control_tx.take() {
                let _ = tx.send(Control::Cancel);
            }
        }
    }
}

fn set_phase(phase: &AtomicU8, next: Phase) {
    phase.store(next as u8, Ordering::Release);
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum OutcomeErr {
    Cancelled,
    Message(String),
}

impl OutcomeErr {
    fn msg(s: &str) -> Self {
        Self::Message(s.to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CmdOutput {
    exit_code: Option<i32>,
    stdout: Vec<u8>,
    stdout_truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RunError {
    SpawnFailed,
    Timeout,
    Cancelled,
}

trait PrintingChild: Send {
    fn try_finish(&mut self) -> Result<Option<CmdOutput>, RunError>;
    fn kill_and_reap(&mut self);
}

trait HexRunner: Send + 'static {
    fn run_bounded(
        &self,
        args: &[&str],
        timeout: Duration,
        max_stdout: usize,
        cancel: &AtomicBool,
    ) -> Result<CmdOutput, RunError>;

    fn spawn_printing_start(
        &self,
        max_stdout: usize,
    ) -> Result<Box<dyn PrintingChild>, RunError>;
}

struct ProcessRunner {
    binary: PathBuf,
}

impl ProcessRunner {
    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(&self.binary);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(target_os = "windows")]
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd
    }
}

impl HexRunner for ProcessRunner {
    fn run_bounded(
        &self,
        args: &[&str],
        timeout: Duration,
        max_stdout: usize,
        cancel: &AtomicBool,
    ) -> Result<CmdOutput, RunError> {
        let mut child = self
            .command(args)
            .spawn()
            .map_err(|_| RunError::SpawnFailed)?;

        let stdout_handle = child.stdout.take().map(|pipe| {
            thread::spawn(move || read_bounded_and_drain(pipe, max_stdout))
        });
        let stderr_handle = child
            .stderr
            .take()
            .map(|pipe| thread::spawn(move || drain_stream(pipe)));

        let deadline = Instant::now() + timeout;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) => {
                    if cancel.load(Ordering::Acquire) {
                        let _ = child.kill();
                        let _ = child.wait();
                        break Err(RunError::Cancelled);
                    }
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        break Err(RunError::Timeout);
                    }
                    thread::sleep(Duration::from_millis(15));
                }
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err(RunError::SpawnFailed);
                }
            }
        };

        let (stdout, stdout_truncated) = stdout_handle
            .and_then(|h| h.join().ok())
            .unwrap_or_default();
        if let Some(h) = stderr_handle {
            let _ = h.join();
        }

        let exit_status = status?;
        Ok(CmdOutput {
            exit_code: exit_status.code(),
            stdout,
            stdout_truncated,
        })
    }

    fn spawn_printing_start(
        &self,
        max_stdout: usize,
    ) -> Result<Box<dyn PrintingChild>, RunError> {
        let mut child = self
            .command(&["dictation", "start", "--print"])
            .spawn()
            .map_err(|_| RunError::SpawnFailed)?;

        let stdout_handle = child.stdout.take().map(|pipe| {
            thread::spawn(move || read_bounded_and_drain(pipe, max_stdout))
        });
        let stderr_handle = child
            .stderr
            .take()
            .map(|pipe| thread::spawn(move || drain_stream(pipe)));

        Ok(Box::new(ProcessPrintingChild {
            child,
            stdout_handle,
            stderr_handle,
            reaped: false,
        }))
    }
}

struct ProcessPrintingChild {
    child: Child,
    stdout_handle: Option<thread::JoinHandle<(Vec<u8>, bool)>>,
    stderr_handle: Option<thread::JoinHandle<()>>,
    reaped: bool,
}

impl PrintingChild for ProcessPrintingChild {
    fn try_finish(&mut self) -> Result<Option<CmdOutput>, RunError> {
        if self.reaped {
            return Ok(None);
        }
        match self.child.try_wait() {
            Ok(Some(status)) => {
                self.reaped = true;
                let (stdout, stdout_truncated) = self
                    .stdout_handle
                    .take()
                    .and_then(|h| h.join().ok())
                    .unwrap_or_default();
                if let Some(h) = self.stderr_handle.take() {
                    let _ = h.join();
                }
                Ok(Some(CmdOutput {
                    exit_code: status.code(),
                    stdout,
                    stdout_truncated,
                }))
            }
            Ok(None) => Ok(None),
            Err(_) => {
                self.kill_and_reap();
                Err(RunError::SpawnFailed)
            }
        }
    }

    fn kill_and_reap(&mut self) {
        if !self.reaped {
            let _ = self.child.kill();
            let _ = self.child.wait();
            self.reaped = true;
        }
        if let Some(h) = self.stdout_handle.take() {
            let _ = h.join();
        }
        if let Some(h) = self.stderr_handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for ProcessPrintingChild {
    fn drop(&mut self) {
        self.kill_and_reap();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct HexStatus {
    running: bool,
    pid: Option<u64>,
    capture_state: String,
    capture_recording: Option<String>,
    capture_id: Option<String>,
    meeting_active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SessionGuard {
    hex_pid: Option<u64>,
    capture_id: Option<String>,
}

impl HexStatus {
    fn is_idle(&self) -> bool {
        self.running
            && self.capture_state == "idle"
            && self.capture_recording.is_none()
            && !self.meeting_active
    }

    fn is_recording_owned(&self, guard: &SessionGuard) -> bool {
        if !self.running || self.capture_state != "recording" {
            return false;
        }
        if let (Some(expected_pid), Some(actual_pid)) = (guard.hex_pid, self.pid) {
            if expected_pid != actual_pid {
                return false;
            }
        }
        if let Some(rec) = self.capture_recording.as_deref() {
            if rec != "dictation" {
                return false;
            }
        }
        if let (Some(expected_id), Some(actual_id)) =
            (guard.capture_id.as_deref(), self.capture_id.as_deref())
        {
            if expected_id != actual_id {
                return false;
            }
        }
        true
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum StartOutcome {
    Started { capture_id: Option<String> },
    Unchanged,
}

fn run_start_stop(
    runner: &dyn HexRunner,
    config: Config,
    phase: &AtomicU8,
    cancel_flag: &AtomicBool,
    control_rx: &Receiver<Control>,
) -> Result<String, OutcomeErr> {
    let status = query_status(runner, config, cancel_flag)?;
    let mut guard = verify_idle(&status)?;

    if cancel_flag.load(Ordering::Acquire) {
        return Err(OutcomeErr::Cancelled);
    }

    // Do not abort `dictation start --json` mid-flight on cancel: let the
    // short bounded control call finish so we know whether we own the recording.
    let never_cancel = AtomicBool::new(false);
    let start_out = runner
        .run_bounded(
            &["dictation", "start", "--json"],
            config.control_timeout,
            config.max_control_bytes,
            &never_cancel,
        )
        .map_err(map_control_error)?;

    if start_out.exit_code != Some(0) || start_out.stdout_truncated {
        return Err(OutcomeErr::msg("Could not start Hex dictation."));
    }

    match parse_start_response(&start_out.stdout)? {
        StartOutcome::Unchanged => {
            return Err(OutcomeErr::msg(
                "Hex is already recording another dictation.",
            ));
        }
        StartOutcome::Started { capture_id } => {
            guard.capture_id = capture_id;
        }
    }

    if cancel_flag.load(Ordering::Acquire) {
        set_phase(phase, Phase::Cancelling);
        cancel_if_owned(runner, config, &guard);
        return Err(OutcomeErr::Cancelled);
    }

    set_phase(phase, Phase::Listening);
    let recording_deadline = Instant::now() + config.max_recording_duration;

    loop {
        if cancel_flag.load(Ordering::Acquire) {
            set_phase(phase, Phase::Cancelling);
            cancel_if_owned(runner, config, &guard);
            return Err(OutcomeErr::Cancelled);
        }

        let now = Instant::now();
        if now >= recording_deadline {
            set_phase(phase, Phase::Cancelling);
            cancel_if_owned(runner, config, &guard);
            return Err(OutcomeErr::msg("Dictation timed out."));
        }

        let wait = config
            .poll_interval
            .min(recording_deadline.saturating_duration_since(now));
        match control_rx.recv_timeout(wait) {
            Ok(Control::Stop) => break,
            Ok(Control::Cancel) | Err(RecvTimeoutError::Disconnected) => {
                set_phase(phase, Phase::Cancelling);
                cancel_if_owned(runner, config, &guard);
                return Err(OutcomeErr::Cancelled);
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
    }

    set_phase(phase, Phase::Transcribing);

    // Verify we still own the active recording before calling stop --print.
    let pre_stop = query_status(runner, config, cancel_flag)?;
    if !pre_stop.is_recording_owned(&guard) {
        return Err(OutcomeErr::msg(
            "Dictation session is no longer active.",
        ));
    }

    let stop_out = runner
        .run_bounded(
            &["dictation", "stop", "--print"],
            config.transcribe_timeout,
            config.max_transcript_bytes,
            cancel_flag,
        )
        .map_err(|e| match e {
            RunError::Cancelled => OutcomeErr::Cancelled,
            RunError::Timeout => OutcomeErr::msg("Dictation transcription timed out."),
            RunError::SpawnFailed => OutcomeErr::msg("Could not stop Hex dictation."),
        })?;

    parse_transcript(&stop_out, config.max_transcript_bytes)
}

fn run_printing_start(
    runner: &dyn HexRunner,
    config: Config,
    phase: &AtomicU8,
    cancel_flag: &AtomicBool,
    control_rx: &Receiver<Control>,
) -> Result<String, OutcomeErr> {
    let status = query_status(runner, config, cancel_flag)?;
    let guard = verify_idle(&status)?;

    if cancel_flag.load(Ordering::Acquire) {
        return Err(OutcomeErr::Cancelled);
    }

    let mut child = runner
        .spawn_printing_start(config.max_transcript_bytes)
        .map_err(|_| OutcomeErr::msg("Could not start Hex dictation."))?;

    set_phase(phase, Phase::Listening);
    let recording_deadline = Instant::now() + config.max_recording_duration;

    let stop_requested = loop {
        match child.try_finish() {
            Ok(Some(output)) => {
                if cancel_flag.load(Ordering::Acquire) {
                    return Err(OutcomeErr::Cancelled);
                }
                return parse_transcript(&output, config.max_transcript_bytes);
            }
            Ok(None) => {}
            Err(_) => {
                return Err(OutcomeErr::msg("Hex dictation process failed."));
            }
        }

        if cancel_flag.load(Ordering::Acquire) {
            set_phase(phase, Phase::Cancelling);
            cancel_printing_child(runner, config, &guard, child.as_mut());
            return Err(OutcomeErr::Cancelled);
        }

        let now = Instant::now();
        if now >= recording_deadline {
            set_phase(phase, Phase::Cancelling);
            cancel_printing_child(runner, config, &guard, child.as_mut());
            return Err(OutcomeErr::msg("Dictation timed out."));
        }

        let wait = config
            .poll_interval
            .min(recording_deadline.saturating_duration_since(now));
        match control_rx.recv_timeout(wait) {
            Ok(Control::Stop) => break true,
            Ok(Control::Cancel) | Err(RecvTimeoutError::Disconnected) => {
                set_phase(phase, Phase::Cancelling);
                cancel_printing_child(runner, config, &guard, child.as_mut());
                return Err(OutcomeErr::Cancelled);
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
    };

    if !stop_requested {
        return Err(OutcomeErr::Cancelled);
    }

    set_phase(phase, Phase::Transcribing);

    let pre_stop = query_status(runner, config, cancel_flag)?;
    if !pre_stop.is_recording_owned(&guard) {
        // The recording may have just finished via Hex hotkey; harvest output if ready.
        if let Ok(Some(output)) = child.try_finish() {
            return parse_transcript(&output, config.max_transcript_bytes);
        }
        child.kill_and_reap();
        return Err(OutcomeErr::msg("Dictation session is no longer active."));
    }

    let never_cancel = AtomicBool::new(false);
    let stop_cmd = runner
        .run_bounded(
            &["dictation", "stop", "--json"],
            config.control_timeout,
            config.max_control_bytes,
            &never_cancel,
        )
        .map_err(|e| {
            child.kill_and_reap();
            map_control_error(e)
        })?;

    if stop_cmd.exit_code != Some(0) || stop_cmd.stdout_truncated {
        child.kill_and_reap();
        return Err(OutcomeErr::msg("Could not stop Hex dictation."));
    }

    let transcribe_deadline = Instant::now() + config.transcribe_timeout;
    loop {
        match child.try_finish() {
            Ok(Some(output)) => {
                return parse_transcript(&output, config.max_transcript_bytes);
            }
            Ok(None) => {}
            Err(_) => {
                return Err(OutcomeErr::msg("Hex dictation process failed."));
            }
        }

        if cancel_flag.load(Ordering::Acquire) {
            child.kill_and_reap();
            return Err(OutcomeErr::Cancelled);
        }

        let now = Instant::now();
        if now >= transcribe_deadline {
            child.kill_and_reap();
            return Err(OutcomeErr::msg("Dictation transcription timed out."));
        }

        let wait = config
            .poll_interval
            .min(transcribe_deadline.saturating_duration_since(now));
        thread::sleep(wait);
    }
}

fn query_status(
    runner: &dyn HexRunner,
    config: Config,
    cancel: &AtomicBool,
) -> Result<HexStatus, OutcomeErr> {
    let out = runner
        .run_bounded(
            &["status", "--json"],
            config.status_timeout,
            config.max_control_bytes,
            cancel,
        )
        .map_err(|e| match e {
            RunError::Cancelled => OutcomeErr::Cancelled,
            RunError::Timeout => OutcomeErr::msg("Hex status check timed out."),
            RunError::SpawnFailed => OutcomeErr::msg("Could not run Hex."),
        })?;

    if out.exit_code != Some(0) || out.stdout_truncated {
        return Err(OutcomeErr::msg("Hex is not running."));
    }

    parse_status(&out.stdout).map_err(OutcomeErr::msg)
}

fn verify_idle(status: &HexStatus) -> Result<SessionGuard, OutcomeErr> {
    if !status.running {
        return Err(OutcomeErr::msg("Hex is not running."));
    }
    if !status.is_idle() {
        return Err(OutcomeErr::msg(
            "Hex is busy with another dictation.",
        ));
    }
    Ok(SessionGuard {
        hex_pid: status.pid,
        capture_id: None,
    })
}

fn cancel_if_owned(runner: &dyn HexRunner, config: Config, guard: &SessionGuard) {
    let never_cancel = AtomicBool::new(false);
    let Ok(status) = query_status(runner, config, &never_cancel) else {
        return;
    };
    if !status.is_recording_owned(guard) {
        return;
    }
    let _ = runner.run_bounded(
        &["dictation", "cancel", "--json"],
        config.cancel_timeout,
        config.max_control_bytes,
        &never_cancel,
    );
}

fn cancel_printing_child(
    runner: &dyn HexRunner,
    config: Config,
    guard: &SessionGuard,
    child: &mut dyn PrintingChild,
) {
    if matches!(child.try_finish(), Ok(Some(_))) {
        return;
    }
    cancel_if_owned(runner, config, guard);
    let deadline = Instant::now() + config.cancel_timeout;
    while Instant::now() < deadline {
        if matches!(child.try_finish(), Ok(Some(_))) {
            return;
        }
        thread::sleep(config.poll_interval);
    }
    child.kill_and_reap();
}

fn map_control_error(err: RunError) -> OutcomeErr {
    match err {
        RunError::Cancelled => OutcomeErr::Cancelled,
        RunError::Timeout => OutcomeErr::msg("Hex command timed out."),
        RunError::SpawnFailed => OutcomeErr::msg("Could not run Hex."),
    }
}

fn parse_status(bytes: &[u8]) -> Result<HexStatus, &'static str> {
    let value: Value =
        serde_json::from_slice(bytes).map_err(|_| "Invalid status response from Hex.")?;
    let obj = value
        .as_object()
        .ok_or("Invalid status response from Hex.")?;

    let running = obj.get("status").and_then(Value::as_str) == Some("running");
    let pid = obj.get("pid").and_then(Value::as_u64);

    let capture = obj.get("capture").and_then(Value::as_object);
    let capture_state = capture
        .and_then(|c| c.get("state"))
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();

    let (capture_recording, recording_obj_id) = match capture.and_then(|c| c.get("recording")) {
        Some(Value::String(s)) => (Some(s.clone()), None),
        Some(Value::Object(rec)) => {
            let kind = rec
                .get("kind")
                .or_else(|| rec.get("type"))
                .and_then(Value::as_str)
                .unwrap_or("dictation")
                .to_string();
            let id = rec.get("id").and_then(Value::as_str).map(str::to_string);
            (Some(kind), id)
        }
        Some(Value::Null) | None => (None, None),
        Some(_) => (Some("unknown".to_string()), None),
    };

    let capture_id = capture
        .and_then(|c| c.get("id"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .or(recording_obj_id)
        .or_else(|| {
            obj.get("capture_id")
                .and_then(Value::as_str)
                .map(str::to_string)
        });

    let meeting_active = obj
        .get("meeting")
        .and_then(Value::as_object)
        .and_then(|m| m.get("state"))
        .and_then(Value::as_str)
        .is_some_and(|state| state != "idle");

    Ok(HexStatus {
        running,
        pid,
        capture_state,
        capture_recording,
        capture_id,
        meeting_active,
    })
}

fn parse_start_response(bytes: &[u8]) -> Result<StartOutcome, OutcomeErr> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|_| OutcomeErr::msg("Unexpected start response from Hex."))?;
    let obj = value
        .as_object()
        .ok_or_else(|| OutcomeErr::msg("Unexpected start response from Hex."))?;

    if obj.get("changed").and_then(Value::as_bool) == Some(false)
        || obj.get("unchanged").and_then(Value::as_bool) == Some(true)
    {
        return Ok(StartOutcome::Unchanged);
    }

    if obj.get("ok").and_then(Value::as_bool) == Some(false) {
        return Err(OutcomeErr::msg("Hex refused to start dictation."));
    }

    if obj.get("error").is_some_and(|v| !v.is_null()) {
        return Err(OutcomeErr::msg("Hex refused to start dictation."));
    }

    if obj
        .get("capture")
        .and_then(Value::as_object)
        .and_then(|c| c.get("state"))
        .and_then(Value::as_str)
        == Some("idle")
    {
        return Err(OutcomeErr::msg("Hex did not start recording."));
    }

    let capture_id = extract_capture_id(obj);
    Ok(StartOutcome::Started { capture_id })
}

fn extract_capture_id(obj: &serde_json::Map<String, Value>) -> Option<String> {
    let capture = obj.get("capture").and_then(Value::as_object);
    capture
        .and_then(|c| c.get("id"))
        .and_then(Value::as_str)
        .or_else(|| {
            capture
                .and_then(|c| c.get("recording"))
                .and_then(Value::as_object)
                .and_then(|r| r.get("id"))
                .and_then(Value::as_str)
        })
        .or_else(|| obj.get("capture_id").and_then(Value::as_str))
        .or_else(|| obj.get("session_id").and_then(Value::as_str))
        .or_else(|| obj.get("id").and_then(Value::as_str))
        .map(str::to_string)
}

fn parse_transcript(output: &CmdOutput, max_bytes: usize) -> Result<String, OutcomeErr> {
    match output.exit_code {
        Some(HEX_EXIT_NO_SPEECH) => Err(OutcomeErr::msg("No speech detected.")),
        Some(0) => {
            let text = utf8_prefix_capped(&output.stdout, max_bytes);
            let trimmed = text.trim();
            if trimmed.is_empty() {
                Err(OutcomeErr::msg("No speech detected."))
            } else {
                Ok(trimmed.to_string())
            }
        }
        _ => Err(OutcomeErr::msg("Hex dictation failed.")),
    }
}

fn utf8_prefix_capped(bytes: &[u8], cap: usize) -> String {
    let slice = if bytes.len() > cap {
        &bytes[..cap]
    } else {
        bytes
    };
    match std::str::from_utf8(slice) {
        Ok(s) => s.to_string(),
        Err(err) => {
            let valid_up_to = err.valid_up_to();
            if err.error_len().is_none() {
                std::str::from_utf8(&slice[..valid_up_to])
                    .unwrap_or_default()
                    .to_string()
            } else {
                String::from_utf8_lossy(slice).into_owned()
            }
        }
    }
}

fn read_bounded_and_drain<R: Read>(mut reader: R, cap: usize) -> (Vec<u8>, bool) {
    let mut out = Vec::new();
    let mut truncated = false;
    let mut buf = [0u8; 4096];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if out.len() < cap {
                    let take = (cap - out.len()).min(n);
                    out.extend_from_slice(&buf[..take]);
                    if take < n {
                        truncated = true;
                    }
                } else {
                    truncated = true;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    (out, truncated)
}

fn drain_stream<R: Read>(mut reader: R) {
    let mut buf = [0u8; 1024];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
}

#[cfg(any(target_os = "windows", target_os = "macos", test))]
fn has_no_parent_traversal(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && !path
            .components()
            .any(|c| matches!(c, Component::ParentDir))
}

#[cfg(any(target_os = "windows", test))]
fn is_windows_absolute_str(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
        && !s.contains("..")
}

#[cfg(any(target_os = "windows", test))]
fn resolve_windows_binary(
    appdata: Option<&str>,
    local_appdata: Option<&str>,
    exists: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(dir) = appdata.filter(|s| is_windows_absolute_str(s)) {
        candidates.push(Path::new(dir).join("hex").join("bin").join("hex.com"));
    }
    if let Some(dir) = local_appdata.filter(|s| is_windows_absolute_str(s)) {
        candidates.push(Path::new(dir).join("hex").join("bin").join("hex.com"));
        candidates.push(Path::new(dir).join("Programs").join("Hex").join("hex.com"));
    }
    candidates.into_iter().find(|p| {
        has_no_parent_traversal(p)
            && (!cfg!(target_os = "windows") || p.is_absolute())
            && exists(p)
    })
}

#[cfg(any(target_os = "macos", test))]
fn resolve_macos_binary(home: Option<&str>, exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let mut candidates = vec![PathBuf::from("/Applications/Hex.app/Contents/MacOS/hex")];
    if let Some(dir) = home.filter(|s| s.starts_with('/') && !s.contains("..")) {
        candidates.push(
            Path::new(dir)
                .join("Applications")
                .join("Hex.app")
                .join("Contents")
                .join("MacOS")
                .join("hex"),
        );
    }
    candidates.into_iter().find(|p| {
        has_no_parent_traversal(p)
            && p.to_str().is_some_and(|s| s.starts_with('/'))
            && (!cfg!(target_os = "macos") || p.is_absolute())
            && exists(p)
    })
}

fn resolve_hex_binary() -> Result<PathBuf, String> {
    #[cfg(target_os = "windows")]
    {
        let appdata = std::env::var("APPDATA").ok();
        let local_appdata = std::env::var("LOCALAPPDATA").ok();
        return resolve_windows_binary(appdata.as_deref(), local_appdata.as_deref(), |p| {
            p.is_file()
        })
        .ok_or_else(|| "Hex desktop app was not found in approved Windows locations.".into());
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var("HOME").ok();
        return resolve_macos_binary(home.as_deref(), |p| p.is_file())
            .ok_or_else(|| "Hex desktop app was not found in /Applications/Hex.app.".into());
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        Err("Voice dictation via Hex is only supported on Windows and macOS.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    const IDLE_STATUS: &[u8] =
        br#"{"status":"running","pid":123,"capture":{"state":"idle","recording":null}}"#;
    const BUSY_STATUS: &[u8] =
        br#"{"status":"running","pid":123,"capture":{"state":"recording","recording":"dictation"}}"#;

    struct FakeCall {
        expected: Vec<String>,
        response: Result<CmdOutput, RunError>,
        delay: Duration,
    }

    struct FakeState {
        calls: VecDeque<FakeCall>,
        recorded: Vec<Vec<String>>,
        printing_output: Option<Result<CmdOutput, RunError>>,
        printing_release: Option<Arc<AtomicBool>>,
    }

    struct FakeRunner {
        state: Arc<Mutex<FakeState>>,
    }

    impl FakeRunner {
        fn new(calls: Vec<FakeCall>) -> (Self, Arc<Mutex<FakeState>>) {
            let state = Arc::new(Mutex::new(FakeState {
                calls: calls.into(),
                recorded: Vec::new(),
                printing_output: None,
                printing_release: None,
            }));
            (
                Self {
                    state: Arc::clone(&state),
                },
                state,
            )
        }
    }

    struct FakePrintingChild {
        release: Arc<AtomicBool>,
        output: Option<Result<CmdOutput, RunError>>,
        killed: bool,
    }

    impl PrintingChild for FakePrintingChild {
        fn try_finish(&mut self) -> Result<Option<CmdOutput>, RunError> {
            if self.killed {
                return Ok(None);
            }
            if self.release.load(Ordering::Acquire) {
                match self.output.take() {
                    Some(Ok(out)) => Ok(Some(out)),
                    Some(Err(e)) => Err(e),
                    None => Ok(None),
                }
            } else {
                Ok(None)
            }
        }

        fn kill_and_reap(&mut self) {
            self.killed = true;
        }
    }

    impl HexRunner for FakeRunner {
        fn run_bounded(
            &self,
            args: &[&str],
            _timeout: Duration,
            _max_stdout: usize,
            _cancel: &AtomicBool,
        ) -> Result<CmdOutput, RunError> {
            let arg_vec: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
            let call = {
                let mut guard = self.state.lock().unwrap();
                guard.recorded.push(arg_vec.clone());
                if args == ["dictation", "stop", "--json"] {
                    if let Some(rel) = &guard.printing_release {
                        rel.store(true, Ordering::Release);
                    }
                }
                guard
                    .calls
                    .pop_front()
                    .unwrap_or_else(|| panic!("unexpected Hex command: {arg_vec:?}"))
            };
            assert_eq!(arg_vec, call.expected);
            if !call.delay.is_zero() {
                thread::sleep(call.delay);
            }
            call.response
        }

        fn spawn_printing_start(
            &self,
            _max_stdout: usize,
        ) -> Result<Box<dyn PrintingChild>, RunError> {
            let mut guard = self.state.lock().unwrap();
            guard.recorded.push(vec![
                "dictation".into(),
                "start".into(),
                "--print".into(),
            ]);
            let release = guard
                .printing_release
                .clone()
                .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
            let output = guard.printing_output.take();
            Ok(Box::new(FakePrintingChild {
                release,
                output,
                killed: false,
            }))
        }
    }

    fn ok_cmd(bytes: &[u8]) -> Result<CmdOutput, RunError> {
        Ok(CmdOutput {
            exit_code: Some(0),
            stdout: bytes.to_vec(),
            stdout_truncated: false,
        })
    }

    fn call(args: &[&str], response: Result<CmdOutput, RunError>) -> FakeCall {
        FakeCall {
            expected: args.iter().map(|s| (*s).to_string()).collect(),
            response,
            delay: Duration::ZERO,
        }
    }

    fn fast_config() -> Config {
        Config {
            status_timeout: Duration::from_millis(200),
            control_timeout: Duration::from_millis(200),
            max_recording_duration: Duration::from_secs(2),
            transcribe_timeout: Duration::from_millis(200),
            cancel_timeout: Duration::from_millis(200),
            poll_interval: Duration::from_millis(5),
            max_control_bytes: 16 * 1024,
            max_transcript_bytes: 64 * 1024,
        }
    }

    fn wait_for_status(dictation: &Dictation, expected: &str) {
        let deadline = Instant::now() + Duration::from_secs(1);
        while Instant::now() < deadline {
            if dictation.status() == expected {
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!(
            "timed out waiting for status {expected:?}, got {:?}",
            dictation.status()
        );
    }

    fn wait_for_poll(dictation: &mut Dictation) -> Result<String, String> {
        let deadline = Instant::now() + Duration::from_secs(1);
        while Instant::now() < deadline {
            if let Some(res) = dictation.poll() {
                return res;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("timed out waiting for dictation result");
    }

    #[test]
    fn happy_path_windows_start_stop() {
        let (runner, state) = FakeRunner::new(vec![
            call(&["status", "--json"], ok_cmd(IDLE_STATUS)),
            call(
                &["dictation", "start", "--json"],
                ok_cmd(br#"{"changed":true,"capture":{"id":"cap-42"}}"#),
            ),
            call(
                &["status", "--json"],
                ok_cmd(
                    br#"{"status":"running","pid":123,"capture":{"state":"recording","recording":"dictation","id":"cap-42"}}"#,
                ),
            ),
            call(&["dictation", "stop", "--print"], ok_cmd(b"  hello atomic  \n")),
        ]);

        let mut d =
            Dictation::start_with_runner(Box::new(runner), FlowMode::StartStop, fast_config())
                .unwrap();
        wait_for_status(&d, "Listening");
        d.stop();

        let res = wait_for_poll(&mut d);
        assert_eq!(res, Ok("hello atomic".to_string()));
        assert_eq!(d.status(), "Done");
        assert_eq!(d.poll(), None);
        assert_eq!(state.lock().unwrap().recorded.len(), 4);
    }

    #[test]
    fn happy_path_macos_printing_start() {
        let (runner, state) = FakeRunner::new(vec![
            call(&["status", "--json"], ok_cmd(IDLE_STATUS)),
            call(&["status", "--json"], ok_cmd(BUSY_STATUS)),
            call(&["dictation", "stop", "--json"], ok_cmd(br#"{"changed":true}"#)),
        ]);
        {
            let mut guard = state.lock().unwrap();
            guard.printing_release = Some(Arc::new(AtomicBool::new(false)));
            guard.printing_output = Some(ok_cmd(b"spoken on mac\n"));
        }

        let mut d = Dictation::start_with_runner(
            Box::new(runner),
            FlowMode::PrintingStart,
            fast_config(),
        )
        .unwrap();
        wait_for_status(&d, "Listening");
        d.stop();

        assert_eq!(wait_for_poll(&mut d), Ok("spoken on mac".to_string()));
        assert_eq!(d.status(), "Done");
    }

    #[test]
    fn busy_status_refuses_takeover() {
        let (runner, state) = FakeRunner::new(vec![call(&["status", "--json"], ok_cmd(BUSY_STATUS))]);
        let mut d =
            Dictation::start_with_runner(Box::new(runner), FlowMode::StartStop, fast_config())
                .unwrap();
        let err = wait_for_poll(&mut d).unwrap_err();
        assert!(err.to_lowercase().contains("busy"), "unexpected err: {err}");
        assert_eq!(
            state.lock().unwrap().recorded,
            vec![vec!["status".to_string(), "--json".to_string()]]
        );
    }

    #[test]
    fn unchanged_start_does_not_cancel_unrelated_recording() {
        let (runner, state) = FakeRunner::new(vec![
            call(&["status", "--json"], ok_cmd(IDLE_STATUS)),
            call(
                &["dictation", "start", "--json"],
                ok_cmd(br#"{"changed":false}"#),
            ),
        ]);
        let mut d =
            Dictation::start_with_runner(Box::new(runner), FlowMode::StartStop, fast_config())
                .unwrap();
        let err = wait_for_poll(&mut d).unwrap_err();
        assert!(err.contains("already recording"), "unexpected err: {err}");
        assert_eq!(state.lock().unwrap().recorded.len(), 2);
    }

    #[test]
    fn timeout_cancels_owned_recording() {
        let (runner, state) = FakeRunner::new(vec![
            call(&["status", "--json"], ok_cmd(IDLE_STATUS)),
            call(
                &["dictation", "start", "--json"],
                ok_cmd(br#"{"changed":true,"capture":{"id":"cap-t"}}"#),
            ),
            call(
                &["status", "--json"],
                ok_cmd(
                    br#"{"status":"running","pid":123,"capture":{"state":"recording","recording":"dictation","id":"cap-t"}}"#,
                ),
            ),
            call(
                &["dictation", "cancel", "--json"],
                ok_cmd(br#"{"changed":true}"#),
            ),
        ]);
        let mut cfg = fast_config();
        cfg.max_recording_duration = Duration::from_millis(30);

        let mut d =
            Dictation::start_with_runner(Box::new(runner), FlowMode::StartStop, cfg).unwrap();
        let err = wait_for_poll(&mut d).unwrap_err();
        assert!(err.contains("timed out"), "unexpected err: {err}");
        let recorded = &state.lock().unwrap().recorded;
        assert_eq!(
            recorded.last().unwrap().as_slice(),
            &["dictation", "cancel", "--json"]
        );
    }

    #[test]
    fn stale_capture_id_blocks_stop() {
        let (runner, state) = FakeRunner::new(vec![
            call(&["status", "--json"], ok_cmd(IDLE_STATUS)),
            call(
                &["dictation", "start", "--json"],
                ok_cmd(br#"{"changed":true,"capture":{"id":"cap-1"}}"#),
            ),
            call(
                &["status", "--json"],
                ok_cmd(
                    br#"{"status":"running","pid":123,"capture":{"state":"recording","recording":"dictation","id":"cap-2"}}"#,
                ),
            ),
        ]);

        let mut d =
            Dictation::start_with_runner(Box::new(runner), FlowMode::StartStop, fast_config())
                .unwrap();
        wait_for_status(&d, "Listening");
        d.stop();

        let err = wait_for_poll(&mut d).unwrap_err();
        assert!(err.contains("no longer active"), "unexpected err: {err}");
        assert_eq!(state.lock().unwrap().recorded.len(), 3);
    }

    #[test]
    fn empty_no_speech_and_whitespace() {
        let (runner, _) = FakeRunner::new(vec![
            call(&["status", "--json"], ok_cmd(IDLE_STATUS)),
            call(&["dictation", "start", "--json"], ok_cmd(br#"{"changed":true}"#)),
            call(&["status", "--json"], ok_cmd(BUSY_STATUS)),
            call(
                &["dictation", "stop", "--print"],
                Ok(CmdOutput {
                    exit_code: Some(HEX_EXIT_NO_SPEECH),
                    stdout: Vec::new(),
                    stdout_truncated: false,
                }),
            ),
        ]);
        let mut d =
            Dictation::start_with_runner(Box::new(runner), FlowMode::StartStop, fast_config())
                .unwrap();
        wait_for_status(&d, "Listening");
        d.stop();
        assert_eq!(wait_for_poll(&mut d), Err("No speech detected.".into()));

        let ws_out = CmdOutput {
            exit_code: Some(0),
            stdout: b"  \r\n\t ".to_vec(),
            stdout_truncated: false,
        };
        assert_eq!(
            parse_transcript(&ws_out, 64),
            Err(OutcomeErr::msg("No speech detected."))
        );
    }

    #[test]
    fn drop_is_nonblocking_and_cancels_owned_session() {
        let (runner, state) = FakeRunner::new(vec![
            call(&["status", "--json"], ok_cmd(IDLE_STATUS)),
            call(
                &["dictation", "start", "--json"],
                ok_cmd(br#"{"changed":true,"capture":{"id":"cap-d"}}"#),
            ),
            call(
                &["status", "--json"],
                ok_cmd(
                    br#"{"status":"running","pid":123,"capture":{"state":"recording","recording":"dictation","id":"cap-d"}}"#,
                ),
            ),
            FakeCall {
                expected: vec!["dictation".into(), "cancel".into(), "--json".into()],
                response: ok_cmd(br#"{"changed":true}"#),
                delay: Duration::from_millis(60),
            },
        ]);

        let d =
            Dictation::start_with_runner(Box::new(runner), FlowMode::StartStop, fast_config())
                .unwrap();
        wait_for_status(&d, "Listening");

        let t0 = Instant::now();
        drop(d);
        assert!(t0.elapsed() < Duration::from_millis(30));

        let deadline = Instant::now() + Duration::from_secs(1);
        while Instant::now() < deadline {
            if state.lock().unwrap().recorded.len() == 4 {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            state.lock().unwrap().recorded.last().unwrap().as_slice(),
            &["dictation", "cancel", "--json"]
        );
    }

    #[test]
    fn transcript_cap_and_privacy() {
        // Multi-byte UTF-8 boundary cap: "é" is 2 bytes (0xC3, 0xA9).
        let text = utf8_prefix_capped("aé".as_bytes(), 2);
        assert_eq!(text, "a");

        // Failed command must never leak raw stdout in error message.
        let secret = CmdOutput {
            exit_code: Some(1),
            stdout: b"private transcript text".to_vec(),
            stdout_truncated: false,
        };
        let err = parse_transcript(&secret, 1024).unwrap_err();
        let OutcomeErr::Message(msg) = err else {
            panic!("expected error message");
        };
        assert!(!msg.contains("private"));
    }

    #[test]
    fn approved_binary_resolution() {
        let win = resolve_windows_binary(
            Some(r"C:\Users\alex\AppData\Roaming"),
            None,
            |p| p.to_string_lossy().ends_with("hex.com"),
        );
        assert!(win.is_some());
        assert_eq!(
            resolve_windows_binary(Some(r"..\relative"), None, |_| true),
            None
        );

        let mac = resolve_macos_binary(Some("/Users/alex"), |p| {
            p == Path::new("/Applications/Hex.app/Contents/MacOS/hex")
        });
        assert_eq!(
            mac,
            Some(PathBuf::from("/Applications/Hex.app/Contents/MacOS/hex"))
        );
    }
}
