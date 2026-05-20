package mars_schema

// scale-band table.
#Scales: {
	// bands ordered fine-to-coarse.
	bands: [...#ScaleBand]
}

// single scale band. `max_denom_exclusive` is the upper bound; the threshold
// itself falls into the next band.
#ScaleBand: {
	name:                 string
	max_denom_exclusive:  int & >0
}
