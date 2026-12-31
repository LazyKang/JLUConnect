# 吉连 · JLU Connect

吉林大学有线校园网（Dr.COM UDP `61440`）原生轻量客户端，基于 **Rust + Tauri 2 + Vue 3 + TypeScript** 构建。桌面端单进程独立维持认证与心跳保活，关闭窗口后静默驻留系统托盘（空闲私有内存约 `8–11 MB`），命令行工具 `jlu-cli` 通过本机进程间通道控制同一会话。

> 当前版本 **`v0.10.2`** · 桌面版面向 **Windows 11 x64**，另有 Windows ARM64、Linux x64 和 macOS ARM64 的核心库与命令行构建配置。

---

## 核心功能

| 分类 | 功能特性 |
| --- | --- |
| **独立认证与保活** | 原生 Dr.COM 协议登录/注销/心跳保活、指数退避智能重连、系统休眠唤醒恢复、网卡与路由抖动防误断；顶号、欠费、密码错误和端口占用自动暂停重连 |
| **右侧停靠轻量化界面** | 竖屏右侧自动停靠（双击标题栏归位）、登录后展示主仪表盘、浅色/深色/跟随系统与多强调色、紧凑首页、动态托盘状态图标、全局快捷键 `Ctrl+Alt+J`、全屏免打扰 |
| **智能联网检测与一键修复** | 区分校内（`ip.jlu.edu.cn`）、外网、DNS、IPv6 及代理/Clash/TUN/VPN 路由；自动探测失效死代理，提供显式触发的「刷新 DNS」「续约 DHCP」「关闭失效代理」「网络设置」一键修复 |
| **网络测速** | 自动选择校外节点，支持指定校内、教育网或 Cloudflare。IPv4 与 IPv6 独立测速，自动调整并发和采样时长。同步显示应用和网卡速率，点选历史记录可按原节点复测 |
| **多账号与计费管理** | Windows 凭据管理器按账号隔离保存密码；自动拉取校方网关已用流量/时长；支持**内置营业厅手登同步**（不保存校园卡密码、不绕验证码）、剪贴板导入与手动校准，按 20 元/月（2、7 月免费）估算余额、到期日并核对登记 MAC |
| **流量统计与配置备份** | 本机 SQLite（WAL 模式）记录实时网速、近 24h 心跳质量、日/7 日/30 日流量、近 30 日网络质量日历与连接事件；支持 30 日 CSV 导出及脱敏偏好配置 JSON 备份/导入（不含账号密码） |
| **无线场景协同** | 低频感知校园无线（`JLU.WIFI` / `JLU.PC`）并提供网页认证入口；使用个人无线/热点时自动脱敏并静默待机 |
| **安全升级与覆盖安装** | 设置页支持**一键检查更新**（请求 GitHub Releases，SHA-256 严格校验后拉起 Inno Setup 静默覆盖安装，自动注销旧会话并保留账号、配置与历史）；开发构建支持 `out\next\` 原子切换与 `out\.previous\` 回退 |

---

## 平台支持状态

| 平台 | 支持范围 | CI 验证 |
| --- | --- | --- |
| **Windows 11 x64** | 完整桌面客户端 + CLI + Inno Setup 安装包 + 系统凭据管理器 | 自动构建、离线 UI/安装回退测试、72 项核心测试 |
| **Windows ARM64** | `jlu-core` 核心库与 `jlu-cli` 交叉编译 | `aarch64-pc-windows-msvc` 自动编译检查 |
| **Linux x64** | `jlu-core` 核心测试与 `jlu-cli` 发布编译（Unix Socket IPC） | `ubuntu-latest` 自动测试与构建 |
| **macOS ARM64** | `jlu-core` 核心测试与 `jlu-cli` 发布编译（Unix Socket IPC） | `macos-latest` 自动测试与构建 |

> Windows ARM64、Linux 与 macOS 的工作流只覆盖核心库与命令行。完整桌面端和安装包的构建目标为 Windows x64。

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

### Linux 和 macOS 的凭据迁移

核心库通过 [keyring 的平台后端](https://docs.rs/keyring/3.6.3/keyring/)保存凭据。Linux 编译需要 pkg-config、D-Bus 与 OpenSSL 开发库，记住密码需要已解锁的 Secret Service。macOS 使用系统钥匙串。默认数据目录分别为 `$XDG_DATA_HOME/JLUConnect-Rust`（未设置时使用 `~/.local/share/JLUConnect-Rust`）和 `~/Library/Application Support/JLUConnect-Rust`。原先指定了 `LOCALAPPDATA` 或使用便携目录的用户沿用原路径。

常规启动时会尝试迁移数据目录中已登记账号的旧版 `.cred-*` 文件。迁移时先存入系统密钥库并读回核对，确认成功才移除对应的旧文件。密钥库不可用或账号不匹配时会提示存储异常并保留旧文件。请检查密钥库后重试。演示与自动化测试不使用个人密钥库。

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
│       ├── speed.rs            # 校内 / 教育网 / Cloudflare 多流实时测速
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

## 测速与结果对照

默认使用 IPv4 自动选点，点击“开始测速”即可。自动选点并行探测北京教育网和 Cloudflare，选用先返回有效下载数据的节点。校内测速需要单独选择。选点衡量开始响应的时间，无法保证该节点持续吞吐量最高。国际选项使用 Cloudflare，实际机房由网络路由决定。

下载最多 12 路并发，上传最多 8 路。单次下载和上传的停止阈值分别为 640 MiB 和 320 MiB。每阶段从 3 路开始，结合网卡协商速率、吞吐量增长和连续采样稳定性调整并发及测量时间。上传块大小在 128 KiB 到 2 MiB 之间自适应。达到阈值时提前结束，预热后有效采样不足时按全段计算。节点探测、协议开销和已经发出的数据会产生额外流量。

- 想对比 IPv4 和 IPv6 时，手动固定同一节点，分两次测量。若网卡、解析或路由不满足条件，程序会提示，不自动回退到其他协议。不同协议可能到达同一域名背后的不同机房。
- 主数值来自测速请求的应用层数据，网卡总速率取同一采样区间的物理网卡计数，包含后台应用和传输开销。网卡读数缺失或计数重置时显示横线。两者有差异时先暂停其他传输再复测。
- 只比较相同节点、相同协议且采样条件一致的结果。旧版记录仍可查看。最近 10 条记录可点击查看并固定节点复测。
- 不同工具、服务器与时段的测速结果不能单独证明账号限速。对照第三方测速时请核对服务器、协议、网络路径和测试时间。

## 隐私、安全与使用边界

- 营业厅同步、剪贴板导入和手动校准在写入前会核对账号与会话。断开或重新连接后需要重新打开内置营业厅。
- 测速由用户手动启动。关窗、断线、休眠和取消测速都会停止并发任务。结果仅保存在本机，可随历史记录清除。
- 导入配置失败时保留输入内容。导出会分别报告文件保存和剪贴板复制结果。导入关闭重连的配置会同时取消已有倒计时。

- **合规使用**：本客户端仅用于吉林大学校园网个人合法接入与链路管理，**不保存校园卡密码、不绕过营业厅验证码、不做 MAC 伪造或反代理绕过**。
- **凭据与日志安全**：校园网密码仅在用户勾选“记住密码”且认证成功后写入系统凭据存储。配置备份不含账号和密码。
- **计费参考**：本机流量、30 日日历和按月推算余额仅供参考，实际计费、余额与到期日请以[吉大校园网自助营业厅](https://ip.jlu.edu.cn/pay/)为准。
- **切勿公开敏感数据**：分享排查问题时请使用诊断页导出的「脱敏排障包」，不要直接公开本地 `settings.json`、`history.db` 或原始日志。

---

## 版本摘要

- **`v0.10.1`** 测速统一使用自适应采样，移除档位选择，保留协议切换与按节点复测。

- **`v0.10.0`** 新增校外自动选点、IPv4 与 IPv6 独立测速、三种测量模式、动态并发与采样、网卡速率对照及按历史记录复测。

- **`v0.9.1`** 修复营业厅跨会话写入、取消测速后继续传输、配置导入未停止重连、离线无线提示失效和备份失败提示错误。Linux 与 macOS 采用系统密钥库。

- **`v0.9.0`**：诊断死代理检测与一键修复、营业厅内置窗口手登同步、日/7 日/30 日统计与 30 日质量日历、CSV 导出、脱敏配置备份恢复、JLU.WIFI/热点场景协同、Inno Setup 安装包与代码签名脚本、跨平台适配与 4 平台 CI 矩阵。
- **`v0.8.0`**：智能联网检测、三档并发实时曲线测速（校内/教育网/国际）、计费来源与时效管理、前后端模块化重构、预发布校验与切换流程。
- **`v0.7.x`**：右侧停靠竖屏 UI、登录后展示主界面、多账号凭据隔离、网关用量读取与营业厅导入估算、Rust 工程置顶与原子更新回退。
