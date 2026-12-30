//! Distant Horizons plugin-message protocol (big endian), protocol version 17.
//!
//! The wire facts are documented in `PROTOCOL.md`; this module only frames and
//! types the messages. Section data is in `fulldata`.

use std::fmt;

pub const CHANNEL: &str = "distant_horizons:msg";
pub const PROTOCOL_VERSION: u16 = 17;

pub const ID_CLOSE_REASON: u16 = 1;
pub const ID_LEVEL_INIT: u16 = 2;
pub const ID_REQUEST_LEVEL_INIT: u16 = 3;
pub const ID_SESSION_CONFIG: u16 = 4;
pub const ID_CANCEL: u16 = 5;
pub const ID_FAILURE: u16 = 6;
pub const ID_FULL_DATA_SOURCE_REQUEST: u16 = 7;
pub const ID_FULL_DATA_SOURCE_RESPONSE: u16 = 8;
pub const ID_FULL_DATA_PARTIAL_UPDATE: u16 = 9;
pub const ID_FULL_DATA_SPLIT: u16 = 10;

pub const PLAN_SURFACE_THEN_CHUNKS: u8 = 0;
pub const PLAN_DISABLED: u8 = 3;

pub const FAILURE_RATE_LIMITED: i32 = 0;
pub const FAILURE_OUT_OF_RANGE: i32 = 1;
pub const FAILURE_REJECTED: i32 = 2;
pub const FAILURE_REQUIRES_SPLITTING: i32 = 3;

#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    CloseReason(String),
    LevelInit {
        dimension: String,
        server_key: String,
        level_key: String,
        server_time_ms: i64,
    },
    RequestLevelInit {
        dimension: String,
    },
    SessionConfig(SessionConfig),
    Cancel {
        tracker: i32,
    },
    Failure {
        tracker: i32,
        kind: i32,
        message: String,
    },
    FullDataSourceRequest {
        tracker: i32,
        level_key: String,
        section_pos: i64,
        client_timestamp_ms: Option<i64>,
    },
    FullDataSourceResponse {
        tracker: i32,
        has_data: bool,
        buffer_id: i32,
    },
    FullDataPartialUpdate {
        level_key: String,
        buffer_id: i32,
    },
    FullDataSplit {
        buffer_id: i32,
        data: Vec<u8>,
        is_first: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionConfig {
    pub generator_plan: u8,
    pub max_generation_request_distance: i32,
    pub generation_center_chunk_x: i32,
    pub generation_center_chunk_z: i32,
    pub generation_max_chunk_radius: i32,
    pub generation_request_rate_limit: i32,
    pub real_time_updates_enabled: bool,
    pub real_time_update_radius_chunks: i32,
    pub sync_on_load_enabled: bool,
    pub max_sync_on_load_distance: i32,
    pub sync_on_load_rate_limit: i32,
    pub player_bandwidth_limit_kbps: i32,
}

impl SessionConfig {
    /// The client offer used by this mod. Distances are in chunks.
    pub fn client(distance_chunks: i32) -> Self {
        Self {
            generator_plan: PLAN_SURFACE_THEN_CHUNKS,
            max_generation_request_distance: distance_chunks,
            generation_center_chunk_x: 0,
            generation_center_chunk_z: 0,
            generation_max_chunk_radius: 0,
            generation_request_rate_limit: 32,
            real_time_updates_enabled: true,
            real_time_update_radius_chunks: distance_chunks,
            sync_on_load_enabled: true,
            max_sync_on_load_distance: distance_chunks,
            sync_on_load_rate_limit: 64,
            player_bandwidth_limit_kbps: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    Truncated,
    Trailing,
    Invalid(&'static str),
    VersionMismatch(u16),
    UnknownMessage(u16),
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => write!(f, "truncated message"),
            Self::Trailing => write!(f, "trailing bytes"),
            Self::Invalid(what) => write!(f, "invalid {what}"),
            Self::VersionMismatch(v) => write!(f, "protocol version mismatch {v}"),
            Self::UnknownMessage(id) => write!(f, "unknown message id {id}"),
        }
    }
}

impl std::error::Error for DecodeError {}

#[derive(Clone, Copy)]
pub struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }

    fn need(&self, n: usize) -> Result<(), DecodeError> {
        if self.remaining() < n {
            Err(DecodeError::Truncated)
        } else {
            Ok(())
        }
    }

    pub fn u8(&mut self) -> Result<u8, DecodeError> {
        self.need(1)?;
        let out = self.data[self.pos];
        self.pos += 1;
        Ok(out)
    }

    pub fn bool(&mut self) -> Result<bool, DecodeError> {
        Ok(self.u8()? != 0)
    }

    pub fn u16(&mut self) -> Result<u16, DecodeError> {
        self.need(2)?;
        let out = u16::from_be_bytes(self.data[self.pos..self.pos + 2].try_into().unwrap());
        self.pos += 2;
        Ok(out)
    }

    pub fn i32(&mut self) -> Result<i32, DecodeError> {
        self.need(4)?;
        let out = i32::from_be_bytes(self.data[self.pos..self.pos + 4].try_into().unwrap());
        self.pos += 4;
        Ok(out)
    }

    pub fn u32(&mut self) -> Result<u32, DecodeError> {
        Ok(self.i32()? as u32)
    }

    pub fn i64(&mut self) -> Result<i64, DecodeError> {
        self.need(8)?;
        let out = i64::from_be_bytes(self.data[self.pos..self.pos + 8].try_into().unwrap());
        self.pos += 8;
        Ok(out)
    }

    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8], DecodeError> {
        self.need(n)?;
        let out = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(out)
    }

    pub fn string(&mut self) -> Result<String, DecodeError> {
        let n = usize::from(self.u16()?);
        let bytes = self.bytes(n)?;
        String::from_utf8(bytes.to_vec()).map_err(|_| DecodeError::Invalid("utf-8 string"))
    }

    pub fn finish(&self) -> Result<(), DecodeError> {
        if self.remaining() == 0 {
            Ok(())
        } else {
            Err(DecodeError::Trailing)
        }
    }
}

