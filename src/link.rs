//! Ephemeral, opt-in Tailscale TCP transport for a single shared Mac/PC Atomic session
//! and PC render offload.
//!
//! - Host binds strictly to its own configured Tailscale IPv4 (`100.64.0.0/10`) on `PORT`
//!   and accepts only the exact configured Tailscale peer IPv4 (one active peer at a time).
//! - Join connects strictly to the configured Tailscale IPv4 host on `PORT`.
//! - Background nonblocking I/O with bounded queues, per-kind size limits, timeouts, and
//!   clean stop on `Drop`. Wire frames: `[kind: u8][len: u32 BE][payload]`; JSON via
//!   `serde_json` for structured messages and raw binary `[revision: u64 BE][png]` for `Rendered`.
//! - Wire revision 6 requires peers that preserve shared comment threads. Reject an incompatible editor
//!   before exchanging a document. An older editor could otherwise drop group membership or finishes.

use crate::pack::StylePack;
use crate::scene::{Id, Scene};
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, SocketAddrV4, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const PORT: u16 = 47_642;
const HELLO_MAGIC: &[u8; 12] = b"ATOMIC-LINK\x06";
static NEXT_CONNECTION_EPOCH: AtomicU64 = AtomicU64::new(1);

const KIND_HELLO: u8 = 0x01;
const KIND_PING: u8 = 0x02;
const KIND_PONG: u8 = 0x03;
const KIND_SNAPSHOT: u8 = 0x10;
const KIND_CURSOR: u8 = 0x11;
const KIND_LEASE: u8 = 0x12;
const KIND_RENDER: u8 = 0x13;
const KIND_RENDERED: u8 = 0x14;
const KIND_ERROR: u8 = 0x15;
const KIND_LEASES: u8 = 0x16;
const KIND_RENDER_SELECTION: u8 = 0x17;
const KIND_MEDIA_REQUEST: u8 = 0x18;
const KIND_MEDIA_CHUNK: u8 = 0x19;
const KIND_MEDIA_UNAVAILABLE: u8 = 0x1a;
const KIND_RENDER_MOVIE: u8 = 0x1b;
const KIND_MOVIE_CHUNK: u8 = 0x1c;
const KIND_COMMENT: u8 = 0x1d;

const HEADER_LEN: usize = 5;
const MAX_CONTROL_BYTES: usize = 4 * 1024;
const MAX_SELECTION_BYTES: usize = 128 * 1024;
const MAX_SELECTION_IDS: usize = 4096;
const MAX_SNAPSHOT_BYTES: usize = 4 * 1024 * 1024;
pub(crate) const MAX_PNG_BYTES: usize = 16 * 1024 * 1024;
const MAX_RENDERED_BYTES: usize = 8 + MAX_PNG_BYTES;
pub(crate) const MEDIA_SHA256_BYTES: usize = 32;
const MEDIA_CHUNK_HEADER_LEN: usize = MEDIA_SHA256_BYTES + 8;
pub(crate) const MAX_MEDIA_CHUNK_BYTES: usize = 256 * 1024;
pub(crate) const MAX_MEDIA_BYTES: u32 = 32 * 1024 * 1024;
const MOVIE_CHUNK_HEADER_LEN: usize = 8 + 8 + MEDIA_SHA256_BYTES + 8 + 8;
pub(crate) const MAX_MOVIE_CHUNK_BYTES: usize = 256 * 1024;
pub(crate) const MAX_MOVIE_BYTES: u64 = 512 * 1024 * 1024;

const OUTBOUND_MAX_FRAMES: usize = 64;
const OUTBOUND_MAX_BYTES: usize = 32 * 1024 * 1024;
const INBOUND_MAX_MESSAGES: usize = 128;
const INBOUND_MAX_BYTES: usize = 32 * 1024 * 1024;
const CONTROL_MAX_FRAMES: usize = 8;
const IO_CHUNK: usize = 16 * 1024;

const ACCEPT_POLL_SLEEP: Duration = Duration::from_millis(10);
const IO_MIN_SLEEP: Duration = Duration::from_millis(1);
const IO_MAX_SLEEP: Duration = Duration::from_millis(8);

#[derive(Clone, Debug)]
pub enum Message {
    Comment(crate::discussion::Event),
    Connected,
    Disconnected(String),
    Snapshot {
        revision: u64,
        scene: Scene,
        pack: StylePack,
    },
    Cursor(f64, f64),
    Lease(Option<Id>),
    /// Full replacement set of leased node IDs; empty releases all leases (`<= 4096` unique IDs).
    Leases(Vec<Id>),
    Render(u64),
    /// Selection-scoped render request; empty `selected` renders the whole canvas, `scale` is `1` or `2`.
    RenderSelection {
        revision: u64,
        selected: Vec<Id>,
        scale: u8,
        clear: bool,
        mono: bool,
        slate: bool,
    },
    Rendered {
        revision: u64,
        png: Vec<u8>,
    },
    /// Request an original moodboard image by its validated 32-byte SHA-256 digest.
    MediaRequest {
        sha256: [u8; MEDIA_SHA256_BYTES],
    },
    /// One in-order binary chunk (`1..=256 KiB`) of an original image (`1..=32 MiB`).
    MediaChunk {
        sha256: [u8; MEDIA_SHA256_BYTES],
        total: u32,
        offset: u32,
        data: Vec<u8>,
    },
    /// Peer does not have (or cannot serve) the requested digest in the current scene.
    MediaUnavailable {
        sha256: [u8; MEDIA_SHA256_BYTES],
    },
    /// Selection-scoped ProRes 4444 `.mov` render request; requires non-empty `selected` (`1..=4096` unique IDs) and `scale` `1` or `2`.
    RenderMovie {
        transition: bool,
        revision: u64,
        job: u64,
        selected: Vec<Id>,
        scale: u8,
        clear: bool,
        mono: bool,
    },
    /// One in-order binary chunk (`1..=256 KiB`) of a rendered movie (`1..=512 MiB`).
    MovieChunk {
        revision: u64,
        job: u64,
        sha256: [u8; 32],
        total: u64,
        offset: u64,
        data: Vec<u8>,
    },
    Error(String),
}

#[derive(Clone, Copy)]
struct Timeouts {
    connect: Duration,
    handshake: Duration,
    ping: Duration,
    idle: Duration,
    write: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(5),
            handshake: Duration::from_secs(5),
            ping: Duration::from_secs(5),
            idle: Duration::from_secs(15),
            write: Duration::from_secs(15),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Host,
    Join,
}

pub struct Link {
    role: Role,
    stop: Arc<AtomicBool>,
    connected: Arc<AtomicBool>,
    connecting: Arc<AtomicBool>,
    epoch: Arc<AtomicU64>,
    outbound: Arc<Mutex<OutboundQueue>>,
    inbound: Arc<Mutex<InboundQueue>>,
    worker: Option<JoinHandle<()>>,
    #[cfg(test)]
    local_addr: Option<SocketAddrV4>,
}

impl Link {
    /// Starts an ephemeral host bound exclusively to `ours` (Tailscale IPv4) on port `47642`,
    /// accepting only connections from `peer` (Tailscale IPv4).
    pub fn host(ours: Ipv4Addr, peer: Ipv4Addr) -> Result<Link, String> {
        validate_tailscale("host", ours)?;
        validate_tailscale("peer", peer)?;
        Self::host_with(SocketAddrV4::new(ours, PORT), peer, Timeouts::default())
    }

    /// Starts an ephemeral client connecting in the background to `host` (Tailscale IPv4)
    /// on port `47642`. Emits `Message::Connected` on success or `Message::Disconnected` on failure.
    pub fn join(host: Ipv4Addr) -> Result<Link, String> {
        validate_tailscale("host", host)?;
        Self::join_with(SocketAddrV4::new(host, PORT), Timeouts::default())
    }

    /// Enqueues a typed message for nonblocking background transmission.
    pub fn send(&self, msg: Message) -> Result<(), String> {
        if self.stop.load(Ordering::Acquire) {
            return Err("link stopped".into());
        }
        if self.role == Role::Host && !self.connected.load(Ordering::Acquire) {
            return Err("no peer connected".into());
        }
        let epoch = self.connection_epoch();
        let frame = encode_message(msg)?;
        let mut out = self.outbound.lock().unwrap_or_else(|e| e.into_inner());
        if self.role == Role::Host && (!self.is_connected() || self.connection_epoch() != epoch) {
            return Err("no peer connected".into());
        }
        out.push(frame)
    }

    /// Pops the next received message or lifecycle event without blocking.
    pub fn recv(&self) -> Option<Message> {
        self.inbound.lock().unwrap_or_else(|e| e.into_inner()).pop()
    }

    pub(crate) fn is_connected(&self) -> bool {
        !self.stop.load(Ordering::Acquire) && self.connected.load(Ordering::Acquire)
    }

    pub(crate) fn connection_epoch(&self) -> u64 {
        self.epoch.load(Ordering::Acquire)
    }

    pub(crate) fn outbound_len(&self) -> usize {
        self.outbound
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .frames
            .len()
    }

    fn host_with(bind: SocketAddrV4, peer: Ipv4Addr, timeouts: Timeouts) -> Result<Link, String> {
        let listener = TcpListener::bind(bind).map_err(|e| format!("bind {bind}: {e}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("nonblocking listener: {e}"))?;
        #[cfg(test)]
        let local_addr = match listener.local_addr() {
            Ok(SocketAddr::V4(v4)) => Some(v4),
            _ => None,
        };

        let stop = Arc::new(AtomicBool::new(false));
        let connected = Arc::new(AtomicBool::new(false));
        let connecting = Arc::new(AtomicBool::new(false));
        let epoch = Arc::new(AtomicU64::new(0));
        let outbound = Arc::new(Mutex::new(OutboundQueue::new()));
        let inbound = Arc::new(Mutex::new(InboundQueue::new()));

        let (s, c, ep, o, i) = (
            Arc::clone(&stop),
            Arc::clone(&connected),
            Arc::clone(&epoch),
            Arc::clone(&outbound),
            Arc::clone(&inbound),
        );
        let worker = thread::Builder::new()
            .name("atomic-link-host".into())
            .spawn(move || host_loop(listener, peer, s, c, ep, o, i, timeouts))
            .map_err(|e| format!("spawn host worker: {e}"))?;

        Ok(Link {
            role: Role::Host,
            stop,
            connected,
            connecting,
            epoch,
            outbound,
            inbound,
            worker: Some(worker),
            #[cfg(test)]
            local_addr,
        })
    }

    fn join_with(target: SocketAddrV4, timeouts: Timeouts) -> Result<Link, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let connected = Arc::new(AtomicBool::new(false));
        let connecting = Arc::new(AtomicBool::new(true));
        let epoch = Arc::new(AtomicU64::new(0));
        let outbound = Arc::new(Mutex::new(OutboundQueue::new()));
        let inbound = Arc::new(Mutex::new(InboundQueue::new()));

        let (s, c, d, ep, o, i) = (
            Arc::clone(&stop),
            Arc::clone(&connected),
            Arc::clone(&connecting),
            Arc::clone(&epoch),
            Arc::clone(&outbound),
            Arc::clone(&inbound),
        );
        let worker = thread::Builder::new()
            .name("atomic-link-join".into())
            .spawn(move || join_loop(target, s, c, d, ep, o, i, timeouts))
            .map_err(|e| format!("spawn join worker: {e}"))?;

        Ok(Link {
            role: Role::Join,
            stop,
            connected,
            connecting,
            epoch,
            outbound,
            inbound,
            worker: Some(worker),
            #[cfg(test)]
            local_addr: None,
        })
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.connected.store(false, Ordering::Release);
        if let Ok(mut out) = self.outbound.lock() {
            out.closed = true;
            out.clear();
        }
        if let Some(handle) = self.worker.take() {
            if !self.connecting.load(Ordering::Acquire) {
                let _ = handle.join();
            }
        }
    }
}

/// Tailscale IPv4 range: CGNAT `100.64.0.0/10`, excluding network and broadcast addresses.
fn is_tailscale_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, c, d] = ip.octets();
    a == 100
        && (64..=127).contains(&b)
        && !((b == 64 && c == 0 && d == 0) || (b == 127 && c == 255 && d == 255))
}

