//! Vector source binding: logical collection to backend locator + projection.

use mars_types::{AttrSchema, CrsCode, DimensionSpec, FeatureIdKind};

use crate::{SourceCollectionId, SourceError};

/// Source-side binding: maps a logical `SourceCollectionId` onto a backend
/// locator, geometry/id fields, attribute projection, and CRS. Lives in
/// `mars-source` because every field is a backend-shaped locator, not domain.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceBinding {
    /// Logical collection name.
    pub collection: SourceCollectionId,
    /// Opaque backend-side locator for the source records. Format is defined
    /// by the adapter (e.g. `"schema.table"` for relational backends, a
    /// collection path for document stores, an object-store prefix, etc.).
    pub from: String,
    /// Geometry field name within each record.
    pub geometry_field: String,
    /// Stable feature-id field name within each record.
    pub id_field: String,
    /// Ordered, deduplicated attribute projection. Carries per-attribute
    /// type / nullability hints. Adapters populate real hints on
    /// binding-open; the default is `AttrTypeHint::Unknown` + nullable.
    pub attributes: Vec<AttrSchema>,
    /// Source CRS.
    pub crs: CrsCode,
    /// Optional binding-level filter applied to every scan this binding
    /// drives. Idents must already be in `attributes ∪ {id_field}` (the
    /// caller is expected to validate up front; lowering double-checks).
    pub filter: Option<mars_expr::Expr>,
    /// Optional adapter-side DSN / connection-string override. Currently
    /// honoured only by the postgis adapter, which routes the binding to a
    /// per-DSN connection pool. Vector-file and other adapters ignore this
    /// field. Carried on the port binding (rather than out-of-band) so the
    /// adapter sees the override at the same boundary it sees the locator.
    pub dsn: Option<String>,
    /// Per-binding dimension projections. Each entry tells the adapter
    /// which source field to bucket on and how. Empty for dimension-free
    /// bindings, in which case rows yield `DimensionTuple::empty()` and
    /// downstream layout is byte-identical to the pre-dimensions path.
    pub dimensions: Vec<DimensionSpec>,
    /// Discriminator advertising which `FeatureId` variant the adapter
    /// will emit for rows on this binding. Defaults to
    /// [`FeatureIdKind::I64`] for legacy bindings; postgres / vectorfile
    /// adapters that resolve UUID or text ids override this on bind.
    pub feature_id_kind: FeatureIdKind,
}

impl SourceBinding {
    /// Construct after validating attribute uniqueness and non-empty
    /// locator / field names. `attributes` are name-only; type hints
    /// default to `Unknown` and nullable. Adapters with real type info
    /// should use `new_with_schemas`.
    pub fn new(
        collection: SourceCollectionId,
        from: impl Into<String>,
        geometry_field: impl Into<String>,
        id_field: impl Into<String>,
        attributes: Vec<String>,
        crs: CrsCode,
    ) -> Result<Self, SourceError> {
        let schemas = attributes.into_iter().map(AttrSchema::unknown).collect();
        Self::new_with_schemas(collection, from, geometry_field, id_field, schemas, crs)
    }

    /// Same as [`Self::new`] but takes pre-built `AttrSchema`s. Use this
    /// from adapters that have interrogated the backend for column types.
    pub fn new_with_schemas(
        collection: SourceCollectionId,
        from: impl Into<String>,
        geometry_field: impl Into<String>,
        id_field: impl Into<String>,
        attributes: Vec<AttrSchema>,
        crs: CrsCode,
    ) -> Result<Self, SourceError> {
        let from = from.into();
        let geometry_field = geometry_field.into();
        let id_field = id_field.into();

        // geometry_field is optional: vectorfile sources carry geometry inline
        // (no named column), so the plan leaves it empty for that kind.
        for (label, v) in [("from", &from), ("id_field", &id_field)] {
            if v.is_empty() {
                return Err(SourceError::InvalidBinding(format!("{label} is empty")));
            }
        }

        // dedup by name, preserves order
        let mut seen = std::collections::HashSet::with_capacity(attributes.len());
        for a in &attributes {
            if a.name.is_empty() {
                return Err(SourceError::InvalidBinding("empty attribute name".into()));
            }
            if !seen.insert(a.name.as_str()) {
                return Err(SourceError::InvalidBinding(format!("duplicate attribute: {}", a.name)));
            }
        }

        Ok(Self {
            collection,
            from,
            geometry_field,
            id_field,
            attributes,
            crs,
            filter: None,
            dsn: None,
            dimensions: Vec::new(),
            feature_id_kind: FeatureIdKind::I64,
        })
    }

    /// names-only convenience iterator. lets call sites that don't care
    /// about type hints stay as before without re-allocating.
    pub fn attribute_names(&self) -> impl Iterator<Item = &str> {
        self.attributes.iter().map(|a| a.name.as_str())
    }

    /// `true` if any attribute carries `name`.
    pub fn has_attribute(&self, name: &str) -> bool {
        self.attributes.iter().any(|a| a.name == name)
    }

    /// Attach (or clear) a binding-level filter expression. Lowering applies
    /// it to the source scan in addition to any caller-supplied filter.
    #[must_use]
    pub fn with_filter(mut self, filter: Option<mars_expr::Expr>) -> Self {
        self.filter = filter;
        self
    }

    /// Attach (or clear) a binding-level DSN override. Honoured by adapters
    /// that route per-DSN (postgis); ignored elsewhere.
    #[must_use]
    pub fn with_dsn(mut self, dsn: Option<String>) -> Self {
        self.dsn = dsn;
        self
    }

    /// Attach per-binding dimension projections. Adapters fold these into
    /// their SELECT and decode the projected values into each row's
    /// `dim_tuple`. Empty `dimensions` preserves the dimension-free
    /// behaviour byte-identically.
    #[must_use]
    pub fn with_dimensions(mut self, dimensions: Vec<DimensionSpec>) -> Self {
        self.dimensions = dimensions;
        self
    }

    /// Override the feature-id discriminator. Adapters call this after
    /// inspecting the source's id-column type; everyone else inherits the
    /// `I64` default.
    #[must_use]
    pub fn with_feature_id_kind(mut self, kind: FeatureIdKind) -> Self {
        self.feature_id_kind = kind;
        self
    }
}

#[cfg(test)]
mod tests;
