//! The client-side Distant Horizons session and the section cache shared by
//! the network hook and Horizon's far-terrain sampler threads.

use crate::dh::{self, Message, SessionConfig};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

pub const RENDER_DISTANCE_CHUNKS: i32 = 256;
const MAX_BUFFER_BYTES: usize = 32 << 20;
const MAX_OPEN_BUFFERS: usize = 256;
const MAX_SECTIONS: usize = 6144;
const TILE_WAIT: Duration = Duration::from_secs(10);
const RETRY_EMPTY_SESSION: Duration = Duration::from_millis(500);



/// Diagnostic logging is opt-in: `DHS_DEBUG=1` in the environment turns on
/// the rate-limited `[dhs]` lines; the counters run either way.
pub static DEBUG_ENABLED: std::sync::LazyLock<bool> =
    std::sync::LazyLock::new(|| std::env::var("DHS_DEBUG").is_ok_and(|v| v != "0"));

pub fn debug_enabled() -> bool {
    *DEBUG_ENABLED
}

// Diagnostic counters for live verification: state transitions and every
// 32nd network event print once, so a broken link in the chain is visible
// in the game log without drowning it.
pub static DIAG_CONFIGS: AtomicU64 = AtomicU64::new(0);
pub static DIAG_LEVELINITS: AtomicU64 = AtomicU64::new(0);
pub static DIAG_RESPONSES: AtomicU64 = AtomicU64::new(0);
pub static DIAG_DATA: AtomicU64 = AtomicU64::new(0);
pub static DIAG_EMPTY: AtomicU64 = AtomicU64::new(0);
pub static DIAG_DECODE_OK: AtomicU64 = AtomicU64::new(0);
pub static DIAG_DECODE_ERR: AtomicU64 = AtomicU64::new(0);
pub static DIAG_FAILURES: AtomicU64 = AtomicU64::new(0);
static DIAG_REQUESTS: AtomicU64 = AtomicU64::new(0);

pub fn diag_summary() -> String {
    format!(
        "configs={} levelinits={} requests={} responses={} data={} empty={} failures={} decode_ok={} decode_err={}",
        DIAG_CONFIGS.load(Ordering::Relaxed),
        DIAG_LEVELINITS.load(Ordering::Relaxed),
        DIAG_REQUESTS.load(Ordering::Relaxed),
        DIAG_RESPONSES.load(Ordering::Relaxed),
        DIAG_DATA.load(Ordering::Relaxed),
        DIAG_EMPTY.load(Ordering::Relaxed),
        DIAG_FAILURES.load(Ordering::Relaxed),
        DIAG_DECODE_OK.load(Ordering::Relaxed),
        DIAG_DECODE_ERR.load(Ordering::Relaxed),
    )
}

static STATE: std::sync::LazyLock<Mutex<Session>> = std::sync::LazyLock::new(|| Mutex::new(Session::new()));
static CHANGED: Condvar = Condvar::new();
static OFFERED: AtomicBool = AtomicBool::new(false);
static GENERATION: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EntryStatus {
    Requested,
    Ready,
    OutOfRange,
}

#[derive(Clone)]
struct SectionEntry {
    status: EntryStatus,
    data: Option<Arc<Vec<u8>>>,
    touched: u64,
}

struct Session {
    offered: bool,
    terminal: bool,
    dimension: Option<String>,
    handshake_dimension: Option<String>,
    level_key: Option<String>,
    config: Option<SessionConfig>,
    generation: u64,
    next_tracker: i32,
    touch: u64,
    pending: HashMap<i32, i64>,
    retry_at: HashMap<i64, Instant>,
    retry_delay: HashMap<i64, u64>,
    sections: HashMap<i64, SectionEntry>,
    buffers: HashMap<i32, Vec<u8>>,
    outgoing: VecDeque<Vec<u8>>,
}

impl Session {
    fn new() -> Self {
        Self {
            offered: false,
            terminal: false,
            dimension: None,
            handshake_dimension: None,
            level_key: None,
            config: None,
            generation: 0,
            next_tracker: 1,
            touch: 0,
            pending: HashMap::new(),
            retry_at: HashMap::new(),
            retry_delay: HashMap::new(),
            sections: HashMap::new(),
            buffers: HashMap::new(),
            outgoing: VecDeque::new(),
        }
    }

