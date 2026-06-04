package mars_schema

// top-level runnable service configuration. wire target of `Config::load`
// and the composition target of `compose(RenderDefinition, Deployment)`.
#Config: {
	service:   #Service
	sources?: [...#Source]
	artifacts: #Artifacts
	scales:    #Scales
	interfaces: #Interfaces
	tile_matrix_sets?: [string]: #TileMatrixSet
	reprojection?:    #Reprojection
	styles?: [string]: #StyleEntry
	layers?: [...#Layer]
	observability?: #Observability
	render?:        #Render
	compiler?:      #Compiler
	tile_export?: [...#TileExport]
}

// portable "what to render" half. authors edit this to publish layers;
// deployment-shaped state lives on #Deployment. composed back into #Config
// via the operator (`compose` in rust).
#RenderDefinition: {
	service: #Service
	scales:  #Scales
	interfaces?: #Interfaces
	tile_matrix_sets?: [string]: #TileMatrixSet
	// service-side narrowing of the deployment allowlist; intersected at compose.
	reprojection?: #Reprojection
	styles?: [string]: #StyleEntry
	layers?: [...#Layer]
}

// "where / how to run" half. env-shaped state: dsns, store endpoint, cache,
// observability, runtime/compiler tuning, cluster-default reprojection.
#Deployment: {
	sources?: [...#Source]
	artifacts: #Artifacts
	observability?: #Observability
	render?:        #Render
	compiler?:      #Compiler
	reprojection?:  #Reprojection
	tile_export?: [...#TileExport]
}
