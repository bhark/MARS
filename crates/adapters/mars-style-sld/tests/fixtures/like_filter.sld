<?xml version="1.0" encoding="UTF-8"?>
<StyledLayerDescriptor xmlns="http://www.opengis.net/sld"
                       xmlns:ogc="http://www.opengis.net/ogc"
                       version="1.0.0">
  <NamedLayer>
    <Name>streets</Name>
    <UserStyle>
      <Name>like_filter</Name>
      <FeatureTypeStyle>
        <Rule>
          <Filter>
            <ogc:PropertyIsLike wildCard="*" singleChar="?" escapeChar="!">
              <ogc:PropertyName>name</ogc:PropertyName>
              <ogc:Literal>Main*</ogc:Literal>
            </ogc:PropertyIsLike>
          </Filter>
          <LineSymbolizer>
            <Stroke>
              <CssParameter name="stroke">#cc0000</CssParameter>
              <CssParameter name="stroke-width">2</CssParameter>
            </Stroke>
          </LineSymbolizer>
        </Rule>
      </FeatureTypeStyle>
    </UserStyle>
  </NamedLayer>
</StyledLayerDescriptor>
