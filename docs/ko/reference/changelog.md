# 변경 이력 (Changelog)

이 페이지는 GeoServer-RS 각 정식 릴리스의 주요 기능 발전, 아키텍처 업그레이드 및 보안 패치 내역을 기록합니다([Keep a Changelog](https://keepachangelog.com/ko/1.1.0/) 규격 준수).

---

## `v0.1.0` — 2026-12-06 (최초 오픈소스 전체 프리뷰 릴리스)

### 핵심 공간 엔진 (`gs-server` 및 16개 Crate)
- **순수 Rust 공간 커널**: `gs-kernel`, `gs-geo`, `gs-crs`, `gs-cql2`, `gs-catalog`, `gs-security`, `gs-store-api`, `gs-stores`, `gs-style`, `gs-render`, `gs-tilecache`, `gs-ows`, `gs-ogcapi`, `gs-admin-api`, `gs-migrator` 풀스택 구현 완료(기본 구성에서 JVM 및 외부 동적 라이브러리 불필요).
- **완전한 OGC 프로토콜 스택**: WMS 1.1.1/1.3.0, WFS 1.1/2.0(WFS-T 트랜잭션 쓰기 포함), WMTS 1.0/XYZ/TMS/TileJSON, WCS 2.0.1 및 최신 OGC API(Features / Tiles / Maps / Styles / Coverages / Processes) 지원.
- **내장 타일 캐시 및 고동시성 보호**: `gs-tilecache`(L1 `moka` + L2 디스크/MBTiles/S3, 3×3 Metatile Singleflight, WFS-T 자동 캐시 무효화) 및 `ArcSwap<CatalogSnapshot>` 무잠금 카탈로그 읽기 구현.
- **보안 및 공간 접근 제어(Spatial ACL)**: Argon2id 비밀번호 해싱, JWT / API Key / Basic / OIDC 인증 체인, 스트리밍 공간 펜스 ACL(행 단위 CQL2 + 컬럼 화이트리스트 + 폴리곤 클리핑) 및 전 구간 감사 로그 구현.
- **기존 GeoServer 마이그레이션 검증**: 기존 GeoServer `data/release` 표준 데이터셋으로 실측 테스트를 완료하여 작업 공간, 벡터/래스터 데이터 스토어, 레이어 그룹, SLD 스타일 및 OGC 지도 렌더링 호환성 검증 완료.

### 듀얼 모드 데스크톱 워크스테이션 및 Studio 2.0 UI (`gs-desktop` 및 `ui/`)
- **Tauri v2 네이티브 데스크톱 셸**: 독립 자식 프로세스로 `gs-server --child`를 감독하며 `stdin` 보안 토큰 핸드셰이크, 로컬 파일 제로카피 직접 등록, 시스템 트레이 상주, 창 포커스 복원 및 LAN 보안 공유 지원.
- **현대적 Studio 2.0 인터페이스**: 22개 핵심 기능 뷰를 전면 설계하고 **옵시디언 다크** 및 **WCAG AA 라이트** 듀얼 테마, 3단계 시작 안내 홈 대시보드, 236px 그룹형 사이드바, 전역 명령 팔레트(`Ctrl+K`) 및 하단 진단 콘솔 내장.
- **100% 오프라인 Apple 스타일 오픈소스 폰트**: `Inter Variable`(`opsz` 광학 크기 지원), `Noto Sans SC Variable` 및 `JetBrains Mono Variable`(전체 SIL OFL 1.1)을 로컬 패키징하여 CI 외부 링크 제로 감사 통과.
- **오류 안내 및 내결함성 강화**: 비 JSON HTML 게이트웨이 예외 원문을 필터링하고 오류 유형별 Toast 중복 제거를 적용하여 백엔드 오프라인·재시작 시 알림 폭주를 원천 차단.

### 문서 및 오픈소스 엔지니어링 체계
- **VitePress** 기반 공식 정적 문서 사이트(`docs/`) 및 자동 배포 **GitHub Pages** 워크플로(`.github/workflows/docs.yml`)를 신설하고, 25장의 전체 기능 고해상도 실기 스크린샷과 다국어 오픈소스 문서를 수록.