    fn bump_generation(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        GENERATION.store(self.generation, Ordering::Release);
    }

    fn clear_level(&mut self) {
        self.level_key = None;
        self.config = None;
        self.pending.clear();
        self.retry_at.clear();
        self.retry_delay.clear();
        self.sections.clear();
        self.buffers.clear();
        self.handshake_dimension = None;
        self.bump_generation();
        CHANGED.notify_all();
    }

    fn start_handshake(&mut self) {
        if self.terminal {
            return;
        }
        let Some(dimension) = self.dimension.clone() else {
            return;
        };
        if self.handshake_dimension.as_deref() == Some(dimension.as_str()) {
            return;
        }
        self.handshake_dimension = Some(dimension.clone());
        self.level_key = None;
        self.config = None;
        self.pending.clear();
        self.outgoing.push_back(dh::encode(&Message::SessionConfig(
            SessionConfig::client(RENDER_DISTANCE_CHUNKS),
        )));
        self.outgoing
            .push_back(dh::encode(&Message::RequestLevelInit { dimension }));
        CHANGED.notify_all();
    }
}

/// Whether the connected server announced `distant_horizons:msg`.
pub fn server_offered() -> bool {
    OFFERED.load(Ordering::Acquire)
}

/// Incremented whenever the connection or level session changes. Native glue
/// uses this to rebuild Horizon's LOD source once and to drop converted data.
pub fn session_generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}

/// Whether the session can serve sections now: the server answered the
/// handshake, did not disable generation for this player, and the level key
/// is known. Cheap enough for every far-terrain tile.
pub fn active() -> bool {
    let state = STATE.lock().unwrap();
    !state.terminal
        && state.level_key.is_some()
        && state
            .config
            .is_some_and(|config| config.generator_plan != dh::PLAN_DISABLED)
}

/// Vanilla's NUL-separated `minecraft:register` payload.
pub fn registered_channels(data: &[u8]) -> Vec<String> {
    data.split(|b| *b == 0)
        .filter(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part).into_owned())
        .collect()
}

/// Notes the server speaks the protocol at all. The handshake is
/// client-initiated, so this is diagnostic only: `active` is what gates use.
pub fn note_channel_offered() {
    let mut state = STATE.lock().unwrap();
    if !state.offered {
        state.offered = true;
        OFFERED.store(true, Ordering::Release);
    }
}

pub fn note_dimension(dimension: &str) {
    let mut state = STATE.lock().unwrap();
    if state.dimension.as_deref() != Some(dimension) {
        state.dimension = Some(dimension.to_owned());
        state.clear_level();
    }
    state.start_handshake();
}

pub fn reset_connection() {
    let mut state = STATE.lock().unwrap();
    *state = Session::new();
    state.bump_generation();
    OFFERED.store(false, Ordering::Release);
    CHANGED.notify_all();
}

pub fn drain_outgoing() -> Vec<Vec<u8>> {
    STATE.lock().unwrap().outgoing.drain(..).collect()
}

pub fn requeue_front(messages: Vec<Vec<u8>>) {
    if messages.is_empty() {
        return;
    }
    let mut state = STATE.lock().unwrap();
    for message in messages.into_iter().rev() {
        state.outgoing.push_front(message);
    }
}

