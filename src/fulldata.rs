//! Decoder for Distant Horizons `FullDataSourceV2` data, format version 3.
//!
//! A section is 64 x 64 block columns. Its five column blobs are compressed as
//! a whole when the section says so; the mapping blob uses Java's modified
//! UTF-8, which is ordinary UTF-8 for the ASCII identifiers this client reads.

use crate::dh::{Reader, SECTION_DETAIL, section_detail};
use std::fmt;

pub const FORMAT_VERSION: u8 = 3;
pub const COMPRESSION_NONE: u8 = 0;
pub const COMPRESSION_LZMA2: u8 = 3;
pub const COMPRESSION_ZSTD: u8 = 4;
pub const SIDE: usize = 64;
pub const MAX_DECOMPRESSED: usize = 64 << 20;
const MAX_POINTS: usize = 1 << 21;
const MAX_MAPPINGS: usize = 1 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodeError(pub String);

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}
impl std::error::Error for DecodeError {}

fn error(text: impl Into<String>) -> DecodeError {
    DecodeError(text.into())
}

/// One decoded detail-6 section. Points of column `(x,z)` are
/// `start[x*64+z] .. start[x*64+z]+count[x*64+z]` in the point arrays.
#[derive(Clone, Debug)]
pub struct Section {
    pub pos: i64,
    pub checksum: i32,
    pub compression_mode: u8,
    pub apply_to_parent: bool,
    pub apply_to_children: bool,
    pub regenerate: bool,
    pub last_modified: i64,
    pub created: i64,
    pub mappings: Vec<String>,
    pub start: Box<[i32; SIDE * SIDE]>,
    pub count: Box<[i32; SIDE * SIDE]>,
    pub mapping: Vec<i32>,
    pub height: Vec<i32>,
    /// Relative to the world's minimum Y.
    pub bottom: Vec<i32>,
    /// `(blockLight << 4) | skyLight`.
    pub light: Vec<u8>,
}

impl Section {
    pub fn section_x(&self) -> i32 {
        crate::dh::section_x(self.pos)
    }
    pub fn section_z(&self) -> i32 {
        crate::dh::section_z(self.pos)
    }
}

pub fn decode(dto: &[u8]) -> Result<Section, DecodeError> {
    let mut r = Reader::new(dto);
    let pos = r.i64().map_err(|e| error(e.to_string()))?;
    let checksum = r.i32().map_err(|e| error(e.to_string()))?;
    let mut blobs: [Vec<u8>; 8] = std::array::from_fn(|_| Vec::new());
    for blob in &mut blobs {
        let len = r.i32().map_err(|e| error(e.to_string()))?;
        if len < 0 || len as usize > MAX_DECOMPRESSED {
            return Err(error("bad blob length"));
        }
        *blob = r
            .bytes(len as usize)
            .map_err(|e| error(e.to_string()))?
            .to_vec();
    }
    let version = r.u8().map_err(|e| error(e.to_string()))?;
    let compression_mode = r.u8().map_err(|e| error(e.to_string()))?;
    let apply_to_parent = r.bool().map_err(|e| error(e.to_string()))?;
    let apply_to_children = r.bool().map_err(|e| error(e.to_string()))?;
    let regenerate = r.bool().map_err(|e| error(e.to_string()))?;
    let last_modified = r.i64().map_err(|e| error(e.to_string()))?;
    let created = r.i64().map_err(|e| error(e.to_string()))?;
    if r.remaining() != 0 {
        return Err(error("section has trailing bytes"));
    }
    if version != FORMAT_VERSION {
        return Err(error(format!("unsupported full-data format {version}")));
    }
    if section_detail(pos) != SECTION_DETAIL {
        return Err(error("full-data section is not detail level 6"));
    }
    if compression_mode != COMPRESSION_NONE && compression_mode != COMPRESSION_LZMA2 {
        return Err(error(format!(
            "unsupported compression mode {compression_mode}"
        )));
    }

    let mappings = read_mappings(&decompress(compression_mode, &blobs[7])?)?;
    let mut out = Section {
        pos,
        checksum,
        compression_mode,
        apply_to_parent,
        apply_to_children,
        regenerate,
        last_modified,
        created,
        mappings,
        start: Box::new([0; SIDE * SIDE]),
        count: Box::new([0; SIDE * SIDE]),
        mapping: Vec::new(),
        height: Vec::new(),
        bottom: Vec::new(),
        light: Vec::new(),
    };

    // Interior, north, south, east, west. Edge blobs overlap at corners in
    // their iteration rectangles; `owner` decides which blob owns the corner.
    decode_blob(&decompress(compression_mode, &blobs[0])?, 0, 1, 63, 1, 63, &mut out)?;
    decode_blob(&decompress(compression_mode, &blobs[1])?, 1, 0, 64, 0, 1, &mut out)?;
    decode_blob(&decompress(compression_mode, &blobs[2])?, 2, 0, 64, 63, 64, &mut out)?;
    decode_blob(&decompress(compression_mode, &blobs[3])?, 3, 63, 64, 0, 64, &mut out)?;
    decode_blob(&decompress(compression_mode, &blobs[4])?, 4, 0, 1, 0, 64, &mut out)?;
    Ok(out)
}

