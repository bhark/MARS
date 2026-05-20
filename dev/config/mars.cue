// dev/local mars service definition, authored in cue. semantically equivalent
// to the sibling mars.yaml (kept side-by-side until phase e deletes the yaml
// pipeline). demonstrates: (a) importing shared, vetted styles from the
// mars-style-lib package, (b) one-off tweaks via cue unification, (c) inline
// service-local styles for things the library does not yet cover.
package devconfig

import (
	mars "github.com/forn/mars-schema:mars_schema"
	base "github.com/forn/mars-style-lib:mars_style_lib"
)

config: mars.#Config & {
	service: {
		name:          "mars-local-dev"
		title:         "MARS local development"
		abstract:      "Local development surface with open OSM data."
		contact_email: "ops@example.org"
	}

	sources: [{
		type:       "postgis"
		id:         "default"
		dsn:        "${PG_DSN}"
		native_crs: "EPSG:25832"
		change_feed: {
			type:        "pgoutput"
			publication: "mars_local_pub"
			slot:        "mars_local_slot"
		}
		pool: {
			max_size:                8
			statement_timeout_ms:    300000
			batch_send_timeout_secs: 30
		}
	}]

	artifacts: {
		store: {
			type: "fs"
			path: "/var/lib/mars/store"
		}
		cache: {
			path:     "/cache"
			max_size: "512MiB"
		}
	}

	compiler: {
		// compile_binding_parallelism omitted: auto-sizes to
		// min(available_parallelism(), smallest postgis pool max_size).
		compile_in_flight_pages_budget_bytes: "512MiB"
		compile_spill_dir:                    "/work/spill"
	}

	scales: bands: [
		{name: "detail", max_denom_exclusive: 12500},
		{name: "hi", max_denom_exclusive:     25000},
		{name: "mid", max_denom_exclusive:    250000},
		{name: "lo", max_denom_exclusive:     10000000},
	]

	interfaces: wms: {
		enabled:             true
		versions:            ["1.3.0"]
		formats:             ["image/png"]
		max_image_dimension: 2048
		max_pixels:          4194304
	}

	reprojection: allowlist: ["EPSG:25832"]

	styles: {
		// service-local solid fill, not yet promoted to the library.
		poly_land: mars.#StyleEntry & {
			type: "polygon"
			fill: "#ffffff"
		}
		// shared library style, used verbatim.
		poly_water: base.#water_polygon
		// service-local pastel fill.
		poly_settlement: mars.#StyleEntry & {
			type: "polygon"
			fill: "#f2f2f2"
		}
		// shared library styles, used verbatim.
		poly_building_default:   base.#building_default
		poly_building_temporary: base.#building_temporary
		line_road_major:         base.#road_major
		line_road_minor:         base.#road_minor
		line_waterway_wide:      base.#waterway_wide
		line_waterway_narrow:    base.#waterway_narrow
	}

	layers: [
		{
			name:  "land"
			title: "Land"
			type:  "polygon"
			sources: [{
				kind:            "postgis_table"
				band:            "lo"
				from:            "e2e_source.land"
				geometry_column: "geom"
				id_column:       "id"
			}]
			classes: [{
				name:  "default"
				title: "Land"
				style: {type: "ref", name: "poly_land"}
			}]
		},
		{
			name:  "water"
			title: "Water"
			type:  "polygon"
			sources: [{
				kind:            "postgis_table"
				band:            "mid"
				from:            "e2e_source.water"
				geometry_column: "geom"
				id_column:       "id"
			}]
			classes: [{
				name:  "default"
				title: "Water"
				style: {type: "ref", name: "poly_water"}
			}]
		},
		{
			name:  "settlements"
			title: "Settlements"
			type:  "polygon"
			sources: [{
				kind:            "postgis_table"
				band:            "mid"
				from:            "e2e_source.settlements"
				geometry_column: "geom"
				id_column:       "id"
			}]
			classes: [{
				name:  "default"
				title: "Settlements"
				style: {type: "ref", name: "poly_settlement"}
			}]
		},
		{
			name:  "roads"
			title: "Roads"
			type:  "line"
			sources: [{
				kind:            "postgis_table"
				band:            "hi"
				from:            "e2e_source.roads"
				geometry_column: "geom"
				id_column:       "id"
				attributes: ["kind"]
			}]
			classes: [
				{
					name:  "major"
					title: "Major roads"
					when:  "kind = 'major'"
					style: {type: "ref", name: "line_road_major"}
				},
				{
					name:  "minor"
					title: "Minor roads"
					style: {type: "ref", name: "line_road_minor"}
				},
			]
		},
		{
			name:  "buildings"
			title: "Buildings"
			type:  "polygon"
			sources: [{
				kind:            "postgis_table"
				band:            "detail"
				from:            "e2e_source.buildings"
				geometry_column: "geom"
				id_column:       "id"
				attributes: ["kind", "status"]
			}]
			classes: [
				{
					name:  "temporary"
					title: "Temporary buildings"
					when:  "status = 'temporary'"
					style: {type: "ref", name: "poly_building_temporary"}
				},
				{
					name:  "default"
					title: "Buildings"
					style: {type: "ref", name: "poly_building_default"}
				},
			]
		},
		{
			name:  "waterways"
			title: "Waterways"
			type:  "line"
			sources: [{
				kind:            "postgis_table"
				band:            "hi"
				from:            "e2e_source.waterways"
				geometry_column: "geom"
				id_column:       "id"
				attributes: ["width_class"]
			}]
			classes: [
				{
					name:  "wide"
					title: "Wide waterways"
					when:  "width_class = 'wide'"
					style: {type: "ref", name: "line_waterway_wide"}
				},
				{
					name:  "narrow"
					title: "Waterways"
					style: {type: "ref", name: "line_waterway_narrow"}
				},
			]
		},
	]

	observability: {
		log_level:  "info"
		log_format: "text"
	}
}
