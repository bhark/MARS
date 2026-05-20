// canonical mars service schema. mirrors crates/support/mars-config::model::*.
// consumers import as `mars "github.com/forn/mars-schema"` and reference
// `mars.#Config`, `mars.#RenderDefinition`, `mars.#Deployment` and the
// nested defs declared in the sibling files of this package.
//
// numeric and structural constraints expressible in cue live here; semantic
// validation (style ref resolution, crs metric-ness via proj, `when:` expr
// parse) stays in rust.
package mars_schema
