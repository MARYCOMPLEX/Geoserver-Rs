//! Clean-room synthetic fixture tests for `gs-migrator` (`MIG-01`..`MIG-14`, `R6`, `R7`, `R16`, `LIC-17`).
//!
//! All test fixtures below are authored from scratch from documented public XML/properties
//! schemas without copying any files from legacy GeoServer distributions (`LIC-14`).

use async_trait::async_trait;
use gs_catalog::{
    CatalogRepository, CatalogSnapshot, LayerGroupInfo, LayerGroupMode, LayerGroupTarget,
    LayerInfo, ProjectionPolicy, ResourceInfo, ResourceKind, StoreInfo, StyleInfo, WorkspaceInfo,
};
use gs_crs::CrsRef;
use gs_kernel::{
    GsResult, LayerGroupId, LayerId, MasterKey, RequestContext, ResourceId, RuntimeMode,
    SecretString, StoreId, StyleId, WorkspaceId,
};
use gs_migrator::{
    convert_ftl_to_minijinja, encrypt_cleanroom_crypt1, parse_java_properties, parse_remap_spec,
    DataDirMigrator, FnMasterPasswordProvider, LegacyMigrator, LegacyPasswordScheme,
    LegacyStyleFormat, MigrationOptions, MigrationSeverity, PathRemapper, ServiceKind,
};
use gs_security::{AccessMode, CatalogMode};
use gs_store_api::StoreKind;
use gs_style::StyleFormat;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tempfile::TempDir;

/// Helper to create parent directories and write a UTF-8 fixture file cleanly.
fn write_fixture(root: &Path, rel: &str, content: &str) {
    let full = root.join(rel);
    if let Some(parent) = full.parent() {
        fs::create_dir_all(parent).expect("create fixture parent dir");
    }
    fs::write(&full, content).expect("write fixture file");
}

