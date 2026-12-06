# CLI 명령어 및 `/api/v1` API 레퍼런스

단일 바이너리 `gs-server`에는 서비스 실행, OS 시스템 서비스 등록, 구성 스냅샷, 기존 GeoServer 마이그레이션, 데이터베이스 유지보수, 관리자 계정 초기화, 타일 캐시 사전 생성 및 오프라인 EPSG 좌표계 조회를 모두 지원하는 완성형 CLI가 내장되어 있습니다.

---

## 1. CLI 하위 명령어 빠른 참조

| 명령어 | 설명 | 주요 사용 예시 |
| :--- | :--- | :--- |
| `serve` | HTTP/HTTPS 공간 데이터 서버 및 내장 Web Studio 실행 | `gs-server serve --data-dir ./data --bind 0.0.0.0:8080` |
| `service` | Windows Service 또는 Linux systemd 서비스 설치 / 시작·중지 / 제거 | `gs-server service install --name geoserver-rs --data-dir /var/lib/geoserver` |
| `config` | `geoserver.toml` 검증 또는 YAML/JSON 카탈로그 스냅샷 가져오기·내보내기 | `gs-server config validate --config /etc/geoserver/geoserver.toml` |
| `migrate-geoserver` | 기존 Java GeoServer `data_dir` 자동 마이그레이션 | `gs-server migrate-geoserver --from /old/data_dir --data-dir ./new_data --dry-run` |
| `db` | 데이터베이스 마이그레이션, 무결성 점검, 온라인 백업 및 SQLite → PostgreSQL 이전 | `gs-server db check --data-dir ./data` / `gs-server db backup --output backup.db` |
| `user` | 로컬 관리자 계정 초기화 또는 생성(Argon2id 해시) | `gs-server user reset-admin --data-dir ./data --username admin` |
| `cache` | CLI 기반 타일 피라미드 사전 생성(Seed) 또는 정리(Truncate) | `gs-server cache seed --data-dir ./data --layer topp:states` |
| `crs` | 내장 오프라인 EPSG 좌표계 정의 조회(WKT / PROJ / JSON) | `gs-server crs info EPSG:4490` |
| `version` | 버전 번호, 빌드 메타데이터, 활성화된 Cargo 피처 및 모듈 목록 출력 | `gs-server version` |

### `serve` 주요 옵션 및 환경 변수

| CLI 옵션 | 환경 변수 | 기본값 / 설명 |
| :--- | :--- | :--- |
| `--config <PATH>` | `GEOSERVER_RS_CONFIG` | `geoserver.toml` 구성 파일 경로 지정(전역 옵션) |
| `--data-dir <PATH>` | `GEOSERVER_RS_DATA_DIR` | 공간 카탈로그 및 SQLite/로그/캐시 루트 디렉터리 지정 |
| `--bind <ADDR>` | `GEOSERVER_RS_BIND` | 바인딩 수신 주소(예: `127.0.0.1:8080`, `0.0.0.0:8080`) |
| `--port <PORT>` | `GEOSERVER_RS_PORT` | 수신 포트 재정의 |
| `--tls-cert` / `--tls-key` | `GEOSERVER_RS_TLS_CERT` / `KEY` | 내장 `rustls` HTTPS 인증서 및 개인 키 경로(핫 리로드 지원) |
| `--safe-mode` | — | 읽기 전용 안전 모드로 기동(장애 분석을 위해 선택적 확장 비활성화) |
| `--log-level` / `--log-format` | `GEOSERVER_RS_LOG_LEVEL` / `FORMAT` | 로그 필터 레벨 및 `text` / `json` 출력 형식 제어 |

---

## 2. 관리 제어 평면 `/api/v1/*` 개요

모든 관리 제어 평면 API는 다음 공통 계약을 따릅니다.
- **인증 강제**: `Authorization: Bearer <JWT>`, `X-API-Key: <key>` 또는 HTTP Basic 인증을 지원하며 URL Query를 통한 토큰 전달은 엄격히 금지합니다.
- **강타입 OpenAPI 3.1**: 서버 기동 후 `/api/v1/openapi.json`에서 OpenAPI 명세를 직접 내려받거나 `/api/v1/docs`에서 내장 오프라인 Scalar 대화형 문서를 열 수 있습니다.
- **표준 오류 응답 및 동시성 제어**: 모든 오류 응답은 RFC 7807 `application/problem+json` 형식을 따르고 `request_id`를 포함하며, 쓰기 API는 `ETag` / `If-Match` 낙관적 동시성 제어와 `Idempotency-Key` 멱등성 키를 지원합니다.

### 핵심 API 그룹

| 그룹 | 주요 경로 | 기능 설명 |
| :--- | :--- | :--- |
| **인증 세션** | `POST /api/v1/auth/login` · `GET /api/v1/auth/me` · `POST /api/v1/auth/refresh` | 로그인 및 JWT 발급, 현재 주체 및 역할 조회 |
| **시스템 및 모니터링** | `GET /api/v1/system/status` · `/metrics` · `PUT /api/v1/system/log-level` · `POST /reload` | 헬스 상태, 메트릭 집계, 동적 로그 레벨 변경, 카탈로그 리로드 |
| **공간 카탈로그** | `/api/v1/workspaces` · `/stores` · `/layers` · `/layer-groups` | 전체 CRUD, 연결 테스트, 네이티브 레이어 열거, 일괄 발행, 경계 상자 계산 |
| **스타일 엔진** | `/api/v1/styles` · `POST /validate` · `POST /convert` · `POST /preview` · `POST /{id}/rollback` | SLD/MapLibre 검증, 양방향 변환 리포트, 실시간 미리보기 및 버전 롤백 |
| **데이터 가져오기** | `POST /api/v1/import/local-register` · `POST /api/v1/import/uploads` | 데스크톱 제로카피 등록 및 웹 분할 이어올리기 업로드 |
| **타일 캐시 및 작업** | `/api/v1/tile-cache/{stats,layers,gridsets,tasks}` · `/api/v1/tasks` | 캐시 통계, 격자 집합 관리, Seed/Truncate 제출 및 작업 취소 |
| **클러스터 및 스냅샷** | `POST /api/v1/sync/{diff,commit}` · `/api/v1/snapshots` · `/api/v1/migration` | 원격 클러스터 차이 비교 및 푸시, YAML 스냅샷 가져오기·내보내기, 원본 마이그레이션 |
| **보안 및 공간 ACL** | `/api/v1/security/{users,roles,api-keys,providers,acl}` · `POST /acl/test` · `/api/v1/audit` | RBAC 관리, 공간 펜스 ACL 구성 및 규칙 시뮬레이션 테스트, 감사 로그 |
| **실시간 이벤트 스트림** | `GET /api/v1/events/catalog` | 카탈로그 리비전 번호 변경 및 백그라운드 작업 진행률 SSE 푸시 |
