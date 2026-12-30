//! DistantHorizonsSupport Horizon Support: a native Horizon mod that plays the Distant Horizons
//! server plugin's protocol (`distant_horizons:msg`, version 17) and feeds the
//! sections it serves into Horizon's far terrain, so a server running the
//! plugin shows distant terrain without running Horizon itself.
//!
//! The crate is the network and protocol half, in plain testable Rust:
//! `dh` frames the messages, `fulldata` decodes sections, `session` runs the
//! client session and section cache, and `mapping` parses mapping strings.
//! The game half — converting sections into `lod::Column`s and feeding them to
//! Horizon's far terrain — is the native support module in `src/lod_support.rs`,
//! which the launcher compiles into the game; `src/mixins/` holds the mixins.

pub mod dh;
pub mod fulldata;
pub mod mapping;
pub mod session;

#[cfg(test)]
mod fixture_tests;

use mod_api::{
    self, ClientHost, ClientPacketEvent, ClientPlayerLoggingOutEvent, ClientTickPreEvent, Hooks,
    Identifier, ServerboundPlayPacket,
};
use std::sync::atomic::{AtomicU64, Ordering};

/// Vanilla's plugin channel registration list channel.
const REGISTER: &str = "minecraft:register";
const CUSTOM_PAYLOAD: &str = "minecraft:custom_payload";

/// The session generation the channel registration was sent for.
static REGISTERED: AtomicU64 = AtomicU64::new(0);

/// A vanilla custom payload body: the channel as a varint-length string,
/// then the bytes.
pub fn payload_body(channel: &str, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(channel.len() + 5 + data.len());
    write_varint(&mut out, channel.len() as i32);
    out.extend_from_slice(channel.as_bytes());
    out.extend_from_slice(data);
    out
}

fn write_varint(out: &mut Vec<u8>, mut value: i32) {
    loop {
        let mut byte = (value & 0x7f) as u8;
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if value == 0 {
            break;
        }
    }
}

fn packet(channel: &str, data: &[u8]) -> ServerboundPlayPacket {
    ServerboundPlayPacket::new(
        Identifier::parse_namespaced(CUSTOM_PAYLOAD).expect("minecraft:custom_payload is a valid identifier"),
        payload_body(channel, data),
    )
}

/// Sends what the session has queued, registering the channel first when the
/// connection (or level session) is new. Registration is what lets a Bukkit
/// server send plugin messages to this client at all.
fn flush(host: &mut dyn ClientHost) {
    let generation = session::session_generation();
    let outgoing = session::drain_outgoing();
    if outgoing.is_empty() {
        return;
    }
    let mut failed = Vec::new();
    if REGISTERED.load(Ordering::Acquire) != generation {
        // NUL-separated channel list, as Bukkit's StandardMessenger reads it.
        if host
            .send_packet(packet(REGISTER, dh::CHANNEL.as_bytes()))
            .is_ok()
        {
            REGISTERED.store(generation, Ordering::Release);
        } else {
            session::requeue_front(outgoing);
            return;
        }
    }
    for message in outgoing {
        if host.send_packet(packet(dh::CHANNEL, &message)).is_err() {
            failed.push(message);
        }
    }
    // Everything after a failure is retried in order next tick: the
    // connection is being reconfigured or is gone, and later sends fail too.
    if !failed.is_empty() {
        session::requeue_front(failed);
    }
}

#[derive(Default)]
struct Mod;

#[mod_api::horizon_mod]
impl Hooks for Mod {
    /// A play packet from the server: `distant_horizons:msg` custom payloads
    /// feed the session. The channel is unregistered with the engine, so —
    /// like voice chat's channels — the packets reach this hook untouched.
    fn client_packet(&self, _host: &mut dyn ClientHost, event: &mut ClientPacketEvent<'_>) {
        let Some(payload) = &event.packet.custom_payload else {
            return;
        };
        if payload.channel == dh::CHANNEL {
            session::on_payload(&payload.data);
        }
    }

    /// The session's outgoing messages go out once a tick, on the game thread
    /// the host belongs to; the sampler threads only queue them. The camera's
    /// dimension drives the session's dimension tracking: it changes with
    /// logins, respawns and portal travel alike, which no packet hook needs
    /// to be parsed for.
    fn client_tick_pre(&self, host: &mut dyn ClientHost, _event: &mut ClientTickPreEvent) {
        if let Some(camera) = host.camera() {
            session::note_dimension(&camera.dimension);
        }
        flush(host);
    }

    /// Leaving the server ends the session: sections of one server are never
    /// served on another, and the next connection registers anew.
    fn client_player_logging_out(
        &self,
        _host: &mut dyn ClientHost,
        _event: &mut ClientPlayerLoggingOutEvent,
    ) {
        session::reset_connection();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_body_is_channel_then_bytes() {
        let body = payload_body("distant_horizons:msg", &[1, 2, 3]);
        // 20 characters, varint 20, then the channel, then the data.
        assert_eq!(body[0], 20);
        assert_eq!(&body[1..21], b"distant_horizons:msg");
        assert_eq!(&body[21..], &[1, 2, 3]);
    }

    #[test]
    fn varint_multi_byte() {
        let mut out = Vec::new();
        write_varint(&mut out, 300);
        assert_eq!(out, [0xac, 0x02]);
    }
}