/// Build a full synthetic clean-room legacy `data_dir` covering MIG-01..MIG-14.
fn build_full_synthetic_data_dir(master_pw: &SecretString) -> TempDir {
    let dir = TempDir::new().expect("create tempdir");
    let root = dir.path();

    // --- 1. Root global, logging, OWS service XMLs (MIG-01) ---
    write_fixture(
        root,
        "global.xml",
        r#"<?xml version="1.0" encoding="UTF-8"?>
<global>
  <settings>
    <id>SettingsInfoImpl-global</id>
    <title>Synthetic GIS Portal</title>
    <charset>UTF-8</charset>
    <numDecimals>6</numDecimals>
    <proxyBaseUrl>https://gis.example.test/geoserver</proxyBaseUrl>
    <useHeadersProxyURL>true</useHeadersProxyURL>
    <verbose>true</verbose>
    <verboseExceptions>false</verboseExceptions>
    <contact>
      <contactOrganization>CleanRoom Mapping Lab</contactOrganization>
      <contactPerson>Ada Lovelace</contactPerson>
      <contactEmail>ops@example.test</contactEmail>
      <addressCity>Beijing</addressCity>
      <addressCountry>CN</addressCountry>
    </contact>
  </settings>
  <jai>
    <tileThreads>7</tileThreads>
  </jai>
  <globalServices>true</globalServices>
  <updateSequence>42</updateSequence>
  <xmlExternalEntitiesEnabled>false</xmlExternalEntitiesEnabled>
</global>"#,
    );

    write_fixture(
        root,
        "logging.xml",
        r#"<logging>
  <level>PRODUCTION_LOGGING.properties</level>
  <location>/var/legacy_gis/logs/service.log</location>
  <stdOutLogging>true</stdOutLogging>
</logging>"#,
    );

    write_fixture(
        root,
        "wms.xml",
        r#"<wms>
  <id>WMSInfoImpl-1</id>
  <enabled>true</enabled>
  <name>WMS</name>
  <title>Synthetic WMS</title>
  <abstrct>Clean-room WMS test service</abstrct>
  <citeCompliant>true</citeCompliant>
  <versions>
    <org.geotools.util.Version><version>1.1.1</version></org.geotools.util.Version>
    <org.geotools.util.Version><version>1.3.0</version></org.geotools.util.Version>
  </versions>
  <keywords><string>WMS</string><string>SYNTHETIC</string></keywords>
  <srs><string>4326</string><string>3857</string><string>4490</string></srs>
  <maxBuffer>25</maxBuffer>
  <maxRequestMemory>65536</maxRequestMemory>
  <maxRenderingTime>60</maxRenderingTime>
  <interpolation>Bilinear</interpolation>
  <watermark>
    <enabled>true</enabled>
    <position>BOT_RIGHT</position>
    <transparency>40</transparency>
    <url>/var/legacy_gis/assets/mark.png</url>
  </watermark>
</wms>"#,
    );

    write_fixture(
        root,
        "wfs.xml",
        r#"<wfs>
  <id>WFSInfoImpl-1</id>
  <enabled>true</enabled>
  <name>WFS</name>
  <title>Synthetic WFS</title>
  <versions>
    <version>1.1.0</version>
    <version>2.0.0</version>
  </versions>
  <maxFeatures>50000</maxFeatures>
  <serviceLevel>TRANSACTIONAL</serviceLevel>
  <featureBounding>true</featureBounding>
</wfs>"#,
    );

    write_fixture(
        root,
        "wcs.xml",
        r#"<wcs>
  <id>WCSInfoImpl-1</id>
  <enabled>true</enabled>
  <name>WCS</name>
  <versions>
    <version>1.1.1</version>
    <version>2.0.1</version>
  </versions>
  <overviewPolicy>QUALITY</overviewPolicy>
  <subsamplingEnabled>true</subsamplingEnabled>
</wcs>"#,
    );

    write_fixture(
        root,
        "wmts.xml",
        r#"<wmts>
  <id>WMTSInfoImpl-1</id>
  <enabled>true</enabled>
  <name>WMTS</name>
  <title>Synthetic WMTS</title>
</wmts>"#,
    );

    // Deprecated/excluded CSW service XML should trigger an Unsupported finding (D-14).
    write_fixture(root, "csw.xml", "<csw><enabled>true</enabled></csw>");

    // --- 2. Global Styles: SLD 1.0, SE 1.1, MapLibre JSON, CSS, YSLD (MIG-03) ---
    write_fixture(
        root,
        "styles/roads.xml",
        r#"<style>
  <id>StyleInfoImpl-roads</id>
  <name>roads</name>
  <format>sld</format>
  <languageVersion><version>1.0.0</version></languageVersion>
  <filename>roads.sld</filename>
</style>"#,
    );
    write_fixture(
        root,
        "styles/roads.sld",
        r#"<?xml version="1.0" encoding="UTF-8"?>
<StyledLayerDescriptor version="1.0.0" xmlns="http://www.opengis.net/sld">
  <NamedLayer>
    <Name>roads</Name>
    <UserStyle>
      <FeatureTypeStyle>
        <Rule>
          <LineSymbolizer>
            <Stroke><CssParameter name="stroke">#112233</CssParameter></Stroke>
          </LineSymbolizer>
          <TextSymbolizer>
            <VendorOption name="followLine">true</VendorOption>
            <VendorOption name="group">yes</VendorOption>
          </TextSymbolizer>
        </Rule>
      </FeatureTypeStyle>
    </UserStyle>
  </NamedLayer>
</StyledLayerDescriptor>"#,
    );

    write_fixture(
        root,
        "styles/buildings_mb.xml",
        r#"<style>
  <id>StyleInfoImpl-mb</id>
  <name>buildings_mb</name>
  <format>mbstyle</format>
  <filename>buildings_mb.json</filename>
</style>"#,
    );
    write_fixture(
        root,
        "styles/buildings_mb.json",
        r##"{"version":8,"name":"buildings","layers":[{"id":"bldg","type":"fill","paint":{"fill-color":"#aaccee"}}]}"##,
    );

    write_fixture(
        root,
        "styles/parcels_css.xml",
        r#"<style>
  <id>StyleInfoImpl-css</id>
  <name>parcels_css</name>
  <format>css</format>
  <filename>parcels.css</filename>
</style>"#,
    );
    write_fixture(
        root,
        "styles/parcels.css",
        "* {\n  fill: #44aa66;\n  stroke: #225533;\n  stroke-width: 1.5;\n}\n",
    );

    write_fixture(
        root,
        "styles/zones_ysld.xml",
        r#"<style>
  <id>StyleInfoImpl-ysld</id>
  <name>zones_ysld</name>
  <format>ysld</format>
  <filename>zones.ysld</filename>
</style>"#,
    );
    write_fixture(
        root,
        "styles/zones.ysld",
        "title: Zones\nfeature-styles:\n  - rules:\n      - symbolizers:\n          - polygon:\n              fill-color: '#cc8844'\n              stroke-color: '#332211'\n",
    );

    // --- 3. Workspaces, Stores (PostGIS w/ crypt1, Shapefile, ImageMosaic), Layers, SQL View ---
    write_fixture(
        root,
        "workspaces/default.xml",
        "<workspace><id>WorkspaceInfoImpl-city</id><name>city</name></workspace>",
    );
    write_fixture(
        root,
        "workspaces/city/workspace.xml",
        "<workspace><id>WorkspaceInfoImpl-city</id><name>city</name><isolated>false</isolated></workspace>",
    );
    write_fixture(
        root,
        "workspaces/city/namespace.xml",
        "<namespace><id>NamespaceInfoImpl-city</id><prefix>city</prefix><uri>https://example.test/ns/city</uri></namespace>",
    );

    // Encrypted PostGIS store credential using clean-room crypt1 envelope (MIG-04, R7).
    let encrypted_pg_pw =
        encrypt_cleanroom_crypt1("s3cr3t_db_pass!", master_pw, [7u8; 16], [9u8; 12])
            .expect("encrypt fixture password");
    write_fixture(
        root,
        "workspaces/city/pg_main/datastore.xml",
        &format!(
            r#"<dataStore>
  <id>DataStoreInfoImpl-pg</id>
  <name>pg_main</name>
  <type>PostGIS</type>
  <enabled>true</enabled>
  <description>Primary city PostGIS database</description>
  <connectionParameters>
    <entry key="dbtype">postgis</entry>
    <entry key="host">db.internal</entry>
    <entry key="port">5432</entry>
    <entry key="database">citygis</entry>
    <entry key="schema">public</entry>
    <entry key="user">gis_reader</entry>
    <entry key="passwd">{encrypted_pg_pw}</entry>
  </connectionParameters>
</dataStore>"#
        ),
    );

    // SQL View featuretype (MIG-10, R16): one valid regex param + one missing regex validator (triggers warning!).
    write_fixture(
        root,
        "workspaces/city/pg_main/active_roads/featuretype.xml",
        r#"<featureType>
  <id>FeatureTypeInfoImpl-roads</id>
  <name>active_roads</name>
  <nativeName>active_roads</nativeName>
  <title>Active City Roads</title>
  <abstract>Parameterized SQL view of active roads</abstract>
  <keywords><string>roads</string><string>transport</string></keywords>
  <nativeCRS>GEOGCS["WGS 84",DATUM["WGS_1984",SPHEROID["WGS 84",6378137,298.257223563]],PRIMEM["Greenwich",0],UNIT["degree",0.0174532925199433],AUTHORITY["EPSG","4326"]]</nativeCRS>
  <srs>EPSG:4326</srs>
  <projectionPolicy>FORCE_DECLARED</projectionPolicy>
  <nativeBoundingBox>
    <minx>115.5</minx><maxx>117.5</maxx><miny>39.4</miny><maxy>41.1</maxy>
    <crs>EPSG:4326</crs>
  </nativeBoundingBox>
  <latLonBoundingBox>
    <minx>115.5</minx><maxx>117.5</maxx><miny>39.4</miny><maxy>41.1</maxy>
    <crs>EPSG:4326</crs>
  </latLonBoundingBox>
  <internationalTitle>
    <entry key="en">Active City Roads</entry>
    <entry key="zh">城市在用道路</entry>
  </internationalTitle>
  <metadata>
    <entry key="JDBC_VIRTUAL_TABLE">
      <virtualTable>
        <name>active_roads</name>
        <sql>SELECT id, name, geom FROM roads WHERE status = %status% AND class_id = %cls%</sql>
        <escapeSql>false</escapeSql>
        <keyColumn>id</keyColumn>
        <geometry>
          <name>geom</name>
          <type>LineString</type>
          <srid>4326</srid>
        </geometry>
        <parameter>
          <name>status</name>
          <defaultValue>open</defaultValue>
          <regexpValidator>^[a-z]+$</regexpValidator>
        </parameter>
        <parameter>
          <name>cls</name>
          <defaultValue>1</defaultValue>
          <regexpValidator></regexpValidator>
        </parameter>
      </virtualTable>
    </entry>
    <entry key="time">
      <dimensionInfo>
        <enabled>true</enabled>
        <attribute>updated_at</attribute>
        <presentation>LIST</presentation>
        <units>ISO8601</units>
        <defaultValue><strategy>MAXIMUM</strategy></defaultValue>
        <nearestMatchEnabled>true</nearestMatchEnabled>
      </dimensionInfo>
    </entry>
  </metadata>
  <enabled>true</enabled>
  <advertised>true</advertised>
</featureType>"#,
    );

    write_fixture(
        root,
        "workspaces/city/pg_main/active_roads/layer.xml",
        r#"<layer>
  <id>LayerInfoImpl-roads</id>
  <name>active_roads</name>
  <type>VECTOR</type>
  <defaultStyle><id>StyleInfoImpl-roads</id></defaultStyle>
  <styles>
    <style><id>StyleInfoImpl-mb</id></style>
  </styles>
  <enabled>true</enabled>
  <advertised>true</advertised>
  <queryable>true</queryable>
</layer>"#,
    );

    // Shapefile store with path remapping target (MIG-12).
    write_fixture(
        root,
        "workspaces/city/shp_parcels/datastore.xml",
        r#"<dataStore>
  <id>DataStoreInfoImpl-shp</id>
  <name>shp_parcels</name>
  <type>Shapefile</type>
  <enabled>true</enabled>
  <connectionParameters>
    <entry key="url">file:///var/legacy_gis/vectors/parcels.shp</entry>
    <entry key="charset">UTF-8</entry>
  </connectionParameters>
</dataStore>"#,
    );
    write_fixture(
        root,
        "workspaces/city/shp_parcels/parcels/featuretype.xml",
        r#"<featureType>
  <id>FeatureTypeInfoImpl-parcels</id>
  <name>parcels</name>
  <nativeName>parcels</nativeName>
  <srs>EPSG:4490</srs>
  <projectionPolicy>REPROJECT_TO_DECLARED</projectionPolicy>
  <enabled>true</enabled>
</featureType>"#,
    );
    write_fixture(
        root,
        "workspaces/city/shp_parcels/parcels/layer.xml",
        r#"<layer>
  <id>LayerInfoImpl-parcels</id>
  <name>parcels</name>
  <type>VECTOR</type>
  <defaultStyle><id>StyleInfoImpl-css</id></defaultStyle>
  <enabled>true</enabled>
</layer>"#,
    );

    // ImageMosaic coverage store + .properties directory (MIG-09).
    write_fixture(
        root,
        "workspaces/city/sat_mosaic/coveragestore.xml",
        r#"<coverageStore>
  <id>CoverageStoreInfoImpl-mosaic</id>
  <name>sat_mosaic</name>
  <type>ImageMosaic</type>
  <enabled>true</enabled>
  <url>file:data/mosaics/sentinel_series</url>
</coverageStore>"#,
    );
    write_fixture(
        root,
        "workspaces/city/sat_mosaic/sentinel/coverage.xml",
        r#"<coverage>
  <id>CoverageInfoImpl-sentinel</id>
  <name>sentinel</name>
  <nativeName>sentinel_series</nativeName>
  <title>Sentinel Time Series</title>
  <srs>EPSG:3857</srs>
  <enabled>true</enabled>
</coverage>"#,
    );
    write_fixture(
        root,
        "workspaces/city/sat_mosaic/sentinel/layer.xml",
        r#"<layer>
  <id>LayerInfoImpl-sentinel</id>
  <name>sentinel</name>
  <type>RASTER</type>
  <enabled>true</enabled>
</layer>"#,
    );
    write_fixture(
        root,
        "data/mosaics/sentinel_series/sentinel_series.properties",
        "Name=sentinel_series\nLevels=10.0,10.0 20.0,20.0\nLevelsNum=2\nEnvelope2D=12800000.0,4800000.0 13000000.0,5000000.0\nLocationAttribute=location\nAbsolutePath=false\nCaching=true\nHeterogeneous=true\nFootprintBehavior=Transparent\nSortBy=ingestion D\nTimeAttribute=ingestion\n",
    );
    write_fixture(
        root,
        "data/mosaics/sentinel_series/indexer.properties",
        "Schema=*the_geom:Polygon,location:String,ingestion:java.util.Date\nPropertyCollectors=TimestampFileNameExtractorSPI[timeregex](ingestion)\nTimeAttribute=ingestion\nWildcard=*.tif\nRecursive=true\n",
    );
    write_fixture(
        root,
        "data/mosaics/sentinel_series/timeregex.properties",
        "regex=[0-9]{8}T[0-9]{6}Z\nformat=yyyyMMdd'T'HHmmss'Z'\n",
    );

    // --- 4. LayerGroup (MIG-02) ---
    write_fixture(
        root,
        "layergroups/city_basemap.xml",
        r#"<layerGroup>
  <id>LayerGroupInfoImpl-basemap</id>
  <name>city_basemap</name>
  <mode>NAMED</mode>
  <title>City Basemap</title>
  <publishables>
    <published type="layer"><id>LayerInfoImpl-sentinel</id></published>
    <published type="layer"><id>LayerInfoImpl-roads</id></published>
  </publishables>
  <styles>
    <style/>
    <style><id>StyleInfoImpl-roads</id></style>
  </styles>
  <bounds>
    <minx>115.5</minx><maxx>117.5</maxx><miny>39.4</miny><maxy>41.1</maxy>
    <crs>EPSG:4326</crs>
  </bounds>
  <enabled>true</enabled>
  <advertised>true</advertised>
</layerGroup>"#,
    );

    // --- 5. Security files: properties + users.xml + roles.xml + keystore (MIG-04..06, R7) ---
    write_fixture(
        root,
        "security/layers.properties",
        "# Layer ACL rules\nmode=CHALLENGE\ncity.active_roads.r=*\ncity.active_roads.w=ROLE_EDITOR,ADMIN\ncity.*.a=ADMIN\n*.*.r=*\n",
    );
    write_fixture(
        root,
        "security/services.properties",
        "# Service ACL rules\nwfs.Transaction=ROLE_EDITOR,ADMIN\nwms.*=*\n",
    );
    write_fixture(
        root,
        "security/rest.properties",
        "/**;GET=ADMIN\n/**;POST,PUT,DELETE=ADMIN\n",
    );
    write_fixture(
        root,
        "security/usergroup/default/users.xml",
        r#"<?xml version="1.0" encoding="UTF-8"?>
<userRegistry version="1.0">
  <users>
    <user name="admin" password="digest1:SyntheticSaltedHashBase64==" enabled="true">
      <property name="email">admin@example.test</property>
    </user>
    <user name="editor" password="crypt1:SyntheticLegacyCryptBlob==" enabled="true"/>
    <user name="legacy_pbe" password="pbe:SyntheticLegacyPbeBlob==" enabled="true"/>
  </users>
  <groups>
    <group name="gis_editors" enabled="true">
      <member username="editor"/>
    </group>
  </groups>
</userRegistry>"#,
    );
    write_fixture(
        root,
        "security/role/default/roles.xml",
        r#"<?xml version="1.0" encoding="UTF-8"?>
<roleRegistry version="1.0">
  <roleList>
    <role id="ADMIN"/>
    <role id="ROLE_VIEWER"/>
    <role id="ROLE_EDITOR" parentID="ROLE_VIEWER"/>
  </roleList>
  <userList>
    <userRoles username="admin">
      <roleRef roleID="ADMIN"/>
    </userRoles>
    <userRoles username="editor">
      <roleRef roleID="ROLE_EDITOR"/>
    </userRoles>
  </userList>
  <groupList>
    <groupRoles groupname="gis_editors">
      <roleRef roleID="ROLE_EDITOR"/>
    </groupRoles>
  </groupList>
</roleRegistry>"#,
    );
    write_fixture(
        root,
        "security/geoserver.jceks",
        "SYNTHETIC-JCEKS-PLACEHOLDER",
    );

    // --- 6. GWC config (MIG-08) ---
    write_fixture(
        root,
        "gwc-gs.xml",
        r#"<GeoServerGWCConfig>
  <directWMSIntegrationEnabled>true</directWMSIntegrationEnabled>
  <TMSEnabled>true</TMSEnabled>
  <metaTilingX>3</metaTilingX>
  <metaTilingY>3</metaTilingY>
  <gutter>16</gutter>
  <defaultCachingGridSetIds>
    <string>EPSG:4326</string>
    <string>EPSG:900913</string>
  </defaultCachingGridSetIds>
  <defaultVectorCacheFormats>
    <string>image/png</string>
    <string>application/vnd.mapbox-vector-tile</string>
  </defaultVectorCacheFormats>
</GeoServerGWCConfig>"#,
    );
    write_fixture(
        root,
        "gwc/geowebcache.xml",
        r#"<gwcConfiguration>
  <gridSets>
    <gridSet>
      <name>CGCS2000_TIANDITU</name>
      <srs><number>4490</number></srs>
      <extent><coords><double>-180.0</double><double>-90.0</double><double>180.0</double><double>90.0</double></coords></extent>
      <alignTopLeft>true</alignTopLeft>
      <resolutions><double>0.703125</double><double>0.3515625</double></resolutions>
      <tileHeight>256</tileHeight>
      <tileWidth>256</tileWidth>
    </gridSet>
  </gridSets>
</gwcConfiguration>"#,
    );
    write_fixture(
        root,
        "gwc-layers/LayerInfoImpl-roads.xml",
        r#"<GeoServerTileLayer>
  <id>LayerInfoImpl-roads</id>
  <enabled>true</enabled>
  <inMemoryCached>true</inMemoryCached>
  <name>city:active_roads</name>
  <mimeFormats>
    <string>image/png</string>
    <string>application/vnd.mapbox-vector-tile</string>
  </mimeFormats>
  <gridSubsets>
    <gridSubset>
      <gridSetName>EPSG:900913</gridSetName>
      <zoomStart>0</zoomStart>
      <zoomStop>18</zoomStop>
    </gridSubset>
  </gridSubsets>
  <metaWidthHeight><int>3</int><int>3</int></metaWidthHeight>
  <expireCache>3600</expireCache>
  <expireClients>600</expireClients>
  <gutter>12</gutter>
  <parameterFilters>
    <styleParameterFilter>
      <key>STYLES</key>
      <defaultValue>roads</defaultValue>
      <values><string>roads</string><string>buildings_mb</string></values>
    </styleParameterFilter>
  </parameterFilters>
</GeoServerTileLayer>"#,
    );

    // --- 7. FreeMarker .ftl templates: one clean, one with untranslatable directives (MIG-11, R6) ---
    write_fixture(
        root,
        "workspaces/city/pg_main/active_roads/content.ftl",
        r#"<#-- GetFeatureInfo table -->
<table>
<#list features as feature>
  <tr>
    <td>${feature.name.value!"Unknown"}</td>
    <td>${feature.status.value?upper_case}</td>
    <#if feature.speed.value?? && feature.speed.value gt 60>
      <td>Fast</td>
    <#else>
      <td>Normal</td>
    </#if>
  </tr>
</#list>
</table>"#,
    );

    write_fixture(
        root,
        "workspaces/city/shp_parcels/parcels/content.ftl",
        r#"<#macro renderRow item>
  <div>${item.label?eval}</div>
</#macro>
<#list features as f>
  <@renderRow f/>
</#list>"#,
    );

    dir
}

