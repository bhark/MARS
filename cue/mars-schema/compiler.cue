package mars_schema

// compiler settings.
#Compiler: {
	// incremental batching window, unit-suffixed duration (`5min`, `30s`).
	window?: string | *"5min"
	// pass-2 page working-set ceiling per binding, unit-suffixed (`256MiB`).
	compile_page_working_set_bytes?: string | *"256MiB"
	// pass-1 plan-allocation ceiling, unit-suffixed (`8GiB`).
	compile_plan_budget_bytes?: string | *"8GiB"
	// bindings compiled concurrently. omit to auto-size; >0 when set.
	compile_binding_parallelism?: int & >0
	// pass-2 ram ceiling across all in-flight bindings, unit-suffixed (`4GiB`).
	// omit for cgroup auto-sizing.
	compile_memory_budget_bytes?: string
	// transient compile-scratch disk budget, unit-suffixed (`32GiB`).
	compile_disk_budget_bytes?: string
	// pass-2 partial-page spill trigger per binding, unit-suffixed (`256MiB`).
	compile_in_flight_pages_budget_bytes?: string | *"256MiB"
	// directory for pass-2 disk spill files. defaults to `${TMPDIR}/mars-compile-spill`.
	compile_spill_dir?: string
	// opportunistic rebalance settings.
	rebalance?: #Rebalance
	// directory of bitmap files referenced by image-fill styles.
	images_dir?: string
	// wall-clock floor on reconciliation cadence (`2h`, `30min`). omit to disable.
	reconcile_max_age?: string
	// per-binding dirty-page ceiling per cycle. >0 when set; omit to disable.
	incremental_dirty_page_ceiling_per_binding?: int & >0 | *10000
	// per-binding failure policy inside an incremental cycle.
	binding_failure_policy?: "isolate" | "fail_cycle" | *"isolate"
}

// opportunistic rebalance settings.
#Rebalance: {
	enabled?: bool | *false
	// rebalance cadence (`1d`, `12h`).
	window?: string | *"1d"
}
