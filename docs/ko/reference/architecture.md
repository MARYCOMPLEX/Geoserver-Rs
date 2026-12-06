# 순수 Rust 아키텍처 및 Crate 계층 개요

GeoServer-RS는 높은 응집도와 낮은 결합도를 갖춘 **Cargo Workspace 멀티 Crate 계층 아키텍처**를 채택하여, 16개의 핵심 라이브러리 Crate와 2개의 실행형 프런트엔드/서버 애플리케이션으로 풀스택을 구성합니다. 기본 빌드에서는 **어떠한 JVM이나 외부 C/C++ GIS 동적 라이브러리에도 의존하지 않으며**, 필요에 따라 Feature Flag를 통해 `gdal-ext` 등의 선택적 확장을 활성화할 수 있습니다.

---

## 거시 시스템 아키텍처

```text
┌────────────────────────────────────────────────────────────────────────────┐
│                클라이언트 접속 계층 (OGC Clients & Studio UI)               │
│  QGIS · OpenLayers · MapLibre · Leaflet · Cesium · GeoServer-RS Studio UI  │
└───────────────┬──────────────────────────────────────────┬─────────────────┘
                │ /geoserver/{wms,wfs,wcs,wmts,ogc/*}      │ /api/v1/* (OpenAPI 3.1)
                ▼                                          ▼
┌────────────────────────────────────────────────────────────────────────────┐
│              apps/gs-server (Axum + Tokio + rustls + rust-embed)           │
│         VirtualServiceMiddleware · Auth Chain · QoS · Metrics · SSE        │
├───────────────────────────┬──────────────────────────┬─────────────────────┤
│        crates/gs-ows      │     crates/gs-ogcapi     │  crates/gs-admin-api│
│  WMS · WFS/T · WMTS · WCS │ Features/Tiles/Maps/Proc │ CRUD · Sync · Upload│
├───────────────────────────┴──────────────────────────┴─────────────────────┤
│  crates/gs-security (RBAC / Spatial ACL / SSRF)  ·  crates/gs-tilecache    │
│  crates/gs-render (tiny-skia / cosmic-text / MVT)·  crates/gs-style (IR)   │
│  crates/gs-catalog (ArcSwap<Snapshot> / SQLite WAL / PostgreSQL)           │
├────────────────────────────────────────────────────────────────────────────┤
│  crates/gs-store-api ──> crates/gs-stores (PostGIS/GPKG/SHP/COG/PMTiles)   │
│                      └── crates/gs-store-gdal (선택 --features gdal-ext)   │
├────────────────────────────────────────────────────────────────────────────┤
│  crates/gs-geo (geo/i_overlay/rstar) · crates/gs-crs (proj4rs/EPSG)        │
│  crates/gs-cql2 (Filter AST/SQL)     · crates/gs-migrator (data_dir 이전)  │
│  crates/gs-kernel (RequestContext / GsError / AES-256-GCM / MemoryBudget)  │
└────────────────────────────────────────────────────────────────────────────┘
```

---

## 핵심 Crate 책임 매트릭스

