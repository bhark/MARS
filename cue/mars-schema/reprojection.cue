package mars_schema

// reprojection allowlist. crs codes are strings (`EPSG:25832`); metric-ness
// validated in rust via proj introspection.
#Reprojection: {
	allowlist?: [...string]
}
