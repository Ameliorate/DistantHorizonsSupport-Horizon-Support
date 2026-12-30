// The DistantHorizonsSupport Horizon Support far-terrain source, compiled into the game's
// `world_update` module as a support module (`dhs`). Everything that names
// the game's own types — `lod::Column`, `BlockStateId`, the registry — lives
// here; the protocol, session and decoders live in the mod's own crate,
// which this module calls. Written with full paths throughout: a support
// module shares its destination file's scope, and explicit paths cannot
// collide with it.

/// The furthest cell stride, in blocks, whose footprint is reduced exactly
/// (every block column of the footprint). Wider cells are point-sampled at
/// their centre, as the generator's own sampler approximates wide cells.
const EXACT_REDUCTION_MAX_STRIDE: i32 = 8;
/// Sampler threads holding one tile request each; like `horizon:lod`'s
/// remote source, a thread here waits for the network, not the CPU.
const MAX_SAMPLERS: usize = 8;

/// A mapping blob entry resolved against this client's registries.
#[derive(Clone, Copy)]
pub struct ResolvedMapping {
    pub state: horizon_world::registry::BlockStateId,
    pub biome: u16,
    pub air: bool,
}

/// Far terrain sampled through the Distant Horizons protocol, overlaid on
/// the source `prepare_lod` would have used without it (the local cache of
/// the server's terrain). While the session is not active — a server without
/// the plugin, or the handshake still in flight — every read falls back to
/// it, so installing the mod never makes a non-DH server's far terrain
/// worse.
pub struct DphSource {
    fallback: std::sync::Arc<dyn crate::streaming::LodSource>,
    registry: &'static horizon_world::registry::BlockRegistry,
    biomes: std::sync::Arc<std::collections::HashMap<String, u16>>,
    plains: u16,
    min_y: i32,
    height: i32,
    samplers: std::sync::atomic::AtomicUsize,
    /// Resolved mapping tables by section position, with the DTO whose
    /// mappings they resolved (a replacement decodes again).
    resolved: std::sync::Mutex<
        std::collections::HashMap<i64, (usize, std::sync::Arc<Vec<ResolvedMapping>>)>,
    >,
}

impl DphSource {
    pub fn new(
        fallback: std::sync::Arc<dyn crate::streaming::LodSource>,
        registry: &'static horizon_world::registry::BlockRegistry,
        biomes: std::collections::HashMap<String, u16>,
        min_y: i32,
        height: i32,
    ) -> std::sync::Arc<Self> {
        let plains = biomes.get("minecraft:plains").copied().unwrap_or(0);
        std::sync::Arc::new(Self {
            fallback,
            registry,
            biomes: std::sync::Arc::new(biomes),
            plains,
            min_y,
            height,
            samplers: std::sync::atomic::AtomicUsize::new(0),
            resolved: std::sync::Mutex::new(std::collections::HashMap::new()),
        })
    }

    /// The section's mapping entries resolved to this client's state and
    /// biome ids, cached by the DTO's identity. Unparsable or unknown
    /// entries are air, as the reference parser treats them.
    fn resolved_mappings(
        &self,
        pos: i64,
        dto: &std::sync::Arc<Vec<u8>>,
        section: &distant_horizons_support_horizon_support::fulldata::Section,
    ) -> std::sync::Arc<Vec<ResolvedMapping>> {
        let key = std::sync::Arc::as_ptr(dto) as usize;
        {
            let cache = self.resolved.lock().unwrap();
            if let Some((cached, table)) = cache.get(&pos)
                && *cached == key
            {
                return table.clone();
            }
        }
        let table: Vec<ResolvedMapping> = section
            .mappings
            .iter()
            .map(|entry| self.resolve(entry))
            .collect();
        let table = std::sync::Arc::new(table);
        let mut cache = self.resolved.lock().unwrap();
        if cache.len() >= 48 {
            cache.clear();
        }
        cache.insert(pos, (key, table.clone()));
        table
    }