#[tokio::test]
async fn full_synthetic_dry_run_migration_and_report_accuracy() {
    let master_pw = SecretString::from("legacy-master-pass-2026");
    let fixture = build_full_synthetic_data_dir(&master_pw);

    let prompt_calls = Arc::new(AtomicUsize::new(0));
    let prompt_calls_clone = Arc::clone(&prompt_calls);
    let pw_clone = master_pw.clone();
    let provider = Arc::new(FnMasterPasswordProvider::new(move |ctx| {
        prompt_calls_clone.fetch_add(1, Ordering::SeqCst);
        assert_eq!(ctx.param_key, "passwd");
        assert_eq!(ctx.scheme, LegacyPasswordScheme::Crypt1);
        Ok(Some(pw_clone.clone()))
    }));

    let target_key = MasterKey::generate("rs-primary");
    let migrator = DataDirMigrator::new()
        .with_master_password_provider(provider)
        .with_target_master_key(target_key.clone());

    let options = MigrationOptions::new(fixture.path())
        .with_dry_run(true)
        .with_remap_spec("/var/legacy_gis=/srv/geoserver_rs")
        .expect("parse remap spec")
        .with_remap_spec("data/mosaics=/srv/geoserver_rs/mosaics")
        .expect("parse mosaic remap spec");

    let bundle = migrator.plan(&options).expect("plan succeeds");
    let report = &bundle.report;

    // Verify exact summary counts.
    assert!(report.dry_run);
    assert_eq!(report.workspaces_imported, 1);
    assert_eq!(report.stores_imported, 3);
    assert_eq!(report.layers_imported, 3);
    assert_eq!(report.layer_groups_imported, 1);
    assert_eq!(report.styles_imported, 4); // sld, mbstyle, css, ysld
    assert_eq!(report.service_configs_imported, 4); // wms, wfs, wcs, wmts
    assert_eq!(report.users_imported, 3);
    assert_eq!(report.roles_imported, 3);
    assert_eq!(report.gwc_layers_imported, 1);
    assert_eq!(report.gwc_gridsets_imported, 1);
    assert_eq!(report.sql_views_imported, 1);
    assert_eq!(report.mosaics_imported, 1);
    assert_eq!(report.templates_converted, 2);
    assert_eq!(report.templates_with_warnings, 1);
    assert_eq!(report.encrypted_secrets_decrypted, 1);
    assert_eq!(report.encrypted_secrets_locked, 0);
    assert_eq!(report.errors_count, 0);

    // Master-password hook was invoked lazily exactly once when encountering encrypted PostGIS passwd!
    assert_eq!(prompt_calls.load(Ordering::SeqCst), 1);

    // Verify Global & Logging & Services (MIG-01).
    let global = bundle.global_settings.as_ref().expect("global.xml parsed");
    assert_eq!(global.title.as_deref(), Some("Synthetic GIS Portal"));
    assert_eq!(global.num_decimals, 6);
    assert_eq!(global.update_sequence, 42);
    assert_eq!(
        global.contact.organization.as_deref(),
        Some("CleanRoom Mapping Lab")
    );

    let logging = bundle.logging.as_ref().expect("logging.xml parsed");
    assert_eq!(logging.mapped_level, "warn");
    assert_eq!(
        logging.location.as_deref(),
        Some("/srv/geoserver_rs/logs/service.log")
    );

    assert!(bundle
        .service_configs
        .iter()
        .any(|s| s.service == ServiceKind::Wms && s.cite_compliant));
    // CSW + WCS 1.1.1 both produce Unsupported findings (D-14).
    assert!(report
        .unsupported_items()
        .any(|f| f.message.contains("CSW 2.0.2")));
    assert!(report
        .unsupported_items()
        .any(|f| f.message.contains("WCS 1.x")));

    // Verify Workspace, Stores, Path Remapping, Secret Re-encryption (MIG-02, MIG-04, MIG-12).
    assert!(bundle.workspaces[0].is_default);
    assert_eq!(
        bundle.workspaces[0].namespace_uri,
        "https://example.test/ns/city"
    );

    let pg_store = bundle
        .stores
        .iter()
        .find(|s| s.name == "pg_main")
        .expect("pg_main store");
    assert_eq!(pg_store.store_type, "postgis");
    assert_eq!(pg_store.kind, StoreKind::Vector);
    let reencrypted_pw = pg_store.connection_params["passwd"]
        .as_str()
        .expect("passwd string");
    assert!(MasterKey::is_encrypted(reencrypted_pw));
    let decrypted_back = target_key
        .decrypt_str(reencrypted_pw)
        .expect("decrypt re-encrypted passwd");
    assert_eq!(decrypted_back.expose_secret(), "s3cr3t_db_pass!");

    let shp_store = bundle
        .stores
        .iter()
        .find(|s| s.name == "shp_parcels")
        .expect("shp_parcels store");
    assert_eq!(
        shp_store.connection_params["url"].as_str(),
        Some("file:///srv/geoserver_rs/vectors/parcels.shp")
    );
    assert!(report
        .applied_path_remappings
        .iter()
        .any(|r| r.entity == "store:city/shp_parcels"
            && r.remapped == "file:///srv/geoserver_rs/vectors/parcels.shp"));

    // Verify SQL View & R16 validator warning (MIG-10, R16).
    let roads_res = bundle
        .resources
        .iter()
        .find(|r| r.name == "active_roads")
        .expect("active_roads resource");
    assert_eq!(roads_res.kind, ResourceKind::Vector);
    assert_eq!(roads_res.projection_policy, ProjectionPolicy::ForceDeclared);
    assert_eq!(roads_res.declared_crs, CrsRef::epsg(4326));
    assert_eq!(roads_res.dimensions.len(), 1);
    assert_eq!(roads_res.dimensions[0].name, "time");
    let sql_view = roads_res.sql_view.as_ref().expect("sql view parsed");
    assert_eq!(sql_view.geometry_column.as_deref(), Some("geom"));
    assert_eq!(sql_view.geometry_srid, Some(4326));
    assert_eq!(sql_view.params.len(), 2);
    assert!(report.warnings().any(|f| f
        .message
        .contains("SQL View parameter 'cls' has no regexpValidator")));

    // Verify ImageMosaic (MIG-09).
    assert_eq!(bundle.mosaics.len(), 1);
    let mosaic = &bundle.mosaics[0];
    assert_eq!(mosaic.mosaic_name, "sentinel_series");
    assert_eq!(mosaic.levels.len(), 2);
    assert_eq!(mosaic.time_attribute.as_deref(), Some("ingestion"));
    assert_eq!(mosaic.regex_collectors.len(), 1);

    // Verify Styles & CSS/YSLD warnings (MIG-03).
    assert!(bundle
        .styles
        .iter()
        .any(|s| s.style.name == "roads" && s.style.format == StyleFormat::Sld10));
    assert!(bundle
        .styles
        .iter()
        .any(|s| s.style.name == "buildings_mb" && s.style.format == StyleFormat::MaplibreJson));
    assert!(bundle
        .styles
        .iter()
        .any(|s| s.style.name == "parcels_css" && s.legacy_format == LegacyStyleFormat::Css));
    assert!(bundle
        .styles
        .iter()
        .any(|s| s.style.name == "zones_ysld" && s.legacy_format == LegacyStyleFormat::Ysld));
    assert!(report
        .warnings()
        .any(|f| f.entity == "style:parcels_css" && f.message.contains("GeoServer CSS")));
    assert!(report
        .warnings()
        .any(|f| f.entity == "style:zones_ysld" && f.message.contains("YSLD")));

    // Verify Layer -> Style & Layer -> GWC attachment & LayerGroup resolution (MIG-02, MIG-08).
    let roads_layer = bundle
        .layers
        .iter()
        .find(|l| l.name == "active_roads")
        .expect("active_roads layer");
    assert!(roads_layer.default_style_id.is_some());
    assert_eq!(roads_layer.alternate_style_ids.len(), 1);
    assert!(roads_layer.tile_cache_config.is_some());
    assert_eq!(
        roads_layer.localized_titles.get("zh").map(String::as_str),
        Some("城市在用道路")
    );

    let lg = &bundle.layer_groups[0];
    assert_eq!(lg.name, "city_basemap");
    assert_eq!(lg.mode, LayerGroupMode::Named);
    assert_eq!(lg.items.len(), 2);
    assert!(matches!(
        lg.items[1],
        LayerGroupTarget::Layer {
            override_style_id: Some(_),
            ..
        }
    ));

    // Verify Security: ACL rules + CatalogMode + legacy password hash prefixes tagged for re-hash (MIG-05, MIG-06, R7).
    assert_eq!(bundle.security.catalog_mode, CatalogMode::Challenge);
    assert!(bundle
        .security
        .acl_rules
        .iter()
        .any(|r| r.workspace_match.as_deref() == Some("city")
            && r.layer_match.as_deref() == Some("active_roads")
            && r.access_mode == AccessMode::Write
            && r.role_match.as_deref() == Some("ROLE_EDITOR")));
    assert!(bundle
        .security
        .acl_rules
        .iter()
        .any(|r| r.service_match.as_deref() == Some("WFS")
            && r.operation_match.as_deref() == Some("Transaction")
            && r.access_mode == AccessMode::Write));
    assert!(bundle
        .security
        .acl_rules
        .iter()
        .any(|r| r.service_match.as_deref() == Some("REST")));

    let admin_user = bundle
        .security
        .users
        .iter()
        .find(|u| u.username == "admin")
        .expect("admin user");
    assert_eq!(admin_user.password.scheme, LegacyPasswordScheme::Digest1);
    assert_eq!(
        admin_user.password.raw_prefixed_hash,
        "digest1:SyntheticSaltedHashBase64=="
    );
    assert!(admin_user.password.needs_rehash_on_login);
    assert_eq!(admin_user.password.target_algorithm, "argon2id");
    assert_eq!(admin_user.roles, vec!["ADMIN"]);

    let editor_user = bundle
        .security
        .users
        .iter()
        .find(|u| u.username == "editor")
        .expect("editor user");
    assert_eq!(editor_user.password.scheme, LegacyPasswordScheme::Crypt1);
    assert!(editor_user.password.needs_rehash_on_login);
    assert_eq!(editor_user.groups, vec!["gis_editors"]);

    let pbe_user = bundle
        .security
        .users
        .iter()
        .find(|u| u.username == "legacy_pbe")
        .expect("legacy_pbe user");
    assert_eq!(pbe_user.password.scheme, LegacyPasswordScheme::Pbe);
    assert!(pbe_user.password.needs_rehash_on_login);

    // Verify GWC EPSG:900913 -> EPSG:3857 normalization & custom gridset (MIG-08).
    let gwc_global = bundle.gwc.global_config.as_ref().expect("gwc-gs.xml");
    assert!(gwc_global
        .default_gridset_ids
        .contains(&"EPSG:3857".to_owned()));
    assert_eq!(bundle.gwc.gridsets[0].name, "CGCS2000_TIANDITU");
    assert_eq!(bundle.gwc.gridsets[0].crs, "EPSG:4490");

    // Verify FreeMarker -> MiniJinja conversion (MIG-11, R6).
    let clean_tpl = bundle
        .templates
        .iter()
        .find(|t| t.source_path.contains("active_roads"))
        .expect("clean template");
    assert!(clean_tpl.minijinja_syntax_valid);
    assert!(clean_tpl.untranslatable_directives.is_empty());
    assert!(clean_tpl
        .converted_minijinja
        .contains("{% for feature in features %}"));
    assert!(clean_tpl
        .converted_minijinja
        .contains("feature.status.value | upper"));

    let macro_tpl = bundle
        .templates
        .iter()
        .find(|t| t.source_path.contains("parcels"))
        .expect("macro template");
    assert!(!macro_tpl.untranslatable_directives.is_empty());
    assert!(report
        .unsupported_items()
        .any(|f| f.message.contains("<#macro")));
    assert!(report
        .unsupported_items()
        .any(|f| f.message.contains("?eval")));

    // Verify trait `LegacyMigrator::migrate` returns identical report counts.
    let via_trait = migrator.migrate(&options).await.expect("trait migrate");
    assert_eq!(via_trait.workspaces_imported, report.workspaces_imported);
    assert_eq!(via_trait.layers_imported, report.layers_imported);
    assert_eq!(via_trait.acl_rules_imported, report.acl_rules_imported);
}

