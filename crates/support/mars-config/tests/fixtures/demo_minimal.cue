package demo_minimal

import mars "github.com/forn/mars-schema:mars_schema"

config: mars.#Config & {
	service: {
		name:          "demo"
		title:         "Demo Service"
		abstract:      "Minimal Phase-0 fixture"
		contact_email: "ops@example.org"
	}

	sources: [{
		type:       "postgis"
		id:         "pg"
		dsn:        "postgres://localhost/mars"
		native_crs: "EPSG:25832"
		change_feed: {
			type:        "pgoutput"
			publication: "mars_demo"
			slot:        "mars_demo"
		}
	}]

	artifacts: {
		store: {type: "fs", path: "/var/lib/mars/store"}
		cache: {path: "/var/cache/mars", max_size: "50GiB"}
	}

	scales: bands: [{name: "hi", max_denom_exclusive: 25000}]

	interfaces: {
		wms: {
			enabled:  true
			versions: ["1.3.0"]
			formats: ["image/png"]
		}
		wmts: {
			enabled:          true
			versions:         ["1.0.0"]
			tile_matrix_sets: ["dk_25832"]
			formats:          ["image/png"]
		}
		tile_cache: {
			enabled:  true
			path:     "/var/cache/mars/tiles"
			max_size: "20GiB"
		}
	}

	tile_matrix_sets: dk_25832: {
		crs:       "EPSG:25832"
		top_left:  [120000, 6500000]
		tile_size: [256, 256]
		levels: [
			{id: 0, scale_denominator: 25000000},
			{id: 1, scale_denominator: 12500000},
		]
	}

	reprojection: allowlist: ["EPSG:25832", "EPSG:4326", "EPSG:3857"]

	let _buildingStyle = {
		type:         "polygon"
		stroke_width: 0.6
	}
	styles: {
		buildings_default: _buildingStyle & {
			fill:   "#d2d2d2"
			stroke: "#a0a0a0"
		}
		buildings_greenhouse: _buildingStyle & {
			fill:   "#fafafa"
			stroke: "#b4b4b4"
		}
	}

	layers: [{
		name:  "buildings"
		title: "Buildings"
		type:  "polygon"
		scale: {min: 1, max: 12500}
		sources: [{
			source:          "pg"
			kind:            "postgis_table"
			band:            "hi"
			from:            "public.buildings"
			geometry_column: "geom"
			id_column:       "ogc_fid"
			attributes: ["building_type"]
		}]
		classes: [
			{
				name:  "greenhouse"
				title: "Greenhouse"
				when:  "building_type = 'greenhouse'"
				style: {type: "ref", name: "buildings_greenhouse"}
			},
			{
				name:  "buildings_default"
				title: "Buildings"
				when:  "building_type != 'greenhouse'"
				style: {type: "ref", name: "buildings_default"}
			},
		]
	}]

	observability: {
		log_level:      "info"
		log_format:     "json"
		metrics_listen: "0.0.0.0:9090"
	}
}
