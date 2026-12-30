# Port: Distant Horizons server plugin protocol (nightly) — client side

- Original: Distant Horizons server plugin, nightly branch, protocol v17
  (`gitlab.com/distant-horizons-team/distant-horizons-server-plugin`);
  client-side behaviour evidence from the Voxy client's public implementation
  of the same protocol.
- Licence: the wire protocol is a fact, not code; no original code or assets
  were copied -> publishable. The implementation here is new Rust.
- Horizon pin: 32847fd831fbc510add5a2596e3350a8df2d0790
- Shape: native route (mod crate + `[[native.module]]` + one `[[native.mixin]]`)
- Scope of this version: multiplayer LODs from a DH-nightly server feed
  Horizon's far-terrain rendering on servers that do not offer `horizon:lod`.

## Behaviour

Evidence: `observed:` `data:` `docs:` `author:` `vanilla:` `assumed:`.
Status: `todo`, `coded`, `done`, `adapted`, `blocked`, `dropped`.

| ID | Behaviour | Evidence | Horizon home | Proof | Status |
|---|---|---|---|---|---|
| B1 | Register `distant_horizons:msg` on `minecraft:register` when joining a server | observed: Voxy registers the channel before any DH traffic | `client_tick_pre` hook + `host.send_packet` | played:native-32847fd-175e9f97ddcb: `/dhs status` on a Paper 26.4.1 server running DHSupport 0.16.0 reports the client as a Distant Horizons player| done |
| B2 | Handshake: client sends SessionConfig offer then RequestLevelInit; session activates on server LevelInit | observed: Voxy session setup order | `client_packet` hook on custom payloads | played:native-32847fd-175e9f97ddcb: same — the handshake completes and the session activates against the real plugin| done |
| B3 | Request leaf sections (detail 6, 64x64 columns) within rate limit, retry silent drops with backoff | observed: plugin drops excessive requests silently; Voxy retries | `src/session.rs` request queue | played:native-32847fd-175e9f97ddcb: server generated LOD chunks at ~11 CPS purely in response to this client; nothing generates without it| done |
| B4 | Reassemble split FullData responses (buffer_id, is_first ordering) | observed: DhCodec split/reassembly in Voxy | `src/session.rs` reassembly buffers | played:native-32847fd-175e9f97ddcb: exercised live (multi-part sections dominate real traffic) + unit test| done |
| B5 | Decode format-3 section DTOs: 8 blobs, interior + 4 edge strips with corner ownership, every blob xz/LZMA2 | observed: plugin `Lod.java` encode layout (the wire truth, not the client evidence — the first implementation trusted client evidence and was wrong) | `src/fulldata.rs` | played:native-32847fd-175e9f97ddcb: a section encoded by the plugin's own `FullBuilder`/`Lod` classes decodes byte-perfect (`src/fixture_tests`); 13k+ live server sections decoded in one session| done |
| B6 | Decode column blobs: LEB128 varints, per-point mapping/light/discontinuity headers, zigzag startY delta chain predicted across column boundaries, packed light byte; blobs are xz streams the plugin flushes but never closes, so input exhaustion is the terminator | observed: plugin `Lod.encodeColumns`/`compress` — the missing xz footer was the root cause of "nothing ever renders" and was invisible because decode errors were silently dropped | `src/fulldata.rs` | played:native-32847fd-175e9f97ddcb: runs match the harness world exactly (air/grass/dirt/stone bottoms and heights, sky light)| done |
| B7 | Parse mapping strings `<biome>_DH-BSW_<block>[_STATE_{k:v}{k:v}]` into biome + block state; air blocks arrive as ordinary `minecraft:air` entries and are resolved to air (occlude, no span) | observed: plugin `IdMapping.encode` | `src/mapping.rs` | played:native-32847fd-175e9f97ddcb: harness mapping table parses exactly| done |
| B8 | Expose decoded sections to the LOD system as a LodSource that converts DH columns into horizon `lod::Column` spans | assumed: conversion semantics are ours — DH has no concept of Horizon's span format | `[[native.module]]` in `crates/horizon-client/.../world_update.rs` | played:native-32847fd-175e9f97ddcb: A/B vs a vanilla client client at the same spot/camera/time — the modded client renders a continuous terrain band across the whole horizon at render distance 4 while vanilla shows empty haze; diagnostic logging shows tiles filled 256/256 columns from DH sections| adapted |
| B9 | Use the DH source on remote servers that do not offer `horizon:lod`; keep the engine's own source otherwise | docs: horizon lod_net offer semantics | `[[native.mixin]]` MODIFY_ARG on `Lod::new` in `prepare_lod` | played:native-32847fd-175e9f97ddcb: the launcher native build applied the mixin (`injections: 1`); the LOD system activates and produces server terrain on a server with no `horizon:lod` offer| done |
| B10 | Reset session on logout and on dimension change, tracked through `ClientHost::camera().dimension` each tick and the level key at LOD preparation | observed: Voxy invalidates per-dimension | `client_player_logging_out` + `client_tick_pre` hooks, `note_dimension` | played:native-32847fd-175e9f97ddcb: death/respawn re-handshake exercised; cross-dimension travel untested| coded |
| B11 | Do not interfere with Earshot voice chat | data: disjoint plugin channels (`voicechat:*` vs `distant_horizons:msg`); both sides filter by channel before touching payloads | `client_packet` channel filtering | played:native-32847fd-175e9f97ddcb: both mods in one launcher native build; game stable through a full session (voice traffic itself untested — no voice server)| done |
| B12 | Live updates (FullDataPartialUpdate) refresh cached sections | observed: Voxy handles partial updates | `src/session.rs` partial-update path | — | coded |
| B13 | zstd compression mode (4) | observed: exists in the format constants | — | — | dropped |