#[tokio::test]
async fn missing_master_password_emits_warning_and_redacts_secret() {
    let pw = SecretString::from("never-supplied");
    let fixture = build_full_synthetic_data_dir(&pw);

    let migrator = DataDirMigrator::new();
    let options = MigrationOptions::new(fixture.path()).with_dry_run(true);
    let bundle = migrator
        .plan(&options)
        .expect("plan succeeds without panic");

    assert_eq!(bundle.report.encrypted_secrets_decrypted, 0);
    assert_eq!(bundle.report.encrypted_secrets_locked, 1);
    assert!(bundle.report.warnings().any(|f| {
        f.entity == "store:city/pg_main" && f.message.contains("requires legacy master password")
    }));

    let pg = bundle
        .stores
        .iter()
        .find(|s| s.name == "pg_main")
        .expect("pg_main");
    assert_eq!(
        pg.connection_params["passwd"].as_str(),
        Some(gs_kernel::REDACTED_MARKER)
    );
}

/// In-memory [`CatalogRepository`] stub verifying dry_run vs apply persistence order.
#[derive(Default)]
struct RecordingRepo {
    ops: Mutex<Vec<String>>,
}

#[async_trait]
impl CatalogRepository for RecordingRepo {
    async fn load_full_snapshot(&self) -> GsResult<CatalogSnapshot> {
        Ok(CatalogSnapshot::default())
    }
    async fn current_revision(&self) -> GsResult<u64> {
        Ok(1)
    }
    async fn upsert_workspace(&self, _ctx: &RequestContext, ws: &WorkspaceInfo) -> GsResult<u64> {
        self.ops.lock().unwrap().push(format!("ws:{}", ws.name));
        Ok(1)
    }
    async fn delete_workspace(&self, _ctx: &RequestContext, _id: WorkspaceId) -> GsResult<u64> {
        Ok(1)
    }
    async fn upsert_store(&self, _ctx: &RequestContext, store: &StoreInfo) -> GsResult<u64> {
        self.ops
            .lock()
            .unwrap()
            .push(format!("store:{}", store.name));
        Ok(1)
    }
    async fn delete_store(&self, _ctx: &RequestContext, _id: StoreId) -> GsResult<u64> {
        Ok(1)
    }
    async fn upsert_resource(&self, _ctx: &RequestContext, res: &ResourceInfo) -> GsResult<u64> {
        self.ops
            .lock()
            .unwrap()
            .push(format!("resource:{}", res.name));
        Ok(1)
    }
    async fn delete_resource(&self, _ctx: &RequestContext, _id: ResourceId) -> GsResult<u64> {
        Ok(1)
    }
    async fn upsert_layer(&self, _ctx: &RequestContext, layer: &LayerInfo) -> GsResult<u64> {
        self.ops
            .lock()
            .unwrap()
            .push(format!("layer:{}", layer.name));
        Ok(1)
    }
    async fn delete_layer(&self, _ctx: &RequestContext, _id: LayerId) -> GsResult<u64> {
        Ok(1)
    }
    async fn upsert_layer_group(
        &self,
        _ctx: &RequestContext,
        group: &LayerGroupInfo,
    ) -> GsResult<u64> {
        self.ops
            .lock()
            .unwrap()
            .push(format!("group:{}", group.name));
        Ok(1)
    }
    async fn delete_layer_group(&self, _ctx: &RequestContext, _id: LayerGroupId) -> GsResult<u64> {
        Ok(1)
    }
    async fn upsert_style(&self, _ctx: &RequestContext, style: &StyleInfo) -> GsResult<u64> {
        self.ops
            .lock()
            .unwrap()
            .push(format!("style:{}", style.name));
        Ok(1)
    }
    async fn delete_style(&self, _ctx: &RequestContext, _id: StyleId) -> GsResult<u64> {
        Ok(1)
    }
}