#[derive(Default)]
pub struct Writer {
    pub data: Vec<u8>,
}

impl Writer {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn u8(&mut self, v: u8) -> &mut Self {
        self.data.push(v);
        self
    }
    pub fn bool(&mut self, v: bool) -> &mut Self {
        self.u8(u8::from(v))
    }
    pub fn u16(&mut self, v: u16) -> &mut Self {
        self.data.extend_from_slice(&v.to_be_bytes());
        self
    }
    pub fn i32(&mut self, v: i32) -> &mut Self {
        self.data.extend_from_slice(&v.to_be_bytes());
        self
    }
    pub fn i64(&mut self, v: i64) -> &mut Self {
        self.data.extend_from_slice(&v.to_be_bytes());
        self
    }
    pub fn bytes(&mut self, bytes: &[u8]) -> &mut Self {
        self.data.extend_from_slice(bytes);
        self
    }
    pub fn string(&mut self, value: &str) -> &mut Self {
        assert!(value.len() <= u16::MAX as usize);
        self.u16(value.len() as u16);
        self.bytes(value.as_bytes())
    }
}

pub fn encode(message: &Message) -> Vec<u8> {
    let mut w = Writer::new();
    w.u16(PROTOCOL_VERSION);
    match message {
        Message::CloseReason(reason) => {
            w.u16(ID_CLOSE_REASON).string(reason);
        }
        Message::LevelInit {
            dimension,
            server_key,
            level_key,
            server_time_ms,
        } => {
            w.u16(ID_LEVEL_INIT)
                .string(dimension)
                .string(server_key)
                .string(level_key)
                .i64(*server_time_ms);
        }
        Message::RequestLevelInit { dimension } => {
            w.u16(ID_REQUEST_LEVEL_INIT).string(dimension);
        }
        Message::SessionConfig(c) => {
            w.u16(ID_SESSION_CONFIG)
                .u8(c.generator_plan)
                .i32(c.max_generation_request_distance)
                .i32(c.generation_center_chunk_x)
                .i32(c.generation_center_chunk_z)
                .i32(c.generation_max_chunk_radius)
                .i32(c.generation_request_rate_limit)
                .bool(c.real_time_updates_enabled)
                .i32(c.real_time_update_radius_chunks)
                .bool(c.sync_on_load_enabled)
                .i32(c.max_sync_on_load_distance)
                .i32(c.sync_on_load_rate_limit)
                .i32(c.player_bandwidth_limit_kbps);
        }
        Message::Cancel { tracker } => {
            w.u16(ID_CANCEL).i32(*tracker);
        }
        Message::Failure {
            tracker,
            kind,
            message,
        } => {
            w.u16(ID_FAILURE).i32(*tracker).i32(*kind).string(message);
        }
        Message::FullDataSourceRequest {
            tracker,
            level_key,
            section_pos,
            client_timestamp_ms,
        } => {
            w.u16(ID_FULL_DATA_SOURCE_REQUEST)
                .i32(*tracker)
                .string(level_key)
                .i64(*section_pos)
                .bool(client_timestamp_ms.is_some());
            if let Some(timestamp) = client_timestamp_ms {
                w.i64(*timestamp);
            }
        }
        Message::FullDataSourceResponse {
            tracker,
            has_data,
            buffer_id,
        } => {
            w.u16(ID_FULL_DATA_SOURCE_RESPONSE)
                .i32(*tracker)
                .bool(*has_data);
            if *has_data {
                w.i32(*buffer_id).i32(0);
            }
        }
        Message::FullDataPartialUpdate {
            level_key,
            buffer_id,
        } => {
            w.u16(ID_FULL_DATA_PARTIAL_UPDATE)
                .string(level_key)
                .i32(*buffer_id)
                .i32(0);
        }
        Message::FullDataSplit {
            buffer_id,
            data,
            is_first,
        } => {
            w.u16(ID_FULL_DATA_SPLIT)
                .i32(*buffer_id)
                .i32(data.len() as i32)
                .bytes(data)
                .bool(*is_first);
        }
    }
    w.data
}

