# Distant Play Horizons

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
LOD renderer. Because no end-to-end session with a real DH-nightly server has
been run, every behaviour row in `PORT.md` is honestly `coded` (written and
unit-tested) or `adapted`, never `done` by play. Per row:

- **B1 (channel registration), B2 (handshake), B3 (section requests and
  retries), B4 (split reassembly), B5 (section decoding), B6 (column blob
  decoding), B7 (mapping strings).** Each is unit-tested against the
  documented wire facts, but none has been observed against a live server.
  Wire-format drift in the plugin's nightlies would go unnoticed until the
  first real connection.
- **B8 (column conversion).** `adapted`: DH column data (block states,
  heights, light) is converted into Horizon's span format by invented
  heuristics — air gaps, surface choice and water handling do not replicate
  what a real DH client renders. Far terrain should look right; it is not
  bit-faithful.
- **B9 (LOD source override).** The mixin row is validated against the
  `horizon-mixins` tool (the plan applies and its output shape matches what
  was compile-checked in the pinned game tree), but the launcher's own
  native-build pipeline has not run it end to end.
- **B10 (session lifetime).** Dimension tracking polls
  `ClientHost::camera().dimension` once per tick rather than reacting to the
  respawn packet the instant it arrives, so a same-tick read could still see
  the previous dimension's sections for one tick.
- **B11 (Earshot coexistence).** Verified by design and channel filtering,
  not by playing both mods together.
- **B12 (live partial updates).** The update path is written but has no
  independent test beyond the shared reassembly logic; servers that edit
  terrain may not see updates propagate correctly on first use.
- **B13 (zstd compression).** `dropped`: sections compressed with mode 4 are
  rejected with a clean error and the tile retries or falls back, where a
  real DH client would decode them. Never observed in practice.

Also: **no client-side generation.** A real DH client can generate its own
LODs where the server has none; this mod only displays what the server
sends. And the `.hmod` in `target/` is packed but unsigned and was not
produced by the launcher's native pipeline — see Building.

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