#[tokio::test]
async fn dry_run_does_not_write_and_non_dry_run_persists_in_dependency_order() {
    let pw = SecretString::from("pw");
    let fixture = build_full_synthetic_data_dir(&pw);
    let repo = Arc::new(RecordingRepo::default());
    let migrator = DataDirMigrator::new().with_target_repository(
        repo.clone(),
        RequestContext::system(RuntimeMode::ServerHeadless),
    );

    // dry_run=true writes zero records.
    let dry_opts = MigrationOptions::new(fixture.path())
        .with_dry_run(true)
        .with_legacy_master_password(pw.clone());
    let dry_report = migrator.migrate(&dry_opts).await.expect("dry run ok");
    assert!(dry_report.dry_run);
    assert!(repo.ops.lock().unwrap().is_empty());

    // dry_run=false writes workspaces -> styles -> stores -> resources -> layers -> groups.
    let apply_opts = MigrationOptions::new(fixture.path())
        .with_dry_run(false)
        .with_legacy_master_password(pw);
    let apply_report = migrator.migrate(&apply_opts).await.expect("apply ok");
    assert!(!apply_report.dry_run);

    let ops = repo.ops.lock().unwrap().clone();
    assert_eq!(ops.first().map(String::as_str), Some("ws:city"));
    let first_style = ops.iter().position(|o| o.starts_with("style:")).unwrap();
    let first_store = ops.iter().position(|o| o.starts_with("store:")).unwrap();
    let first_res = ops.iter().position(|o| o.starts_with("resource:")).unwrap();
    let first_layer = ops.iter().position(|o| o.starts_with("layer:")).unwrap();
    let first_group = ops.iter().position(|o| o.starts_with("group:")).unwrap();
    assert!(first_style < first_store);
    assert!(first_store < first_res);
    assert!(first_res < first_layer);
    assert!(first_layer < first_group);
}

