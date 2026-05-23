<?xml version="1.0" encoding="UTF-8"?>
<StyledLayerDescriptor xmlns="http://www.opengis.net/sld"
                       version="1.0.0">
  <NamedLayer>
    <Name>spec_layer</Name>
    <UserStyle>
      <Name>spec_user_style</Name>
      <Title>Spec-shaped style</Title>
      <Abstract>Canonical NamedLayer + UserStyle skeleton from the SLD 1.0 spec.</Abstract>
      <FeatureTypeStyle>
        <Name>fts_a</Name>
        <Rule>
          <Name>only</Name>
          <PolygonSymbolizer>
            <Fill>
              <CssParameter name="fill">#aabbcc</CssParameter>
            </Fill>
          </PolygonSymbolizer>
        </Rule>
      </FeatureTypeStyle>
    </UserStyle>
  </NamedLayer>
</StyledLayerDescriptor>
