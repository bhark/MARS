<?xml version="1.0" encoding="UTF-8"?>
<StyledLayerDescriptor xmlns="http://www.opengis.net/sld"
                       version="1.0.0">
  <NamedLayer>
    <Name>dem</Name>
    <UserStyle>
      <Name>elevation_ramp</Name>
      <FeatureTypeStyle>
        <Rule>
          <RasterSymbolizer>
            <Opacity>0.85</Opacity>
            <ChannelSelection>
              <GrayChannel>
                <SourceChannelName>1</SourceChannelName>
              </GrayChannel>
            </ChannelSelection>
            <ContrastEnhancement>
              <GammaValue>1.2</GammaValue>
            </ContrastEnhancement>
            <ColorMap type="ramp">
              <ColorMapEntry color="#000080" quantity="0" label="sea"/>
              <ColorMapEntry color="#00ff00" quantity="500" opacity="1.0" label="lowland"/>
              <ColorMapEntry color="#ffffff" quantity="3000" label="peak"/>
            </ColorMap>
          </RasterSymbolizer>
        </Rule>
      </FeatureTypeStyle>
    </UserStyle>
  </NamedLayer>
</StyledLayerDescriptor>