pub fn on_payload(data: &[u8]) {
    note_channel_offered();
    let message = match dh::decode(data) {
        Ok(message) => message,
        Err(dh::DecodeError::VersionMismatch(_)) => {
            let mut state = STATE.lock().unwrap();
            state.terminal = true;
            state.clear_level();
            return;
        }
        Err(_) => return,
    };
    let mut state = STATE.lock().unwrap();
    match message {
        Message::CloseReason(reason) => {
            eprintln!("[dhs] server closed the session: {reason}");
            state.terminal = true;
            state.clear_level();
        }
        Message::SessionConfig(config) => {
            DIAG_CONFIGS.fetch_add(1, Ordering::Relaxed);
            // Always logged: once per handshake, and the values decide
            // everything the session does afterwards.
            eprintln!("[dhs] session config: {:?}", config);
            state.config = Some(config);
            CHANGED.notify_all();
        }
        Message::LevelInit {
            dimension,
            level_key,
            ..
        } => {
            if state.dimension.as_deref() == Some(dimension.as_str()) {
                DIAG_LEVELINITS.fetch_add(1, Ordering::Relaxed);
                eprintln!("[dhs] level init for {dimension}");
                state.level_key = Some(level_key);
                CHANGED.notify_all();
            } else {
                eprintln!(
                    "[dhs] level init for {dimension} ignored: client is in {:?}",
                    state.dimension
                );
            }
        }
        Message::Failure { tracker, kind, .. } => {
            let fails = DIAG_FAILURES.fetch_add(1, Ordering::Relaxed);
            if fails < 4 || fails.is_multiple_of(64) {
                eprintln!("[dhs] section request failed, kind {kind} ({}); {}", fails + 1, diag_summary());
            }
            if let Some(pos) = state.pending.remove(&tracker) {
                match kind {
                    dh::FAILURE_OUT_OF_RANGE => {
                        insert_status(&mut state, pos, EntryStatus::OutOfRange, None);
                    }
                    dh::FAILURE_REQUIRES_SPLITTING => {
                        // The server cannot send this section whole; nothing
                        // this client asks changes that, so it is done empty.
                        insert_status(&mut state, pos, EntryStatus::Ready, None);
                    }
                    dh::FAILURE_RATE_LIMITED => {
                        state.retry_at.insert(pos, Instant::now() + Duration::from_secs(1));
                        if matches!(
                            state.sections.get(&pos).map(|e| e.status),
                            Some(EntryStatus::Requested)
                        ) {
                            state.sections.remove(&pos);
                        }
                    }
                    _ => {
                        // Rejected or unknown: 5 s doubling to 60 s, as the
                        // reference client backs off.
                        let delay = state
                            .retry_delay
                            .get(&pos)
                            .copied()
                            .unwrap_or(5_000)
                            .min(60_000);
                        state.retry_delay.insert(pos, (delay * 2).min(60_000));
                        state.retry_at.insert(
                            pos,
                            Instant::now() + Duration::from_millis(delay),
                        );
                        if matches!(
                            state.sections.get(&pos).map(|e| e.status),
                            Some(EntryStatus::Requested)
                        ) {
                            state.sections.remove(&pos);
                        }
                    }
                }
                CHANGED.notify_all();
            }
        }
        Message::FullDataSplit {
            buffer_id,
            data,
            is_first,
        } => {
            if is_first {
                if state.buffers.len() >= MAX_OPEN_BUFFERS
                    && let Some(oldest) = state.buffers.keys().next().copied()
                {
                    state.buffers.remove(&oldest);
                }
                state.buffers.insert(buffer_id, data);
            } else if let Some(buffer) = state.buffers.get_mut(&buffer_id) {
                if buffer.len() + data.len() > MAX_BUFFER_BYTES {
                    state.buffers.remove(&buffer_id);
                } else {
                    buffer.extend_from_slice(&data);
                }
            }
        }
        Message::FullDataSourceResponse {
            tracker,
            has_data,
            buffer_id,
        } => {
            let Some(pos) = state.pending.remove(&tracker) else {
                return;
            };
            state.retry_delay.remove(&pos);
            state.retry_at.remove(&pos);
            DIAG_RESPONSES.fetch_add(1, Ordering::Relaxed);
            if has_data {
                DIAG_DATA.fetch_add(1, Ordering::Relaxed);
                if let Some(dto) = state.buffers.remove(&buffer_id)
                    && dto_matches(&dto, pos)
                {
                    insert_status(
                        &mut state,
                        pos,
                        EntryStatus::Ready,
                        Some(Arc::new(dto)),
                    );
                } else {
                    state.sections.remove(&pos);
                }
            } else {
                DIAG_EMPTY.fetch_add(1, Ordering::Relaxed);
                // With no prior copy this is the server's empty-section answer;
                // with one it is the sync answer "your copy is current".
                let old = state.sections.get(&pos).and_then(|entry| entry.data.clone());
                insert_status(&mut state, pos, EntryStatus::Ready, old);
            }
            CHANGED.notify_all();
        }
        Message::FullDataPartialUpdate {
            level_key,
            buffer_id,
        } => {
            // An update's buffered bytes are a full re-encode of whatever
            // section the server rebuilt; the position readback is therefore
            // self-describing. Non-leaf details are filtered out since tiles
            // only assemble from leaf sections.
            if state.level_key.as_deref() == Some(level_key.as_str())
                && let Some(dto) = state.buffers.remove(&buffer_id)
                && dto.len() >= 8
            {
                let pos = i64::from_be_bytes(dto[..8].try_into().unwrap());
                if dh::section_detail(pos) == dh::SECTION_DETAIL {
                    insert_status(
                        &mut state,
                        pos,
                        EntryStatus::Ready,
                        Some(Arc::new(dto)),
                    );
                    CHANGED.notify_all();
                }
            }
        }
        _ => {}
    }
}