#[test]
fn xxe_doctype_and_path_traversal_are_safely_rejected_without_panic() {
    let dir = TempDir::new().expect("tempdir");
    // Malicious XXE DOCTYPE in global.xml
    write_fixture(
        dir.path(),
        "global.xml",
        "<!DOCTYPE foo [<!ENTITY xxe SYSTEM \"file:///etc/passwd\">]><global><title>&xxe;</title></global>",
    );
    // Malicious path traversal in styles/evil.xml
    write_fixture(
        dir.path(),
        "styles/evil.xml",
        "<style><name>evil</name><format>sld</format><filename>../../secret.sld</filename></style>",
    );

    let migrator = DataDirMigrator::new();
    let opts = MigrationOptions::new(dir.path());
    let bundle = migrator
        .plan(&opts)
        .expect("plan handles malformed files gracefully");

    assert!(bundle.global_settings.is_none());
    assert_eq!(bundle.styles.len(), 0);
    assert_eq!(bundle.report.errors_count, 2);
    assert!(bundle
        .report
        .errors()
        .any(|f| f.message.contains("DOCTYPE")));
    assert!(bundle
        .report
        .errors()
        .any(|f| f.message.contains("path traversal")));
}

#[test]
fn path_remapper_longest_prefix_and_file_uri_semantics() {
    let (k1, v1) = parse_remap_spec("/var/gis=/data/base").expect("valid spec");
    let (k2, v2) = parse_remap_spec("/var/gis/rasters=/fast_ssd/rasters").expect("valid spec");
    assert!(parse_remap_spec("no_equals_sign").is_err());
    assert!(parse_remap_spec("=/target").is_err());

    let mut map = BTreeMap::new();
    map.insert(k1, v1);
    map.insert(k2, v2);
    let remapper = PathRemapper::from_map(&map);

    assert_eq!(
        remapper.remap("/var/gis/rasters/dem.tif").as_deref(),
        Some("/fast_ssd/rasters/dem.tif")
    );
    assert_eq!(
        remapper
            .remap("file:///var/gis/vectors/roads.shp")
            .as_deref(),
        Some("file:///data/base/vectors/roads.shp")
    );
    // Boundary check: `/var/gis_other` must NOT match `/var/gis`.
    assert_eq!(remapper.remap("/var/gis_other/a.shp"), None);
}

