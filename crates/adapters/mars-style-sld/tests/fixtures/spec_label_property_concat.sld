<?xml version="1.0" encoding="UTF-8"?>
<StyledLayerDescriptor xmlns="http://www.opengis.net/sld"
                       xmlns:ogc="http://www.opengis.net/ogc"
                       version="1.0.0">
  <NamedLayer>
    <Name>cities</Name>
    <UserStyle>
      <Name>spec_label_property_concat</Name>
      <FeatureTypeStyle>
        <Rule>
          <TextSymbolizer>
            <Label>Name: <ogc:PropertyName>name</ogc:PropertyName> (<ogc:PropertyName>iso</ogc:PropertyName>)</Label>
            <Font>
              <CssParameter name="font-family">DejaVu Sans</CssParameter>
              <CssParameter name="font-size">11</CssParameter>
            </Font>
            <Fill>
              <CssParameter name="fill">#000000</CssParameter>
            </Fill>
          </TextSymbolizer>
        </Rule>
      </FeatureTypeStyle>
    </UserStyle>
  </NamedLayer>
</StyledLayerDescriptor>
