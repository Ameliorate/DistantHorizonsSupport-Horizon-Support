// Feeds Distant Horizons sections into far terrain: on a remote server that
// made no `horizon:lod` offer, the source `prepare_lod` builds is wrapped in
// the Distant Horizons one. The session hears the level here too, so its
// handshake starts with the first far terrain preparation rather than with
// the first tile. Single player and `horizon:lod` servers keep the game's
// own source exactly.
fn lod_source(
    game: &Game<'_>,
    value: std::sync::Arc<dyn crate::streaming::LodSource>,
) -> std::sync::Arc<dyn crate::streaming::LodSource> {
    if game.integrated.is_some() {
        return value;
    }
    let Some(remote) = game.remote.as_ref() else {
        return value;
    };
    if game.server_far_terrain().is_some() {
        return value;
    }
    distant_horizons_support_horizon_support::session::note_dimension(&remote.level);
    let biomes = game.res.biomes().index.clone();
    dhs::DphSource::new(
        value,
        game.pack.assets.registry,
        biomes,
        remote.dimension.min_y,
        remote.dimension.height,
    )
}
