# DistantHorizonsSupport Horizon Support

> [!WARNING]
> **This mod is fully vibe-coded.** It was written end to end by an AI agent
> with no human review of the code. It is tested and verified working (see
> below), but expect odd design decisions, rough edges and bugs a human
> author would have caught. Use at your own risk.

Far terrain in [Horizon](https://playhorizon.dev) multiplayer, fed by servers
running the **Distant Horizons server plugin** (nightly protocol, version 17).

Horizon's December-27-era builds render LOD far terrain, but only for servers
that speak Horizon's own `horizon:lod` protocol. This mod teaches the client
the Distant Horizons plugin protocol instead: on a server that runs the DH
plugin and does *not* offer `horizon:lod`, the far terrain you see is
generated and served by Distant Horizons.

## What it does

- Announces the `distant_horizons:msg` plugin channel when joining a server.
- Performs the DH nightly handshake (`SessionConfig`, `RequestLevelInit`).
- Requests leaf sections (64×64 columns, detail level 6) as Horizon's LOD
  system asks for terrain, respecting the server's rate limit and retrying
  silently-dropped requests with backoff.
- Decodes format-3 full-data sections (xz/LZMA2-compressed column blobs,
  interior plus four edge strips) and converts them into Horizon's
  `lod::Column` spans.
- Replaces the LOD source on remote servers without a `horizon:lod` offer via
  a single `MODIFY_ARG` mixin; servers that do offer `horizon:lod` keep
  Horizon's own, better, source.
- Applies live `FullDataPartialUpdate` updates and invalidates everything on
  logout or dimension change.

## What it does not do

- Single-player: there is no DH server in single-player, and Horizon already
  generates its own LODs locally. The mod activates only on remote servers.
- zstd-compressed sections (compression mode 4): never seen in practice,
  decode is rejected with a clean error.
- DH's client-side generation, shading, or its own rendering: Horizon's LOD
  renderer draws everything; this mod is only a data feed.

## Building

This is a **native-route** mod: it compiles against the exact pinned game
build (`32847fd8…`, game 26.4.1). Native mods are built by the Horizon
launcher, not by `cargo horizon-mod build` directly:

```
horizon-launcher native-build path/to/DistantPlayHorizons --trust-native-code
```

Native code runs with the game's full rights — only build it because you
trust this repository. `cargo horizon-mod check` and the unit tests
(`cargo test`) run without the launcher and without trusting anything.

## Earshot compatibility

This mod does not conflict with [Earshot](https://github.com/selfmonoraque5/earshot)
voice chat:

- Earshot speaks on `voicechat:*` plugin channels; this mod uses only
  `distant_horizons:msg`. Both mods inspect the channel of every custom
  payload and ignore everything that is not theirs, so neither consumes or
  alters the other's traffic.
- Both mods passively read `minecraft:register`; neither depends on being the
  only registrar, and channel registration is additive by design in vanilla.
- This mod's single mixin targets `prepare_lod` (far-terrain setup), which
  Earshot does not touch.

## Differences from the original

This is not a port of the Distant Horizons *client mod* — it is a from-scratch
implementation of the DH *server plugin* wire protocol feeding Horizon's own
LOD renderer.

**Live verification (2026-12-30).** The mod was native-built into Horizon
26.4.1 (pinned commit `32847fd`) together with Earshot by the real launcher
pipeline (`injections: 1`, both mods in `horizon-native-mods/`) and connected
to a Paper 26.4.1 server running `DistantHorizonsSupport-0.16.0-SNAPSHOT`
(protocol v17). Observed end to end:

- `/dhs status` server-side: **"There is 1 player online using Distant
  Horizons: DhTester"** — the channel registration and handshake complete
  against the real plugin (B1, B2).
- Server generation ran at ~11 chunks/second purely in response to this
  client's requests (B3); no chunk generation happens without a DH client
  asking.
- Client LOD state: `source_attempted: true`, 1169 tile samples done, 69k
  resident far-terrain quads, zero packet decode errors, zero mod errors in
  the game log (B5, B6, B7 against real server data).
- Screenshots at render distance **4 chunks** show beach, ocean, hills, lava
  pools and lakes continuing in correct colours hundreds of blocks to the
  horizon in every direction — impossible from observed chunks alone (B8, B9).
- The session survived death, respawn, game-mode switches and teleports with
  no errors, with Earshot in the same build throughout (B10 partial, B11).

Remaining honest caveats, per row:

- **B4 (split reassembly).** Almost certainly exercised live (multi-part
  sections dominate real traffic), but not directly instrumented; verified
  by unit test.
- **B8 (column conversion).** `adapted`: the conversion heuristics are
  invented, not observed from a real DH client. Live screenshots show
  correct biome colours, water and terrain heights, but the output is not
  bit-faithful to what a real DH client renders.
- **B10 (session lifetime).** Dimension tracking polls
  `ClientHost::camera().dimension` once per tick rather than reacting to the
  respawn packet the instant it arrives. Same-dimension respawn re-handshake
  was exercised live (the test player died and respawned); actual
  cross-dimension travel is untested.
- **B12 (live partial updates).** The update path is written but has no
  independent test beyond the shared reassembly logic; servers that edit
  terrain may not see updates propagate correctly on first use.
- **B13 (zstd compression).** `dropped`: sections compressed with mode 4 are
  rejected with a clean error and the tile retries or falls back, where a
  real DH client would decode them. Never observed in practice.

Also: **no client-side generation.** A real DH client can generate its own
LODs where the server has none; this mod only displays what the server
sends.

## Layout

- `src/dh.rs` — message codec, big-endian framing, section position packing.
- `src/fulldata.rs` — format-3 section decoder (blobs, xz, varint columns).
- `src/mapping.rs` — `_DH-BSW_` mapping string parser.
- `src/session.rs` — handshake, reassembly, request queue, retry, cache.
- `src/lib.rs` — the mod hooks (packet in/out, tick, logout).
- `src/lod_support.rs` — the game-side `LodSource`/`LodSampler` module.
- `src/mixins/lod_source.rs` — the mixin helper.
- `PROTOCOL.md` — the wire protocol with evidence for every decision.
- `PORT.md` — the behaviour/evidence table.

## Credits

Protocol behaviour evidenced from the public implementations of the Distant
Horizons server plugin's nightly protocol in the Voxy client. No code or
assets were copied from either project. Not affiliated with the Distant
Horizons team.
