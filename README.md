# 吉连 · JLU Connect

吉林大学有线校园网（Dr.COM UDP `61440`）原生轻量客户端，基于 **Rust + Tauri 2 + Vue 3 + TypeScript** 构建。桌面端单进程独立维持认证与心跳保活，关闭窗口后静默驻留系统托盘（空闲私有内存约 `8–11 MB`），命令行工具 `jlu-cli` 通过本机进程间通道控制同一会话。

> 当前版本：**`v0.9.0`** · 主力完整支持 **Windows 11 x64**，核心库与命令行同步验证 **Windows ARM64 / Linux x64 / macOS ARM64**。

---

## 核心功能

| 分类 | 功能特性 |
| --- | --- |
| **独立认证与保活** | 原生 Dr.COM 协议登录/注销/心跳保活、指数退避智能重连、系统休眠唤醒恢复、网卡与路由抖动防误断；顶号、欠费、密码错误和端口占用自动暂停重连 |
| **右侧停靠轻量化界面** | 竖屏右侧自动停靠（双击标题栏归位）、登录后展示主仪表盘、浅色/深色/跟随系统与多强调色、紧凑首页、动态托盘状态图标、全局快捷键 `Ctrl+Alt+J`、全屏免打扰 |
| **智能联网检测与一键修复** | 区分校内（`ip.jlu.edu.cn`）、外网、DNS、IPv6 及代理/Clash/TUN/VPN 路由；自动探测失效死代理，提供显式触发的「刷新 DNS」「续约 DHCP」「关闭失效代理」「网络设置」一键修复 |
| **三档实时测速** | 支持 **校内（`speedtest.jlu.edu.cn`）**、**教育网（CERNET 北京骨干）** 与 **国际（Cloudflare）** 三档切换；6 路下载 / 4 路上传并发稳态计时，实时展示速率、`MB/s` 换算、阶段进度条与动态曲线，保留最近 10 次同节点对比 |
| **多账号与计费管理** | Windows 凭据管理器按账号隔离保存密码；自动拉取校方网关已用流量/时长；支持**内置营业厅手登同步**（不保存校园卡密码、不绕验证码）、剪贴板导入与手动校准，按 20 元/月（2、7 月免费）估算余额、到期日并核对登记 MAC |
| **流量统计与配置备份** | 本机 SQLite（WAL 模式）记录实时网速、近 24h 心跳质量、日/7 日/30 日流量、近 30 日网络质量日历与连接事件；支持 30 日 CSV 导出及脱敏偏好配置 JSON 备份/导入（不含账号密码） |
| **无线场景协同** | 低频感知校园无线（`JLU.WIFI` / `JLU.PC`）并提供网页认证入口；使用个人无线/热点时自动脱敏并静默待机 |
| **安全升级与回退** | 旧版运行时自动预发布到 `out\next\` 并生成 SHA-256 清单，支持原子替换与 `out\.previous\` 回退；内置 Inno Setup 6 安装包脚本与 Authenticode 代码签名脚本 |

---

## 平台支持状态

| 平台 | 支持范围 | CI 验证 |
| --- | --- | --- |
| **Windows 11 x64** | 完整桌面客户端 + CLI + Inno Setup 安装包 + 系统凭据管理器 | 自动构建、离线 UI/安装回退测试、49 项核心测试 |
| **Windows ARM64** | `jlu-core` 核心库与 `jlu-cli` 交叉编译 | `aarch64-pc-windows-msvc` 自动编译检查 |
| **Linux x64** | `jlu-core` 核心测试与 `jlu-cli` 发布编译（Unix Socket IPC） | `ubuntu-latest` 自动测试与构建 |
| **macOS ARM64** | `jlu-core` 核心测试与 `jlu-cli` 发布编译（Unix Socket IPC） | `macos-latest` 自动测试与构建 |

> Windows ARM64、Linux 与 macOS 桌面端打包与系统级凭据库适配仍在演进中，日常生产推荐使用 Windows x64 版本。

---

## 快速开始

### 1. 直接运行或离线演示

构建后运行 `out\jlu-connect.exe`（Windows 需系统自带 WebView2 运行时，请保留同目录的 `jlu-cli.exe` 与 `WebView2Loader.dll`）。

```powershell
# 启动离线演示模式（模拟网卡、内存数据库、独立通道，不登录校园网、不改动启动项）
.\out\jlu-connect.exe --demo

# 命令行查看演示会话状态
.\out\jlu-cli.exe status --demo --json
```

### 2. 命令行控制（`jlu-cli`）

`jlu-cli` 通过当前用户隔离的本机通道控制同目录已启动的桌面端，**不接收明文密码**：

```powershell
.\out\jlu-cli.exe show           # 唤起桌面窗口
.\out\jlu-cli.exe status --json  # 查询在线状态、延迟与流量摘要
.\out\jlu-cli.exe doctor         # 执行校内/外网/IPv6/路由/代理诊断
.\out\jlu-cli.exe login          # 使用当前默认已保存账号连接
.\out\jlu-cli.exe logout         # 主动断开连接
```

### 3. 数据存储与便携模式

- **常规模式**：设置位于 `%LOCALAPPDATA%\JLUConnect-Rust\settings.json`，历史数据库位于 `history.db`，脱敏日志位于 `logs\`，导出文件位于 `exports\`。
- **便携模式**：在程序同级目录新建空文件 `portable.flag`，配置和历史将存放在同级 `data\` 目录（Windows 凭据仍绑定当前 Windows 用户）。

---

## 开发、构建与打包

### 环境要求（Windows x64）

- Windows PowerShell 5.1 或 PowerShell 7
- Node.js `>= 22.12`
- Rust 稳定版工具链（MSVC 或 LLVM-MinGW）
- Microsoft Edge（或通过环境变量 `JLU_BROWSER` 指定本机 Chromium 路径，仅用于离线界面测试）

### 一键构建与测试

```powershell
# 首次构建（联网下载锁定依赖并跑完全部测试与自检）
.\Build-Rust.ps1

