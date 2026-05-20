// road-line style definitions. mirror dev/config/mars.yaml `line_road_*` so
// switching a service to the library produces byte-identical wire json.
package mars_style_lib

#road_major: {
	type:         "line"
	stroke:       #Palette.road_major
	stroke_width: #Widths.road_major
}

#road_minor: {
	type:         "line"
	stroke:       #Palette.road_minor
	stroke_width: #Widths.road_minor
}
