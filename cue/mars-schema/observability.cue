package mars_schema

// observability settings.
#Observability: {
	log_level?:      string
	log_format?:     "json" | "text"
	metrics_listen?: string
	// optional listen addr for the pprof debug endpoint; only active when the
	// binary is built with the `pprof` cargo feature.
	debug_pprof_listen?: string
	tracing?:            #Tracing
}

// otlp tracing configuration. `type:` is the kind (`otlp`); rust renames to
// `kind`.
#Tracing: {
	type:     string
	endpoint: string
	sample_rate?: float & >=0 & <=1
}
