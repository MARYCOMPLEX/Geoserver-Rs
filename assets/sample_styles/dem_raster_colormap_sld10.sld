<?xml version="1.0" encoding="UTF-8"?>
<!-- Clean-room OGC SLD 1.0.0 raster hypsometric colormap style for sample_dem.tif (Apache-2.0 OR MIT) -->
<StyledLayerDescriptor version="1.0.0"
  xmlns="http://www.opengis.net/sld"
  xmlns:ogc="http://www.opengis.net/ogc">
  <NamedLayer>
    <Name>sample_dem</Name>
    <UserStyle>
      <Name>dem_hypsometric_ramp</Name>
      <Title>Digital Elevation Model Hypsometric Ramp (SLD 1.0)</Title>
      <Abstract>Clean-room continuous elevation color ramp with NoData transparency and subtle relief shading.</Abstract>
      <FeatureTypeStyle>
        <Name>dem_raster_style</Name>
        <Rule>
          <Name>elevation_ramp</Name>
          <Title>Elevation (m)</Title>
          <RasterSymbolizer>
            <Opacity>1.0</Opacity>
            <ColorMap type="ramp">
              <ColorMapEntry color="#000000" quantity="-9999" opacity="0.0" label="NoData"/>
              <ColorMapEntry color="#2E7D44" quantity="50" opacity="1.0" label="Lowland Plain (50 m)"/>
              <ColorMapEntry color="#A2BE60" quantity="400" opacity="1.0" label="Foothills (400 m)"/>
              <ColorMapEntry color="#E2C36B" quantity="900" opacity="1.0" label="Upland Basin (900 m)"/>
              <ColorMapEntry color="#A87044" quantity="1500" opacity="1.0" label="Mountain Slope (1500 m)"/>
              <ColorMapEntry color="#F5F5F8" quantity="2100" opacity="1.0" label="Alpine Peak (2100 m)"/>
            </ColorMap>
            <ShadedRelief>
              <BrightnessOnly>false</BrightnessOnly>
              <ReliefFactor>1.5</ReliefFactor>
            </ShadedRelief>
          </RasterSymbolizer>
        </Rule>
      </FeatureTypeStyle>
    </UserStyle>
  </NamedLayer>
</StyledLayerDescriptor>