| Crate / App | 소속 계층 | 핵심 책임 |
| :--- | :--- | :--- |
| `crates/gs-kernel` | 인프라 계층 | `RequestContext`, `RuntimeMode`, `VirtualServiceScope`, 취소 토큰 `DropGuard`, 통합 `GsError`(HTTP/OGC/RFC 7807), UUID v7, AES-256-GCM 키 래핑, `MemoryBudget`, `BackgroundTaskRegistry` |
| `crates/gs-geo` | 공간 기반 계층 | 통합 지오메트리 모델, WKB/EWKB/WKT/GeoJSON/GML 인코딩·디코딩, `i_overlay` 폴리곤 클리핑 및 불리언 연산, 지오메트리 단순화, 버퍼, R-Tree 공간 인덱스 |
| `crates/gs-crs` | 좌표 참조 계층 | 내장 오프라인 EPSG 레지스트리(전체 CGCS2000 `4490–4554` 포함), WKT1/WKT2 파싱, `proj4rs` 좌표 변환, OGC 축 순서 준수, 경계 상자 재투영 |
| `crates/gs-cql2` | 필터 표현식 계층 | 통합 Filter AST, CQL / ECQL / CQL2-Text / CQL2-JSON / OGC Filter XML 파싱, 인메모리 평가 및 매개변수화 SQL 푸시다운 컴파일 |
| `crates/gs-catalog` | 카탈로그 및 영속성 | `Workspace`/`Store`/`Resource`/`Layer`/`LayerGroup`/`Style` 도메인 모델, `ArcSwap<CatalogSnapshot>` 무잠금 스냅샷, SQLite WAL / PostgreSQL 저장소, YAML 스냅샷 |
| `crates/gs-security` | 보안 및 공간 펜스 | JWT/API Key/Basic/OIDC/Desktop 세션 인증 체인, RBAC, 스트리밍 공간 접근 제어(행 단위 CQL2 + 컬럼 화이트리스트 + 폴리곤 클리핑), SSRF 및 Host/Origin 보호 |
| `crates/gs-store-api` | 스토리지 추상화 계층 | `VectorStore`, `VectorTransactionalStore`, `CoverageReader`, `TileSource`, `VectorQuery`, `FeatureBatch` 등 핵심 Trait 정의 |
| `crates/gs-stores` | 순수 Rust 저장소 구현 | PostGIS, GeoPackage, Shapefile, GeoJSON, FlatGeobuf, GeoParquet, COG/GeoTIFF, PMTiles, MBTiles, ImageMosaic, Cascading OWS |
| `crates/gs-store-gdal` | 선택적 확장 계층 | `--features gdal-ext`로 선택 활성화하는 GDAL/OGR 드라이버 연동(특수·레거시 원격탐사/벡터 형식 대응) |
| `crates/gs-style` | 스타일 컴파일 계층 | 통합 `StyleIR`, SLD 1.0/SE 1.1 및 MapLibre v8 JSON 양방향 컴파일러, 구조화된 변환 진단 리포트, OGC 축척 분모와 Zoom 간 환산 |
| `crates/gs-render` | 지도 렌더링 엔진 | `VectorRenderPipeline`(`tiny-skia` + `cosmic-text` + `rstar` 라벨 충돌 회피), `DirectRasterPipeline`, 선형 따라가기 라벨링, MVT/PNG/JPEG/WebP/SVG/PDF 인코더 및 범례 렌더링 |
| `crates/gs-tilecache` | 내장 타일 캐시 | GridSet 격자 계산, 3×3 Metatile Singleflight, `moka` L1 메모리 + 디스크/MBTiles/S3 L2 캐시, WFS-T 쓰기 후 자동 무효화 및 사전 생성 엔진 |
| `crates/gs-ows` | 클래식 OGC 프로토콜 | 통합 OWS 디스패처, 가상 서비스 스코프 라우팅, WMS 1.1.1/1.3.0, WFS 1.1/2.0(+T), WMTS 1.0/XYZ/TMS, WCS 2.0.1 |
| `crates/gs-ogcapi` | 최신 OGC API | OGC API Features / Tiles / Maps / Styles / Coverages / Processes + OpenAPI 3.1 + 오프라인 HTML 탐색 뷰 |
| `crates/gs-admin-api` | 관리 제어 평면 | `/api/v1/*` 강타입 REST API, 로컬 제로카피 직접 등록, 분할 이어올리기 업로드, 클러스터 증분 동기화 프로토콜, SSE 실시간 이벤트 스트림 |
| `crates/gs-migrator` | 마이그레이션 엔진 | 기존 Java GeoServer `data_dir`의 XML/SLD/JCEKS/보안 규칙 클린룸 파싱 및 마이그레이션 리포트 생성 |
| `apps/gs-server` | 서버 애플리케이션 | 단일 바이너리 CLI 및 HTTP/HTTPS 서버(오프라인 `ui/dist` 내장) |
| `apps/gs-desktop` | 데스크톱 워크스테이션 | Tauri v2 네이티브 데스크톱 셸, 독립 자식 프로세스 모드로 `gs-server` 감독 및 시스템 트레이·제로카피 드래그 앤 드롭·OS Keyring·QGIS 내보내기 제공 |

---

## 심화 문서

메모리 예산 제어, Singleflight 잠금, 데이터베이스 스키마 설계 및 동시성 모델 등 하위 아키텍처 세부 사항은 영문 전체 기술 백서인 [시스템 아키텍처 백서 (ARCHITECTURE.md)](/ARCHITECTURE)를 참조하시기 바랍니다.