#[test]
fn java_properties_escapes_and_continuations() {
    let raw =
        "# comment\n! alt comment\nkey\\=one = alpha\\\n   beta\nws.layer.r: ROLE_A, ROLE_B\n";
    let parsed = parse_java_properties(raw);
    assert_eq!(
        parsed,
        vec![
            ("key=one".to_owned(), "alphabeta".to_owned()),
            ("ws.layer.r".to_owned(), "ROLE_A, ROLE_B".to_owned()),
        ]
    );
}

#[test]
fn freemarker_converter_renders_with_minijinja_and_flags_unsupported() {
    let ftl = r#"<ul>
<#list features as f>
  <#if f.code!="SKIP">
  <li>${f.name!"N/A"} (${f.code?lower_case?trim})</li>
  </#if>
</#list>
</ul>"#;
    let conv = convert_ftl_to_minijinja("content.ftl", ftl);
    assert!(
        conv.minijinja_syntax_valid,
        "err={:?}",
        conv.minijinja_error
    );
    assert!(conv.untranslatable_directives.is_empty());

    // Actually execute the converted template in MiniJinja to verify runtime correctness!
    let mut env = minijinja::Environment::new();
    env.add_template("content", &conv.converted_minijinja)
        .expect("compile converted minijinja");
    let rendered = env
        .get_template("content")
        .unwrap()
        .render(minijinja::context! {
            features => vec![
                serde_json::json!({"name": "Main St", "code": "  HWY1  "}),
                serde_json::json!({"code": " RD2 "}),
            ]
        })
        .expect("render converted minijinja");
    assert!(rendered.contains("Main St (hwy1)"));
    assert!(rendered.contains("N/A (rd2)"));

    // Untranslatable directives are listed with line numbers.
    let complex = "<#switch x>\n<#case 1>one\n</#switch>\n${val?js_string}";
    let conv2 = convert_ftl_to_minijinja("complex.ftl", complex);
    assert!(conv2.untranslatable_directives.len() >= 3);
    assert!(conv2
        .untranslatable_directives
        .iter()
        .any(|d| d.directive.contains("switch") && d.line == 1));
    assert!(conv2
        .untranslatable_directives
        .iter()
        .any(|d| d.directive == "?js_string" && d.line == 4));
}

#[test]
fn include_security_and_include_gwc_flags_control_phases() {
    let pw = SecretString::from("pw");
    let fixture = build_full_synthetic_data_dir(&pw);
    let migrator = DataDirMigrator::new();

    let opts = MigrationOptions::new(fixture.path())
        .with_include_security(false)
        .with_include_gwc(false);
    let bundle = migrator.plan(&opts).expect("plan succeeds");
    assert_eq!(bundle.report.acl_rules_imported, 0);
    assert_eq!(bundle.report.users_imported, 0);
    assert_eq!(bundle.report.gwc_layers_imported, 0);
    assert_eq!(bundle.report.gwc_gridsets_imported, 0);
    assert!(bundle
        .report
        .findings
        .iter()
        .all(|f| f.severity != MigrationSeverity::Error));
}

