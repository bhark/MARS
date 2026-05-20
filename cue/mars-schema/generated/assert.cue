// cross-check assertions between hand-curated mars_schema and the
// rust-generated baseline mars_schema_generated. evaluated by
// `cue vet ./cue/mars-schema/...` (see scripts/check-cue-schema.sh).
//
// rationale: scripts/check-cue-schema.sh handles byte-level lockstep on the
// generated baseline files - that catches any rust-side drift. this file
// adds an *instance-level* sanity check: a minimal example value must
// unify with both the hand-curated and the rust-generated definition of
// each top-level dto. if a required field disappears on either side or a
// value type narrows incompatibly, the unification below fails loudly.
//
// limits: full closed-struct unification (`mars.#Config & gen.#Config`) is
// not viable because the two sides name nested types differently
// (hand-curated `#Cache` vs schemars-derived `#ArtifactCache`) and the
// generated baseline carries every nested type inside the root definition
// while the hand-curated package spreads them across sibling files. so we
// assert at the leaf-value level: a value that satisfies the documented
// fields on the hand side must also satisfy the rust side.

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
