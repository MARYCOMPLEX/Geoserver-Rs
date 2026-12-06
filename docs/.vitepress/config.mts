import { defineConfig } from 'vitepress';

const base = process.env.DOCS_BASE ?? '/';

export default defineConfig({
  base,
  lang: 'zh-CN',
  title: 'GeoServer-RS',
  description: '纯 Rust 开源空间数据服务器与双形态桌面 GIS 工作站 — 100% 离线、零 JVM、完整 OGC 协议栈',
  cleanUrls: true,
  lastUpdated: true,

  // Exclude internal planning specs from public Pages build while keeping all deep technical docs live
  srcExclude: ['MASTER_BACKLOG.md', 'SPEC_REVIEW.md'],
  ignoreDeadLinks: [/SPEC_REVIEW/, /MASTER_BACKLOG/, /PULL_REQUEST_TEMPLATE/, /localhost/, /127\.0\.0\.1/],

  head: [
    ['link', { rel: 'icon', type: 'image/svg+xml', href: `${base}logo.svg` }],
    ['meta', { name: 'theme-color', content: '#0284C7' }],
    ['meta', { property: 'og:type', content: 'website' }],
    ['meta', { property: 'og:title', content: 'GeoServer-RS 官方文档' }],
    [
      'meta',
      {
        property: 'og:description',
        content: '纯 Rust 高性能开源空间服务器与桌面 GIS 工作站：WMS/WFS/WMTS/WCS、OGC API、空间围栏 ACL 与离线一键部署',
      },
    ],
  ],

  themeConfig: {
    logo: '/logo.svg',
    siteTitle: 'GeoServer-RS',

    nav: [
      { text: '快速开始', link: '/guide/introduction', activeMatch: '/guide/' },
      { text: '全功能图鉴', link: '/features/overview', activeMatch: '/features/' },
      { text: '架构与参考', link: '/reference/architecture', activeMatch: '/reference/' },
      {
        text: '技术规范',
        items: [
          { text: '系统架构设计', link: '/ARCHITECTURE' },
          { text: 'OGC 协议支持矩阵', link: '/PROTOCOL_MATRIX' },
          { text: '样式引擎兼容性', link: '/STYLE_COMPATIBILITY' },
          { text: '离线内网部署指南', link: '/OFFLINE_DEPLOYMENT' },
          { text: '安全加固指南', link: '/SECURITY_HARDENING' },
          { text: '原版迁移规范', link: '/MIGRATION_GUIDE' },
          { text: '洁净室声明', link: '/CLEAN_ROOM_POLICY' },
        ],
      },
      { text: '更新日志', link: '/reference/changelog' },
    ],

    sidebar: {
      '/guide/': [
        {
          text: '快速开始',
          items: [
            { text: '项目简介与核心优势', link: '/guide/introduction' },
            { text: '5 分钟快速上手', link: '/guide/quick-start' },
            { text: '桌面端 vs 服务端双形态', link: '/guide/desktop-vs-server' },
            { text: '从原版 Java GeoServer 迁移', link: '/guide/migration' },
          ],
        },
        {
          text: '下一步',
          items: [
            { text: '全功能实机图鉴总览', link: '/features/overview' },
            { text: 'CLI 与配置参考', link: '/reference/api-and-cli' },
          ],
        },
      ],

      '/features/': [
        {
          text: '功能全景',
          items: [
            { text: '全功能实机演示总览', link: '/features/overview' },
            { text: '首页工作台与数据导入', link: '/features/dashboard-and-import' },
            { text: '交互式地图工作台', link: '/features/map-studio' },
            { text: '样式配图工作室', link: '/features/style-studio' },
          ],
        },
        {
          text: '空间数据与切片运维',
          items: [
            { text: '空间目录管理（工作区/数据源/图层）', link: '/features/catalog-management' },
            { text: '切片缓存与后台任务', link: '/features/tile-cache-and-tasks' },
            { text: '集群同步、快照与原版迁移', link: '/features/cluster-sync-and-snapshots' },
            { text: 'OGC 协议与在线调试台', link: '/features/ogc-protocols' },
          ],
        },
        {
          text: '安全治理与监控',
          items: [
            { text: '安全中心与空间围栏 ACL', link: '/features/security-and-acl' },
            { text: '服务设置、运行监控与登录鉴权', link: '/features/observability-and-settings' },
          ],
        },
      ],

      '/reference/': [
        {
          text: '架构与开发参考',
          items: [
            { text: '纯 Rust 架构与 Crate 分层', link: '/reference/architecture' },
            { text: 'CLI 命令与 /api/v1 接口速查', link: '/reference/api-and-cli' },
            { text: '生产环境与离线部署', link: '/reference/deployment' },
            { text: '常见问题与排障 FAQ', link: '/reference/faq' },
            { text: '版本更新日志', link: '/reference/changelog' },
          ],
        },
        {
          text: '深度技术规范文档',
          items: [
            { text: '系统架构白皮书 (EN)', link: '/ARCHITECTURE' },
            { text: 'OGC 协议与参数矩阵 (EN)', link: '/PROTOCOL_MATRIX' },
            { text: 'SLD ↔ MapLibre 样式兼容 (EN)', link: '/STYLE_COMPATIBILITY' },
            { text: '离线与内网部署规范 (EN)', link: '/OFFLINE_DEPLOYMENT' },
            { text: '安全加固白皮书 (EN)', link: '/SECURITY_HARDENING' },
            { text: '原版迁移工程指南 (EN)', link: '/MIGRATION_GUIDE' },
            { text: '洁净室开源合规声明 (EN)', link: '/CLEAN_ROOM_POLICY' },
          ],
        },
      ],
    },

    search: {
      provider: 'local',
      options: {
        translations: {
          button: {
            buttonText: '搜索文档',
            buttonAriaLabel: '搜索文档',
          },
          modal: {
            noResultsText: '未找到相关内容',
            resetButtonTitle: '清除搜索条件',
            footer: {
              selectText: '选择',
              navigateText: '切换',
              closeText: '关闭',
            },
          },
        },
      },
    },

    outline: {
      level: [2, 3],
      label: '本页目录',
    },

    docFooter: {
      prev: '上一篇',
      next: '下一篇',
    },

    lastUpdated: {
      text: '最近更新',
    },

    darkModeSwitchLabel: '外观主题',
    lightModeSwitchTitle: '切换至浅色模式',
    darkModeSwitchTitle: '切换至深色模式',
    sidebarMenuLabel: '目录菜单',
    returnToTopLabel: '回到顶部',

    footer: {
      message: '基于 Apache-2.0 / MIT 双协议开源 · 100% 洁净室纯 Rust 实现，与 OSGeo GeoServer 无隶属关系',
      copyright: 'Copyright © 2026 GeoServer-RS Contributors',
    },
  },
});
