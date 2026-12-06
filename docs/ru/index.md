---
layout: home

hero:
  name: "GeoServer-RS"
  text: "Открытый геопространственный сервер на чистом Rust · Двухрежимная ГИС-станция"
  tagline: "Без JVM · Без внешних динамических библиотек · 100% автономная работа · Поддержка OGC WMS / WFS / WMTS / WCS и современных OGC API · Встроенная студия со светлой и тёмной темами"
  image:
    src: /logo.svg
    alt: Логотип GeoServer-RS
  actions:
    - theme: brand
      text: Быстрый старт за 5 минут
      link: /ru/guide/quick-start
    - theme: alt
      text: Обзор всех модулей (25 скриншотов)
      link: /ru/features/overview
    - theme: alt
      text: Архитектура и матрица протоколов
      link: /ru/reference/architecture

features:
  - icon: { src: '/icons/engine.svg', width: 22, height: 22 }
    title: Высокопроизводительное пространственное ядро на чистом Rust
    details: Построено с нуля на базе Tokio + Axum, tiny-skia, cosmic-text, geo, i_overlay и proj4rs. Холодный старт за миллисекунды, отсутствие накладных расходов JVM и пауз сборщика мусора, высокая конкурентность картографического рендеринга и потоковой выдачи объектов в одном процессе.
  - icon: { src: '/icons/topology.svg', width: 22, height: 22 }
    title: Настольная рабочая станция и серверный кластер
    details: Единый движок одновременно управляет нативной настольной ГИС-станцией на Tauri v2 (регистрация локальных файлов без копирования, импорт перетаскиванием, встроенный sidecar-сервер) и автономным серверным бинарником или горизонтально масштабируемым кластером Kubernetes с инкрементальной синхронизацией конфигураций.
  - icon: { src: '/icons/offline.svg', width: 22, height: 22 }
    title: 100% готовность к изолированным сетям
    details: Веб-интерфейс Studio, MapLibre GL, редактор Monaco, вариативные шрифты с открытой лицензией, справочник систем координат EPSG (включая CGCS2000), базовая библиотека символов и опорные подложки полностью встроены в единый исполняемый файл с автоматической CI-проверкой отсутствия внешних URL.
  - icon: { src: '/icons/protocols.svg', width: 22, height: 22 }
    title: Полный стек классических протоколов OGC и OGC API
    details: Полная реализация WMS 1.1.1/1.3.0, WFS 1.1/2.0 (включая транзакционное редактирование WFS-T), WMTS 1.0/XYZ/TMS/TileJSON, WCS 2.0.1, а также современных спецификаций OGC API Features / Tiles / Maps / Styles / Coverages / Processes.
  - icon: { src: '/icons/style.svg', width: 22, height: 22 }
    title: Двунаправленная студия стилей SLD и MapLibre
    details: Построена вокруг унифицированного промежуточного представления StyleIR с двунаправленной конвертацией между SLD 1.0 / SE 1.1 и MapLibre v8 JSON с подробным отчётом диагностики, мастером градационной окраски, авторитетным серверным предпросмотром, шторкой сравнения и откатом версий.
  - icon: { src: '/icons/security.svg', width: 22, height: 22 }
    title: Пространственный контроль доступа на уровне ядра
    details: Встроенная ролевая модель RBAC, аутентификация JWT / API Key / OIDC и потоковая матрица пространственного контроля доступа с построчной фильтрацией CQL2, белым списком атрибутивных полей и полигональным отсечением по геозоне во всех протоколах OGC с полным аудитом.
---

<div class="gs-hero-showcase">
  <img src="/images/ru/01-dashboard-dark.webp" alt="Скриншот стартовой панели управления GeoServer-RS Studio в тёмной теме" />
</div>

<div class="gs-hero-showcase">
  <div class="gs-metric-strip">
    <div class="gs-metric-item">
      <div class="gs-metric-value">16+ крейтов</div>
      <div class="gs-metric-label">Модульный пространственный движок на чистом Rust</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">0 JVM / 0 CDN</div>
      <div class="gs-metric-label">Один исполняемый файл · 100% автономная работа</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">22 модуля</div>
      <div class="gs-metric-label">Современный интерфейс Studio со светлой и тёмной темами</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">Apache-2.0 / MIT</div>
      <div class="gs-metric-label">Коммерчески дружественная двойная открытая лицензия</div>
    </div>
  </div>
</div>

<div class="gs-hero-showcase">
  <div class="gs-shot-grid">
    <div class="gs-shot-card">
      <img src="/images/ru/04-map-studio-dark.webp" alt="Скриншот интерактивной студии карт" />
      <div class="gs-shot-caption">Студия карт: многослойное наложение, панель масштаба HUD, инспектирование объектов и режим шторки</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/ru/06-style-studio-dark.webp" alt="Скриншот студии стилей" />
      <div class="gs-shot-caption">Студия стилей: редактор Monaco, двунаправленная конвертация SLD и MapLibre и предпросмотр в реальном времени</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/ru/02-dashboard-light.webp" alt="Скриншот панели управления в светлой теме" />
      <div class="gs-shot-caption">Светлая тема стандарта WCAG AA: мгновенное переключение тем и встроенные вариативные шрифты</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/ru/19-acl-studio.webp" alt="Скриншот матрицы пространственного контроля доступа ACL" />
      <div class="gs-shot-caption">Пространственный контроль доступа: фильтрация CQL2, белый список полей и симулятор правил</div>
    </div>
  </div>
</div>
