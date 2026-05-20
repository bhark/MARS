// instance-level schema conformance checks. every #name style definition in
// this package must unify with mars.#StyleEntry. fails loudly at `cue vet` if
// the schema and library drift apart on a required field, type, or
// discriminator. underscore-prefixed identifiers are package-private; they
// participate in unification but never appear in exported json.
package mars_style_lib

import (
	mars "github.com/forn/mars-schema:mars_schema"
)

_check_road_major:         mars.#StyleEntry & #road_major
_check_road_minor:         mars.#StyleEntry & #road_minor
_check_water_polygon:      mars.#StyleEntry & #water_polygon
_check_waterway_wide:      mars.#StyleEntry & #waterway_wide
_check_waterway_narrow:    mars.#StyleEntry & #waterway_narrow
_check_building_default:   mars.#StyleEntry & #building_default
_check_building_temporary: mars.#StyleEntry & #building_temporary
_check_city_label:         mars.#StyleEntry & #city_label
_check_place_label:        mars.#StyleEntry & #place_label