    fn resolve(&self, entry: &str) -> ResolvedMapping {
        let air = ResolvedMapping {
            state: horizon_world::registry::BlockStateId(0),
            biome: self.plains,
            air: true,
        };
        let Some(parsed) = distant_horizons_support_horizon_support::mapping::parse(entry) else {
            return air;
        };
        let biome = self
            .biomes
            .get(&parsed.biome)
            .copied()
            .unwrap_or(self.plains);
        let Some(block) = parsed.block else {
            return ResolvedMapping { biome, ..air };
        };
        // Air blocks are ordinary mapping entries on the wire (`minecraft:air`
        // rather than the `_DH-BSW_AIR` form), so resolution, not parsing,
        // recognizes them: they occlude but emit no span.
        if matches!(block.as_str(), "minecraft:air" | "minecraft:void_air" | "minecraft:cave_air") {
            return ResolvedMapping { biome, ..air };
        }
        let properties: Vec<(&str, &str)> = parsed
            .properties
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        match self.registry.tolerant_state_id(&block, &properties) {
            Some(state) => ResolvedMapping {
                state,
                biome,
                air: false,
            },
            // An unknown block reads as air, as the reference parser's
            // missing-entry fallback does.
            None => ResolvedMapping { biome, ..air },
        }
    }

    /// One tile's columns converted from the session's sections; an empty
    /// vector when they could not be had and the tile should be retried, as
    /// `horizon:lod`'s remote source reports a refused tile.
    fn tile(
        &self,
        fallback: &mut dyn crate::streaming::LodSampler,
        x: i32,
        z: i32,
        stride: i32,
        side: usize,
    ) -> Vec<crate::lod::Column> {
        use distant_horizons_support_horizon_support::session::{self, EnsureError};
        let positions = session::sections_for_tile(x, z, stride);
        let dtos = match session::ensure_sections(&positions) {
            Ok(dtos) => dtos,
            // Past the server's distance there is no terrain, now or later:
            // empty columns, so the tile settles instead of retrying.
            Err(EnsureError::OutOfRange) => return vec![crate::lod::Column::default(); side * side],
            Err(EnsureError::NotActive) => {
                // The session dropped mid-wait (a respawn, a disconnect):
                // what the fallback knows stands in until it is back.
                return fallback.grid(x, z, stride, side);
            }
            Err(EnsureError::Timeout) => {
                static TIMEOUTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
                let n = TIMEOUTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if *distant_horizons_support_horizon_support::session::DEBUG_ENABLED && (n < 4 || n % 32 == 0) {
                    eprintln!("[dhs] tile ({x},{z}) timed out waiting for sections; {}", distant_horizons_support_horizon_support::session::diag_summary());
                }
                return Vec::new();
            }
        };

        // Decode every section once, then convert the tile's columns. The
        // decode is the expensive part; it is cached across tiles.
        let mut sections: std::collections::HashMap<i64, SectionParts> =
            std::collections::HashMap::new();
        for (index, &pos) in positions.iter().enumerate() {
            let Some(dto) = &dtos[index] else {
                // The server's own empty answer: legitimately no terrain.
                continue;
            };
            let Some(decoded) = session::decoded_section(pos, dto) else {
                // Data the server sent that cannot be decoded: a hole here
                // would freeze into the tile forever, so the whole tile is
                // retried once the corrupt section refetches.
                return Vec::new();
            };
            let mappings = self.resolved_mappings(pos, dto, &decoded);
            sections.insert(pos, SectionParts { decoded, mappings });
        }

        let width = stride.max(1);
        let mut columns = Vec::with_capacity(side * side);
        for dz in 0..side {
            for dx in 0..side {
                let bx = x + dx as i32 * stride;
                let bz = z + dz as i32 * stride;
                columns.push(self.cell(&sections, bx, bz, width));
            }
        }
        // Diagnostics: every 32nd tile reports how much of it came from Distant
        // Horizons sections, so the game log shows the live data path.
        static TILES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let tile_n = TILES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if *distant_horizons_support_horizon_support::session::DEBUG_ENABLED && (tile_n < 8 || tile_n % 32 == 0) {
            let filled = columns.iter().filter(|c| !c.spans.as_slice().is_empty()).count();
            eprintln!(
                "[dhs] tile ({x},{z}) stride {stride}: {filled}/{} columns filled from {} sections; {}",
                columns.len(),
                sections.len(),
                distant_horizons_support_horizon_support::session::diag_summary(),
            );
        }
        columns
    }