fn dto_matches(dto: &[u8], pos: i64) -> bool {
    dto.len() >= 8 && i64::from_be_bytes(dto[..8].try_into().unwrap()) == pos
}

fn insert_status(
    state: &mut Session,
    pos: i64,
    status: EntryStatus,
    data: Option<Arc<Vec<u8>>>,
) {
    state.touch = state.touch.wrapping_add(1);
    state.sections.insert(
        pos,
        SectionEntry {
            status,
            data,
            touched: state.touch,
        },
    );
    evict_sections(state);
}

fn evict_sections(state: &mut Session) {
    while state.sections.len() > MAX_SECTIONS {
        let victim = state
            .sections
            .iter()
            .filter(|(_, entry)| entry.status != EntryStatus::Requested)
            .min_by_key(|(_, entry)| entry.touched)
            .map(|(pos, _)| *pos);
        let Some(victim) = victim else {
            break;
        };
        state.sections.remove(&victim);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnsureError {
    NotActive,
    OutOfRange,
    Timeout,
}

/// Wait for the raw full-data DTOs of `positions`, requesting those not in
/// the session cache. `None` is the server's empty-section answer.
pub fn ensure_sections(positions: &[i64]) -> Result<Vec<Option<Arc<Vec<u8>>>>, EnsureError> {
    let deadline = Instant::now() + TILE_WAIT;
    let mut wait_slice = RETRY_EMPTY_SESSION;
    loop {
        let mut state = STATE.lock().unwrap();
        if state.terminal
            || state.level_key.is_none()
            || !state
                .config
                .is_some_and(|config| config.generator_plan != dh::PLAN_DISABLED)
        {
            return Err(EnsureError::NotActive);
        }
        if positions.iter().any(|pos| {
            matches!(
                state.sections.get(pos).map(|entry| entry.status),
                Some(EntryStatus::OutOfRange)
            )
        }) {
            return Err(EnsureError::OutOfRange);
        }
        let all_ready = positions.iter().all(|pos| {
            matches!(
                state.sections.get(pos).map(|entry| entry.status),
                Some(EntryStatus::Ready)
            )
        });
        // Every poll touches what the tile already has, not only success:
        // a coarse tile assembles over many seconds, and untouched sections
        // are the eviction victims of every other tile arriving meanwhile.
        state.touch = state.touch.wrapping_add(1);
        let touched = state.touch;
        for pos in positions {
            if let Some(entry) = state.sections.get_mut(pos)
                && entry.status == EntryStatus::Ready
            {
                entry.touched = touched;
            }
        }
        if all_ready {
            let out = positions
                .iter()
                .map(|pos| state.sections.get(pos).unwrap().data.clone())
                .collect();
            return Ok(out);
        }

        let Some(level_key) = state.level_key.clone() else {
            return Err(EnsureError::NotActive);
        };
        let in_flight_limit = state
            .config
            .map(|config| config.generation_request_rate_limit.clamp(1, 32) as usize)
            .unwrap_or(16);
        let now_for_retry = Instant::now();
        for &pos in positions {
            if state.pending.len() >= in_flight_limit {
                break;
            }
            if state.sections.contains_key(&pos) {
                continue;
            }
            if state
                .retry_at
                .get(&pos)
                .is_some_and(|at| *at > now_for_retry)
            {
                continue;
            }
            let tracker = state.next_tracker;
            state.next_tracker = state.next_tracker.wrapping_add(1).max(1);
            let n = DIAG_REQUESTS.fetch_add(1, Ordering::Relaxed);
            if *DEBUG_ENABLED && (n < 4 || n.is_multiple_of(256)) {
                eprintln!("[dhs] requesting section {pos} ({}); {}", n + 1, diag_summary());
            }
            state.pending.insert(tracker, pos);
insert_status(&mut state, pos, EntryStatus::Requested, None);
            state.outgoing.push_back(dh::encode(&Message::FullDataSourceRequest {
                tracker,
                level_key: level_key.clone(),
                section_pos: pos,
                client_timestamp_ms: None,
            }));
        }

        let now = Instant::now();
        if now >= deadline {
            return Err(EnsureError::Timeout);
        }
        let left = deadline.saturating_duration_since(now).min(wait_slice);
        let (guard, timeout) = CHANGED.wait_timeout(state, left).unwrap();
        state = guard;
        drop(state);
        wait_slice = Duration::from_millis(250);
        if timeout.timed_out() && Instant::now() >= deadline {
            return Err(EnsureError::Timeout);
        }
    }
}

// ---- Decoded sections ----

type DecodedCache = Mutex<HashMap<i64, (usize, Arc<crate::fulldata::Section>)>>;
static DECODED: std::sync::LazyLock<DecodedCache> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));
/// Decoded sections kept across tiles; decoding is the expensive part
/// (decompression), while conversion is cheap and per-tile.
const MAX_DECODED: usize = 1024;

