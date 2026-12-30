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
| B1 | Register `distant_horizons:msg` on `minecraft:register` when joining a server | observed: Voxy registers the channel before any DH traffic | `client_tick_pre` hook + `host.send_packet` | rule:payload_body_is_channel_then_bytes | coded |
| B2 | Handshake: client sends SessionConfig offer then RequestLevelInit; session activates on server LevelInit | observed: Voxy session setup order | `client_packet` hook on custom payloads | rule:a_session_handshakes_reassembles_and_resets | coded |
| B3 | Request leaf sections (detail 6, 64x64 columns) within rate limit, retry silent drops with backoff | observed: plugin drops excessive requests silently; Voxy retries | `src/session.rs` request queue | rule:tile_sections_cover_negative_edges, rule:an_aligned_level_two_tile_needs_one_section | coded |
| B4 | Reassemble split FullData responses (buffer_id, is_first ordering) | observed: DhCodec split/reassembly in Voxy | `src/session.rs` reassembly buffers | rule:a_session_handshakes_reassembles_and_resets | coded |
| B5 | Decode format-3 section DTOs: 8 blobs, per-blob xz/LZMA2 or none, interior + 4 edge strips with corner ownership | observed: DhFullDataDecoder blob order and owner rectangles | `src/fulldata.rs` | rule:xz_round_trip_with_the_system_encoder, rule:blob_owner_partitions_the_square | coded |
| B6 | Decode column blobs: LEB128 varints, per-point headers, zigzag bottom delta chain, packed light byte | observed: DhFullDataDecoder read loop | `src/fulldata.rs` | rule:blob_owner_partitions_the_square | coded |
| B7 | Parse mapping strings `<biome>_DH-BSW_<block>[_STATE_k:v]` into biome + block state | observed: DhMappingParser | `src/mapping.rs` | rule:plain_block, rule:block_with_sorted_properties, rule:malformed_entries_are_none | coded |
| B8 | Expose decoded sections to the LOD system as a LodSource that converts DH columns into horizon `lod::Column` spans | assumed: conversion semantics are ours — DH has no concept of Horizon's span format | `[[native.module]]` in `crates/horizon-client/.../world_update.rs` | compile-checked against the pinned game tree: the support module, mixin helper and transformed `Lod::new` call all type-check in `cargo check -p horizon-client` | adapted |
| B9 | Use the DH source on remote servers that do not offer `horizon:lod`; keep the engine's own source otherwise | docs: horizon lod_net offer semantics | `[[native.mixin]]` MODIFY_ARG on `Lod::new` in `prepare_lod` | row validated by the pinned horizon-mixins tool (`plan`/`apply` accept it and produce the compile-checked transformation) | coded |
| B10 | Reset session on logout and on dimension change, tracked through `ClientHost::camera().dimension` each tick and the level key at LOD preparation | observed: Voxy invalidates per-dimension | `client_player_logging_out` + `client_tick_pre` hooks, `note_dimension` | rule:a_session_handshakes_reassembles_and_resets | coded |
| B11 | Do not interfere with Earshot voice chat | data: disjoint plugin channels (`voicechat:*` vs `distant_horizons:msg`); both sides filter by channel before touching payloads | `client_packet` channel filtering | rule:payload_body_is_channel_then_bytes | coded |
| B12 | Live updates (FullDataPartialUpdate) refresh cached sections | observed: Voxy handles partial updates | `src/session.rs` partial-update path | — | coded |
| B13 | zstd compression mode (4) | observed: exists in the format constants | — | — | dropped |

## Libraries

| Library | What this mod uses from it | Decision and reason |
|---|---|---|
| xz4rust 0.2.3 | xz-stream decompression of LZMA2 blobs | pure-Rust, no_std-friendly, no liblzma dependency; pinned exact version |

## API gaps

| Rows | What is missing | Counterpart in NeoForge or Fabric | Request |
|---|---|---|---|
| B8/B9 | No hook to replace or wrap the LOD source of remote servers | Fabric has no equivalent either; DH itself is a rendering mod | `mod API: LOD source injection point` |

## Compatibility

Only builds that were checked.

| Build | `check` and `fits` | Tests | Played |
|---|---|---|---|
| 32847fd831fbc510add5a2596e3350a8df2d0790 | `cargo horizon-mod check` passes | 15/15 unit tests | never |

## Debt

| What | What goes wrong if nobody returns to it |
|---|---|
| The mixin row is validated by the standalone horizon-mixins tool and the transformation compile-checked in the pinned tree, but not by the launcher's own pipeline | packaging mistakes the launcher makes differently would surface only at first real `horizon-launcher native-build` |
| DH-to-span conversion heuristics (air gaps, surface picks) are invented, not observed | distant terrain may look subtly different from a real DH client |
| No live test against a real DH-nightly server | wire-format drift in nightlies would go unnoticed |
