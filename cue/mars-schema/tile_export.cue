package mars_schema

// post-compile tile-export job. renders one layer's pyramid over a bbox +
// zoom range against a declared tile-matrix-set and streams the tiles into a
// single-file sink. additive: omitting `tile_export` leaves behaviour unchanged.
#TileExport: {
	// human-readable name; lands verbatim in the sink metadata.
	name: string
	// layer to render; must be declared under `layers`.
	layer: string
	// tile-matrix-set id from `tile_matrix_sets`.
	tile_matrix_set: string
	// extent to cover in the tms crs: [min_x, min_y, max_x, max_y].
	bbox: [number, number, number, number]
	// inclusive zoom range [lo, hi]; both levels must exist in the tms.
	zoom: [int & >=0, int & >=0]
	// encoded tile format. defaults to png.
	format?: "png" | "png8" | "jpeg" | "webp" | *"png"
	// single-file sink backend.
	sink: "mbtiles" | "pmtiles"
	// output file path (clobbered if it exists).
	output: string
}