/// The decoded form of `dto`, cached by section position while the same DTO
/// is current. The pointer identity of the stored DTO decides: a partial
/// update or a refetch under the same position is decoded again. `None` when
/// the DTO is malformed — the caller treats the section as empty.
pub fn decoded_section(
    pos: i64,
    dto: &Arc<Vec<u8>>,
) -> Option<Arc<crate::fulldata::Section>> {
    let key = Arc::as_ptr(dto) as usize;
    {
        let cache = DECODED.lock().unwrap();
        if let Some((cached, section)) = cache.get(&pos)
            && *cached == key
        {
            return Some(section.clone());
        }
    }
    let section = match crate::fulldata::decode(dto) {
        Ok(section) => {
            DIAG_DECODE_OK.fetch_add(1, Ordering::Relaxed);
            Arc::new(section)
        }
        Err(e) => {
            let n = DIAG_DECODE_ERR.fetch_add(1, Ordering::Relaxed);
            if n < 8 || (*DEBUG_ENABLED && n.is_multiple_of(64)) {
                eprintln!("[dhs] section decode failed: {e}");
            }
            if *DEBUG_ENABLED && n < 6 {
                let _ = std::fs::write(format!("/tmp/dhs-bad-dto-{n}.bin"), dto.as_slice());
            }
            // The DTO is corrupt beyond use (a reassembly race or wire
            // damage): drop it so the section is requested again rather
            // than frozen as a hole in every tile over it.
            let mut state = STATE.lock().unwrap();
            if state
                .sections
                .get(&pos)
                .and_then(|entry| entry.data.as_ref())
                .is_some_and(|cached| Arc::as_ptr(cached) == key as *const Vec<u8>)
            {
                state.sections.remove(&pos);
            }
            drop(state);
            return None;
        }
    };
    let mut cache = DECODED.lock().unwrap();
    if cache.len() >= MAX_DECODED {
        // Sections are re-decoded on demand, so a full clear is the
        // cheapest eviction that cannot keep a stale entry.
        cache.clear();
    }
    cache.insert(pos, (key, section.clone()));
    Some(section)
}

