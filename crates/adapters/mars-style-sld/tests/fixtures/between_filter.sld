<?xml version="1.0" encoding="UTF-8"?>
<StyledLayerDescriptor xmlns="http://www.opengis.net/sld"
                       xmlns:ogc="http://www.opengis.net/ogc"
                       version="1.0.0">
  <NamedLayer>
    <Name>cities</Name>
    <UserStyle>
      <Name>between_filter</Name>
      <FeatureTypeStyle>
        <Rule>
          <Filter>
            <ogc:PropertyIsBetween>
              <ogc:PropertyName>pop</ogc:PropertyName>
              <ogc:LowerBoundary><ogc:Literal>10000</ogc:Literal></ogc:LowerBoundary>
              <ogc:UpperBoundary><ogc:Literal>500000</ogc:Literal></ogc:UpperBoundary>
            </ogc:PropertyIsBetween>
          </Filter>
          <PointSymbolizer>
            <Graphic>
              <Mark>
                <WellKnownName>circle</WellKnownName>
                <Fill>
                  <CssParameter name="fill">#222222</CssParameter>
                </Fill>
              </Mark>
              <Size>5</Size>
            </Graphic>
          </PointSymbolizer>
        </Rule>
      </FeatureTypeStyle>
    </UserStyle>
  </NamedLayer>
</StyledLayerDescriptor>