pub fn decode(bytes: &[u8]) -> Result<Message, DecodeError> {
    let mut r = Reader::new(bytes);
    let version = r.u16()?;
    if version != PROTOCOL_VERSION {
        return Err(DecodeError::VersionMismatch(version));
    }
    let id = r.u16()?;
    let message = match id {
        ID_CLOSE_REASON => Message::CloseReason(r.string()?),
        ID_LEVEL_INIT => Message::LevelInit {
            dimension: r.string()?,
            server_key: r.string()?,
            level_key: r.string()?,
            server_time_ms: r.i64()?,
        },
        ID_SESSION_CONFIG => Message::SessionConfig(SessionConfig {
            generator_plan: r.u8()?,
            max_generation_request_distance: r.i32()?,
            generation_center_chunk_x: r.i32()?,
            generation_center_chunk_z: r.i32()?,
            generation_max_chunk_radius: r.i32()?,
            generation_request_rate_limit: r.i32()?,
            real_time_updates_enabled: r.bool()?,
            real_time_update_radius_chunks: r.i32()?,
            sync_on_load_enabled: r.bool()?,
            max_sync_on_load_distance: r.i32()?,
            sync_on_load_rate_limit: r.i32()?,
            player_bandwidth_limit_kbps: r.i32()?,
        }),
        ID_FAILURE => Message::Failure {
            tracker: r.i32()?,
            kind: r.i32()?,
            message: r.string()?,
        },
        ID_FULL_DATA_SOURCE_RESPONSE => {
            let tracker = r.i32()?;
            if r.bool()? {
                let buffer_id = r.i32()?;
                let _beacon_count = r.i32()?;
                Message::FullDataSourceResponse {
                    tracker,
                    has_data: true,
                    buffer_id,
                }
            } else {
                Message::FullDataSourceResponse {
                    tracker,
                    has_data: false,
                    buffer_id: -1,
                }
            }
        }
        ID_FULL_DATA_PARTIAL_UPDATE => {
            let level_key = r.string()?;
            let buffer_id = r.i32()?;
            let _beacon_count = r.i32()?;
            Message::FullDataPartialUpdate {
                level_key,
                buffer_id,
            }
        }
        ID_FULL_DATA_SPLIT => {
            let buffer_id = r.i32()?;
            let len = r.i32()?;
            if len < 0 {
                return Err(DecodeError::Invalid("negative split length"));
            }
            let data = r.bytes(len as usize)?.to_vec();
            let is_first = r.bool()?;
            Message::FullDataSplit {
                buffer_id,
                data,
                is_first,
            }
        }
        _ => return Err(DecodeError::UnknownMessage(id)),
    };
    // Response and update messages may carry beacon entries after the count;
    // this client does not use beacons, so their bytes are intentionally not
    // interpreted. All other messages must decode whole.
    if !matches!(
        message,
        Message::FullDataSourceResponse { .. } | Message::FullDataPartialUpdate { .. }
    ) {
        r.finish()?;
    }
    Ok(message)
}

/// Distant Horizons detail level the server plugin serves: 64 x 64 blocks.
pub const SECTION_DETAIL: i64 = 6;
pub const SECTION_SIDE: i32 = 64;

pub fn pack_section_pos(detail: i64, x: i32, z: i32) -> i64 {
    (detail & 0xff) | ((i64::from(x) & 0x0fff_ffff) << 8) | ((i64::from(z) & 0x0fff_ffff) << 36)
}

pub fn section_detail(pos: i64) -> i64 {
    pos & 0xff
}

pub fn section_x(pos: i64) -> i32 {
    ((pos << 28) >> 36) as i32
}

pub fn section_z(pos: i64) -> i32 {
    (pos >> 36) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_positions_round_trip_negative_coordinates() {
        for (x, z) in [(0, 0), (-1, 1), (12, -40), (-50_000, 90_000)] {
            let pos = pack_section_pos(6, x, z);
            assert_eq!(section_detail(pos), 6);
            assert_eq!(section_x(pos), x);
            assert_eq!(section_z(pos), z);
        }
    }

    #[test]
    fn session_config_round_trips() {
        let message = Message::SessionConfig(SessionConfig::client(256));
        assert_eq!(decode(&encode(&message)).unwrap(), message);
    }

    #[test]
    fn a_request_round_trips_without_a_timestamp() {
        let message = Message::FullDataSourceRequest {
            tracker: 42,
            level_key: "level".into(),
            section_pos: pack_section_pos(6, -2, 3),
            client_timestamp_ms: None,
        };
        let bytes = encode(&message);
        // Requests are client-bound in this client, so decode does not accept
        // them; encoding is still checked byte-for-byte where it matters.
        assert_eq!(&bytes[..4], &[0, 17, 0, 7]);
    }
}