fn validate_tailscale(label: &str, ip: Ipv4Addr) -> Result<(), String> {
    if is_tailscale_ipv4(ip) {
        Ok(())
    } else {
        Err(format!(
            "{label} address {ip} is not a Tailscale IPv4 (100.64.0.0/10)"
        ))
    }
}

// ---------------------------------------------------------------------------------------------
// Wire protocol (typed frames; raw binary payload for Rendered PNG)
// ---------------------------------------------------------------------------------------------

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SnapshotWire {
    revision: u64,
    scene: Scene,
    pack: StylePack,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CursorWire {
    x: f64,
    y: f64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LeaseWire {
    id: Option<Id>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RenderWire {
    revision: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ErrorWire {
    message: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LeasesWire {
    ids: Vec<Id>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RenderSelectionWire {
    revision: u64,
    selected: Vec<Id>,
    scale: u8,
    clear: bool,
    mono: bool,
    slate: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RenderMovieWire {
    #[serde(default)]
    transition: bool,
    revision: u64,
    job: u64,
    selected: Vec<Id>,
    scale: u8,
    clear: bool,
    mono: bool,
}

struct Frame {
    kind: u8,
    bytes: Vec<u8>,
}

fn validate_id_set(label: &str, ids: &[Id]) -> Result<(), String> {
    if ids.len() > MAX_SELECTION_IDS {
        return Err(format!(
            "{label} id count {} exceeds max {MAX_SELECTION_IDS}",
            ids.len()
        ));
    }
    let mut seen = HashSet::with_capacity(ids.len());
    for &id in ids {
        if !seen.insert(id) {
            return Err(format!("{label} contains duplicate id"));
        }
    }
    Ok(())
}

fn validate_render_selection(selected: &[Id], scale: u8) -> Result<(), String> {
    if scale != 1 && scale != 2 {
        return Err(format!("render_selection scale {scale} must be 1 or 2"));
    }
    validate_id_set("render_selection", selected)
}

fn validate_render_movie(selected: &[Id], scale: u8) -> Result<(), String> {
    if scale != 1 && scale != 2 {
        return Err(format!("render_movie scale {scale} must be 1 or 2"));
    }
    if selected.is_empty() {
        return Err("render_movie requires an explicit selection".into());
    }
    validate_id_set("render_movie", selected)
}

fn validate_media_chunk(total: u32, offset: u32, data_len: usize) -> Result<(), String> {
    if total == 0 || total > MAX_MEDIA_BYTES {
        return Err(format!(
            "media chunk total {total} outside 1..={MAX_MEDIA_BYTES}"
        ));
    }
    if data_len == 0 || data_len > MAX_MEDIA_CHUNK_BYTES {
        return Err(format!(
            "media chunk data size {data_len} outside 1..={MAX_MEDIA_CHUNK_BYTES}"
        ));
    }
    let end = u64::from(offset).saturating_add(data_len as u64);
    if end > u64::from(total) {
        return Err(format!(
            "media chunk range {offset}..+{data_len} exceeds total {total}"
        ));
    }
    Ok(())
}

fn validate_movie_chunk(total: u64, offset: u64, data_len: usize) -> Result<(), String> {
    if total == 0 || total > MAX_MOVIE_BYTES {
        return Err(format!(
            "movie chunk total {total} outside 1..={MAX_MOVIE_BYTES}"
        ));
    }
    if data_len == 0 || data_len > MAX_MOVIE_CHUNK_BYTES {
        return Err(format!(
            "movie chunk data size {data_len} outside 1..={MAX_MOVIE_CHUNK_BYTES}"
        ));
    }
    let Some(end) = offset.checked_add(data_len as u64) else {
        return Err(format!(
            "movie chunk range {offset}..+{data_len} overflows u64"
        ));
    };
    if end > total {
        return Err(format!(
            "movie chunk range {offset}..+{data_len} exceeds total {total}"
        ));
    }
    Ok(())
}

fn frame_bounds(kind: u8) -> Result<(usize, usize), String> {
    match kind {
        KIND_HELLO => Ok((HELLO_MAGIC.len(), HELLO_MAGIC.len())),
        KIND_PING | KIND_PONG => Ok((0, 0)),
        KIND_SNAPSHOT => Ok((2, MAX_SNAPSHOT_BYTES)),
        KIND_CURSOR | KIND_LEASE | KIND_RENDER | KIND_ERROR => Ok((2, MAX_CONTROL_BYTES)),
        KIND_COMMENT | KIND_LEASES | KIND_RENDER_SELECTION | KIND_RENDER_MOVIE => Ok((2, MAX_SELECTION_BYTES)),
        KIND_RENDERED => Ok((8, MAX_RENDERED_BYTES)),
        KIND_MEDIA_REQUEST | KIND_MEDIA_UNAVAILABLE => Ok((MEDIA_SHA256_BYTES, MEDIA_SHA256_BYTES)),
        KIND_MEDIA_CHUNK => Ok((
            MEDIA_CHUNK_HEADER_LEN + 1,
            MEDIA_CHUNK_HEADER_LEN + MAX_MEDIA_CHUNK_BYTES,
        )),
        KIND_MOVIE_CHUNK => Ok((
            MOVIE_CHUNK_HEADER_LEN + 1,
            MOVIE_CHUNK_HEADER_LEN + MAX_MOVIE_CHUNK_BYTES,
        )),
        _ => Err(format!("unknown frame kind 0x{kind:02x}")),
    }
}

fn pack_frame(kind: u8, payload: &[u8]) -> Result<Frame, String> {
    let (min, max) = frame_bounds(kind)?;
    if payload.len() < min || payload.len() > max {
        return Err(format!(
            "frame 0x{kind:02x} size {} outside {min}..={max}",
            payload.len()
        ));
    }
    let len = u32::try_from(payload.len()).map_err(|_| "frame too large".to_string())?;
    let mut bytes = Vec::with_capacity(HEADER_LEN + payload.len());
    bytes.push(kind);
    bytes.extend_from_slice(&len.to_be_bytes());
    bytes.extend_from_slice(payload);
    Ok(Frame { kind, bytes })
}

fn hello_frame() -> Frame {
    let mut bytes = Vec::with_capacity(HEADER_LEN + HELLO_MAGIC.len());
    bytes.push(KIND_HELLO);
    bytes.extend_from_slice(&(HELLO_MAGIC.len() as u32).to_be_bytes());
    bytes.extend_from_slice(HELLO_MAGIC);
    Frame {
        kind: KIND_HELLO,
        bytes,
    }
}

fn empty_frame(kind: u8) -> Frame {
    Frame {
        kind,
        bytes: vec![kind, 0, 0, 0, 0],
    }
}

fn encode_json<T: Serialize>(kind: u8, label: &str, value: &T) -> Result<Frame, String> {
    let payload = serde_json::to_vec(value).map_err(|e| format!("encode {label}: {e}"))?;
    pack_frame(kind, &payload)
}

fn encode_message(msg: Message) -> Result<Frame, String> {
    match msg {
        Message::Connected | Message::Disconnected(_) => {
            Err("cannot send local lifecycle event".into())
        }
        Message::Snapshot {
            revision,
            scene,
            pack,
        } => encode_json(
            KIND_SNAPSHOT,
            "snapshot",
            &SnapshotWire {
                revision,
                scene,
                pack,
            },
        ),
        Message::Cursor(x, y) => {
            if !x.is_finite() || !y.is_finite() {
                return Err("cursor coordinates must be finite".into());
            }
            encode_json(KIND_CURSOR, "cursor", &CursorWire { x, y })
        }
        Message::Lease(id) => encode_json(KIND_LEASE, "lease", &LeaseWire { id }),
        Message::Leases(ids) => {
            validate_id_set("leases", &ids)?;
            encode_json(KIND_LEASES, "leases", &LeasesWire { ids })
        }
        Message::Render(revision) => encode_json(KIND_RENDER, "render", &RenderWire { revision }),
        Message::RenderSelection {
            revision,
            selected,
            scale,
            clear,
            mono,
            slate,
        } => {
            validate_render_selection(&selected, scale)?;
            encode_json(
                KIND_RENDER_SELECTION,
                "render_selection",
                &RenderSelectionWire {
                    revision,
                    selected,
                    scale,
                    clear,
                    mono,
                    slate,
                },
            )
        }
        Message::Rendered { revision, png } => {
            if png.len() > MAX_PNG_BYTES {
                return Err(format!(
                    "rendered PNG size {} exceeds max {MAX_PNG_BYTES}",
                    png.len()
                ));
            }
            let payload_len = 8 + png.len();
            let len =
                u32::try_from(payload_len).map_err(|_| "rendered frame too large".to_string())?;
            let mut bytes = Vec::with_capacity(HEADER_LEN + payload_len);
            bytes.push(KIND_RENDERED);
            bytes.extend_from_slice(&len.to_be_bytes());
            bytes.extend_from_slice(&revision.to_be_bytes());
            bytes.extend_from_slice(&png);
            Ok(Frame {
                kind: KIND_RENDERED,
                bytes,
            })
        }
        Message::MediaRequest { sha256 } => pack_frame(KIND_MEDIA_REQUEST, &sha256),
        Message::MediaChunk {
            sha256,
            total,
            offset,
            data,
        } => {
            validate_media_chunk(total, offset, data.len())?;
            let payload_len = MEDIA_CHUNK_HEADER_LEN + data.len();
            let len = u32::try_from(payload_len)
                .map_err(|_| "media chunk frame too large".to_string())?;
            let mut bytes = Vec::with_capacity(HEADER_LEN + payload_len);
            bytes.push(KIND_MEDIA_CHUNK);
            bytes.extend_from_slice(&len.to_be_bytes());
            bytes.extend_from_slice(&sha256);
            bytes.extend_from_slice(&total.to_be_bytes());
            bytes.extend_from_slice(&offset.to_be_bytes());
            bytes.extend_from_slice(&data);
            Ok(Frame {
                kind: KIND_MEDIA_CHUNK,
                bytes,
            })
        }
        Message::MediaUnavailable { sha256 } => pack_frame(KIND_MEDIA_UNAVAILABLE, &sha256),
        Message::RenderMovie {
            transition,
            revision,
            job,
            selected,
            scale,
            clear,
            mono,
        } => {
            validate_render_movie(&selected, scale)?;
            encode_json(
                KIND_RENDER_MOVIE,
                "render_movie",
                &RenderMovieWire {
                    transition,
                    revision,
                    job,
                    selected,
                    scale,
                    clear,
                    mono,
                },
            )
        }
        Message::MovieChunk {
            revision,
            job,
            sha256,
            total,
            offset,
            data,
        } => {
            validate_movie_chunk(total, offset, data.len())?;
            let payload_len = MOVIE_CHUNK_HEADER_LEN + data.len();
            let len = u32::try_from(payload_len)
                .map_err(|_| "movie chunk frame too large".to_string())?;
            let mut bytes = Vec::with_capacity(HEADER_LEN + payload_len);
            bytes.push(KIND_MOVIE_CHUNK);
            bytes.extend_from_slice(&len.to_be_bytes());
            bytes.extend_from_slice(&revision.to_be_bytes());
            bytes.extend_from_slice(&job.to_be_bytes());
            bytes.extend_from_slice(&sha256);
            bytes.extend_from_slice(&total.to_be_bytes());
            bytes.extend_from_slice(&offset.to_be_bytes());
            bytes.extend_from_slice(&data);
            Ok(Frame {
                kind: KIND_MOVIE_CHUNK,
                bytes,
            })
        }
        Message::Comment(event)=>{
            event.validate()?;
            encode_json(KIND_COMMENT,"comment",&event)
        }
        Message::Error(message) => encode_json(KIND_ERROR, "error", &ErrorWire { message }),
    }
}

fn decode_message(kind: u8, payload: Vec<u8>) -> Result<Message, String> {
    match kind {
        KIND_COMMENT=>{
            if !(2..=MAX_SELECTION_BYTES).contains(&payload.len()){return Err("Comment exceeds the wire limit".into());}
            let event:crate::discussion::Event=serde_json::from_slice(&payload).map_err(|_|"Invalid comment event")?;
            event.validate()?;
            Ok(Message::Comment(event))
        }
        KIND_SNAPSHOT => {
            let w: SnapshotWire =
                serde_json::from_slice(&payload).map_err(|e| format!("decode snapshot: {e}"))?;
            Ok(Message::Snapshot {
                revision: w.revision,
                scene: w.scene,
                pack: w.pack,
            })
        }
        KIND_CURSOR => {
            let w: CursorWire =
                serde_json::from_slice(&payload).map_err(|e| format!("decode cursor: {e}"))?;
            if !w.x.is_finite() || !w.y.is_finite() {
                return Err("non-finite cursor coordinates".into());
            }
            Ok(Message::Cursor(w.x, w.y))
        }
        KIND_LEASE => {
            let w: LeaseWire =
                serde_json::from_slice(&payload).map_err(|e| format!("decode lease: {e}"))?;
            Ok(Message::Lease(w.id))
        }
        KIND_LEASES => {
            if payload.len() < 2 || payload.len() > MAX_SELECTION_BYTES {
                return Err(format!(
                    "leases payload size {} outside 2..={MAX_SELECTION_BYTES}",
                    payload.len()
                ));
            }
            let w: LeasesWire =
                serde_json::from_slice(&payload).map_err(|e| format!("decode leases: {e}"))?;
            validate_id_set("leases", &w.ids)?;
            Ok(Message::Leases(w.ids))
        }
        KIND_RENDER => {
            let w: RenderWire =
                serde_json::from_slice(&payload).map_err(|e| format!("decode render: {e}"))?;
            Ok(Message::Render(w.revision))
        }
        KIND_RENDER_SELECTION => {
            if payload.len() < 2 || payload.len() > MAX_SELECTION_BYTES {
                return Err(format!(
                    "render_selection payload size {} outside 2..={MAX_SELECTION_BYTES}",
                    payload.len()
                ));
            }
            let w: RenderSelectionWire = serde_json::from_slice(&payload)
                .map_err(|e| format!("decode render_selection: {e}"))?;
            validate_render_selection(&w.selected, w.scale)?;
            Ok(Message::RenderSelection {
                revision: w.revision,
                selected: w.selected,
                scale: w.scale,
                clear: w.clear,
                mono: w.mono,
                slate: w.slate,
            })
        }
        KIND_RENDERED => {
            if payload.len() < 8 {
                return Err("truncated rendered frame".into());
            }
            let mut rev = [0u8; 8];
            rev.copy_from_slice(&payload[..8]);
            let mut png = payload;
            png.drain(..8);
            Ok(Message::Rendered {
                revision: u64::from_be_bytes(rev),
                png,
            })
        }
        KIND_MEDIA_REQUEST => {
            if payload.len() != MEDIA_SHA256_BYTES {
                return Err(format!(
                    "media_request payload size {} must be {MEDIA_SHA256_BYTES}",
                    payload.len()
                ));
            }
            let mut sha256 = [0u8; MEDIA_SHA256_BYTES];
            sha256.copy_from_slice(&payload);
            Ok(Message::MediaRequest { sha256 })
        }
        KIND_MEDIA_CHUNK => {
            if payload.len() < MEDIA_CHUNK_HEADER_LEN + 1
                || payload.len() > MEDIA_CHUNK_HEADER_LEN + MAX_MEDIA_CHUNK_BYTES
            {
                return Err(format!(
                    "media_chunk payload size {} outside {}..={}",
                    payload.len(),
                    MEDIA_CHUNK_HEADER_LEN + 1,
                    MEDIA_CHUNK_HEADER_LEN + MAX_MEDIA_CHUNK_BYTES
                ));
            }
            let mut sha256 = [0u8; MEDIA_SHA256_BYTES];
            sha256.copy_from_slice(&payload[..MEDIA_SHA256_BYTES]);
            let mut total_bytes = [0u8; 4];
            total_bytes.copy_from_slice(&payload[MEDIA_SHA256_BYTES..MEDIA_SHA256_BYTES + 4]);
            let mut offset_bytes = [0u8; 4];
            offset_bytes.copy_from_slice(&payload[MEDIA_SHA256_BYTES + 4..MEDIA_CHUNK_HEADER_LEN]);
            let total = u32::from_be_bytes(total_bytes);
            let offset = u32::from_be_bytes(offset_bytes);
            let mut data = payload;
            data.drain(..MEDIA_CHUNK_HEADER_LEN);
            validate_media_chunk(total, offset, data.len())?;
            Ok(Message::MediaChunk {
                sha256,
                total,
                offset,
                data,
            })
        }
        KIND_MEDIA_UNAVAILABLE => {
            if payload.len() != MEDIA_SHA256_BYTES {
                return Err(format!(
                    "media_unavailable payload size {} must be {MEDIA_SHA256_BYTES}",
                    payload.len()
                ));
            }
            let mut sha256 = [0u8; MEDIA_SHA256_BYTES];
            sha256.copy_from_slice(&payload);
            Ok(Message::MediaUnavailable { sha256 })
        }
        KIND_RENDER_MOVIE => {
            if payload.len() < 2 || payload.len() > MAX_SELECTION_BYTES {
                return Err(format!(
                    "render_movie payload size {} outside 2..={MAX_SELECTION_BYTES}",
                    payload.len()
                ));
            }
            let w: RenderMovieWire = serde_json::from_slice(&payload)
                .map_err(|e| format!("decode render_movie: {e}"))?;
            validate_render_movie(&w.selected, w.scale)?;
            Ok(Message::RenderMovie {
                transition: w.transition,
                revision: w.revision,
                job: w.job,
                selected: w.selected,
                scale: w.scale,
                clear: w.clear,
                mono: w.mono,
            })
        }
        KIND_MOVIE_CHUNK => {
            if payload.len() < MOVIE_CHUNK_HEADER_LEN + 1
                || payload.len() > MOVIE_CHUNK_HEADER_LEN + MAX_MOVIE_CHUNK_BYTES
            {
                return Err(format!(
                    "movie_chunk payload size {} outside {}..={}",
                    payload.len(),
                    MOVIE_CHUNK_HEADER_LEN + 1,
                    MOVIE_CHUNK_HEADER_LEN + MAX_MOVIE_CHUNK_BYTES
                ));
            }
            let mut rev_bytes = [0u8; 8];
            rev_bytes.copy_from_slice(&payload[0..8]);
            let mut job_bytes = [0u8; 8];
            job_bytes.copy_from_slice(&payload[8..16]);
            let mut sha256 = [0u8; 32];
            sha256.copy_from_slice(&payload[16..48]);
            let mut total_bytes = [0u8; 8];
            total_bytes.copy_from_slice(&payload[48..56]);
            let mut offset_bytes = [0u8; 8];
            offset_bytes.copy_from_slice(&payload[56..64]);
            let revision = u64::from_be_bytes(rev_bytes);
            let job = u64::from_be_bytes(job_bytes);
            let total = u64::from_be_bytes(total_bytes);
            let offset = u64::from_be_bytes(offset_bytes);
            let mut data = payload;
            data.drain(..MOVIE_CHUNK_HEADER_LEN);
            validate_movie_chunk(total, offset, data.len())?;
            Ok(Message::MovieChunk {
                revision,
                job,
                sha256,
                total,
                offset,
                data,
            })
        }
        KIND_ERROR => {
            let w: ErrorWire =
                serde_json::from_slice(&payload).map_err(|e| format!("decode error: {e}"))?;
            Ok(Message::Error(w.message))
        }
        _ => Err(format!("unexpected frame kind 0x{kind:02x}")),
    }
}

// ---------------------------------------------------------------------------------------------
// Bounded queues
// ---------------------------------------------------------------------------------------------

struct OutboundQueue {
    frames: VecDeque<Frame>,
    bytes: usize,
    closed: bool,
}

impl OutboundQueue {
    fn new() -> Self {
        Self {
            frames: VecDeque::new(),
            bytes: 0,
            closed: false,
        }
    }

    fn push(&mut self, frame: Frame) -> Result<(), String> {
        if self.closed {
            return Err("link disconnected".into());
        }
        let next_bytes = self.bytes.saturating_add(frame.bytes.len());
        let at_cap = self.frames.len() >= OUTBOUND_MAX_FRAMES
            || (!self.frames.is_empty() && next_bytes > OUTBOUND_MAX_BYTES);
        if at_cap {
            if frame.kind == KIND_CURSOR {
                if let Some(prev) = self.frames.iter_mut().rev().find(|f| f.kind == KIND_CURSOR) {
                    let replaced = self
                        .bytes
                        .saturating_sub(prev.bytes.len())
                        .saturating_add(frame.bytes.len());
                    if replaced <= OUTBOUND_MAX_BYTES {
                        self.bytes = replaced;
                        *prev = frame;
                        return Ok(());
                    }
                }
            }
            return Err("send queue full".into());
        }
        self.bytes = next_bytes;
        self.frames.push_back(frame);
        Ok(())
    }

    fn pop(&mut self) -> Option<Frame> {
        let frame = self.frames.pop_front()?;
        self.bytes = self.bytes.saturating_sub(frame.bytes.len());
        Some(frame)
    }

    fn clear(&mut self) {
        self.frames.clear();
        self.bytes = 0;
    }
}

struct InboundItem {
    msg: Message,
    bytes: usize,
}

struct InboundQueue {
    items: VecDeque<InboundItem>,
    bytes: usize,
}

impl InboundQueue {
    fn new() -> Self {
        Self {
            items: VecDeque::new(),
            bytes: 0,
        }
    }

    fn try_push(&mut self, msg: Message, wire_bytes: usize) -> Result<(), (Message, usize)> {
        let next_bytes = self.bytes.saturating_add(wire_bytes);
        let at_cap = self.items.len() >= INBOUND_MAX_MESSAGES
            || (!self.items.is_empty() && next_bytes > INBOUND_MAX_BYTES);
        if at_cap {
            if matches!(msg, Message::Cursor(_, _)) {
                if let Some(prev) = self
                    .items
                    .iter_mut()
                    .rev()
                    .find(|it| matches!(it.msg, Message::Cursor(_, _)))
                {
                    self.bytes = self
                        .bytes
                        .saturating_sub(prev.bytes)
                        .saturating_add(wire_bytes);
                    prev.msg = msg;
                    prev.bytes = wire_bytes;
                }
                return Ok(());
            }
            return Err((msg, wire_bytes));
        }
        self.bytes = next_bytes;
        self.items.push_back(InboundItem {
            msg,
            bytes: wire_bytes,
        });
        Ok(())
    }

    fn push_disconnect(&mut self, reason: String) {
        if self.items.len() >= INBOUND_MAX_MESSAGES {
            if let Some(pos) = self
                .items
                .iter()
                .position(|it| matches!(it.msg, Message::Cursor(_, _)))
            {
                if let Some(removed) = self.items.remove(pos) {
                    self.bytes = self.bytes.saturating_sub(removed.bytes);
                }
            }
        }
        self.items.push_back(InboundItem {
            msg: Message::Disconnected(reason),
            bytes: 0,
        });
    }

    fn pop(&mut self) -> Option<Message> {
        let item = self.items.pop_front()?;
        self.bytes = self.bytes.saturating_sub(item.bytes);
        Some(item.msg)
    }
}

// ---------------------------------------------------------------------------------------------
// Nonblocking background framing I/O
// ---------------------------------------------------------------------------------------------

enum ReadState {
    Header {
        buf: [u8; HEADER_LEN],
        filled: usize,
    },
    Payload {
        kind: u8,
        expected: usize,
        buf: Vec<u8>,
    },
}

enum ReadStep {
    WouldBlock,
    Progress,
    Frame(u8, Vec<u8>),
    CleanEof,
}

struct FrameReader {
    state: ReadState,
    scratch: Vec<u8>,
}

impl FrameReader {
    fn new() -> Self {
        Self {
            state: ReadState::Header {
                buf: [0u8; HEADER_LEN],
                filled: 0,
            },
            scratch: vec![0u8; IO_CHUNK],
        }
    }

    fn step(&mut self, stream: &mut TcpStream) -> Result<ReadStep, String> {
        enum Action {
            Result(ReadStep),
            StartPayload { kind: u8, expected: usize },
            EmitAndReset(u8, Vec<u8>),
        }

        let action = match &mut self.state {
            ReadState::Header { buf, filled } => loop {
                match stream.read(&mut buf[*filled..]) {
                    Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        break Action::Result(ReadStep::WouldBlock);
                    }
                    Err(e) => return Err(format!("read failed: {e}")),
                    Ok(0) if *filled == 0 => break Action::Result(ReadStep::CleanEof),
                    Ok(0) => return Err("unexpected EOF in frame header".into()),
                    Ok(n) => {
                        *filled += n;
                        if *filled < HEADER_LEN {
                            break Action::Result(ReadStep::Progress);
                        }
                        let kind = buf[0];
                        let len = u32::from_be_bytes([buf[1], buf[2], buf[3], buf[4]]) as usize;
                        let (min, max) = frame_bounds(kind)?;
                        if len < min || len > max {
                            return Err(format!(
                                "frame 0x{kind:02x} length {len} outside {min}..={max}"
                            ));
                        }
                        if len == 0 {
                            break Action::EmitAndReset(kind, Vec::new());
                        }
                        break Action::StartPayload {
                            kind,
                            expected: len,
                        };
                    }
                }
            },
            ReadState::Payload {
                kind,
                expected,
                buf,
            } => {
                let want = (*expected - buf.len()).min(self.scratch.len());
                loop {
                    match stream.read(&mut self.scratch[..want]) {
                        Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                        Err(e) if e.kind() == ErrorKind::WouldBlock => {
                            break Action::Result(ReadStep::WouldBlock);
                        }
                        Err(e) => return Err(format!("read failed: {e}")),
                        Ok(0) => return Err("unexpected EOF in frame payload".into()),
                        Ok(n) => {
                            buf.extend_from_slice(&self.scratch[..n]);
                            if buf.len() == *expected {
                                break Action::EmitAndReset(*kind, std::mem::take(buf));
                            }
                            break Action::Result(ReadStep::Progress);
                        }
                    }
                }
            }
        };

        match action {
            Action::Result(step) => Ok(step),
            Action::StartPayload { kind, expected } => {
                self.state = ReadState::Payload {
                    kind,
                    expected,
                    buf: Vec::with_capacity(expected.min(IO_CHUNK)),
                };
                Ok(ReadStep::Progress)
            }
            Action::EmitAndReset(kind, payload) => {
                self.state = ReadState::Header {
                    buf: [0u8; HEADER_LEN],
                    filled: 0,
                };
                Ok(ReadStep::Frame(kind, payload))
            }
        }
    }
}

struct FrameWriter {
    control: VecDeque<Vec<u8>>,
    active: Option<(Vec<u8>, usize)>,
    stalled_since: Option<Instant>,
}

impl FrameWriter {
    fn new() -> Self {
        Self {
            control: VecDeque::new(),
            active: None,
            stalled_since: None,
        }
    }

    fn enqueue_control(&mut self, frame: Frame) {
        if self.control.len() < CONTROL_MAX_FRAMES {
            self.control.push_back(frame.bytes);
        }
    }

    fn pump(
        &mut self,
        stream: &mut TcpStream,
        outbound: &Mutex<OutboundQueue>,
        allow_data: bool,
        now: Instant,
        write_timeout: Duration,
    ) -> Result<bool, String> {
        if self.active.is_none() {
            let next = self.control.pop_front().or_else(|| {
                allow_data
                    .then(|| {
                        outbound
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .pop()
                            .map(|f| f.bytes)
                    })
                    .flatten()
            });
            if let Some(buf) = next {
                self.active = Some((buf, 0));
                self.stalled_since = Some(now);
            } else {
                self.stalled_since = None;
                return Ok(false);
            }
        }

        let write_res = {
            let Some((buf, offset)) = self.active.as_mut() else {
                return Ok(false);
            };
            let end = (*offset + IO_CHUNK).min(buf.len());
            loop {
                match stream.write(&buf[*offset..end]) {
                    Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                    Ok(0) => break Err("connection closed during write".into()),
                    Ok(n) => {
                        *offset += n;
                        break Ok(Some(*offset >= buf.len()));
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => break Ok(None),
                    Err(e) => break Err(format!("write failed: {e}")),
                }
            }
        };

        match write_res {
            Ok(Some(finished)) => {
                if finished {
                    self.active = None;
                    self.stalled_since = None;
                } else {
                    self.stalled_since = Some(now);
                }
                Ok(true)
            }
            Ok(None) => {
                if self
                    .stalled_since
                    .is_some_and(|s| now.duration_since(s) >= write_timeout)
                {
                    return Err("write timed out".into());
                }
                Ok(false)
            }
            Err(e) => Err(e),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn host_loop(
    listener: TcpListener,
    allowed_peer: Ipv4Addr,
    stop: Arc<AtomicBool>,
    connected: Arc<AtomicBool>,
    epoch: Arc<AtomicU64>,
    outbound: Arc<Mutex<OutboundQueue>>,
    inbound: Arc<Mutex<InboundQueue>>,
    timeouts: Timeouts,
) {
    while !stop.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((stream, addr)) => {
                if !matches!(addr, SocketAddr::V4(v4) if *v4.ip() == allowed_peer) {
                    let _ = stream.shutdown(Shutdown::Both);
                    continue;
                }
                if let Ok(mut out) = outbound.lock() {
                    out.clear();
                }
                let (handshake_done, reason) = serve_connection(
                    stream,
                    true,
                    Some(&listener),
                    &stop,
                    &connected,
                    &epoch,
                    &outbound,
                    &inbound,
                    timeouts,
                );
                if let Ok(mut out) = outbound.lock() {
                    out.clear();
                }
                if handshake_done && !stop.load(Ordering::Acquire) {
                    if let Some(msg) = reason {
                        inbound
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .push_disconnect(msg);
                    }
                }
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => thread::sleep(ACCEPT_POLL_SLEEP),
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => {
                if !stop.load(Ordering::Acquire) {
                    inbound
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push_disconnect(format!("accept failed: {e}"));
                }
                break;
            }
        }
    }
    connected.store(false, Ordering::Release);
    if let Ok(mut out) = outbound.lock() {
        out.closed = true;
        out.clear();
    }
}

fn connect_verified(
    target: SocketAddrV4,
    connecting: &AtomicBool,
    stop: &AtomicBool,
    timeout: Duration,
) -> Result<Option<TcpStream>, String> {
    let stream = match TcpStream::connect_timeout(&SocketAddr::V4(target), timeout) {
        Ok(s) => {
            connecting.store(false, Ordering::Release);
            s
        }
        Err(e) => {
            connecting.store(false, Ordering::Release);
            return Err(format!("connect failed: {e}"));
        }
    };
    if stop.load(Ordering::Acquire) {
        let _ = stream.shutdown(Shutdown::Both);
        return Ok(None);
    }
    match stream.peer_addr() {
        Ok(SocketAddr::V4(v4)) if *v4.ip() == *target.ip() => Ok(Some(stream)),
        Ok(other) => {
            let _ = stream.shutdown(Shutdown::Both);
            Err(format!("unexpected peer {other}"))
        }
        Err(e) => {
            let _ = stream.shutdown(Shutdown::Both);
            Err(format!("peer addr failed: {e}"))
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn join_loop(
    target: SocketAddrV4,
    stop: Arc<AtomicBool>,
    connected: Arc<AtomicBool>,
    connecting: Arc<AtomicBool>,
    epoch: Arc<AtomicU64>,
    outbound: Arc<Mutex<OutboundQueue>>,
    inbound: Arc<Mutex<InboundQueue>>,
    timeouts: Timeouts,
) {
    let reason = match connect_verified(target, &connecting, &stop, timeouts.connect) {
        Ok(Some(stream)) => {
            serve_connection(
                stream, false, None, &stop, &connected, &epoch, &outbound, &inbound, timeouts,
            )
            .1
        }
        Ok(None) => None,
        Err(e) => Some(e),
    };
    if let Ok(mut out) = outbound.lock() {
        out.closed = true;
        out.clear();
    }
    if !stop.load(Ordering::Acquire) {
        if let Some(msg) = reason {
            inbound
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push_disconnect(msg);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn serve_connection(
    mut stream: TcpStream,
    is_host: bool,
    listener: Option<&TcpListener>,
    stop: &AtomicBool,
    connected: &AtomicBool,
    epoch: &AtomicU64,
    outbound: &Mutex<OutboundQueue>,
    inbound: &Mutex<InboundQueue>,
    timeouts: Timeouts,
) -> (bool, Option<String>) {
    let _ = stream.set_nodelay(true);
    if let Err(e) = stream.set_nonblocking(true) {
        let _ = stream.shutdown(Shutdown::Both);
        return (false, Some(format!("nonblocking failed: {e}")));
    }

    let mut reader = FrameReader::new();
    let mut writer = FrameWriter::new();
    let started_at = Instant::now();
    let mut last_rx = started_at;
    let mut last_ping = started_at;
    let mut handshake_done = false;
    let mut pending_inbound: Option<(Message, usize)> = None;
    let mut idle_sleep = IO_MIN_SLEEP;

    if !is_host {
        writer.enqueue_control(hello_frame());
    }

    let disconnect_reason = loop {
        if stop.load(Ordering::Acquire) {
            break None;
        }
        if let Some(l) = listener {
            while let Ok((extra, _)) = l.accept() {
                let _ = extra.shutdown(Shutdown::Both);
            }
        }

        let now = Instant::now();
        let mut made_progress = false;

        if let Some((msg, wire_bytes)) = pending_inbound.take() {
            match inbound
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .try_push(msg, wire_bytes)
            {
                Ok(()) => made_progress = true,
                Err(returned) => pending_inbound = Some(returned),
            }
        }

        match writer.pump(&mut stream, outbound, handshake_done, now, timeouts.write) {
            Ok(true) => made_progress = true,
            Ok(false) => {}
            Err(reason) => break Some(reason),
        }

        if pending_inbound.is_none() {
            match reader.step(&mut stream) {
                Ok(ReadStep::WouldBlock) => {}
                Ok(ReadStep::Progress) => {
                    last_rx = Instant::now();
                    made_progress = true;
                }
                Ok(ReadStep::CleanEof) => break Some("peer closed connection".into()),
                Ok(ReadStep::Frame(kind, payload)) => {
                    last_rx = Instant::now();
                    made_progress = true;
                    if !handshake_done {
                        if kind != KIND_HELLO || payload.as_slice() != HELLO_MAGIC {
                            break Some(
                                if kind == KIND_HELLO && payload.starts_with(b"ATOMIC-LINK") {
                                    "Update Atomic on both computers before sharing".into()
                                } else {
                                    "invalid handshake".into()
                                },
                            );
                        }
                        handshake_done = true;
                        last_ping = last_rx;
                        epoch.store(
                            NEXT_CONNECTION_EPOCH.fetch_add(1, Ordering::Relaxed),
                            Ordering::Release,
                        );
                        connected.store(true, Ordering::Release);
                        let mut inbox = inbound.lock().unwrap_or_else(|e| e.into_inner());
                        if is_host {
                            *inbox = InboundQueue::new();
                        }
                        if let Err(ret) = inbox.try_push(Message::Connected, 0) {
                            pending_inbound = Some(ret);
                        }
                        if is_host {
                            writer.enqueue_control(hello_frame());
                        }
                    } else {
                        match kind {
                            KIND_HELLO => break Some("unexpected duplicate handshake".into()),
                            KIND_PING => writer.enqueue_control(empty_frame(KIND_PONG)),
                            KIND_PONG => {}
                            _ => {
                                let wire_bytes = payload.len();
                                match decode_message(kind, payload) {
                                    Ok(msg) => {
                                        if let Err(ret) = inbound
                                            .lock()
                                            .unwrap_or_else(|e| e.into_inner())
                                            .try_push(msg, wire_bytes)
                                        {
                                            pending_inbound = Some(ret);
                                        }
                                    }
                                    Err(e) => break Some(format!("protocol error: {e}")),
                                }
                            }
                        }
                    }
                }
                Err(reason) => break Some(reason),
            }
        }

        let now = Instant::now();
        if !handshake_done {
            if now.duration_since(started_at) >= timeouts.handshake {
                break Some("handshake timed out".into());
            }
        } else {
            if now.duration_since(last_rx) >= timeouts.idle {
                break Some("peer timed out".into());
            }
            if now.duration_since(last_rx) >= timeouts.ping
                && now.duration_since(last_ping) >= timeouts.ping
            {
                writer.enqueue_control(empty_frame(KIND_PING));
                last_ping = now;
                made_progress = true;
            }
        }

        if made_progress {
            idle_sleep = IO_MIN_SLEEP;
        } else {
            thread::sleep(idle_sleep);
            idle_sleep = (idle_sleep * 2).min(IO_MAX_SLEEP);
        }
    };

    let _ = stream.shutdown(Shutdown::Both);
    connected.store(false, Ordering::Release);
    (handshake_done, disconnect_reason)
}

// ---------------------------------------------------------------------------------------------
// Loopback-only unit tests (strictly gated under cfg(test))
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
impl Link {
    pub(crate) fn test_pair() -> (Self, Self) {
        let host = Self::host_loopback(Ipv4Addr::LOCALHOST, Timeouts::default()).unwrap();
        let client = Self::join_loopback(host.bound_port(), Timeouts::default()).unwrap();
        (host, client)
    }
    pub(crate) fn test_reconnect(&self) -> Self {
        Self::join_loopback(self.bound_port(), Timeouts::default()).unwrap()
    }
    fn host_loopback(allowed_peer: Ipv4Addr, timeouts: Timeouts) -> Result<Link, String> {
        Self::host_with(
            SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0),
            allowed_peer,
            timeouts,
        )
    }

    fn join_loopback(port: u16, timeouts: Timeouts) -> Result<Link, String> {
        Self::join_with(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port), timeouts)
    }

    fn bound_port(&self) -> u16 {
        self.local_addr.expect("host bound addr").port()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::editorial_warm;
    use crate::scene::Node;

    fn recv_wait(link: &Link, timeout: Duration) -> Message {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if let Some(msg) = link.recv() {
                return msg;
            }
            thread::sleep(Duration::from_millis(2));
        }
        panic!("timed out waiting for message");
    }

    #[test]
    fn tailscale_ip_validation() {
        assert!(is_tailscale_ipv4(Ipv4Addr::new(100, 64, 0, 1)));
        assert!(is_tailscale_ipv4(Ipv4Addr::new(100, 100, 100, 100)));
        assert!(is_tailscale_ipv4(Ipv4Addr::new(100, 127, 255, 254)));

        let rejected = [
            Ipv4Addr::UNSPECIFIED,
            Ipv4Addr::LOCALHOST,
            Ipv4Addr::new(192, 168, 1, 10),
            Ipv4Addr::new(10, 0, 0, 1),
            Ipv4Addr::new(172, 16, 0, 1),
            Ipv4Addr::new(8, 8, 8, 8),
            Ipv4Addr::new(100, 63, 255, 255),
            Ipv4Addr::new(100, 128, 0, 0),
            Ipv4Addr::new(100, 64, 0, 0),
            Ipv4Addr::new(100, 127, 255, 255),
        ];
        let ts_ok = Ipv4Addr::new(100, 64, 0, 2);
        for ip in rejected {
            assert!(!is_tailscale_ipv4(ip), "expected reject for {ip}");
            assert!(Link::host(ip, ts_ok).is_err());
            assert!(Link::host(ts_ok, ip).is_err());
            assert!(Link::join(ip).is_err());
        }
    }

    #[test]
    fn rendered_wire_format_is_binary_not_json() {
        let png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0xff];
        let frame = encode_message(Message::Rendered {
            revision: 42,
            png: png.clone(),
        })
        .unwrap();
        assert_eq!(frame.kind, KIND_RENDERED);
        assert_eq!(frame.bytes[0], KIND_RENDERED);
        assert_eq!(&frame.bytes[1..5], &((8 + png.len()) as u32).to_be_bytes());
        assert_eq!(&frame.bytes[5..13], &42u64.to_be_bytes());
        assert_eq!(&frame.bytes[13..], png.as_slice());

        match decode_message(KIND_RENDERED, frame.bytes[5..].to_vec()).unwrap() {
            Message::Rendered { revision, png: got } => {
                assert_eq!(revision, 42);
                assert_eq!(got, png);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn roundtrip_all_message_variants() {
        let host = Link::host_loopback(Ipv4Addr::LOCALHOST, Timeouts::default()).unwrap();
        let client = Link::join_loopback(host.bound_port(), Timeouts::default()).unwrap();
        assert!(matches!(
            recv_wait(&host, Duration::from_secs(2)),
            Message::Connected
        ));
        assert!(matches!(
            recv_wait(&client, Duration::from_secs(2)),
            Message::Connected
        ));

        let mut scene = Scene::default();
        let id = scene.add(Node::new("Circle", 12.5, 34.25));
        let pack = editorial_warm();

        host.send(Message::Snapshot {
            revision: 7,
            scene: scene.clone(),
            pack: pack.clone(),
        })
        .unwrap();
        match recv_wait(&client, Duration::from_secs(2)) {
            Message::Snapshot {
                revision,
                scene: s,
                pack: p,
            } => {
                assert_eq!(revision, 7);
                assert_eq!(s.order, vec![id]);
                assert_eq!(s.nodes.get(id).unwrap().name, "Circle");
                assert_eq!(p, pack);
            }
            other => panic!("expected Snapshot, got {other:?}"),
        }

        client.send(Message::Cursor(123.5, -45.25)).unwrap();
        match recv_wait(&host, Duration::from_secs(2)) {
            Message::Cursor(x, y) => assert_eq!((x, y), (123.5, -45.25)),
            other => panic!("expected Cursor, got {other:?}"),
        }

        client.send(Message::Lease(Some(id))).unwrap();
        assert!(
            matches!(recv_wait(&host, Duration::from_secs(2)), Message::Lease(Some(got)) if got == id)
        );
        client.send(Message::Lease(None)).unwrap();
        assert!(matches!(
            recv_wait(&host, Duration::from_secs(2)),
            Message::Lease(None)
        ));

        host.send(Message::Render(9)).unwrap();
        assert!(matches!(
            recv_wait(&client, Duration::from_secs(2)),
            Message::Render(9)
        ));

        // Multi-chunk binary PNG payload exercising nonblocking chunked writes/reads.
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
        png.extend((0..200_000usize).map(|i| (i.wrapping_mul(31) & 0xff) as u8));
        client
            .send(Message::Rendered {
                revision: 9,
                png: png.clone(),
            })
            .unwrap();
        match recv_wait(&host, Duration::from_secs(2)) {
            Message::Rendered { revision, png: got } => {
                assert_eq!(revision, 9);
                assert_eq!(got, png);
            }
            other => panic!("expected Rendered, got {other:?}"),
        }

        host.send(Message::Error("render busy".into())).unwrap();
        match recv_wait(&client, Duration::from_secs(2)) {
            Message::Error(e) => assert_eq!(e, "render busy"),
            other => panic!("expected Error, got {other:?}"),
        }
    }

    #[test]
    fn rejects_disallowed_peer_ip() {
        let host = Link::host_loopback(Ipv4Addr::new(100, 64, 0, 99), Timeouts::default()).unwrap();
        let mut raw =
            TcpStream::connect(SocketAddrV4::new(Ipv4Addr::LOCALHOST, host.bound_port())).unwrap();
        raw.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let _ = raw.write_all(&hello_frame().bytes);
        let mut buf = [0u8; 32];
        assert!(matches!(raw.read(&mut buf), Ok(0) | Err(_)));
        thread::sleep(Duration::from_millis(30));
        assert!(host.recv().is_none());
    }

    #[test]
    fn rejects_invalid_and_oversized_messages() {
        assert!(encode_message(Message::Connected).is_err());
        assert!(encode_message(Message::Disconnected("x".into())).is_err());
        assert!(encode_message(Message::Cursor(f64::NAN, 0.0)).is_err());
        assert!(encode_message(Message::Cursor(0.0, f64::INFINITY)).is_err());
        assert!(encode_message(Message::Error("x".repeat(MAX_CONTROL_BYTES + 1))).is_err());
        assert!(
            encode_message(Message::Rendered {
                revision: 1,
                png: vec![0u8; MAX_PNG_BYTES + 1]
            })
            .is_err()
        );

        let host = Link::host_loopback(Ipv4Addr::LOCALHOST, Timeouts::default()).unwrap();
        let mut raw =
            TcpStream::connect(SocketAddrV4::new(Ipv4Addr::LOCALHOST, host.bound_port())).unwrap();
        raw.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        raw.write_all(&hello_frame().bytes).unwrap();
        let mut ack = [0u8; HEADER_LEN + HELLO_MAGIC.len()];
        raw.read_exact(&mut ack).unwrap();
        assert_eq!(ack, hello_frame().bytes.as_slice());
        assert!(matches!(
            recv_wait(&host, Duration::from_secs(2)),
            Message::Connected
        ));

        let mut bad_hdr = [0u8; HEADER_LEN];
        bad_hdr[0] = KIND_CURSOR;
        bad_hdr[1..5].copy_from_slice(&((MAX_CONTROL_BYTES + 1) as u32).to_be_bytes());
        raw.write_all(&bad_hdr).unwrap();
        assert!(matches!(
            recv_wait(&host, Duration::from_secs(2)),
            Message::Disconnected(_)
        ));
    }

    #[test]
    fn drop_stops_and_reconnect_works() {
        let host = Link::host_loopback(Ipv4Addr::LOCALHOST, Timeouts::default()).unwrap();
        let port = host.bound_port();
        assert!(host.send(Message::Render(1)).is_err());

        let client1 = Link::join_loopback(port, Timeouts::default()).unwrap();
        assert!(matches!(
            recv_wait(&host, Duration::from_secs(2)),
            Message::Connected
        ));
        assert!(matches!(
            recv_wait(&client1, Duration::from_secs(2)),
            Message::Connected
        ));

        drop(client1);
        assert!(matches!(
            recv_wait(&host, Duration::from_secs(2)),
            Message::Disconnected(_)
        ));

        let client2 = Link::join_loopback(port, Timeouts::default()).unwrap();
        assert!(matches!(
            recv_wait(&host, Duration::from_secs(2)),
            Message::Connected
        ));
        assert!(matches!(
            recv_wait(&client2, Duration::from_secs(2)),
            Message::Connected
        ));

        drop(host);
        assert!(matches!(
            recv_wait(&client2, Duration::from_secs(2)),
            Message::Disconnected(_)
        ));
        assert!(client2.send(Message::Render(2)).is_err());
    }

    #[test]
    fn handshake_and_idle_timeouts() {
        let fast = Timeouts {
            connect: Duration::from_secs(1),
            handshake: Duration::from_millis(120),
            ping: Duration::from_millis(60),
            idle: Duration::from_millis(180),
            write: Duration::from_secs(1),
        };
        let host = Link::host_loopback(Ipv4Addr::LOCALHOST, fast).unwrap();
        let port = host.bound_port();

        let started = Instant::now();
        let mut silent = TcpStream::connect(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)).unwrap();
        silent
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut b = [0u8; 8];
        assert!(matches!(silent.read(&mut b), Ok(0) | Err(_)));
        assert!(started.elapsed() < Duration::from_secs(1));
        assert!(host.recv().is_none());

        let mut stalled = TcpStream::connect(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)).unwrap();
        stalled
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        stalled.write_all(&hello_frame().bytes).unwrap();
        let mut ack = [0u8; HEADER_LEN + HELLO_MAGIC.len()];
        stalled.read_exact(&mut ack).unwrap();
        assert!(matches!(
            recv_wait(&host, Duration::from_secs(2)),
            Message::Connected
        ));
        match recv_wait(&host, Duration::from_secs(2)) {
            Message::Disconnected(reason) => assert!(reason.contains("timed out"), "got: {reason}"),
            other => panic!("expected Disconnected, got {other:?}"),
        }
    }

    #[test]
    fn outbound_queue_is_bounded() {
        let mut q = OutboundQueue::new();
        for i in 0..OUTBOUND_MAX_FRAMES {
            q.push(encode_message(Message::Render(i as u64)).unwrap())
                .unwrap();
        }
        assert!(
            q.push(encode_message(Message::Render(999)).unwrap())
                .is_err()
        );

        let mut q2 = OutboundQueue::new();
        let big = vec![0u8; MAX_PNG_BYTES];
        q2.push(
            encode_message(Message::Rendered {
                revision: 1,
                png: big.clone(),
            })
            .unwrap(),
        )
        .unwrap();
        assert!(
            q2.push(
                encode_message(Message::Rendered {
                    revision: 2,
                    png: big
                })
                .unwrap()
            )
            .is_err()
        );
    }

    fn make_ids(n: usize) -> Vec<Id> {
        let mut map = slotmap::SlotMap::<Id, ()>::with_key();
        (0..n).map(|_| map.insert(())).collect()
    }

    fn make_large_ids(n: usize) -> Vec<Id> {
        (0..n)
            .map(|i| {
                let raw = (1_000_000_001u64 << 32) | (1_000_000_000u64 + i as u64);
                Id::from(slotmap::KeyData::from_ffi(raw))
            })
            .collect()
    }

    fn connect_raw_handshaked(port: u16, host: &Link) -> TcpStream {
        let mut raw = TcpStream::connect(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)).unwrap();
        raw.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        raw.write_all(&hello_frame().bytes).unwrap();
        let mut ack = [0u8; HEADER_LEN + HELLO_MAGIC.len()];
        raw.read_exact(&mut ack).unwrap();
        assert_eq!(ack, hello_frame().bytes.as_slice());
        assert!(matches!(
            recv_wait(host, Duration::from_secs(2)),
            Message::Connected
        ));
        raw
    }

    #[test]
    fn leases_encode_decode_roundtrip() {
        for ids in [vec![], make_ids(3), make_ids(MAX_SELECTION_IDS)] {
            let frame = encode_message(Message::Leases(ids.clone())).unwrap();
            assert_eq!(frame.kind, KIND_LEASES);
            assert_eq!(frame.bytes[0], KIND_LEASES);
            let payload_len = frame.bytes.len() - HEADER_LEN;
            assert!(payload_len >= 2 && payload_len <= MAX_SELECTION_BYTES);
            assert_eq!(&frame.bytes[1..5], &(payload_len as u32).to_be_bytes());

            match decode_message(KIND_LEASES, frame.bytes[HEADER_LEN..].to_vec()).unwrap() {
                Message::Leases(got) => assert_eq!(got, ids),
                other => panic!("expected Leases, got {other:?}"),
            }
        }
    }

    #[test]
    fn render_selection_encode_decode_roundtrip() {
        let cases = [
            (0u64, vec![], 1u8, false, false, false),
            (u64::MAX, make_ids(3), 2u8, true, true, true),
            (42u64, make_ids(MAX_SELECTION_IDS), 1u8, true, false, true),
        ];
        for (revision, selected, scale, clear, mono, slate) in cases {
            let frame = encode_message(Message::RenderSelection {
                revision,
                selected: selected.clone(),
                scale,
                clear,
                mono,
                slate,
            })
            .unwrap();
            assert_eq!(frame.kind, KIND_RENDER_SELECTION);
            assert_eq!(frame.bytes[0], KIND_RENDER_SELECTION);
            let payload_len = frame.bytes.len() - HEADER_LEN;
            assert!(payload_len >= 2 && payload_len <= MAX_SELECTION_BYTES);
            assert_eq!(&frame.bytes[1..5], &(payload_len as u32).to_be_bytes());

            match decode_message(KIND_RENDER_SELECTION, frame.bytes[HEADER_LEN..].to_vec()).unwrap()
            {
                Message::RenderSelection {
                    revision: got_rev,
                    selected: got_sel,
                    scale: got_scale,
                    clear: got_clear,
                    mono: got_mono,
                    slate: got_slate,
                } => {
                    assert_eq!(got_rev, revision);
                    assert_eq!(got_sel, selected);
                    assert_eq!(got_scale, scale);
                    assert_eq!(got_clear, clear);
                    assert_eq!(got_mono, mono);
                    assert_eq!(got_slate, slate);
                }
                other => panic!("expected RenderSelection, got {other:?}"),
            }
        }
    }

    #[test]
    fn leases_validation_send_and_receive() {
        let ids = make_ids(2);
        let dup = vec![ids[0], ids[1], ids[0]];
        assert!(encode_message(Message::Leases(dup.clone())).is_err());
        let dup_json = serde_json::to_vec(&LeasesWire { ids: dup }).unwrap();
        assert!(decode_message(KIND_LEASES, dup_json).is_err());

        let over = make_ids(MAX_SELECTION_IDS + 1);
        assert!(encode_message(Message::Leases(over.clone())).is_err());
        let over_json = serde_json::to_vec(&LeasesWire { ids: over }).unwrap();
        assert!(decode_message(KIND_LEASES, over_json).is_err());

        assert!(encode_message(Message::Leases(make_large_ids(MAX_SELECTION_IDS))).is_err());
        let mut padded = b"{\"ids\":[]}".to_vec();
        padded.resize(MAX_SELECTION_BYTES + 1, b' ');
        assert!(decode_message(KIND_LEASES, padded).is_err());

        for bad in [
            b"".as_slice(),
            b"{",
            b"{}",
            b"{\"ids\":[],\"extra\":1}",
            b"{\"ids\":\"bad\"}",
        ] {
            assert!(decode_message(KIND_LEASES, bad.to_vec()).is_err());
        }
    }

    #[test]
    fn render_selection_validation_send_and_receive() {
        for bad_scale in [0u8, 3, 255] {
            assert!(
                encode_message(Message::RenderSelection {
                    revision: 1,
                    selected: vec![],
                    scale: bad_scale,
                    clear: false,
                    mono: false,
                    slate: false,
                })
                .is_err()
            );
            let raw = serde_json::to_vec(&RenderSelectionWire {
                revision: 1,
                selected: vec![],
                scale: bad_scale,
                clear: false,
                mono: false,
                slate: false,
            })
            .unwrap();
            assert!(decode_message(KIND_RENDER_SELECTION, raw).is_err());
        }

        let ids = make_ids(2);
        let dup = vec![ids[0], ids[1], ids[0]];
        assert!(
            encode_message(Message::RenderSelection {
                revision: 2,
                selected: dup.clone(),
                scale: 1,
                clear: false,
                mono: false,
                slate: false,
            })
            .is_err()
        );
        let dup_json = serde_json::to_vec(&RenderSelectionWire {
            revision: 2,
            selected: dup,
            scale: 1,
            clear: false,
            mono: false,
            slate: false,
        })
        .unwrap();
        assert!(decode_message(KIND_RENDER_SELECTION, dup_json).is_err());

        let over = make_ids(MAX_SELECTION_IDS + 1);
        assert!(
            encode_message(Message::RenderSelection {
                revision: 3,
                selected: over.clone(),
                scale: 2,
                clear: true,
                mono: false,
                slate: false,
            })
            .is_err()
        );
        let over_json = serde_json::to_vec(&RenderSelectionWire {
            revision: 3,
            selected: over,
            scale: 2,
            clear: true,
            mono: false,
            slate: false,
        })
        .unwrap();
        assert!(decode_message(KIND_RENDER_SELECTION, over_json).is_err());

        assert!(
            encode_message(Message::RenderSelection {
                revision: 4,
                selected: make_large_ids(MAX_SELECTION_IDS),
                scale: 1,
                clear: false,
                mono: false,
                slate: false,
            })
            .is_err()
        );
        let mut padded =
            b"{\"revision\":4,\"selected\":[],\"scale\":1,\"clear\":false,\"mono\":false,\"slate\":false}"
                .to_vec();
        padded.resize(MAX_SELECTION_BYTES + 1, b' ');
        assert!(decode_message(KIND_RENDER_SELECTION, padded).is_err());

        for bad in [
            b"".as_slice(),
            b"{",
            b"{\"revision\":1,\"selected\":[],\"scale\":1,\"clear\":false,\"mono\":false}",
            b"{\"revision\":1,\"selected\":[],\"scale\":1,\"clear\":false,\"mono\":false,\"slate\":false,\"extra\":1}",
            b"{\"revision\":1,\"selected\":[],\"scale\":\"1\",\"clear\":false,\"mono\":false,\"slate\":false}",
        ] {
            assert!(decode_message(KIND_RENDER_SELECTION, bad.to_vec()).is_err());
        }
    }

    #[test]
    fn roundtrip_leases_and_render_selection_over_loopback() {
        let host = Link::host_loopback(Ipv4Addr::LOCALHOST, Timeouts::default()).unwrap();
        let port = host.bound_port();
        let client = Link::join_loopback(port, Timeouts::default()).unwrap();
        assert!(matches!(
            recv_wait(&host, Duration::from_secs(2)),
            Message::Connected
        ));
        assert!(matches!(
            recv_wait(&client, Duration::from_secs(2)),
            Message::Connected
        ));

        let ids = make_ids(2);
        client.send(Message::Leases(ids.clone())).unwrap();
        match recv_wait(&host, Duration::from_secs(2)) {
            Message::Leases(got) => assert_eq!(got, ids),
            other => panic!("expected Leases, got {other:?}"),
        }

        client.send(Message::Leases(vec![])).unwrap();
        match recv_wait(&host, Duration::from_secs(2)) {
            Message::Leases(got) => assert!(got.is_empty()),
            other => panic!("expected empty Leases, got {other:?}"),
        }

        host.send(Message::RenderSelection {
            revision: 11,
            selected: ids.clone(),
            scale: 2,
            clear: true,
            mono: false,
            slate: true,
        })
        .unwrap();
        match recv_wait(&client, Duration::from_secs(2)) {
            Message::RenderSelection {
                revision,
                selected,
                scale,
                clear,
                mono,
                slate,
            } => {
                assert_eq!(revision, 11);
                assert_eq!(selected, ids);
                assert_eq!(scale, 2);
                assert!(clear);
                assert!(!mono);
                assert!(slate);
            }
            other => panic!("expected RenderSelection, got {other:?}"),
        }

        host.send(Message::RenderSelection {
            revision: 12,
            selected: vec![],
            scale: 1,
            clear: false,
            mono: true,
            slate: false,
        })
        .unwrap();
        match recv_wait(&client, Duration::from_secs(2)) {
            Message::RenderSelection {
                revision,
                selected,
                scale,
                clear,
                mono,
                slate,
            } => {
                assert_eq!(revision, 12);
                assert!(selected.is_empty());
                assert_eq!(scale, 1);
                assert!(!clear);
                assert!(mono);
                assert!(!slate);
            }
            other => panic!("expected whole-canvas RenderSelection, got {other:?}"),
        }

        drop(client);
        assert!(matches!(
            recv_wait(&host, Duration::from_secs(2)),
            Message::Disconnected(_)
        ));

        // Wire-level header bounds enforcement for both new variants and unknown-tag disconnect.
        for kind in [KIND_LEASES, KIND_RENDER_SELECTION] {
            let mut raw = connect_raw_handshaked(port, &host);
            let mut bad_hdr = [0u8; HEADER_LEN];
            bad_hdr[0] = kind;
            bad_hdr[1..5].copy_from_slice(&((MAX_SELECTION_BYTES + 1) as u32).to_be_bytes());
            raw.write_all(&bad_hdr).unwrap();
            assert!(matches!(
                recv_wait(&host, Duration::from_secs(2)),
                Message::Disconnected(_)
            ));
        }

        let mut raw = connect_raw_handshaked(port, &host);
        let unknown_hdr = [0x7fu8, 0, 0, 0, 2];
        raw.write_all(&unknown_hdr).unwrap();
        match recv_wait(&host, Duration::from_secs(2)) {
            Message::Disconnected(reason) => {
                assert!(reason.contains("unknown frame kind"), "got: {reason}");
            }
            other => panic!("expected Disconnected on unknown frame kind, got {other:?}"),
        }
    }

    #[test]
    fn media_wire_encode_decode_and_validation() {
        let digest = [0xab; MEDIA_SHA256_BYTES];

        // MediaRequest exact 32-byte payload
        let req = encode_message(Message::MediaRequest { sha256: digest }).unwrap();
        assert_eq!(req.kind, KIND_MEDIA_REQUEST);
        assert_eq!(req.bytes.len(), HEADER_LEN + MEDIA_SHA256_BYTES);
        assert_eq!(&req.bytes[1..5], &(MEDIA_SHA256_BYTES as u32).to_be_bytes());
        match decode_message(KIND_MEDIA_REQUEST, req.bytes[HEADER_LEN..].to_vec()).unwrap() {
            Message::MediaRequest { sha256 } => assert_eq!(sha256, digest),
            other => panic!("expected MediaRequest, got {other:?}"),
        }
        assert!(decode_message(KIND_MEDIA_REQUEST, vec![0u8; 31]).is_err());
        assert!(decode_message(KIND_MEDIA_REQUEST, vec![0u8; 33]).is_err());

        // MediaUnavailable exact 32-byte payload
        let unavail = encode_message(Message::MediaUnavailable { sha256: digest }).unwrap();
        assert_eq!(unavail.kind, KIND_MEDIA_UNAVAILABLE);
        assert_eq!(unavail.bytes.len(), HEADER_LEN + MEDIA_SHA256_BYTES);
        match decode_message(KIND_MEDIA_UNAVAILABLE, unavail.bytes[HEADER_LEN..].to_vec()).unwrap()
        {
            Message::MediaUnavailable { sha256 } => assert_eq!(sha256, digest),
            other => panic!("expected MediaUnavailable, got {other:?}"),
        }
        assert!(decode_message(KIND_MEDIA_UNAVAILABLE, vec![]).is_err());
        assert!(decode_message(KIND_MEDIA_UNAVAILABLE, vec![0u8; 64]).is_err());

        // MediaChunk binary payload
        let payload = vec![0x5a; MAX_MEDIA_CHUNK_BYTES];
        let chunk = encode_message(Message::MediaChunk {
            sha256: digest,
            total: MAX_MEDIA_BYTES,
            offset: 1024,
            data: payload.clone(),
        })
        .unwrap();
        assert_eq!(chunk.kind, KIND_MEDIA_CHUNK);
        assert_eq!(
            chunk.bytes.len(),
            HEADER_LEN + MEDIA_CHUNK_HEADER_LEN + MAX_MEDIA_CHUNK_BYTES
        );
        match decode_message(KIND_MEDIA_CHUNK, chunk.bytes[HEADER_LEN..].to_vec()).unwrap() {
            Message::MediaChunk {
                sha256,
                total,
                offset,
                data,
            } => {
                assert_eq!(sha256, digest);
                assert_eq!(total, MAX_MEDIA_BYTES);
                assert_eq!(offset, 1024);
                assert_eq!(data, payload);
            }
            other => panic!("expected MediaChunk, got {other:?}"),
        }

        // Invalid MediaChunk cases on encode and decode
        let bad_cases = [
            (0u32, 0u32, vec![1u8]),
            (MAX_MEDIA_BYTES + 1, 0, vec![1u8]),
            (10, 0, vec![]),
            (MAX_MEDIA_BYTES, 0, vec![1u8; MAX_MEDIA_CHUNK_BYTES + 1]),
            (10, 8, vec![1u8; 3]),
            (10, u32::MAX, vec![1u8]),
        ];
        for (total, offset, data) in bad_cases {
            assert!(
                encode_message(Message::MediaChunk {
                    sha256: digest,
                    total,
                    offset,
                    data: data.clone(),
                })
                .is_err()
            );
            let mut raw = Vec::with_capacity(MEDIA_CHUNK_HEADER_LEN + data.len());
            raw.extend_from_slice(&digest);
            raw.extend_from_slice(&total.to_be_bytes());
            raw.extend_from_slice(&offset.to_be_bytes());
            raw.extend_from_slice(&data);
            assert!(decode_message(KIND_MEDIA_CHUNK, raw).is_err());
        }
    }

    #[test]
    fn roundtrip_media_messages_and_wire_bounds_over_loopback() {
        let (host, client) = Link::test_pair();
        assert!(matches!(
            recv_wait(&host, Duration::from_secs(2)),
            Message::Connected
        ));
        assert!(matches!(
            recv_wait(&client, Duration::from_secs(2)),
            Message::Connected
        ));

        let digest = [0x3c; MEDIA_SHA256_BYTES];
        client
            .send(Message::MediaRequest { sha256: digest })
            .unwrap();
        assert!(matches!(
            recv_wait(&host, Duration::from_secs(2)),
            Message::MediaRequest { sha256 } if sha256 == digest
        ));

        let data: Vec<u8> = (0..MAX_MEDIA_CHUNK_BYTES)
            .map(|i| (i.wrapping_mul(17) & 0xff) as u8)
            .collect();
        host.send(Message::MediaChunk {
            sha256: digest,
            total: MAX_MEDIA_CHUNK_BYTES as u32,
            offset: 0,
            data: data.clone(),
        })
        .unwrap();
        match recv_wait(&client, Duration::from_secs(2)) {
            Message::MediaChunk {
                sha256,
                total,
                offset,
                data: got,
            } => {
                assert_eq!(sha256, digest);
                assert_eq!(total, MAX_MEDIA_CHUNK_BYTES as u32);
                assert_eq!(offset, 0);
                assert_eq!(got, data);
            }
            other => panic!("expected MediaChunk, got {other:?}"),
        }

        host.send(Message::MediaUnavailable { sha256: digest })
            .unwrap();
        assert!(matches!(
            recv_wait(&client, Duration::from_secs(2)),
            Message::MediaUnavailable { sha256 } if sha256 == digest
        ));

        let port = host.bound_port();
        drop(client);
        assert!(matches!(
            recv_wait(&host, Duration::from_secs(2)),
            Message::Disconnected(_)
        ));

        // Strict wire-length enforcement on header before payload read.
        for (kind, bad_len) in [
            (KIND_MEDIA_REQUEST, 31u32),
            (KIND_MEDIA_REQUEST, 33u32),
            (KIND_MEDIA_UNAVAILABLE, 0u32),
            (KIND_MEDIA_CHUNK, MEDIA_CHUNK_HEADER_LEN as u32),
            (
                KIND_MEDIA_CHUNK,
                (MEDIA_CHUNK_HEADER_LEN + MAX_MEDIA_CHUNK_BYTES + 1) as u32,
            ),
        ] {
            let mut raw = connect_raw_handshaked(port, &host);
            let mut hdr = [0u8; HEADER_LEN];
            hdr[0] = kind;
            hdr[1..5].copy_from_slice(&bad_len.to_be_bytes());
            raw.write_all(&hdr).unwrap();
            assert!(matches!(
                recv_wait(&host, Duration::from_secs(2)),
                Message::Disconnected(_)
            ));
        }
    }

    #[test]
    fn hello_magic_is_revision_6_and_rejects_revision_5() {
        assert_eq!(HELLO_MAGIC, b"ATOMIC-LINK\x06");

        // Host rejects an older revision-3 peer before handshake completes.
        let host = Link::host_loopback(Ipv4Addr::LOCALHOST, Timeouts::default()).unwrap();
        let port = host.bound_port();
        let mut raw = TcpStream::connect(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)).unwrap();
        raw.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let mut old_hello = Vec::with_capacity(HEADER_LEN + 12);
        old_hello.push(KIND_HELLO);
        old_hello.extend_from_slice(&12u32.to_be_bytes());
        old_hello.extend_from_slice(b"ATOMIC-LINK\x05");
        raw.write_all(&old_hello).unwrap();
        let mut buf = [0u8; 32];
        assert!(matches!(raw.read(&mut buf), Ok(0) | Err(_)));
        thread::sleep(Duration::from_millis(30));
        assert!(host.recv().is_none());

        // Client disconnects with update prompt if server replies with revision-2 magic.
        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).unwrap();
        let fake_port = match listener.local_addr().unwrap() {
            SocketAddr::V4(v4) => v4.port(),
            _ => panic!("expected ipv4"),
        };
        let server = thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut got = [0u8; HEADER_LEN + 12];
            s.read_exact(&mut got).unwrap();
            assert_eq!(&got[HEADER_LEN..], b"ATOMIC-LINK\x06");
            s.write_all(&old_hello).unwrap();
        });
        let client = Link::join_loopback(fake_port, Timeouts::default()).unwrap();
        match recv_wait(&client, Duration::from_secs(2)) {
            Message::Disconnected(reason) => {
                assert!(reason.contains("Update Atomic"), "got: {reason}");
            }
            other => panic!("expected Disconnected on revision 2, got {other:?}"),
        }
        server.join().unwrap();
    }

    #[test]
    fn render_movie_encode_decode_and_validation() {
        let cases = [
            (0u64, 0u64, make_ids(1), 1u8, false, false),
            (u64::MAX, 42u64, make_ids(3), 2u8, true, true),
            (
                7u64,
                u64::MAX,
                make_ids(MAX_SELECTION_IDS),
                1u8,
                true,
                false,
            ),
        ];
        for (revision, job, selected, scale, clear, mono) in cases {
            let frame = encode_message(Message::RenderMovie {
                transition: false,
                revision,
                job,
                selected: selected.clone(),
                scale,
                clear,
                mono,
            })
            .unwrap();
            assert_eq!(frame.kind, KIND_RENDER_MOVIE);
            assert_eq!(frame.bytes[0], KIND_RENDER_MOVIE);
            let payload_len = frame.bytes.len() - HEADER_LEN;
            assert!(payload_len >= 2 && payload_len <= MAX_SELECTION_BYTES);
            assert_eq!(&frame.bytes[1..5], &(payload_len as u32).to_be_bytes());

            match decode_message(KIND_RENDER_MOVIE, frame.bytes[HEADER_LEN..].to_vec()).unwrap() {
                Message::RenderMovie {
                    transition: false,
                    revision: got_rev,
                    job: got_job,
                    selected: got_sel,
                    scale: got_scale,
                    clear: got_clear,
                    mono: got_mono,
                } => {
                    assert_eq!(got_rev, revision);
                    assert_eq!(got_job, job);
                    assert_eq!(got_sel, selected);
                    assert_eq!(got_scale, scale);
                    assert_eq!(got_clear, clear);
                    assert_eq!(got_mono, mono);
                }
                other => panic!("expected RenderMovie, got {other:?}"),
            }
        }

        // Empty selection rejected on both encode and decode.
        assert!(
            encode_message(Message::RenderMovie {
                transition: false,
                revision: 1,
                job: 1,
                selected: vec![],
                scale: 1,
                clear: false,
                mono: false,
            })
            .is_err()
        );
        let empty_raw = serde_json::to_vec(&RenderMovieWire {
            transition: false,
            revision: 1,
            job: 1,
            selected: vec![],
            scale: 1,
            clear: false,
            mono: false,
        })
        .unwrap();
        assert!(decode_message(KIND_RENDER_MOVIE, empty_raw).is_err());

        // Invalid scale rejected.
        let one = make_ids(1);
        for bad_scale in [0u8, 3, 255] {
            assert!(
                encode_message(Message::RenderMovie {
                    transition: false,
                    revision: 1,
                    job: 2,
                    selected: one.clone(),
                    scale: bad_scale,
                    clear: false,
                    mono: false,
                })
                .is_err()
            );
            let raw = serde_json::to_vec(&RenderMovieWire {
                transition: false,
                revision: 1,
                job: 2,
                selected: one.clone(),
                scale: bad_scale,
                clear: false,
                mono: false,
            })
            .unwrap();
            assert!(decode_message(KIND_RENDER_MOVIE, raw).is_err());
        }

        // Duplicate IDs rejected.
        let ids = make_ids(2);
        let dup = vec![ids[0], ids[1], ids[0]];
        assert!(
            encode_message(Message::RenderMovie {
                transition: false,
                revision: 2,
                job: 3,
                selected: dup.clone(),
                scale: 1,
                clear: false,
                mono: false,
            })
            .is_err()
        );
        let dup_raw = serde_json::to_vec(&RenderMovieWire {
            transition: false,
            revision: 2,
            job: 3,
            selected: dup,
            scale: 1,
            clear: false,
            mono: false,
        })
        .unwrap();
        assert!(decode_message(KIND_RENDER_MOVIE, dup_raw).is_err());

        // Over MAX_SELECTION_IDS rejected.
        let over = make_ids(MAX_SELECTION_IDS + 1);
        assert!(
            encode_message(Message::RenderMovie {
                transition: false,
                revision: 3,
                job: 4,
                selected: over.clone(),
                scale: 2,
                clear: true,
                mono: false,
            })
            .is_err()
        );
        let over_raw = serde_json::to_vec(&RenderMovieWire {
            transition: false,
            revision: 3,
            job: 4,
            selected: over,
            scale: 2,
            clear: true,
            mono: false,
        })
        .unwrap();
        assert!(decode_message(KIND_RENDER_MOVIE, over_raw).is_err());

        // Oversized JSON payload rejected.
        assert!(
            encode_message(Message::RenderMovie {
                transition: false,
                revision: 4,
                job: 5,
                selected: make_large_ids(MAX_SELECTION_IDS),
                scale: 1,
                clear: false,
                mono: false,
            })
            .is_err()
        );
        let mut padded = serde_json::to_vec(&RenderMovieWire {
            transition: false,
            revision: 4,
            job: 5,
            selected: one,
            scale: 1,
            clear: false,
            mono: false,
        })
        .unwrap();
        padded.resize(MAX_SELECTION_BYTES + 1, b' ');
        assert!(decode_message(KIND_RENDER_MOVIE, padded).is_err());

        for bad in [
            b"".as_slice(),
            b"{",
            b"{\"revision\":1,\"job\":1,\"selected\":[],\"scale\":1,\"clear\":false}",
            b"{\"revision\":1,\"job\":1,\"selected\":[],\"scale\":1,\"clear\":false,\"mono\":false,\"extra\":1}",
            b"{\"revision\":1,\"job\":\"1\",\"selected\":[],\"scale\":1,\"clear\":false,\"mono\":false}",
        ] {
            assert!(decode_message(KIND_RENDER_MOVIE, bad.to_vec()).is_err());
        }
    }

    #[test]
    fn movie_chunk_encode_decode_and_validation() {
        let digest = [0xcd; 32];
        let payload = vec![0x42; MAX_MOVIE_CHUNK_BYTES];
        let frame = encode_message(Message::MovieChunk {
            revision: 99,
            job: 77,
            sha256: digest,
            total: MAX_MOVIE_BYTES,
            offset: 4096,
            data: payload.clone(),
        })
        .unwrap();
        assert_eq!(frame.kind, KIND_MOVIE_CHUNK);
        assert_eq!(
            frame.bytes.len(),
            HEADER_LEN + MOVIE_CHUNK_HEADER_LEN + MAX_MOVIE_CHUNK_BYTES
        );
        match decode_message(KIND_MOVIE_CHUNK, frame.bytes[HEADER_LEN..].to_vec()).unwrap() {
            Message::MovieChunk {
                revision,
                job,
                sha256,
                total,
                offset,
                data,
            } => {
                assert_eq!(revision, 99);
                assert_eq!(job, 77);
                assert_eq!(sha256, digest);
                assert_eq!(total, MAX_MOVIE_BYTES);
                assert_eq!(offset, 4096);
                assert_eq!(data, payload);
            }
            other => panic!("expected MovieChunk, got {other:?}"),
        }

        // Invalid MovieChunk cases on encode and decode.
        let bad_cases = [
            (0u64, 0u64, vec![1u8]),
            (MAX_MOVIE_BYTES + 1, 0, vec![1u8]),
            (10, 0, vec![]),
            (MAX_MOVIE_BYTES, 0, vec![1u8; MAX_MOVIE_CHUNK_BYTES + 1]),
            (10, 8, vec![1u8; 3]),
            (10, u64::MAX, vec![1u8]),
        ];
        for (total, offset, data) in bad_cases {
            assert!(
                encode_message(Message::MovieChunk {
                    revision: 1,
                    job: 2,
                    sha256: digest,
                    total,
                    offset,
                    data: data.clone(),
                })
                .is_err()
            );
            let mut raw = Vec::with_capacity(MOVIE_CHUNK_HEADER_LEN + data.len());
            raw.extend_from_slice(&1u64.to_be_bytes());
            raw.extend_from_slice(&2u64.to_be_bytes());
            raw.extend_from_slice(&digest);
            raw.extend_from_slice(&total.to_be_bytes());
            raw.extend_from_slice(&offset.to_be_bytes());
            raw.extend_from_slice(&data);
            assert!(decode_message(KIND_MOVIE_CHUNK, raw).is_err());
        }
        assert!(decode_message(KIND_MOVIE_CHUNK, vec![0u8; MOVIE_CHUNK_HEADER_LEN]).is_err());
    }

    #[test]
    fn roundtrip_movie_messages_and_wire_bounds_over_loopback() {
        let (host, client) = Link::test_pair();
        assert!(matches!(
            recv_wait(&host, Duration::from_secs(2)),
            Message::Connected
        ));
        assert!(matches!(
            recv_wait(&client, Duration::from_secs(2)),
            Message::Connected
        ));

        let ids = make_ids(2);
        host.send(Message::RenderMovie {
            transition: false,
            revision: 15,
            job: 303,
            selected: ids.clone(),
            scale: 2,
            clear: true,
            mono: false,
        })
        .unwrap();
        match recv_wait(&client, Duration::from_secs(2)) {
            Message::RenderMovie {
                transition: false,
                revision,
                job,
                selected,
                scale,
                clear,
                mono,
            } => {
                assert_eq!(revision, 15);
                assert_eq!(job, 303);
                assert_eq!(selected, ids);
                assert_eq!(scale, 2);
                assert!(clear);
                assert!(!mono);
            }
            other => panic!("expected RenderMovie, got {other:?}"),
        }

        let digest = [0x9e; 32];
        let data: Vec<u8> = (0..MAX_MOVIE_CHUNK_BYTES)
            .map(|i| (i.wrapping_mul(29) & 0xff) as u8)
            .collect();
        client
            .send(Message::MovieChunk {
                revision: 15,
                job: 303,
                sha256: digest,
                total: MAX_MOVIE_CHUNK_BYTES as u64,
                offset: 0,
                data: data.clone(),
            })
            .unwrap();
        match recv_wait(&host, Duration::from_secs(2)) {
            Message::MovieChunk {
                revision,
                job,
                sha256,
                total,
                offset,
                data: got,
            } => {
                assert_eq!(revision, 15);
                assert_eq!(job, 303);
                assert_eq!(sha256, digest);
                assert_eq!(total, MAX_MOVIE_CHUNK_BYTES as u64);
                assert_eq!(offset, 0);
                assert_eq!(got, data);
            }
            other => panic!("expected MovieChunk, got {other:?}"),
        }

        let port = host.bound_port();
        drop(client);
        assert!(matches!(
            recv_wait(&host, Duration::from_secs(2)),
            Message::Disconnected(_)
        ));

        // Strict wire-length enforcement on header before payload read.
        for (kind, bad_len) in [
            (KIND_RENDER_MOVIE, 1u32),
            (KIND_RENDER_MOVIE, (MAX_SELECTION_BYTES + 1) as u32),
            (KIND_MOVIE_CHUNK, MOVIE_CHUNK_HEADER_LEN as u32),
            (
                KIND_MOVIE_CHUNK,
                (MOVIE_CHUNK_HEADER_LEN + MAX_MOVIE_CHUNK_BYTES + 1) as u32,
            ),
        ] {
            let mut raw = connect_raw_handshaked(port, &host);
            let mut hdr = [0u8; HEADER_LEN];
            hdr[0] = kind;
            hdr[1..5].copy_from_slice(&bad_len.to_be_bytes());
            raw.write_all(&hdr).unwrap();
            assert!(matches!(
                recv_wait(&host, Duration::from_secs(2)),
                Message::Disconnected(_)
            ));
        }
    }
}
