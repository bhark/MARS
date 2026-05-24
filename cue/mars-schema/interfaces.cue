package mars_schema

// external interface toggles.
#Interfaces: {
	wms?:          #Wms
	wmts?:         #Wmts
	ogc_tiles?:    #OgcTiles
	ogc_maps?:     #OgcMaps
	ogc_styles?:   #OgcStyles
	ogc_features?: #OgcFeatures
	wfs?:          #Wfs
	tile_cache?:   #TileCache
	cors?:         #Cors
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
	listen?:              string
	max_image_dimension?: int & >0
	max_pixels?:          int & >0
	// mime used when `FORMAT=` is missing. unset = require explicit format.
	default_format?:            string
	prefer_webp_when_accepted?: bool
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

// ogc api - tiles endpoint config. modern sibling of wmts; shares renders.
#OgcTiles: {
	enabled: bool
	tile_matrix_sets?: [...string]
	formats?: [...string]
	// mime used when a request omits `f=`. must appear in `formats` when set.
	default_format?:            string
	prefer_webp_when_accepted?: bool
	// `Cache-Control: max-age=...` on tile responses.
	tile_cache_max_age_seconds?: int & >=0
	// `Cache-Control: max-age=...` on metadata responses.
	metadata_cache_max_age_seconds?: int & >=0
}

// ogc api - maps endpoint config. dynamic-viewport sibling of wms getmap.
#OgcMaps: {
	enabled: bool
	formats?: [...string]
	// mime used when a request omits `f=`. must appear in `formats` when set.
	default_format?:            string
	prefer_webp_when_accepted?: bool
	max_image_dimension?:       int & >0
	max_pixels?:                int & >0
	// `Cache-Control: max-age=...` on map image responses.
	map_cache_max_age_seconds?: int & >=0
	// `Cache-Control: max-age=...` on metadata responses.
	metadata_cache_max_age_seconds?: int & >=0
}

// ogc api - styles endpoint config. exposes `config.styles` discoverably.
#OgcStyles: {
	enabled: bool
	// allowlist of style ids surfaced to clients. empty = expose all.
	exposed_styles?: [...string]
	// `Cache-Control: max-age=...` on metadata responses.
	metadata_cache_max_age_seconds?: int & >=0
}

// ogc api - features endpoint config. json/rest vector delivery.
#OgcFeatures: {
	enabled: bool
	// supported mime formats (e.g. geojson, gml32, html).
	formats?: [...string]
	default_format?: string
	// hard cap on returned features per request.
	max_features?: int & >0
	// default count when the client omits `limit=`.
	count_default?: int & >0
	// additional crs we will reproject to.
	declared_crs?: [...string]
	metadata_cache_max_age_seconds?: int & >=0
	items_cache_max_age_seconds?:    int & >=0
	// toggle html representation.
	html?: bool
	// opt in to numberMatched via COUNT(*); off by default for cost reasons.
	count_matched?: bool
}

// wfs 2.0 endpoint config. legacy xml/kvp sibling of ogc api - features.
#Wfs: {
	enabled: bool
	versions?: [...string]
	formats?: [...string]
	default_format?: string
	// hard cap on returned features per request.
	max_features?: int & >0
	// default count when the client omits `count=`.
	count_default?: int & >0
	// additional crs we will reproject to.
	declared_crs?: [...string]
	// default xml namespace bound to emitted FeatureTypes.
	default_namespace?: #NamespaceConfig | null
}

// xml namespace binding for wfs FeatureType qualification.
#NamespaceConfig: {
	prefix: string
	uri:    string
}

// final tile cache config.
#TileCache: {
	enabled: bool
	path:    string
	// max disk size, unit-suffixed (`50GiB`).
	max_size: string
}
