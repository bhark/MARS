package mars_schema

// external interface toggles.
#Interfaces: {
	wms?:        #Wms
	wmts?:       #Wmts
	tile_cache?: #TileCache
	cors?:       #Cors
}

// http cors policy. `allow_origins: ["*"]` is wildcard; otherwise exact-match.
#Cors: {
	allow_origins: [...string]
	allow_methods?: [...string]
	max_age_seconds?: int & >=0
}

// wms endpoint config.
#Wms: {
	enabled: bool
	versions?: [...string]
	formats?: [...string]
	// optional `host:port` override.
	listen?: string
	max_image_dimension?: int & >0
	max_pixels?:          int & >0
	// mime used when `FORMAT=` is missing. unset = require explicit format.
	default_format?:              string
	prefer_webp_when_accepted?:   bool
}

// wmts endpoint config.
#Wmts: {
	enabled: bool
	versions?: [...string]
	tile_matrix_sets?: [...string]
	formats?: [...string]
	// mime used when a kvp gettile omits `FORMAT=`.
	default_format?:            string
	prefer_webp_when_accepted?: bool
}

// final tile cache config.
#TileCache: {
	enabled: bool
	path:    string
	// max disk size, unit-suffixed (`50GiB`).
	max_size: string
}
