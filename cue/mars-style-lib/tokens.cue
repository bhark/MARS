// shared design tokens for the mars style library. consumers reference these
// by path (e.g. `tokens.#Palette.water`) so a single token edit recolours every
// style that derives from it. token values are concrete, not constraint defs.
package mars_style_lib

// named hex colours.
#Palette: {
	land:               "#ffffff"
	water:              "#dcf0ff"
	water_stroke:       "#2896e6"
	settlement:         "#f2f2f2"
	building_default:   "#d2d2d2"
	building_temporary: "#ebebeb"
	building_stroke:    "#a0a0a0"
	road_major:         "#bebebe"
	road_minor:         "#c8c8c8"
}

// stroke widths in pixels.
#Widths: {
	water_outline:    0.15
	road_major:       1.6
	road_minor:       0.8
	waterway_wide:    1.2
	waterway_narrow:  0.5
	building_outline: 0.6
}

// font family names. used by label styles.
#Fonts: {
	sans: "DejaVu Sans"
}
