# 전체 기능 실기 데모 개요

이 장에서는 **실제 순수 Rust `gs-server` 공간 엔진에 연결해 촬영한 25장의 고해상도 실기 스크린샷**을 통해 GeoServer-RS Studio의 22개 핵심 기능 모듈 전체(다크 및 라이트 듀얼 테마 포함)를 상세히 소개합니다. 모든 스크린샷에 표시된 작업 공간, 데이터 스토어, 24개의 벡터/래스터 레이어, 4개의 복합 레이어 그룹, 27개의 SLD 스타일 및 13개의 공간 접근 제어(Spatial ACL) 규칙은 모두 실제 구동 중인 `gs-server` 인스턴스에서 제공된 것이며, **모의 데이터나 외부 CDN 요청이 전혀 없습니다**.

---

## 모듈 탐색 지도

| 분류 | 핵심 페이지 | 주요 기능 하이라이트 | 상세 가이드 |
| :--- | :--- | :--- | :--- |
| **워크벤치** | 홈 대시보드, 데이터 가져오기 | 3단계 시작 마법사, 드래그 기반 제로카피 직접 등록, 표준 OGC 엔드포인트 원클릭 복사, 다크/라이트 듀얼 테마 | [자세히 보기 →](/ko/features/dashboard-and-import) |
| **지도 제작 및 스타일링** | 맵 스튜디오, 스타일 스튜디오 | 다중 레이어 실시간 중첩, 스와이프 비교, 픽셀 단위 피처 조회, SLD/MapLibre 양방향 변환, 단계별 색상 분류 마법사 | [맵 스튜디오 →](/ko/features/map-studio) · [스타일 스튜디오 →](/ko/features/style-studio) |
| **공간 카탈로그** | 작업 공간, 데이터 스토어, 레이어, 레이어 그룹, 아이콘·폰트 | 벡터/래스터/타일 소스 통합 관리, CRS 자동 인식, 경계 계산, 복합 레이어 그룹 및 오프라인 심볼·폰트 관리 | [자세히 보기 →](/ko/features/catalog-management) |
| **타일 캐시 및 운영** | 타일 캐시, 백그라운드 작업 | L1/L2 다계층 캐시, 3×3 Metatile, GridSet 관리, Seed/Truncate 사전 생성 및 실시간 진행 로그 | [자세히 보기 →](/ko/features/tile-cache-and-tasks) |
| **동기화 및 마이그레이션** | 클러스터 동기화, 원본 마이그레이션, 구성 스냅샷 | 로컬 데스크톱 → 원격 클러스터 Diff/Apply 증분 동기화, Java `data_dir` 원클릭 마이그레이션, GitOps YAML 스냅샷 | [자세히 보기 →](/ko/features/cluster-sync-and-snapshots) |
| **프로토콜 디버깅** | OGC 프로토콜 디버깅 콘솔 | WMS / WFS / WCS / WMTS / OGC API 요청의 대화형 구성, 실시간 지도 렌더링 및 GeoJSON/XML 응답 미리보기 | [자세히 보기 →](/ko/features/ogc-protocols) |
| **보안 거버넌스** | 공간 접근 제어(ACL), 보안 센터 | RBAC 사용자·역할·API Key, 폴리곤 공간 펜스 및 행 단위 CQL2 클리핑, 규칙 시뮬레이터, 감사 로그 | [자세히 보기 →](/ko/features/security-and-acl) |
| **모니터링 및 구성** | 서비스 구성, 시스템 설정, 모니터링 진단, 정보, 로그인 | 프로토콜별 정밀 제한 및 활성화/비활성화, Prometheus 메트릭, 실시간 로그 레벨 동적 변경, 듀얼 모드 인증 로그인 | [자세히 보기 →](/ko/features/observability-and-settings) |

---

## 다크/라이트 듀얼 테마 설계

GeoServer-RS Studio는 **옵시디언 다크(Obsidian Dark `#080C12`)**와 **고대비 데이라이트 라이트(WCAG AA Daylight `#F3F5F8`)** 두 가지 완전한 디자인 토큰 체계를 내장하고 있으며, 오프라인 오픈소스 Apple 스타일 가변 폰트(`Inter Variable` + `Noto Sans SC Variable` + `JetBrains Mono Variable`)를 번들링하여 상단 내비게이션 바에서 깜박임 없이 원클릭으로 전환할 수 있습니다.

<div class="gs-shot-grid">
  <div class="gs-shot-card">
    <img src="/images/ko/01-dashboard-dark.webp" alt="다크 모드 홈 대시보드" />
    <div class="gs-shot-caption">옵시디언 다크 테마 (장시간 지도 제작 작업 시 눈의 피로 최소화)</div>
  </div>
  <div class="gs-shot-card">
    <img src="/images/ko/02-dashboard-light.webp" alt="라이트 모드 홈 대시보드" />
    <div class="gs-shot-caption">WCAG AA 라이트 테마 (밝은 사무 환경에서 높은 가독성 제공)</div>
  </div>
</div>

---

## 전역 빠른 상호작용 기능

- **전역 명령 팔레트 (`Ctrl + K` / `Cmd + K`)**: 어느 페이지에서든 단축키를 눌러 모든 레이어, 스타일, 작업 공간 및 기능 페이지를 퍼지 검색하고 대상 화면으로 즉시 이동할 수 있습니다.
- **상단 인스턴스 전환기**: 데스크톱 모드에서 **로컬 내장 엔진**과 여러 개의 **원격 운영/테스트 `gs-server` 인스턴스** 사이를 원클릭으로 즉시 전환할 수 있습니다.
- **하단 실시간 상태 표시줄**: 엔진 연결 상태, 카탈로그 리비전 번호(`rev`), 현재 지도의 좌표계/경위도/줌 레벨 및 원클릭으로 펼칠 수 있는 **실시간 진단 콘솔**을 상시 표시합니다.
