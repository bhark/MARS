<?xml version="1.0" encoding="UTF-8"?>
<StyledLayerDescriptor version="1.0.0"
    xmlns="http://www.opengis.net/sld"
    xmlns:ogc="http://www.opengis.net/ogc">
  <NamedLayer>
    <Name>parcels</Name>
    <UserStyle>
      <Name>default</Name>
      <Title>Parcels by adjusted area</Title>
      <FeatureTypeStyle>
        <Rule>
          <Name>large</Name>
          <Filter>
            <ogc:PropertyIsGreaterThan>
              <ogc:Add>
                <ogc:PropertyName>area</ogc:PropertyName>
                <ogc:Literal>100</ogc:Literal>
              </ogc:Add>
              <ogc:Literal>500</ogc:Literal>
            </ogc:PropertyIsGreaterThan>
          </Filter>
          <PolygonSymbolizer>
            <Fill>
              <CssParameter name="fill">#88cc88</CssParameter>
            </Fill>
          </PolygonSymbolizer>
        </Rule>
      </FeatureTypeStyle>
    </UserStyle>
  </NamedLayer>
</StyledLayerDescriptor>
