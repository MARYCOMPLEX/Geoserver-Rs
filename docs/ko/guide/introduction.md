# 프로젝트 소개 및 핵심 장점

**GeoServer-RS**는 **순수 Rust 언어로 처음부터 클린룸(Clean-Room) 방식으로 구현한** 차세대 오픈소스 공간 데이터 서버이자 듀얼 모드 데스크톱 GIS 워크스테이션입니다. 최신 클라우드 네이티브 클러스터와 공공·기업 오프라인 폐쇄망 환경을 겨냥해 주요 OGC 클래식 지리공간 서비스 프로토콜 및 차세대 OGC API 규격을 완벽히 구현했으며, 진입 장벽이 낮고 다크/라이트 듀얼 테마를 지원하는 최신 **GeoServer-RS Studio** 시각적 워크벤치를 함께 제공합니다.

> [!NOTE] 클린룸 및 오픈소스 라이선스 고지
> GeoServer-RS는 OGC 공개 표준 규격에 근거하여 독자적으로 작성된 클린룸(Clean-Room) 구현체이며, OSGeo 공식 Java GeoServer 프로젝트(GPL-2.0)와 **어떠한 소속, 파생 또는 코드 재사용 관계도 없습니다**. 본 프로젝트는 상용 친화적인 **Apache-2.0 OR MIT** 듀얼 라이선스로 공개되며, 상세한 컴플라이언스 정책은 [클린룸 개발 정책](/CLEAN_ROOM_POLICY)을 참조하시기 바랍니다.

---

## 왜 GeoServer-RS인가?

기존 Java 기반 GIS 서버는 리소스 점유량, 콜드 스타트 지연, 오프라인 배포 복잡성, 다중 노드 간 일관성 유지 및 데스크톱 상호작용 측면에서 오랜 한계를 안고 있습니다. GeoServer-RS는 이러한 엔지니어링 과제를 하위 아키텍처 수준에서 근본적으로 재설계했습니다.

| 비교 항목 | 기존 Java GIS 서버 | GeoServer-RS (순수 Rust) |
| :--- | :--- | :--- |
| **런타임 및 의존성** | JDK / Tomcat / JAI / 외부 동적 라이브러리 필요 | **단일 바이너리 정적 컴파일**, 기본 구성에서 JVM 및 외부 GDAL/PROJ 동적 라이브러리 불필요(`gdal-ext` 선택 활성화 가능) |
| **기동 속도 및 메모리** | 콜드 스타트 10–30초, 유휴 상태에서도 1–2 GB 힙 메모리 상주 | **밀리초 단위 콜드 스타트**, 유휴 메모리 수십 MB 수준, GC 정지 없음 |
| **오프라인 폐쇄망 배포** | 외부 플러그인, 외부 폰트 및 프런트엔드 CDN 리소스 의존 빈번 | **100% 오프라인 패키징**(프런트엔드 UI + MapLibre + Monaco + 오픈소스 폰트 + EPSG 좌표계 + 배경지도), CI에서 외부 URL 0건 자동 검증 |
| **제품 형태** | 웹 관리자 콘솔 단일 형태 | **네이티브 데스크톱 워크스테이션(`gs-desktop`) + 헤드리스 서버(`gs-server`) 듀얼 모드**, 로컬 스타일링 후 운영 클러스터로 원클릭 동기화 |
| **카탈로그 및 동시성 잠금** | 디스크 분산 XML 파일 + 전역 구성 잠금 | **SQLite WAL / PostgreSQL** + `ArcSwap<CatalogSnapshot>` 무잠금 원자적 스냅샷 읽기, 클러스터 `LISTEN/NOTIFY` 실시간 동기화 지원 |
| **스타일 엔지니어링 경험** | 기존 평문 폼 기반 SLD 수동 편집 | 통합 `StyleIR` 커널 기반 **시각적 단계별 색상 분류 마법사 + SLD/MapLibre 양방향 변환 + 진단 리포트 + 공식 미리보기 + 버전 롤백** |
| **공간 보안 거버넌스** | 별도 GeoFence 플러그인 설치 필요 | **커널 수준 네이티브 공간 접근 제어(Spatial ACL)** 내장, 행 단위 CQL2·필드 화이트리스트·폴리곤 펜스 클리핑을 WMS/WFS/WMTS/WCS/OGC API 전체에 통합 적용 |
| **오픈소스 라이선스** | GPL-2.0 (강한 카피레프트) | **Apache-2.0 / MIT 듀얼 라이선스** (상용 통합 및 2차 개발 친화적) |

---

## 핵심 기술 스택 요약

- **비동기 서비스 및 제어 평면**: `tokio`, `axum`, `tower`, `rustls`(내장 HTTPS 인증서 핫 리로드), OpenAPI 3.1 + 오프라인 Scalar API 문서
- **순수 Rust 공간 엔진**: `geo`, `i_overlay`(고성능 폴리곤 클리핑 및 불리언 연산), `rstar`(공간 R-Tree 인덱스 및 라벨 충돌 회피), `proj4rs`(내장 EPSG / CGCS2000 좌표 투영 변환)
- **벡터 및 래스터 렌더링**: `tiny-skia`(벡터 안티앨리어싱 렌더링), `cosmic-text`(다국어 글리프 조판 및 선형 따라가기 라벨링), 네이티브 GeoTIFF/COG/Shapefile/GeoPackage/FlatGeobuf/GeoParquet/PostGIS/PMTiles/MBTiles 리더
- **내장 타일 캐시 엔진 (`gs-tilecache`)**: 3×3 Metatile 병합 및 Singleflight 캐시 관통 방지, `moka` L1 메모리 캐시 + 로컬 디스크 / MBTiles / S3 `object_store` L2 캐시, WFS-T 쓰기 후 자동 무효화
- **데스크톱 셸 및 프런트엔드 Studio**: Tauri v2 네이티브 데스크톱 셸(독립 `gs-server` 자식 프로세스 감독) + React 19 + Tailwind CSS v4 + MapLibre GL JS + Monaco Editor + Apple 스타일 오프라인 가변 폰트(`Inter Variable` + `Noto Sans SC Variable` + `JetBrains Mono Variable`)

---

## 다음 읽기 안내

- 5분 안에 서비스를 실행하고 첫 번째 레이어를 발행하려면 [5분 빠른 시작](/ko/guide/quick-start)을 확인하시기 바랍니다.
- 소프트웨어의 22개 핵심 모듈 전체 실기 화면을 살펴보려면 [전체 기능 실기 갤러리](/ko/features/overview)를 참조하시기 바랍니다.
- 데스크톱과 서버 모드의 선택 기준과 연계 워크플로를 알아보려면 [데스크톱 vs 서버 듀얼 모드](/ko/guide/desktop-vs-server)를 확인하시기 바랍니다.
- 기존 Java GeoServer의 운영 서비스를 이전할 계획이라면 [기존 Java GeoServer에서 마이그레이션](/ko/guide/migration)을 참조하시기 바랍니다.
