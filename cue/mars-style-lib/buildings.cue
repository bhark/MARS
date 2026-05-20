// building polygon styles. mirror dev/config/mars.yaml `poly_building_*`.
package mars_style_lib

#building_default: {
	type:         "polygon"
	fill:         #Palette.building_default
	stroke:       #Palette.building_stroke
	stroke_width: #Widths.building_outline
}

#building_temporary: {
	type:             "polygon"
	fill:             #Palette.building_temporary
	stroke:           #Palette.building_stroke
	stroke_width:     #Widths.building_outline
	// floats to satisfy the schema's strict `[...float]` constraint; rust
	// deserialises f32 from either int or float on the wire.
	stroke_dasharray: [5.0, 3.0]
	stroke_linecap:   "butt"
}