    /// One cell of a tile: the single column at `(bx, bz)` when it is one
    /// block wide, the exact reduction of its footprint while the stride is
    /// small enough, and the centre column past it.
    fn cell(
        &self,
        sections: &std::collections::HashMap<i64, SectionParts>,
        bx: i32,
        bz: i32,
        stride: i32,
    ) -> crate::lod::Column {
        if stride <= 1 {
            return self.column(sections, bx, bz);
        }
        if stride > EXACT_REDUCTION_MAX_STRIDE {
            return self.column(sections, bx + stride / 2, bz + stride / 2);
        }
        let side = stride as usize;
        let mut footprint = Vec::with_capacity(side * side);
        for dz in 0..side {
            for dx in 0..side {
                footprint.push(self.column(sections, bx + dx as i32, bz + dz as i32));
            }
        }
        crate::lod::Column::reduced_square(&footprint, side)
    }

    /// The one-block column at `(bx, bz)`, empty where no section carries it.
    fn column(
        &self,
        sections: &std::collections::HashMap<i64, SectionParts>,
        bx: i32,
        bz: i32,
    ) -> crate::lod::Column {
        use distant_horizons_support_horizon_support::dh;
        let sx = bx.div_euclid(64);
        let sz = bz.div_euclid(64);
        let pos = dh::pack_section_pos(dh::SECTION_DETAIL, sx, sz);
        let Some(parts) = sections.get(&pos) else {
            return crate::lod::Column::default();
        };
        let lx = bx.rem_euclid(64) as usize;
        let lz = bz.rem_euclid(64) as usize;
        let column = lx * distant_horizons_support_horizon_support::fulldata::SIDE + lz;
        let start = parts.decoded.start[column] as usize;
        let end = start + parts.decoded.count[column] as usize;
        if start >= end || end > parts.decoded.mapping.len() {
            return crate::lod::Column::default();
        }
        convert_column(parts, start, end, self.min_y, self.height)
    }
}

struct SectionParts {
    decoded: std::sync::Arc<distant_horizons_support_horizon_support::fulldata::Section>,
    mappings: std::sync::Arc<Vec<ResolvedMapping>>,
}

/// One column's Horizon spans from its Distant Horizons points.
///
/// The points are ordered top to bottom and a lower point overwrites what an
/// upper one wrote where they overlap (the reference client writes them into
/// a raster in order), so the conversion walks them bottom first, clipping
/// every run against what is already occupied. Air points occlude too but
/// emit no span. `bottom` is relative to the level's minimum Y and `height`
/// is the run's vertical extent.
fn convert_column(
    parts: &SectionParts,
    start: usize,
    end: usize,
    min_y: i32,
    height: i32,
) -> crate::lod::Column {
    // Occupied intervals, ascending and non-overlapping; a column has a
    // handful of runs, so a small vector beats any cleverer structure.
    let mut occupied: Vec<(i32, i32)> = Vec::new();
    let mut pending: Vec<crate::lod::Span> = Vec::new();
    for point in (start..end).rev() {
        let mapping = parts.decoded.mapping[point] as usize;
        let Some(resolved) = parts.mappings.get(mapping).copied() else {
            continue;
        };
        let bottom = parts.decoded.bottom[point];
        let run_start = bottom.max(0);
        let run_end = (bottom as i64 + parts.decoded.height[point] as i64)
            .min(i64::from(height)) as i32;
        if run_start >= run_end {
            continue;
        }
        let light = parts.decoded.light[point];
        let sky = u16::from(light & 0x0f);
        let block = u16::from(light >> 4);
        let span_light = (sky << 4) | (block << 12);
        for (s, e) in clip(run_start, run_end, &occupied) {
            occupy(s, e, &mut occupied);
            if resolved.air {
                continue;
            }
            pending.push(crate::lod::Span {
                min: (min_y + s) as i16,
                max: (min_y + e) as i16,
                state: resolved.state,
                biome: resolved.biome,
                light: span_light,
            });
        }
    }
    // The clipping walk is bottom-up but interleaves runs, so the spans come
    // out unordered; the column wants them ascending.
    pending.sort_by_key(|span| span.min);
    let mut column = crate::lod::Column {
        surface: None,
        spans: crate::lod::Spans::new(),
    };
    for span in pending {
        if span.max > span.min {
            column.push(span);
        }
    }
    column
}

