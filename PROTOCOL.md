# The Distant Horizons nightly plugin protocol, as implemented here

This document records what the wire protocol actually is and the evidence for
every non-obvious decision. The implementation target is the **nightly** branch
of the Distant Horizons server plugin
(`gitlab.com/distant-horizons-team/distant-horizons-server-plugin`), wire
protocol version **17** (`src/dh.rs::PROTOCOL_VERSION`). The primary evidence
base is the Voxy client (`/tmp/voxy-dh` research tree): its
`me.cortex.voxy` networking package (`DhCodec`, `DhFullDataDecoder`,
`DhMappingParser`) is the most complete public client implementation of the
nightly protocol and agrees with the plugin's own messages.

## Channel and framing

All messages travel on the plugin-messaging channel `distant_horizons:msg`,
which the client announces on `minecraft:register` (vanilla NUL-separated
channel list). Every message on the channel is framed:

```
u16  protocol version (17), big-endian
u16  message id, big-endian
...  id-specific fields, all big-endian
```

Unlike vanilla's mixed endianness everything here is big-endian — the DH
codebase is Java and uses `DataInputStream`/`DataOutputStream` throughout.
Strings are Java `writeUTF`-style: a big-endian **u16 byte length** then
modified UTF-8 (identical to ordinary UTF-8 for the ASCII identifiers the
client reads).

## Message ids (`src/dh.rs`)

| id | name                    | direction     |
|----|-------------------------|---------------|
| 1  | CloseReason             | server→client |
| 2  | LevelInit               | server→client |
| 3  | RequestLevelInit        | client→server |
| 4  | SessionConfig           | both          |
| 5  | Cancel                  | client→server |
| 6  | Failure                 | server→client |
| 7  | FullDataSourceRequest   | client→server |
| 8  | FullDataSourceResponse  | server→client |
| 9  | FullDataPartialUpdate   | server→client |
| 10 | FullDataSplit           | server→client |

### Handshake

1. Client sends `SessionConfig` with its offer (generation plan
   `PLAN_SURFACE_THEN_CHUNKS` = 0, rate limits, distances in chunks).
2. Client sends `RequestLevelInit` carrying the dimension name.
3. Server answers `SessionConfig` (the authoritative limits) and `LevelInit`
   carrying `{dimension, server_key, level_key, server_time_ms}`.
4. The session is now active; `level_key` scopes every later request.

`Failure` carries `{tracker, kind, message}` with kinds rate-limited(0),
out-of-range(1), rejected(2), requires-splitting(3). Because the plugin
silently drops excessive requests, the client retries unanswered sections
with exponential backoff (`src/session.rs`) — Voxy's retry loop exists for
exactly this reason.

### Requesting data

`FullDataSourceRequest` is `{tracker i32, level_key string, section_pos i64,
has_timestamp bool, [client_timestamp_ms i64]}`. The answer is a
`FullDataSourceResponse` `{tracker, has_data, buffer_id}` followed by one or
more `FullDataSplit` `{buffer_id, data, is_first}` messages whose `data`
payloads concatenate into the section DTO; large sections arrive split across
many plugin messages. `FullDataPartialUpdate` re-uses the same split
reassembly for live updates.

**Section position packing**: `section_pos` is a packed i64 of section x,
section z, and detail level — see `src/dh.rs::section_*`. Full data is always
the leaves, detail level **6**, one section covering 64×64 block columns.
Negative section coordinates round-trip as two's-complement; the unit tests
pin this.

## The full-data format, version 3 (`src/fulldata.rs`)

The reassembled section DTO is:

```
i64  section pos (packed, must be detail 6)
i32  checksum
8 x  blob: i32 length + bytes
u8   format version (must be 3)
u8   compression mode: 0 = none, 3 = xz/LZMA2, 4 = zstd (unsupported)
bool apply_to_parent, apply_to_children, regenerate
i64  last_modified, created
```

- Blob 7 is the mapping table: `i32 count` then that many `writeUTF` strings.
- Blobs 0–4 are column data for, in order, the **interior** (62×62) and the
  **north, south, east, west edge strips**. Corners overlap between edge
  rectangles and are assigned by the `owner` function (north/south own the
  corners) so every one of the 4096 columns is written exactly once.
- Compression applies **per blob**, and mode 3 is a complete xz container
  stream (the plugin writes `XZOutputStream`/`LzmaOutputStream` output, not a
  raw LZMA2 stream), decoded with `xz4rust`'s streaming `XzReader` because the
  implementation is `no_std`-friendly and needs no liblzma. The round-trip
  test compresses with the system `xz` encoder to prove compatibility.

### Column blob layout

Each column blob is a varint stream (unsigned LEB128, max 5 bytes):

```
per column in row-major x/z order: varint point count
per point (all columns concatenated): varint header
per point: varint height   (non-negative, world-relative above min y handling below)
per point: optional zigzag-varint bottom delta, present iff header & 1
per point: nothing — mapping index is (header >> 2), light byte present iff header & 2
```

Non-obvious facts the decoder depends on:

1. **Bottom positions delta-chain along the whole blob.** The expected bottom
   of point *i* is `previous_bottom - height[i]`; the stored zigzag varint is
   added to that expectation when present. Getting the chain wrong corrupts
   every following column — the tests exercise multi-column sections for this
   reason.
2. **The light byte packs both channels**: `(blockLight << 4) | skyLight`,
   and is absent (zero) when `header & 2` is clear, so day-lit surfaces cost
   no light bytes.
3. **Mapping strings** have the form
   `<biome>_DH-BSW_<block>[_STATE_<k:v,...>]`, e.g.
   `minecraft:plains_DH-BSW_minecraft:stone` or
   `minecraft:desert_DH-BSW_minecraft:oak_log_STATE_axis:y`. Parsing is in
   `src/mapping.rs`; the `_DH-BSW_` separator is literal and uppercase, so it
   cannot collide with the lowercase biome/block identifiers.
4. Point heights are relative to the world minimum-y handling of the encoder;
   `bottom` values are stored relative to the same base, and `src/fulldata.rs`
   documents them as "relative to the world's minimum Y".

## Dimensions and lifetime

`LevelInit` names the dimension and level key; sections are valid only for
the dimension they were decoded in. The session resets its decoded-section
cache and re-handshakes when the dimension changes or the player logs out
(`src/session.rs`, `client_player_logging_out` in `src/lib.rs`). Detecting the
dimension change inside Horizon is an integration limitation discussed in the
README's Differences section.
