package mars_schema

// renderer / encoder settings.
#Render: {
	jpeg_quality?: int & >=1 & <=100 | *85
	// total in-flight raw-pixmap memory budget, unit-suffixed (`512MiB`).
	// omit for cgroup auto-sizing.
	pixel_budget?:   string
	png_compression?: "none" | "fastest" | "fast" | "balanced" | "high" | *"fast"
	page_fetch_concurrency?: int & >=1 | *16
	// rayon pool size for paint + encode. 0 = auto-size to physical cores.
	render_pool_size?: int & >=0 | *0
	// reuse `tiny_skia::Pixmap` allocations via a per-render-worker thread-
	// local pool. off by default; the win is cache locality, not allocation.
	pool_pixmaps?: bool | *false
	xyz_client?: #XyzClient
}

// xyz raster source http client knobs.
#XyzClient: {
	// end-to-end request timeout (`30s`, `1min`).
	timeout?: string | *"30s"
	// tcp / tls connect timeout.
	connect_timeout?: string | *"10s"
	// user-agent header. public xyz servers commonly require an identifying ua.
	user_agent?: string
}
