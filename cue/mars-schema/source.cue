package mars_schema

// fields common to every source variant.
_#SourceCommon: {
	// stable identifier referenced by per-layer bindings. defaults to
	// "default" so single-source configs can omit it.
	id?: string | *"default"
	// native crs the source delivers. metric-ness validated in rust via proj.
	native_crs: string
}

// one configured data source. tagged on `type:` (postgis | vectorfile).
#Source: #PostgisSource | #VectorFileSource

// postgis-backed source. `type: postgis`.
#PostgisSource: {
	_#SourceCommon
	type: "postgis"
	// connection string.
	dsn: string
	// optional change-feed configuration.
	change_feed?: #ChangeFeed
	// connection-pool tuning. defaults adapter-side.
	pool?: #Pool
	// catalog-provisioning surface for `mars setup`/`teardown`.
	bootstrap?: #Bootstrap
}

// vector-file source over object store (`s3://`, `gs://`, `file://`,
// `https://`). per-binding uri/format/source_crs lives on `SourceBinding`.
#VectorFileSource: {
	_#SourceCommon
	type: "vector_file"
	// local cache root.
	cache_dir: string
	// etag-polling cadence (`30s`, `5min`). omit to disable polling.
	poll_interval?: string
	// cache size cap, unit-suffixed (`8GiB`). omit for uncapped.
	cache_max_size?: string
	// permit plain http:// uris.
	allow_http?: bool | *false
}

// postgis connection-pool tuning.
#Pool: {
	max_size?:                int & >0
	recycle_timeout_secs?:    int & >=0
	statement_timeout_ms?:    int & >=0
	fetch_concurrency?:       int & >0
	batch_send_timeout_secs?: int & >=0
}

// postgis change-feed configuration. `type:` is the kind (`pgoutput` |
// `polling`); rust renames to `kind`.
#ChangeFeed: {
	type:          string
	publication?:  string
	slot?:         string
	// duration literal (`5s`, `1min`) for polling fallback.
	poll_interval?: string
}

// catalog provisioning surface consumed by `mars setup`/`teardown`.
#Bootstrap: {
	// login role to provision with REPLICATION + SELECT.
	role: string
	// schemas whose tables are published. non-empty.
	schemas: [string, ...string]
}