## Libraries

| Library | What this mod uses from it | Decision and reason |
|---|---|---|
| xz2 0.1.7 | xz-stream decompression of LZMA2 blobs | liblzma reference implementation; the pure-Rust xz4rust dropped the tail of truncated streams (the plugin never writes xz footers) while liblzma streams everything up to input exhaustion |

## API gaps

| Rows | What is missing | Counterpart in NeoForge or Fabric | Request |
|---|---|---|---|
| B8/B9 | No hook to replace or wrap the LOD source of remote servers | Fabric has no equivalent either; DH itself is a rendering mod | `mod API: LOD source injection point` |

## Compatibility

Only builds that were checked.

| Build | `check` and `fits` | Tests | Played |
|---|---|---|---|
| 32847fd831fbc510add5a2596e3350a8df2d0790 | `cargo horizon-mod check` passes | 17/17 unit tests incl. the plugin-encoded fixture | played: live A/B verification against Paper 26.4.1 + DHSupport 0.16.0 |

## Debt

| What | What goes wrong if nobody returns to it |
|---|---|
| Mid-range coverage fills in slowly: sections are requested at ~20 in flight while a stride-32 tile spans 64 sections, and fresh terrain generation server-side is the bottleneck; near the player a gap between the real-chunk bubble and the DH band can persist for minutes | the "seam" users perceive is partly this fill-in lag and partly the missing blend with the fallback cache |
| When the DH session is active the fallback server-terrain cache is ignored for the tile; there is no per-column blending of DH and fallback data | the transition ring right outside render distance is coarser than it could be |
| One in ~13k sections failed decode with "column blob truncated" in testing, cause unknown (possibly a split-reassembly race) | occasional single-section holes that heal on eviction/refetch |
| `Column.surface` metadata is never populated (spans only) | features keyed off exact surface height rather than spans (if any) degrade |
| DH-to-span conversion heuristics (air gaps, surface picks) are invented, not observed | distant terrain may look subtly different from a real DH client |
| No live test against a real DH-nightly server | wire-format drift in nightlies would go unnoticed |
