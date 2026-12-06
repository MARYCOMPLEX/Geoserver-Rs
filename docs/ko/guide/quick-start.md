# 5분 빠른 시작

개인 PC에서 **데스크톱 GIS 워크스테이션**을 바로 실행하든, Linux/Windows 서버에 **헤드리스 공간 데이터 엔진**을 배포하든 5분 이내에 설치를 마치고 첫 번째 표준 OGC 지도 서비스를 발행할 수 있습니다.

---

## 방법 1: 네이티브 데스크톱 워크스테이션 실행 (`gs-desktop`)

GIS 지도 제작 엔지니어, 데이터 분석가 및 로컬 개발·디버깅 환경에 적합합니다. 더블 클릭만으로 실행되며 내장된 순수 Rust `gs-server` 공간 엔진을 자동으로 관리하므로 **별도의 계정, 비밀번호 또는 포트를 구성할 필요가 없습니다**.

### 소스 코드에서 빌드 및 실행

사전 요구 사항:
- **Rust** `1.85+` (저장소에 `.cargo/config.toml` 구성 포함)
- **Node.js** `20+` 및 **pnpm** `9+`

```bash
# 1. 저장소 복제
git clone https://github.com/MARYCOMPLEX/Geoserver-Rs.git
cd Geoserver-Rs

# 2. 100% 오프라인 프런트엔드 에셋 빌드 및 외부 링크 제로 검증
pnpm --dir ui install
pnpm --dir ui run verify

# 3. 순수 Rust 공간 엔진 빌드
cargo build --release -p gs-server

# 4. Tauri v2 네이티브 데스크톱 워크스테이션 빌드
cargo build --release -p gs-desktop --features "tauri-app,tauri/custom-protocol"
```

> [!TIP] 내장 Sidecar 엔진 패키징
> `gs-desktop`을 빌드할 때 Tauri는 `apps/gs-desktop/binaries/gs-server-<target-triple>[.exe]` 경로를 확인합니다. 개발 및 디버깅 시 방금 빌드한 `gs-server` 바이너리를 해당 경로에 복사해 두면 데스크톱 애플리케이션 패키지에 자동으로 포함됩니다.

데스크톱 앱을 실행하면 **홈 시작 대시보드**가 바로 열리며, 다음 3단계만으로 로컬 데이터를 발행할 수 있습니다.

1. **「데이터 바로 가져오기」**를 클릭해 `.shp` / `.gpkg` / `.tif` / `.geojson` / `.fgb` 파일을 그대로 끌어다 놓습니다(데스크톱 모드에서는 **로컬 제로카피 직접 등록**을 지원하므로 대용량 영상도 밀리초 단위로 발행됩니다).
2. **「맵 스튜디오」**에서 실시간 렌더링된 지도를 확인하고 레이어 중첩, 스와이프 비교 및 클릭 기반 피처 속성 조회를 체험합니다.
3. **「스타일 스튜디오」**에서 색상을 조정하거나 표준 SLD / MapLibre JSON으로 내보내고, 홈 대시보드에서 **WMS / WFS / WMTS / OGC API** 엔드포인트 주소를 원클릭으로 복사하여 QGIS / OpenLayers / MapLibre에 바로 연동합니다.

---

## 방법 2: 헤드리스 서버 단일 바이너리 실행 (`gs-server`)

서버 배포, Docker 컨테이너, 폐쇄망 클러스터 및 CI/CD 자동화 환경에 적합합니다.

```bash
# 내장 Web Studio + OGC 서비스를 포함한 전체 엔진 시작
./gs-server serve \
  --data-dir ./data_dir \
  --bind 0.0.0.0:8080
```

최초 기동 시 엔진은 `data_dir` 디렉터리(SQLite WAL 카탈로그 데이터베이스 + AES-256-GCM 마스터 키)를 자동 초기화하고, 콘솔 `stderr`에 1회성으로 무작위 생성된 초기 관리자 비밀번호를 출력합니다.

```text
=========================================================================
 GeoServer-RS First-Boot Administrator Account Initialized
   Username : admin
   Password : <일회성 강력 무작위 비밀번호>
   Note     : Store this password securely; it is hashed with Argon2id
=========================================================================
```

기동이 완료되면 아래 엔드포인트로 접속할 수 있습니다.

| 접속 주소 | 설명 |
| :--- | :--- |
| `http://127.0.0.1:8080/` | 내장 오프라인 **GeoServer-RS Studio** 웹 관리 및 지도 제작 워크벤치 |
| `http://127.0.0.1:8080/api/v1/docs` | 오프라인 인터랙티브 **OpenAPI 3.1 (Scalar)** API 문서 |
| `http://127.0.0.1:8080/geoserver/wms?SERVICE=WMS&REQUEST=GetCapabilities` | OGC WMS 기능 명세(Capabilities) 문서 |
| `http://127.0.0.1:8080/geoserver/ogc/features/v1` | 최신 OGC API Features 진입점 |
| `http://127.0.0.1:8080/healthz` & `/metrics` | 헬스 체크 프로브 및 Prometheus 모니터링 메트릭 |

---

## 방법 3: Docker 원클릭 배포

저장소의 `deploy/docker/` 디렉터리에 운영 환경용 멀티 스테이지 Dockerfile과 Compose 오케스트레이션 템플릿이 완비되어 있습니다.

```bash
cd deploy/docker
docker compose up -d
```

운영 환경에서는 PostgreSQL 카탈로그 데이터베이스를 사용하여 무상태 다중 복제본 수평 확장을 구성하고, Helm Chart(`deploy/helm/`)를 통해 Kubernetes 클러스터에 배포하는 것을 권장합니다. 자세한 내용은 [운영 환경 및 오프라인 배포](/ko/reference/deployment)를 참조하시기 바랍니다.

---

## 내장 샘플 데이터로 빠르게 체험하기

저장소의 `assets/sample_data/` 및 `assets/sample_styles/` 경로에는 100% 오픈소스 클린룸 샘플 데이터가 포함되어 있어 별도 준비 없이 즉시 테스트할 수 있습니다.

- **벡터 데이터**: `provinces.geojson`, `cities.geojson`, `roads.geojson`, `sample_geodata.gpkg`, `sample_cities.shp`, `sample_provinces.shp`
- **래스터 데이터**: `sample_dem.tif`(단일 밴드 고도 DEM), `sample_rgb.tif`(3밴드 원격탐사 영상)
- **지도 스타일**: SLD 1.0, SE 1.1 및 MapLibre v8 JSON 형식의 다양한 예제 스타일 파일

위 파일 중 아무 파일이나 **데이터 가져오기 및 발행** 페이지에 끌어다 놓으면 10초 이내에 맵 스튜디오에서 즉시 지도 렌더링 결과를 확인할 수 있습니다.
