package mars_schema

// artifact storage configuration.
#Artifacts: {
	store: #Store
	cache: #Cache
}

// long-term artifact store. `type:` selects backend (`s3` | `fs` | ...).
// renamed to `kind` rust-side; wire stays `type`. backend-specific fields
// applicable per kind.
#Store: {
	// store kind (`s3`, `fs`, `memory`, ...). open string: new backends add
	// without schema churn.
	type: string
	// object-store endpoint url.
	endpoint?: string
	// object-store bucket name.
	bucket?: string
	// key prefix.
	prefix?: string
	// filesystem path for `type: fs`.
	path?: string
	// permit plain http:// endpoints.
	allow_http?: bool | *false
	// allow non-atomic manifest publish on backends lacking conditional put.
	allow_non_atomic_publish?: bool | *false
	// override conditional-put: `etag` (default) | `disabled`.
	conditional_put?: "etag" | "disabled"
	// named compatibility profile for backends that diverge from strict s3
	// semantics. authoritative on apply: wins over any individual flags set
	// above so the resulting tuple is internally consistent.
	compatibility?: #StoreCompatibility
}

// known compatibility profiles for object-store backends.
#StoreCompatibility: "garage"

// local on-disk artifact cache.
#Cache: {
	path: string
	// max disk size, unit-suffixed (`50GiB`).
	max_size: string
	// trust content-hashed key path on hits. defaults to true.
	trust_path_hash?: bool | *true
}
