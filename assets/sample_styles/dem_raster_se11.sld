<?xml version="1.0" encoding="UTF-8"?>
<!-- Clean-room OGC SLD 1.1.0 / Symbology Encoding 1.1.0 raster style (Apache-2.0 OR MIT) -->
<sld:StyledLayerDescriptor version="1.1.0"
  xmlns:sld="http://www.opengis.net/sld"
  xmlns:se="http://www.opengis.net/se"
  xmlns:ogc="http://www.opengis.net/ogc">
  <sld:NamedLayer>
    <se:Name>sample_dem</se:Name>
    <sld:UserStyle>
      <se:Name>dem_interpolate_se11</se:Name>
      <se:Description>
        <se:Title>DEM Continuous Color Interpolation (SLD 1.1 / SE 1.1)</se:Title>
        <se:Abstract>Clean-room SE 1.1.0 RasterSymbolizer using se:Interpolate color mapping.</se:Abstract>
      </se:Description>
      <se:FeatureTypeStyle>
        <se:Name>dem_se11_rule</se:Name>
        <se:Rule>
          <se:Name>hypsometric_interpolate</se:Name>
          <se:RasterSymbolizer>
            <se:Opacity>1.0</se:Opacity>
            <se:ColorMap>
              <se:Interpolate fallbackValue="#000000" method="color" mode="linear">
                <se:LookupValue>Rasterdata</se:LookupValue>
                <se:InterpolationPoint>
                  <se:Data>50</se:Data>
                  <se:Value>#2E7D44</se:Value>
                </se:InterpolationPoint>
                <se:InterpolationPoint>
                  <se:Data>400</se:Data>
                  <se:Value>#A2BE60</se:Value>
                </se:InterpolationPoint>
                <se:InterpolationPoint>
                  <se:Data>900</se:Data>
                  <se:Value>#E2C36B</se:Value>
                </se:InterpolationPoint>
                <se:InterpolationPoint>
                  <se:Data>1500</se:Data>
                  <se:Value>#A87044</se:Value>
                </se:InterpolationPoint>
                <se:InterpolationPoint>
                  <se:Data>2100</se:Data>
                  <se:Value>#F5F5F8</se:Value>
                </se:InterpolationPoint>
              </se:Interpolate>
            </se:ColorMap>
          </se:RasterSymbolizer>
        </se:Rule>
      </se:FeatureTypeStyle>
    </sld:UserStyle>
  </sld:NamedLayer>
</sld:StyledLayerDescriptor>
