// water polygon + waterway line styles. mirror dev/config/mars.yaml `poly_water`
// and `line_waterway_*`. fill / stroke / widths are taken from the palette and
// width tokens so a single token edit recolours every consumer.
package mars_style_lib

#water_polygon: {
	type:         "polygon"
	fill:         #Palette.water
	stroke:       #Palette.water_stroke
	stroke_width: #Widths.water_outline
}

#waterway_wide: {
	type:         "line"
	stroke:       #Palette.water
	stroke_width: #Widths.waterway_wide
}

#waterway_narrow: {
	type:         "line"
	stroke:       #Palette.water
	stroke_width: #Widths.waterway_narrow
}
