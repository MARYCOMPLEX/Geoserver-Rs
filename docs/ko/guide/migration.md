# 기존 Java GeoServer에서 마이그레이션

GeoServer-RS는 **공간 도메인 개념**(Workspace / Store / Layer / LayerGroup / Style)과 **OGC 서비스 엔드포인트 경로**(`/geoserver/wms`, `/geoserver/wfs`, `/geoserver/wcs`, `/geoserver/gwc/service/wmts` 및 작업 공간 가상 서비스) 측면에서 기존 GeoServer와 높은 호환성을 유지하므로, 기존 **QGIS, OpenLayers, MapLibre, Leaflet, Cesium, ArcGIS** 클라이언트 애플리케이션은 대부분 코드를 수정하지 않고도 원활하게 전환할 수 있습니다.

또한 GeoServer-RS에는 클린룸 방식으로 구현된 자동 마이그레이션 엔진 `gs-migrator`가 내장되어 있어 CLI 일괄 마이그레이션과 그래픽 기반 **기존 GeoServer 마이그레이션 마법사**를 모두 제공합니다.

---

## 마이그레이션 4단계 절차

### 1단계: 읽기 전용 사전 점검 (Dry-Run)

대상 카탈로그 데이터를 전혀 변경하지 않고 경로 매핑, 스타일 변환 항목 및 잠재적 경고를 포함한 구조화된 마이그레이션 진단 리포트를 생성하기 위해 먼저 `--dry-run`을 실행하는 것을 강력히 권장합니다.

```bash
gs-server migrate-geoserver \
  --from /srv/legacy-geoserver/data_dir \
  --data-dir /var/lib/geoserver/data_dir \
  --remap-path "/old/gis=/srv/gis-data" \
  --dry-run
```

### 2단계: 경로 재매핑 및 자격 증명 안전 이전

- **파일 경로 재작성**: `--remap-path "기존접두사=신규접두사"` 옵션(복수 지정 가능)을 사용하여 기존 `datastore.xml` / `coveragestore.xml` 내부의 절대 파일 경로를 자동으로 교정합니다.
- **데이터 스토어 암호화 비밀번호**: 기존 `data_dir`이 JCEKS 키스토어로 PostGIS 등 데이터베이스 연결 비밀번호를 암호화한 경우, `--master-password-env LEGACY_MASTER_PW`로 마스터 비밀번호가 저장된 환경 변수 이름을 지정하면(명령줄 히스토리에 평문 비밀번호가 남는 것을 방지) 마이그레이션 엔진이 자동으로 복호화한 즉시 GeoServer-RS의 **AES-256-GCM** 마스터 키로 재암호화하여 저장합니다.
- **사용자 비밀번호 무중단 업그레이드**: 기존 구형 해시 알고리즘으로 저장된 계정은 레거시 해시로 표시되어 가져오며, 사용자가 GeoServer-RS에 처음 정상 로그인하는 시점에 자동으로 **Argon2id**로 투명하게 업그레이드됩니다.

### 3단계: 본 마이그레이션 실행 (CLI 또는 Studio 마법사)

명령줄에서 실행하는 경우:

```bash
export LEGACY_MASTER_PW="<legacy-master-password>"
gs-server migrate-geoserver \
  --from /srv/legacy-geoserver/data_dir \
  --data-dir /var/lib/geoserver/data_dir \
  --remap-path "/old/gis=/srv/gis-data" \
  --master-password-env LEGACY_MASTER_PW
```

또는 데스크톱/Web Studio의 **「원본 마이그레이션」** 페이지에서 원본 디렉터리 경로를 선택하고 경로 매핑을 설정한 뒤 원클릭으로 가져오기를 실행하여 작업 공간, 데이터 스토어, 레이어, 레이어 그룹 및 스타일의 가져오기 수량 내역을 실시간으로 확인할 수 있습니다(자세한 내용은 [클러스터 동기화, 스냅샷 및 원본 마이그레이션](/ko/features/cluster-sync-and-snapshots) 참조).

### 4단계: 지도 렌더링 검증 및 트래픽 전환

1. `migration-report.json`의 각 항목별 `EXACT` / `APPROXIMATED` / `UNSUPPORTED` 진단 결과(예: CSS/YSLD 스타일이나 FreeMarker 템플릿 변환 내역)를 검토합니다.
2. **맵 스튜디오**에서 핵심 업무 레이어와 레이어 그룹을 순차적으로 미리보기하여 좌표계, 경계 상자(BBOX), 다국어 라벨링 및 렌더링 스타일을 검증합니다.
3. 이상이 없음을 확인한 후 리버스 프록시 또는 DNS 트래픽을 GeoServer-RS로 전환합니다.

---

## 의도적인 아키텍처 설계 선택 (사전 검토 권장)

코드의 간결성, 강타입 안전성 및 높은 보안 수준을 유지하기 위해 GeoServer-RS는 다음 두 영역에서 기존 시스템과의 1:1 레거시 호환을 의도적으로 지양합니다.

1. **관리 제어 평면 REST API**: 구식 `/geoserver/rest/*` XML 인터페이스를 모방하지 않고, 인증을 강제하며 `ETag` / `If-Match` 낙관적 동시성 제어와 RFC 7807 오류 응답 형식을 지원하는 새로운 **OpenAPI 3.1 강타입 JSON `/api/v1/*`** 관리 API를 제공합니다. 전체 엔드포인트 매핑 표는 [마이그레이션 엔지니어링 가이드 (EN)](/MIGRATION_GUIDE)를 참조하시기 바랍니다.
2. **단계적으로 폐지된 레거시 프로토콜**: 활용도가 감소한 **CSW 2.0.2**, **XML WPS 1.0/2.0** 및 **WCS 1.0/1.1**은 구현하지 않으며, 대응하는 최신 표준인 **OGC API Processes**와 **WCS 2.0.1 / OGC API Coverages** 사용을 권장합니다.