/// Detail-6 section positions whose 64 x 64 block footprints intersect the
/// Horizon tile at block origin `(x,z)` with `stride`-wide cells.
pub fn sections_for_tile(x: i32, z: i32, stride: i32) -> Vec<i64> {
    if stride <= 0 {
        return Vec::new();
    }
    let width = i64::from(stride) * 16;
    let x0 = i64::from(x);
    let z0 = i64::from(z);
    let x1 = x0 + width - 1;
    let z1 = z0 + width - 1;
    let mut out = Vec::new();
    for sx in x0.div_euclid(64)..=x1.div_euclid(64) {
        for sz in z0.div_euclid(64)..=z1.div_euclid(64) {
            out.push(dh::pack_section_pos(
                dh::SECTION_DETAIL,
                sx as i32,
                sz as i32,
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The whole session walk in one test, because the session is global:
    /// handshake, activation, a split section answer reassembled in order,
    /// and the reset a disconnect causes.
    #[test]
    fn a_session_handshakes_reassembles_and_resets() {
        reset_connection();
        assert!(!active());

        note_dimension("minecraft:overworld");
        let outgoing = drain_outgoing();
        assert_eq!(outgoing.len(), 2);
        assert!(matches!(
            dh::decode(&outgoing[0]).unwrap(),
            Message::SessionConfig(_)
        ));
        // Outbound messages are not what `dh::decode` reads, so the
        // level-init request is checked against the framing itself:
        // version, id 3, then the dimension as a length-prefixed string.
        let init = &outgoing[1];
        assert_eq!(init[..4], [0, 17, 0, 3]);
        let mut reader = dh::Reader::new(&init[4..]);
        assert_eq!(reader.string().unwrap(), "minecraft:overworld");

        on_payload(&dh::encode(&Message::SessionConfig(SessionConfig::client(64))));
        // The config alone does not activate: the level key is what scopes requests.
        assert!(!active());
        on_payload(&dh::encode(&Message::LevelInit {
            dimension: "minecraft:overworld".into(),
            server_key: "server".into(),
            level_key: "level".into(),
            server_time_ms: 1,
        }));
        assert!(active());

        let pos = dh::pack_section_pos(dh::SECTION_DETAIL, 0, 0);
        let worker = std::thread::spawn(move || ensure_sections(&[pos]));
        let mut request = None;
        for _ in 0..200 {
            if let Some(first) = drain_outgoing().into_iter().next() {
                request = Some(first);
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        // The outbound request, read field by field past its version and id.
        let request = request.expect("the section request is queued");
        assert_eq!(request[..4], [0, 17, 0, 7]);
        let mut reader = dh::Reader::new(&request[4..]);
        let tracker = reader.i32().unwrap();
        assert_eq!(reader.string().unwrap(), "level");
        assert_eq!(reader.i64().unwrap(), pos);

        // A section DTO is its position's big-endian bytes followed by the
        // format's fields; `ensure_sections` stores it raw, so the rest can
        // be anything here. It arrives in two splits.
        let mut dto = pos.to_be_bytes().to_vec();
        dto.extend_from_slice(&[7u8; 40]);
        let half = dto.len() / 2;
        let second = dto.split_off(half);
        let expected = [dto.clone(), second.clone()].concat();
        on_payload(&dh::encode(&Message::FullDataSplit {
            buffer_id: 7,
            data: dto,
            is_first: true,
        }));
        on_payload(&dh::encode(&Message::FullDataSplit {
            buffer_id: 7,
            data: second,
            is_first: false,
        }));
        on_payload(&dh::encode(&Message::FullDataSourceResponse {
            tracker,
            has_data: true,
            buffer_id: 7,
        }));
        let got = worker.join().unwrap().expect("the section arrives");
        assert_eq!(got.len(), 1);
        assert_eq!(
            got[0].as_deref().map(Vec::as_slice),
            Some(expected.as_slice())
        );

        reset_connection();
        assert!(!active());
        assert!(drain_outgoing().is_empty());
    }

    #[test]
    fn tile_sections_cover_negative_edges() {
        // x in -1..=14 crosses the section boundary at 0; z stays in section 0.
        let positions = sections_for_tile(-1, 0, 1);
        assert_eq!(positions.len(), 2);
        assert!(positions.contains(&dh::pack_section_pos(6, -1, 0)));
        assert!(positions.contains(&dh::pack_section_pos(6, 0, 0)));
        // x in -16..=-1 is wholly inside section -1.
        assert_eq!(sections_for_tile(-16, 0, 1), vec![dh::pack_section_pos(6, -1, 0)]);
    }

    #[test]
    fn an_aligned_level_two_tile_needs_one_section() {
        let positions = sections_for_tile(64, -64, 4);
        assert_eq!(positions, vec![dh::pack_section_pos(6, 1, -1)]);
    }

    #[test]
    fn registered_channels_split_on_nul() {
        assert_eq!(
            registered_channels(b"one\0distant_horizons:msg\0"),
            ["one", "distant_horizons:msg"]
        );
    }
}
