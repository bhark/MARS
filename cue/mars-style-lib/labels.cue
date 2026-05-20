// demonstration label styles. not consumed by the dev service today; serves as
// a visible example of the css-modules-style sharing pattern for label glyphs.
package mars_style_lib

#city_label: {
	type:        "label"
	font_family: #Fonts.sans
	font_size:   14
	fill:        "#202020"
	halo: {
		colour: "#ffffff"
		// float to satisfy schema's `float & >=0`; rust deserialises f32 either way.
		width: 2.0
	}
	priority: 100
}

#place_label: {
	type:        "label"
	font_family: #Fonts.sans
	font_size:   11
	fill:        "#404040"
	halo: {
		colour: "#ffffff"
		width:  1.5
	}
	priority: 50
}
