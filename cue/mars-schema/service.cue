package mars_schema

// service identity + capabilities metadata.
#Service: {
	// service slug used in urls and manifest paths. non-empty, no whitespace
	// (enforced in rust).
	name: string
	// human-readable title surfaced in capabilities.
	title?: string
	// long-form abstract. wire field is `abstract` (rust renames to keyword-safe).
	abstract?: string
	// operator contact email shorthand; the full `contact.email` wins when set.
	contact_email?: string
	// font discovery for label rendering.
	fonts?: #Fonts
	// dpi for scale-denominator computation. defaults to 96 (mapserver parity).
	scale_dpi?: float & >0 | *96
	// full contact block.
	contact?: #Contact
	// verbatim public-base-url override. used as the absolute base for
	// capabilities hrefs without further parsing. cdn / signed-url
	// deployments only - the common case derives the base from forwarded
	// headers / the request uri instead. format:
	// `scheme://host[:port][/prefix]`.
	public_url_override?: string
	// trust policy for ingress-forwarded headers. defaults trust loopback +
	// private-network peers; only touch this for dmz / hostNetwork pods.
	forwarded_headers_trust?: #TrustPolicy
	// cross-protocol ows service metadata.
	ows?: #ServiceOws
	// wms-only service metadata.
	wms?: #ServiceWms
}

// trust policy for `Forwarded` / `X-Forwarded-*` header acceptance.
#TrustPolicy: {
	enabled?: bool | *true
	additional_cidrs?: [...string]
}

// font discovery configuration.
#Fonts: {
	// directories walked for .ttf / .otf faces.
	paths?: [...string]
	// append the vendored DejaVu Sans fallback. defaults to true.
	bundle_default?: bool | *true
}

// full operator contact block. all fields optional; empty fields drop out of
// emitted xml.
#Contact: {
	person?:       string
	position?:     string
	organization?: string
	phone?:        string
	fax?:          string
	email?:        string
	address?:      #Address
}

// postal address. wire field `type` renamed to `type_` in rust; on the wire
// stays `type`.
#Address: {
	type?:              string
	street?:            string
	city?:              string
	state_or_province?: string
	postcode?:          string
	country?:           string
}

// service-level ows metadata. surfaced into both wms and wmts capabilities.
// public-url configuration is on `#Service` itself; this block stays
// scoped to ows xml shaping.
#ServiceOws: {
	keywords?: [...string]
	fees?:               string
	access_constraints?: string
	encoding?:           string
}

// service-level wms-only metadata.
#ServiceWms: {
	bbox_extended?: bool | *false
	advertised_crs?: [...string]
	sld_enabled?: bool | *false
	authorities?: [...#AuthorityRef]
	identifiers?: [...#IdentifierRef]
	formats?: #ServiceFormats
}

// per-operation advertised format lists.
#ServiceFormats: {
	get_map?: [...string]
	get_feature_info?: [...string]
	get_legend_graphic?: [...string]
}

// `(name, href)` pair for `<AuthorityURL>` elements.
#AuthorityRef: {
	name: string
	href: string
}

// `(authority, value)` pair for `<Identifier authority="...">value</Identifier>`.
#IdentifierRef: {
	authority: string
	value:     string
}

// `<MetadataURL>` entry. wire field `type` renamed to `type_` in rust.
#MetadataUrl: {
	type:   string
	format: string
	href:   string
}

// `<Attribution>` block.
#Attribution: {
	title?:           string
	online_resource?: string
	logo?:            #LogoUrl
}

// `<LogoURL ...>` block.
#LogoUrl: {
	format: string
	href:   string
	width?: int & >0
	height?: int & >0
}

// `ows_include_items` policy: which attributes flow into gfi/wfs output.
#IncludeItems: {
	mode?: "all" | "none" | "explicit" | *"all"
	names?: [...string]
}

// ows-family operation names (snake_case wire form).
#ServiceOp:
	"wms_get_map" |
	"wms_get_capabilities" |
	"wms_get_feature_info" |
	"wms_get_legend_graphic" |
	"wms_get_styles" |
	"wms_describe_layer" |
	"wmts_get_tile" |
	"wmts_get_capabilities" |
	"wmts_get_feature_info" |
	"ogc_features_create_item" |
	"ogc_features_replace_item" |
	"ogc_features_update_item" |
	"ogc_features_delete_item"

// per-layer ows metadata + cross-protocol request gating.
#LayerOws: {
	keywords?: [...string]
	metadata_urls?: [...#MetadataUrl]
	authorities?: [...#AuthorityRef]
	identifiers?: [...#IdentifierRef]
	attribution?:    #Attribution
	include_items?:  #IncludeItems
	request_gating?: [#ServiceOp]: bool
}

// per-layer wms-only extras.
#LayerWms: {
	opaque?: bool | *false
	advertised_crs?: [...string]
	enable_get_feature_info?: bool | *false
}
