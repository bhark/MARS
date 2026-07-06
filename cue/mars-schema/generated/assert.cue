// cross-check assertions between the hand-curated mars_schema and the
// rust-generated baseline mars_schema_generated. evaluated by
// `cue vet ./cue/mars-schema/...` (see scripts/check-cue-schema.sh).
//
// scripts/check-cue-schema.sh byte-diffs the generated baseline against the
// rust emitter, so any *rust-side* drift is caught there. this file guards the
// other direction: hand-curated drift, where cue/mars-schema/*.cue fails to
// mirror what the engine actually accepts. two independent nets:
//
//   1. minimal top-level instances (_assert_*): a minimal valid value must
//      unify with both the hand-curated and the generated root dto. catches
//      gross required-field / value-type divergence on the exercised path.
//
//   2. leaf drift probes (_probe_* / _gen_* / _hand_*): guard the field- and
//      enum-level drift that (1) cannot see. the generated defs are open
//      (`...`), so unifying `hand & gen` reopens the closed hand def and its
//      closedness never fires - a field the engine supports but the hand def
//      omits stays invisible. so each side is checked SEPARATELY against one
//      concrete probe value:
//        _gen_<x>:  gen.#X  & probe   // realism: probe is a valid engine value
//        _hand_<x>: mars.#X & probe   // authorability: hand accepts it too
//      a field the hand def omits surfaces as `field not allowed`; a
//      discriminant literal that contradicts the engine surfaces as an
//      empty-disjunction / conflicting-values error. both historical drifts -
//      `StrokeGap.angle_mode` unauthorable, and `VectorFileSource.type`
//      "vectorfile" vs "vector_file" - fail here.
//
//   full closed-struct unification (`mars.#Config & gen.#Config`) is not a
//   viable third net: the two sides name nested types differently and encode
//   `Option<T>` differently, and disjunctions stay lazy under vet, so it
//   neither catches these drifts nor stays quiet.

package mars_schema_generated

import (
	mars "github.com/forn/mars-schema:mars_schema"
)

// minimal valid #Config instance. fields populated mirror the required-or-
// required-in-rust set on both sides; any drift on those surfaces here.
_assert_config: mars.#Config & #Config & {
	service: {
		name: "asserted"
	}
	artifacts: {
		store: {
			type: "fs"
			path: "/var/lib/mars"
		}
		cache: {
			path:     "/var/cache/mars"
			max_size: "50GiB"
		}
	}
	scales: {
		bands: [{
			name:                "default"
			max_denom_exclusive: 1_000_000_000
		}]
	}
	interfaces: {}
}

// minimal valid #RenderDefinition instance.
_assert_render_definition: mars.#RenderDefinition & #RenderDefinition & {
	service: {
		name: "asserted"
	}
	scales: {
		bands: [{
			name:                "default"
			max_denom_exclusive: 1_000_000_000
		}]
	}
}

// minimal valid #Deployment instance.
_assert_deployment: mars.#Deployment & #Deployment & {
	artifacts: {
		store: {
			type: "fs"
			path: "/var/lib/mars"
		}
		cache: {
			path:     "/var/cache/mars"
			max_size: "50GiB"
		}
	}
}

// leaf drift probes. add a stanza whenever the engine gains an authorable
// field or a tagged variant: one probe value, checked against gen (realism)
// and hand (drift). keep the probe to the discriminant plus the field under
// guard; unrelated required fields only add churn.

// stroke-along-line marker repeat: the optional `angle_mode` rotation knob
// must stay authorable in the hand-curated #StrokeGap.
_probe_stroke_gap: {
	interval_px: 4.0
	angle_mode:  "tangent"
}
_gen_stroke_gap:  #RenderDefinition.#StrokeGap & _probe_stroke_gap
_hand_stroke_gap: mars.#StrokeGap & _probe_stroke_gap

// source variants: the `type` discriminant literal must agree with the engine
// on both branches of the source disjunction.
_probe_postgis_source: {
	type:       "postgis"
	native_crs: "EPSG:25832"
	dsn:        "postgresql://localhost/db"
}
_gen_postgis_source:  #Config.#Source & _probe_postgis_source
_hand_postgis_source: mars.#Source & _probe_postgis_source

_probe_vector_file_source: {
	type:       "vector_file"
	native_crs: "EPSG:25832"
	cache_dir:  "/var/cache/mars"
}
_gen_vector_file_source:  #Config.#Source & _probe_vector_file_source
_hand_vector_file_source: mars.#Source & _probe_vector_file_source