#[test]
fn xml_entities_cdata_and_sql_view_operators_survive_unescaping() {
    let dir = TempDir::new().expect("tempdir");
    write_fixture(
        dir.path(),
        "workspaces/demo/workspace.xml",
        "<workspace><id>ws-1</id><name>demo</name></workspace>",
    );
    write_fixture(
        dir.path(),
        "workspaces/demo/namespace.xml",
        "<namespace><id>ns-1</id><prefix>demo</prefix><uri>https://example.test/demo</uri></namespace>",
    );
    write_fixture(
        dir.path(),
        "workspaces/demo/pg/datastore.xml",
        "<dataStore><name>pg</name><type>PostGIS</type><connectionParameters><entry key=\"dbtype\">postgis</entry></connectionParameters></dataStore>",
    );
    write_fixture(
        dir.path(),
        "workspaces/demo/pg/filtered/featuretype.xml",
        r#"<featureType>
  <name>filtered</name>
  <title>Roads &amp; Bridges &#39;A&apos;</title>
  <srs>EPSG:4326</srs>
  <metadata>
    <entry key="JDBC_VIRTUAL_TABLE">
      <virtualTable>
        <name>filtered</name>
        <sql>SELECT * FROM items WHERE score &gt;= %min_score% AND score &lt;= 100</sql>
        <parameter>
          <name>min_score</name>
          <defaultValue>10</defaultValue>
          <regexpValidator>^[0-9]+$</regexpValidator>
        </parameter>
      </virtualTable>
    </entry>
  </metadata>
</featureType>"#,
    );
    write_fixture(
        dir.path(),
        "workspaces/demo/pg/filtered/layer.xml",
        "<layer><name>filtered</name><type>VECTOR</type><enabled>true</enabled></layer>",
    );

    let migrator = DataDirMigrator::new();
    let bundle = migrator
        .plan(&MigrationOptions::new(dir.path()))
        .expect("plan ok");
    assert_eq!(bundle.report.errors_count, 0);
    assert_eq!(
        bundle.layers[0].title.as_deref(),
        Some("Roads & Bridges 'A'")
    );
    let sv = bundle.resources[0]
        .sql_view
        .as_ref()
        .expect("sql view present");
    assert_eq!(
        sv.sql,
        "SELECT * FROM items WHERE score >= %min_score% AND score <= 100"
    );
}

#[test]
fn geofence_rules_cascading_stores_and_nested_layer_groups() {
    let dir = TempDir::new().expect("tempdir");
    write_fixture(
        dir.path(),
        "workspaces/ext/workspace.xml",
        "<workspace><id>ws-ext</id><name>ext</name><isolated>true</isolated></workspace>",
    );
    write_fixture(
        dir.path(),
        "workspaces/ext/namespace.xml",
        "<namespace><prefix>ext</prefix><uri>https://example.test/ext</uri></namespace>",
    );
    write_fixture(
        dir.path(),
        "workspaces/ext/remote_wms/wmsstore.xml",
        r#"<wmsStore>
  <name>remote_wms</name>
  <type>WMS</type>
  <enabled>true</enabled>
  <capabilitiesURL>https://upstream.example.test/wms?service=WMS&amp;request=GetCapabilities</capabilitiesURL>
  <user>svc_user</user>
  <password>crypt1:VGhpc0lzQUxlZ2FjeUphdmFKQ0VLU0Jsb2I=</password>
</wmsStore>"#,
    );
    write_fixture(
        dir.path(),
        "workspaces/ext/remote_wms/ortho/wmslayer.xml",
        "<wmsLayer><name>ortho</name><srs>EPSG:3857</srs><enabled>true</enabled></wmsLayer>",
    );
    write_fixture(
        dir.path(),
        "workspaces/ext/remote_wms/ortho/layer.xml",
        "<layer><id>ly-ortho</id><name>ortho</name><type>WMS</type><enabled>true</enabled></layer>",
    );
    write_fixture(
        dir.path(),
        "workspaces/ext/layergroups/inner.xml",
        r#"<layerGroup>
  <id>lg-inner</id>
  <name>inner</name>
  <mode>CONTAINER</mode>
  <publishables>
    <published type="layer"><id>ly-ortho</id></published>
  </publishables>
</layerGroup>"#,
    );
    write_fixture(
        dir.path(),
        "layergroups/outer.xml",
        r#"<layerGroup>
  <id>lg-outer</id>
  <name>outer</name>
  <mode>SINGLE</mode>
  <publishables>
    <published type="layerGroup"><id>lg-inner</id></published>
  </publishables>
</layerGroup>"#,
    );
    write_fixture(
        dir.path(),
        "security/geofence/rules.xml",
        r#"<Rules>
  <Rule>
    <priority>10</priority>
    <roleName>ROLE_ANALYST</roleName>
    <service>WFS</service>
    <request>GetFeature</request>
    <workspace>ext</workspace>
    <layer>ortho</layer>
    <access>LIMIT</access>
    <layerDetails>
      <cqlFilterRead>region = 'NORTH'</cqlFilterRead>
      <attribute><name>id</name><access>READONLY</access></attribute>
      <attribute><name>secret</name><access>NONE</access></attribute>
    </layerDetails>
  </Rule>
</Rules>"#,
    );

    let migrator = DataDirMigrator::new();
    let opts =
        MigrationOptions::new(dir.path()).with_legacy_master_password("supplied-but-legacy-jceks");
    let bundle = migrator.plan(&opts).expect("plan ok");

    // Cascading WMS store parsed & legacy Java JCEKS crypt1 blob gracefully reported (non-panicking).
    assert_eq!(bundle.stores.len(), 1);
    assert_eq!(bundle.stores[0].kind, StoreKind::CascadingWms);
    assert_eq!(bundle.report.encrypted_secrets_locked, 1);
    assert!(bundle
        .report
        .warnings()
        .any(|f| f.message.contains("JCEKS")));

    // Nested LayerGroup resolved cleanly.
    assert_eq!(bundle.layer_groups.len(), 2);
    let outer = bundle
        .layer_groups
        .iter()
        .find(|g| g.name == "outer")
        .expect("outer group");
    assert!(matches!(
        outer.items.first(),
        Some(LayerGroupTarget::Group { .. })
    ));

    // GeoFence rule imported with CQL filter & attribute whitelist.
    assert_eq!(bundle.security.acl_rules.len(), 1);
    let gf = &bundle.security.acl_rules[0];
    assert_eq!(gf.role_match.as_deref(), Some("ROLE_ANALYST"));
    assert_eq!(gf.cql2_filter.as_deref(), Some("region = 'NORTH'"));
    assert_eq!(gf.allowed_attributes, Some(vec!["id".to_owned()]));
}