# 依赖缓存齐全时完全离线构建
.\Build-Rust.ps1 -Offline

# 输出到指定预览目录
.\Build-Rust.ps1 -Offline -Destination .\target\preview
```

构建脚本会依次执行：前端 TypeScript 检查与 Vite 打包 → Edge Playwright 离线界面测试 → 安装回退测试 → `cargo test -p jlu-core --locked` → 工作区发布编译 → `--check-cli` / `--check-ui` 隐藏窗口自检 → 版本一致性校验。

- 若 `out\jlu-connect.exe` 正在运行，`Build-Rust.ps1` **不会强制中断你的联网**，而是自动将新版输出到 `out\next\` 并生成 SHA-256 校验文件 `release.json` 及快捷入口 `out\切换到新版.lnk`。待方便短暂断网时右键托盘退出旧版，运行 `.\Install-Next.ps1` 即可原子切换，旧版自动备份在 `out\.previous\`。
- 若使用独立便携工具链，可在仓库根目录放置不纳入 Git 的 `tools.local` 指定工具链路径。

### 安装包与代码签名

```powershell
# 编译 Inno Setup 6 安装包（需安装 Inno Setup 6，或直接通过 GitHub Actions 自动生成）
.\scripts\Build-Installer.ps1

# 使用已有证书签名并打包（通过 JLU_SIGN_PFX / JLU_SIGN_PASSWORD 或 JLU_SIGN_THUMBPRINT 配置）
.\scripts\Build-Installer.ps1 -Sign

# 仅本机开发测试：生成自签名测试证书
.\scripts\Sign-Binaries.ps1 -CreateSelfSigned
```

---

## 项目结构

```text
JLUConnect/
├── core/                       # Rust 核心引擎（Tokio）
│   └── src/
│       ├── auth.rs             # Dr.COM 协议封包、心跳与网关用量解析
│       ├── connectivity.rs     # 校内 / 外网 / DNS / IPv6 连通性探测
│       ├── diagnostics.rs      # 诊断检查与脱敏排障报告导出
│       ├── speed.rs            # 校内 / 教育网 / Cloudflare 三档多流实时测速
│       ├── store.rs            # SQLite 历史、30 日统计、CSV 与配置备份
│       ├── ipc.rs              # 本机 IPC（Windows Named Pipe / Unix Socket）
│       ├── platform/           # 跨平台适配层（windows.rs / unix.rs）
│       └── engine/             # 状态机拆分子模块（会话/账号/计费/测速/流量/命令）
├── src-tauri/                  # Tauri 2 桌面壳（托盘、停靠、内置营业厅同步、原生事件）
├── frontend/                   # Vue 3 + TypeScript + Tailwind + Reka UI + ECharts
│   └── src/
│       ├── views/              # 独立页面（概览/流量/测速/诊断/账户/设置/登录）
│       └── components/         # 通用组件与联网状态条
├── cli/                        # jlu-cli 命令行控制工具
├── installer/                  # Inno Setup 6 安装包脚本（JLUConnect.iss）
├── scripts/                    # 原子安装回退、安装包构建与代码签名脚本
├── tests/                      # Edge Playwright 离线界面测试与安装回退测试
├── .github/workflows/          # GitHub Actions 多平台 CI 与 Windows 安装包工作流
├── Build-Rust.ps1              # 本地全量构建与自检入口
├── Install-Next.ps1            # SHA-256 校验与原子切换脚本
└── 使用说明.txt                # 随程序发布的简明用户手册
```

---

## 隐私、安全与使用边界

- **合规使用**：本客户端仅用于吉林大学校园网个人合法接入与链路管理，**不保存校园卡密码、不绕过营业厅验证码、不做 MAC 伪造或反代理绕过**。
- **凭据与日志安全**：校园网密码仅在用户勾选“记住密码”且认证成功后写入系统凭据存储（Windows 凭据管理器）；日志、脱敏排障报告与配置备份均不记录明文密码、完整账号或个人隐私。
- **计费参考**：本机流量、30 日日历和按月推算余额仅供参考，实际计费、余额与到期日请以[吉大校园网自助营业厅](https://ip.jlu.edu.cn/pay/)为准。
- **切勿公开敏感数据**：分享排查问题时请使用诊断页导出的「脱敏排障包」，不要直接公开本地 `settings.json`、`history.db` 或原始日志。

---

## 版本摘要

- **`v0.9.0`**：诊断死代理检测与一键修复、营业厅内置窗口手登同步、日/7 日/30 日统计与 30 日质量日历、CSV 导出、脱敏配置备份恢复、JLU.WIFI/热点场景协同、Inno Setup 安装包与代码签名脚本、跨平台适配与 4 平台 CI 矩阵。
- **`v0.8.0`**：智能联网检测、三档并发实时曲线测速（校内/教育网/国际）、计费来源与时效管理、前后端模块化重构、预发布校验与切换流程。
- **`v0.7.x`**：右侧停靠竖屏 UI、登录后展示主界面、多账号凭据隔离、网关用量读取与营业厅导入估算、Rust 工程置顶与原子更新回退。
