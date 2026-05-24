<?xml version="1.0" encoding="UTF-8"?>
<StyledLayerDescriptor xmlns="http://www.opengis.net/sld"
                       xmlns:ogc="http://www.opengis.net/ogc"
                       version="1.0.0">
  <NamedLayer>
    <Name>roads</Name>
    <UserStyle>
      <Name>unsupported_function</Name>
      <FeatureTypeStyle>
        <Rule>
          <Filter>
            <ogc:PropertyIsEqualTo>
              <ogc:Function name="interpolateColor">
                <ogc:PropertyName>name</ogc:PropertyName>
              </ogc:Function>
              <ogc:Literal>5</ogc:Literal>
            </ogc:PropertyIsEqualTo>
          </Filter>
          <LineSymbolizer>
            <Stroke>
              <CssParameter name="stroke">#000000</CssParameter>
            </Stroke>
          </LineSymbolizer>
        </Rule>
      </FeatureTypeStyle>
    </UserStyle>
  </NamedLayer>
</StyledLayerDescriptor>
