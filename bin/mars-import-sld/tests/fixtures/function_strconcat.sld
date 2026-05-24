<?xml version="1.0" encoding="UTF-8"?>
<StyledLayerDescriptor version="1.0.0"
    xmlns="http://www.opengis.net/sld"
    xmlns:ogc="http://www.opengis.net/ogc">
  <NamedLayer>
    <Name>features</Name>
    <UserStyle>
      <Name>default</Name>
      <Title>By concatenated key</Title>
      <FeatureTypeStyle>
        <Rule>
          <Name>tagged</Name>
          <Filter>
            <ogc:PropertyIsEqualTo>
              <ogc:Function name="strConcat">
                <ogc:PropertyName>category</ogc:PropertyName>
                <ogc:PropertyName>subcategory</ogc:PropertyName>
              </ogc:Function>
              <ogc:Literal>parkpublic</ogc:Literal>
            </ogc:PropertyIsEqualTo>
          </Filter>
          <PolygonSymbolizer>
            <Fill>
              <CssParameter name="fill">#88aa44</CssParameter>
            </Fill>
          </PolygonSymbolizer>
        </Rule>
      </FeatureTypeStyle>
    </UserStyle>
  </NamedLayer>
</StyledLayerDescriptor>
