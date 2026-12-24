<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/logo-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="assets/logo-light.svg" />
  <img src="assets/logo-dark.svg" alt="todoru Logo" width="280" />
</picture>

**极简、贴边悬浮、工业功能主义风格的多端同步待办工具**（谐音《命运石之门》椎名真由理口癖 *Tuturu~*）。

打开电脑第一眼看到待办，拿起手机第一眼看到待办——除了你写下的任务，界面几乎没有任何多余文字。

**中文** | [English](README_EN.md) &nbsp;·&nbsp; [下载最新 Release](https://github.com/Majowaveon/todoru/releases/latest)

</div>

---

## 资源占用

| 平台 | 内存占用 | 硬盘占用 | CPU |
| :--- | :---: | :---: | :---: |
| **Windows 桌面端** | ~5 MB | ~11 MB | ~0% |
| **Linux 服务端** | ~5.6 MB | ~2.6 MB | 0.0% |
| **Android 端** | 0 MB（关悬浮）/ ~20 MB（开悬浮） | ~417 KB（安装包） | ~0% |

---

## 核心特性

- **极致轻量**：Rust + Slint 原生软件渲染桌面端、Rust + SQLite 服务端、纯原生 Kotlin 安卓端，无 Electron / WebView 负担。
- **工业功能主义 UI（跨端单源主题）**：
  - 炭黑 / 冷白双基底 × 终末地黄 / 激光品红强调色实时切换，支持 `0.0 ~ 1.0`（步进 `0.1`）背景不透明度调节；
  - 45° 切角复选框与工业实心镂空图标（固定态钉子自动倾斜 45°），并可在设置中按需开启 16px 点阵底纹与四角取景框。
- **贴边悬浮与多屏吸附**：自由拖拽与缩放，靠近屏幕边缘或双屏中缝时自动收起为 `26px` 切角 `todoru` 贴边耳标，鼠标划过即展开。
- **顺手的高效交互**：
  - `Alt + Space` 全局随时呼出快速记录，`Esc` 立即收起。
  - **多分页 & 拖拽排序**：顶部自由新建/重命名/拖拽重排分页，待办支持同优先级内拖拽排序及跨分页拖拽移动。
  - **多行直显 & 子任务**：`Shift + Enter` 多行输入并直接完整展示；任意行尾点 `+` 按需添加子待办，大任务显示 `完成/总数` 进度并支持固定展开。
  - **统一右键/长按菜单 & 回收站恢复**：PC 端右键、安卓端长按呼出统一操作菜单（优先级 / 归档 / 固定展开 / 子待办 / 移动分页 / 删除）；删除父任务二次确认，已完成与已删除记录按日期折叠展示且支持一键恢复整棵任务树。
- **多端实时同步**：首次启动自动分配个人 Token，一行 `todoru://` 链接即可在电脑与手机间通过 SSE 实时同步。
- **静默自动更新**：后台免限流自动检测更新，支持自定义代理并在不可用时自动回退直连，支持安装版与绿色版原地自更新。

---

## 下载与使用

前往 [GitHub Releases (Latest)](https://github.com/Majowaveon/todoru/releases/latest) 直接下载最新版本：

- **Windows 安装版（推荐）**：`todoru-setup-windows-x86_64-<版本号>.exe`（免管理员权限安装，带开始菜单与卸载项，支持静默原地更新）
- **Windows 绿色免安装版**：`todoru-portable-windows-x86_64-<版本号>.exe`（单文件即开即用，同样支持静默原地自更新）
- **Android 客户端**：`todoru-android-<版本号>.apk`（支持原地覆盖升级、应用内更新与全局侧边悬浮栏）

---

> 架构说明、CLI 命令、自建服务端部署及开发规范请见 [AGENTS.md](AGENTS.md)。
