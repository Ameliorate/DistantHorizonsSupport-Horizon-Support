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
pipeline and connected to a Paper 26.4.1 server running
`DistantHorizonsSupport-0.16.0-SNAPSHOT` (protocol v17). The decisive test
was an A/B comparison: a modded client and a vanilla client on the same
server, teleported to the same never-before-visited jungle, identical
cameras, render distance **4 chunks** (64 blocks), same time of day:

- The vanilla client shows the jungle canopy ending in empty haze.
- The modded client shows a continuous band of distant terrain — mountains,
  water, badlands colouring — stretching across the entire horizon.

That distant band can only come from the Distant Horizons stream: the
server offers no `horizon:lod`, and the fallback terrain cache can only
echo chunks the client has personally observed. Supporting evidence:

- `/dhs status` server-side: "1 player online using Distant Horizons:
  DhTester" (handshake completes against the real plugin).
- Server chunk generation ran at up to ~90 chunks/second purely because
  this client requested sections.
- Diagnostic counters over one session: ~19k section requests, ~19k
  responses all carrying data, ~1.7k sections decoded (5 decode failures,
  cause unknown — sections self-heal on refetch); tile logs show
  `256/256 columns filled` for tiles at every stride.
- `src/fixture_tests` decodes a section encoded by the plugin's own
  `FullBuilder`/`Lod` classes byte-perfectly — the wire format is verified
  against ground truth, not against another client's guesses.

Two honest caveats about the road here: an earlier version of this file
claimed visual proof that did not exist (dark screenshots were misread —
the "distant terrain" was kelp). The real bugs turned out to be three, all
fixed now: the plugin never closes its xz streams so blobs end without a
footer — every blob silently failed decompression before; air blocks arrive
as ordinary `minecraft:air` mapping entries and were emitted as spans; and
the section cache (256 entries for tiles spanning 64 sections each)
thrashed so badly that no tile near the player ever assembled.

Remaining honest caveats, per row:

- **The seam.** Near the player a gap can persist for minutes between the
  real-chunk bubble and the DH band: wide tiles span 64 sections each and
  fresh generation server-side is the bottleneck. When the DH session is
  active the fallback server-terrain cache is not blended in per-column,
  so the transition ring outside render distance is coarser than ideal.
- **B8 (column conversion).** `adapted`: conversion heuristics are
  invented, not observed from a real DH client.
- **B10 (session lifetime).** Same-dimension respawn re-handshake was
  exercised live; cross-dimension travel is untested.
- **B12 (live partial updates).** Written but not independently verified;
  terrain edits server-side may not propagate on first use.
- **B13 (zstd compression).** `dropped`: rejected with a clean error;
  never observed in practice.
- Offscreen/headless clients mesh far terrain only while frames are being
  produced (e.g. while screenshots are taken); visible clients are
  unaffected. This is a Horizon engine behaviour, not the mod's.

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
