# OGC 표준 프로토콜 및 온라인 디버깅 콘솔

GeoServer-RS는 클래식 **OGC Web Services (OWS)**와 차세대 REST/JSON 기반 **OGC API** 프로토콜 제품군을 모두 구현했으며, 시각적 **OGC 프로토콜 디버깅 콘솔(OGC Demo Builder)**을 내장하여 Postman을 열거나 URL을 수동으로 조합하지 않고도 모든 인터페이스의 지도 렌더링 결과와 데이터 응답을 현장에서 즉시 검증할 수 있습니다.

---

## 온라인 프로토콜 디버깅 콘솔 (`/demo`)

![OGC 프로토콜 온라인 디버깅 콘솔 실기 스크린샷](/images/ko/18-ogc-demo.webp)

### 디버깅 콘솔 핵심 기능

- **전 프로토콜 요청 템플릿 원클릭 생성**: WMS `GetCapabilities` / `GetMap` / `GetFeatureInfo` / `GetLegendGraphic`, WFS `GetFeature`(GeoJSON / GML / CSV / FlatGeobuf / SHAPE-ZIP), WMTS `GetTile`, WCS `GetCoverage` 및 OGC API `Features` / `Tiles` / `Maps` / `Styles` / `Coverages` / `Processes`용 주요 요청 빌더를 기본 제공합니다.
- **동적 레이어 및 매개변수 자동 연동**: 발행된 임의의 레이어를 선택하면 해당 레이어의 실제 좌표 범위(`BBOX`), 좌표계(`CRS`) 및 사용 가능한 스타일이 자동으로 채워지며, **WMS 1.3.0 `EPSG:4326` 위도 우선 축 순서**와 같은 규격 세부 사항도 자동 처리합니다.
- **실시간 듀얼 모드 응답 렌더링**:
  - 이미지 응답(PNG / JPEG / WebP / SVG)은 화면 내에 즉시 시각화되며 밀리초 단위 렌더링 소요 시간과 응답 크기를 함께 집계합니다.
  - 텍스트 및 구조화 응답(XML / GeoJSON / JSON)은 내장 Monaco 에디터의 구문 강조로 표시되며 `curl` 명령 또는 전체 요청 URL을 원클릭으로 복사할 수 있습니다.

---

## OGC 프로토콜 전체 지원 현황

| 프로토콜 체계 | 버전 / 규격 | 주요 엔드포인트 | 핵심 기능 |
| :--- | :--- | :--- | :--- |
| **WMS** | `1.1.1` / `1.3.0` | `/geoserver/[ws/]wms` | `GetCapabilities` / `GetMap` / `GetFeatureInfo` / `GetLegendGraphic` / `DescribeLayer`; `CQL_FILTER`, `TIME`, `ELEVATION`, `ENV` 및 다중 출력 형식(PNG/PNG8/JPEG/WebP/SVG/PDF) 지원 |
| **WFS & WFS-T** | `1.1.0` / `2.0.0` | `/geoserver/[ws/]wfs` | 종단 간 스트리밍 피처 조회(전체 메모리 버퍼링 없음), 페이지네이션, Stored Queries, WFS-T 원자적 트랜잭션 편집(PostGIS / GeoPackage) 및 자동 캐시 무효화 |
| **WMTS / XYZ / TMS** | WMTS `1.0.0` / TMS `1.0.0` / TileJSON `3.0` | `/geoserver/gwc/service/wmts`, `/geoserver/tiles/{layer}/{z}/{x}/{y}.{ext}` | KVP 및 RESTful, 3×3 Metatile, MVT 벡터 타일, ETag / `304 Not Modified` |
| **WCS** | `2.0.1` | `/geoserver/[ws/]wcs` | `GetCapabilities` / `DescribeCoverage` / `GetCoverage`; 공간/시간 서브셋 추출, 재투영, 리샘플링 및 밴드 서브셋(`RANGESUBSET`) 지원 |
| **OGC API** | Features / Tiles / Maps / Styles / Coverages / Processes | `/geoserver/ogc/{api}/v1` | 네이티브 JSON / GeoJSON / OpenAPI 3.1 및 오프라인 HTML 탐색 뷰, CQL2 필터링 지원 |

> 매개변수별 상세 지원 목록 및 가상 서비스 라우팅 규칙은 [OGC 프로토콜 지원 매트릭스 (EN)](/PROTOCOL_MATRIX)를 참조하시기 바랍니다.