pub fn decompress(mode: u8, input: &[u8]) -> Result<Vec<u8>, DecodeError> {
    if mode == COMPRESSION_NONE {
        if input.len() > MAX_DECOMPRESSED {
            return Err(error("blob too large"));
        }
        return Ok(input.to_vec());
    }
    if mode != COMPRESSION_LZMA2 {
        return Err(error(format!("unsupported compression mode {mode}")));
    }
    // The plugin flushes but never closes its XZ output streams, so the wire
    // blobs lack the xz index and footer: input exhaustion is the real end
    // of a blob, and the stream's own end state is never reached. Decoding
    // feeds input until it is gone rather than until the stream finishes.
    let mut stream = xz2::stream::Stream::new_stream_decoder(u64::MAX, 0)
        .map_err(|e| error(format!("xz decoder init failed: {e}")))?;
    let mut out = Vec::with_capacity(input.len().saturating_mul(4).min(MAX_DECOMPRESSED));
    loop {
        let before_in = stream.total_in() as usize;
        let before_out = stream.total_out();
        out.reserve(8192);
        let status = stream
            .process_vec(&input[before_in.min(input.len())..], &mut out, xz2::stream::Action::Run)
            .map_err(|e| error(format!("corrupt xz blob: {e}")))?;
        if out.len() > MAX_DECOMPRESSED {
            return Err(error("decompressed blob too large"));
        }
        if status == xz2::stream::Status::StreamEnd {
            break;
        }
        // The truncation end is no progress, not input exhaustion: liblzma
        // still emits buffered output after the last input byte is gone, so
        // the loop feeds the empty slice until a whole pass yields nothing.
        if stream.total_in() as usize == before_in && stream.total_out() == before_out {
            break;
        }
    }
    Ok(out)
}

fn read_mappings(bytes: &[u8]) -> Result<Vec<String>, DecodeError> {
    let mut r = Reader::new(bytes);
    let count = r.i32().map_err(|e| error(e.to_string()))?;
    if count < 0 || count as usize > MAX_MAPPINGS {
        return Err(error("bad mapping count"));
    }
    let mut out = Vec::with_capacity(count as usize);
    for _ in 0..count {
        // DataInputStream.readUTF: a big-endian u16 byte length, then bytes.
        // DH's block and biome identifiers are ASCII, for which modified and
        // ordinary UTF-8 are the same byte sequences.
        out.push(r.string().map_err(|e| error(e.to_string()))?);
    }
    if r.remaining() != 0 {
        return Err(error("mapping blob has trailing bytes"));
    }
    Ok(out)
}

fn owner(x: usize, z: usize) -> usize {
    if (1..=62).contains(&x) && (1..=62).contains(&z) {
        0
    } else if z == 0 {
        1
    } else if z == 63 {
        2
    } else if x == 63 {
        3
    } else {
        4
    }
}

