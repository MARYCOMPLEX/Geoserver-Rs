# 운영 환경 및 오프라인 폐쇄망 배포

GeoServer-RS는 **공공·기업 오프라인 폐쇄망, 전통적인 Linux/Windows 물리 서버, 클라우드 네이티브 Kubernetes 클러스터** 세 가지 핵심 배포 환경에 최적화되어 설계되었습니다.

---

## 1. 단독 Linux (`systemd`) 오프라인 배포

1. 컴파일된 단일 바이너리 `gs-server`와 예제 구성 파일 `geoserver.example.toml`을 대상 오프라인 호스트로 복사합니다(JDK / GDAL / PROJ / OpenSSL 설치 불필요).

```bash
sudo install -m 0755 gs-server /usr/local/bin/gs-server
sudo mkdir -p /etc/geoserver /var/lib/geoserver /var/log/geoserver
sudo cp geoserver.example.toml /etc/geoserver/geoserver.toml
```

2. 데이터 스토어 비밀번호 암호화에 사용할 32바이트 AES-256-GCM 마스터 키를 생성합니다(안전하게 백업하고 코드 저장소에 절대 커밋하지 마십시오).

```bash
openssl rand -base64 32 | sudo tee /etc/geoserver/master.key >/dev/null
sudo chmod 0600 /etc/geoserver/master.key
```

3. 구성 파일을 검증하고 시스템 서비스를 설치합니다.

```bash
gs-server config validate --config /etc/geoserver/geoserver.toml
sudo gs-server service install \
  --name geoserver-rs \
  --data-dir /var/lib/geoserver
sudo systemctl enable --now geoserver-rs
```

---

## 2. Docker 및 Kubernetes 클러스터 배포

저장소의 `deploy/` 디렉터리에 컨테이너 및 오케스트레이션 리소스가 완비되어 있습니다.

- **Docker / Compose**: `deploy/docker/`에 위치하며, 멀티 스테이지 빌드로 초소형 이미지를 생성하여 오프라인 폐쇄망에 이미지를 반입해 즉시 실행할 수 있습니다.
- **Helm Chart**: `deploy/helm/`에 위치하며, `/healthz`(Liveness), `/readyz`(Readiness), `/metrics`(Prometheus ServiceMonitor) 및 다중 복제본 수평 자동 확장(HPA)이 기본 구성되어 있습니다.
- **리버스 프록시 템플릿**: `deploy/proxy/`에 Nginx / Caddy / systemd 보안 강화 템플릿이 포함되어 있으며, `X-Forwarded-Proto`, `X-Forwarded-Host` 전달 및 SSE 스트림 버퍼링 비활성화를 올바르게 처리합니다.

### 무상태 다중 복제본 클러스터 권장 아키텍처

2개 이상의 `gs-server` 복제본을 운영할 경우 다음 구성을 권장합니다.
1. **카탈로그 데이터베이스**: 로컬 SQLite 대신 `PostgreSQL`을 사용합니다(`gs-server db migrate-to-postgres` 명령으로 단독 SQLite 데이터를 PostgreSQL로 원클릭 무중단 이전할 수 있습니다). 카탈로그 변경 사항은 PostgreSQL `LISTEN/NOTIFY`를 통해 밀리초 단위로 전체 클러스터에 전파되어 각 노드의 `ArcSwap<CatalogSnapshot>`을 즉시 갱신합니다.
2. **L2 타일 캐시**: 공유 S3 / MinIO 오브젝트 스토리지(`object_store`) 또는 공유 고성능 스토리지 볼륨을 구성하여 복제본 간 중복 렌더링을 방지합니다.
3. **통합 마스터 키**: 모든 클러스터 복제본이 동일한 `GS_MASTER_KEY`를 공유하여 데이터베이스 내 데이터 스토어 자격 증명을 일관되게 복호화할 수 있도록 구성합니다.

---

## 3. 완전 격리(Air-Gapped) 오프라인 소스 빌드

대상 보안 구역에서 외부 인터넷 접속이 전면 차단된 경우, 인터넷 연결이 가능한 중계 환경에서 오프라인 의존성 패키지를 사전에 준비할 수 있습니다.

```bash
# 인터넷 연결 환경에서 Rust 및 프런트엔드 오프라인 의존성 캐시 패키징
cargo vendor vendor/
pnpm --dir ui fetch

# 전체 저장소 + vendor/ + pnpm-store/를 내부망으로 반입한 뒤 오프라인 빌드 수행
pnpm --dir ui install --offline
pnpm --dir ui run verify
cargo build --release --offline -p gs-server
```

내부망 인증서 구성, 보안 샌드박스 격리 및 오프라인 패키지 무결성 검증에 관한 상세 지침은 [오프라인 및 내부망 배포 규격 (EN)](/OFFLINE_DEPLOYMENT)을 참조하시기 바랍니다.