/// `[start, end)` minus the occupied intervals, as ascending pieces.
fn clip(start: i32, end: i32, occupied: &[(i32, i32)]) -> Vec<(i32, i32)> {
    let mut pieces = vec![(start, end)];
    for &(os, oe) in occupied {
        let mut next = Vec::with_capacity(pieces.len() + 1);
        for (s, e) in pieces {
            if oe <= s || os >= e {
                next.push((s, e));
                continue;
            }
            if os > s {
                next.push((s, os.min(e)));
            }
            if oe < e {
                next.push((oe.max(s), e));
            }
        }
        pieces = next;
    }
    pieces.into_iter().filter(|(s, e)| e > s).collect()
}

/// Adds `[start, end)` to the occupied intervals, merging overlaps.
fn occupy(start: i32, end: i32, occupied: &mut Vec<(i32, i32)>) {
    occupied.push((start, end));
    occupied.sort_unstable();
    let mut merged: Vec<(i32, i32)> = Vec::with_capacity(occupied.len());
    for &(s, e) in occupied.iter() {
        if let Some(last) = merged.last_mut()
            && s <= last.1
        {
            last.1 = last.1.max(e);
            continue;
        }
        merged.push((s, e));
    }
    *occupied = merged;
}

impl crate::streaming::LodSource for DphSource {
    fn sampler(self: std::sync::Arc<Self>) -> Box<dyn crate::streaming::LodSampler> {
        self.samplers
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Box::new(DphSampler {
            fallback: self.fallback.clone().sampler(),
            source: self,
        })
    }
    fn keeps_observed(&self) -> bool {
        self.fallback.keeps_observed()
    }
    fn invalidated(&self) -> bool {
        self.fallback.invalidated()
    }
    fn validation_accepted(&self) -> bool {
        self.fallback.validation_accepted()
    }
    /// One sampling thread for each tile request in flight, whatever the
    /// client's cores: a thread here waits for the network, not the CPU.
    fn waiting_samplers(&self) -> Option<usize> {
        Some(MAX_SAMPLERS)
    }
}

struct DphSampler {
    source: std::sync::Arc<DphSource>,
    fallback: Box<dyn crate::streaming::LodSampler>,
}

impl crate::streaming::LodSampler for DphSampler {
    fn fork(&self) -> Option<Box<dyn crate::streaming::LodSampler>> {
        if self.source.samplers.load(std::sync::atomic::Ordering::Relaxed) > MAX_SAMPLERS {
            return None;
        }
        // UFCS: a support module shares its destination file's module but
        // not its imports, and method syntax wants the trait in scope.
        Some(crate::streaming::LodSource::sampler(self.source.clone()))
    }
    fn request_detail(&mut self, chunks: &[(i32, i32)], center: [i32; 2]) {
        self.fallback.request_detail(chunks, center);
    }
    fn drain_details(&mut self) -> Vec<crate::streaming::LodDetail> {
        self.fallback.drain_details()
    }
    /// A loaded chunk's summary still goes to the fallback: the local cache
    /// keeps it for sessions and servers without the plugin.
    fn observed(&mut self, key: (i32, i32), columns: &std::sync::Arc<[crate::lod::Column; 256]>) {
        self.fallback.observed(key, columns);
    }
    fn set_approximate(&mut self, approximate: bool) {
        self.fallback.set_approximate(approximate);
    }
    fn sample(&mut self, x: i32, z: i32) -> Option<crate::lod::Surface> {
        // A single surface is never worth a section request; the tile path
        // is what far terrain samples. The fallback answers what it knows.
        self.fallback.sample(x, z)
    }
    fn grid(&mut self, x: i32, z: i32, stride: i32, side: usize) -> Vec<crate::lod::Column> {
        if !distant_horizons_support_horizon_support::session::active() {
            return self.fallback.grid(x, z, stride, side);
        }
        self.source.tile(&mut *self.fallback, x, z, stride, side)
    }
}