struct VarReader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> VarReader<'a> {
    fn remaining(&self) -> usize {
        self.bytes.len() - self.pos
    }
    fn u8(&mut self) -> Result<u8, DecodeError> {
        if self.pos >= self.bytes.len() {
            return Err(error("column blob truncated"));
        }
        let out = self.bytes[self.pos];
        self.pos += 1;
        Ok(out)
    }
    /// Unsigned LEB128, low group first, at most a signed 32-bit value.
    fn varint(&mut self) -> Result<i32, DecodeError> {
        let mut result = 0u32;
        for shift in (0..35).step_by(7) {
            let b = self.u8()?;
            if shift == 28 && (b & 0xf0) != 0 {
                return Err(error("varint too long"));
            }
            result |= u32::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Ok(result as i32);
            }
        }
        Err(error("varint too long"))
    }
}

fn decode_blob(
    bytes: &[u8],
    blob_index: usize,
    min_x: usize,
    max_x: usize,
    min_z: usize,
    max_z: usize,
    section: &mut Section,
) -> Result<(), DecodeError> {
    let mut input = VarReader { bytes, pos: 0 };
    let columns = (max_x - min_x) * (max_z - min_z);
    let mut counts = vec![0i32; columns];
    let mut total = 0usize;
    for count in &mut counts {
        *count = input.varint()?;
        if *count < 0 {
            return Err(error("negative column point count"));
        }
        total += *count as usize;
        if total > MAX_POINTS {
            return Err(error("too many points"));
        }
    }
    let n = total;
    let mut headers = Vec::with_capacity(n);
    for _ in 0..n {
        headers.push(input.varint()?);
    }
    let base = section.mapping.len();
    section.mapping.resize(base + n, 0);
    section.height.resize(base + n, 0);
    section.bottom.resize(base + n, 0);
    section.light.resize(base + n, 0);

    for i in 0..n {
        let h = input.varint()?;
        if h < 0 {
            return Err(error("negative point height"));
        }
        section.height[base + i] = h;
    }
    let mut previous = 0i32;
    for (i, &header) in headers.iter().enumerate() {
        let expected = previous - section.height[base + i];
        let mut bottom = expected;
        if header & 1 != 0 {
            let zigzag = input.varint()?;
            bottom = bottom.wrapping_add((zigzag >> 1) ^ -(zigzag & 1));
        }
        section.bottom[base + i] = bottom;
        previous = bottom;
    }
    for (i, &header) in headers.iter().enumerate() {
        let mapping = (header as u32 >> 2) as usize;
        if mapping >= section.mappings.len() {
            return Err(error("mapping index out of range"));
        }
        section.mapping[base + i] = mapping as i32;
        section.light[base + i] = if header & 2 != 0 { input.u8()? } else { 0 };
    }
    if input.remaining() != 0 {
        return Err(error("column blob has trailing bytes"));
    }

    let mut point = base;
    let mut index = 0usize;
    for x in min_x..max_x {
        for z in min_z..max_z {
            if owner(x, z) == blob_index {
                section.start[x * SIDE + z] = point as i32;
                section.count[x * SIDE + z] = counts[index];
            }
            point += counts[index] as usize;
            index += 1;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blob_owner_partitions_the_square() {
        let mut seen = std::collections::HashSet::new();
        for x in 0..64 {
            for z in 0..64 {
                assert!(seen.insert((owner(x, z), x, z)));
            }
        }
        assert_eq!(owner(0, 0), 1);
        assert_eq!(owner(63, 0), 1);
        assert_eq!(owner(0, 63), 2);
        assert_eq!(owner(63, 63), 2);
        assert_eq!(owner(1, 1), 0);
        assert_eq!(owner(63, 1), 3);
        assert_eq!(owner(0, 1), 4);
    }

    #[test]
    fn xz_round_trip_with_the_system_encoder() {
        use std::io::Write;
        let input = b"distant horizons full data";
        let mut child = std::process::Command::new("xz")
            .args(["-z", "-c", "-T0", "-0"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("xz command");
        child.stdin.take().unwrap().write_all(input).unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        assert_eq!(decompress(COMPRESSION_LZMA2, &output.stdout).unwrap(), input);
    }
}
