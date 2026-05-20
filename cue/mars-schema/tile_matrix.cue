package mars_schema

// tile-matrix-set definition.
#TileMatrixSet: {
	crs:      string
	top_left: [float, float]
	tile_size: [int & >0, int & >0]
	levels: [...#TileMatrix]
}

// single tile-matrix level.
#TileMatrix: {
	id:                int & >=0
	scale_denominator: float & >0
	matrix_width?:     int & >0 | *1
	matrix_height?:    int & >0 | *1
}
