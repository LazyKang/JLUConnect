# 吉连 · JLU Connect 0.9.0

吉林大学 Windows 11 x64 有线校园网客户端。Rust 工作区和构建入口位于本目录。桌面端独立维持认证会话，命令行通过本机命名管道操作同一个会话。

## 运行

构建后打开 `out\jlu-connect.exe`。Windows 需要 WebView2 运行时，请保留输出目录中的配套文件。开发构建尚未签名。

```powershell
.\out\jlu-connect.exe --demo
.\out\jlu-cli.exe status --demo --json
```

演示模式使用模拟网卡、内存数据库和独立命名管道，不登录校园网，不保存账号或修改开机启动。可在演示首页模拟超时和顶号。主动点击营业厅或网页认证入口会打开外部浏览器。

### 切换与升级

- 旧版仍在 `out\` 运行时，执行 `.\Build-Rust.ps1 -Offline` 会自动把经过校验的新版预发布到 `out\next\`，生成 `release.json` SHA-256 清单、`out\next\离线演示.lnk` 和 `out\切换到新版.lnk`，不会中断当前联网。
- 在方便短暂断网时，先右键托盘图标退出旧版，再双击 `out\切换到新版.lnk` 或运行 `.\Install-Next.ps1` 完成原子替换并保留 `out\.previous` 回退。关闭窗口只会回到托盘。
- 常规模式沿用 `%LOCALAPPDATA%\JLUConnect-Rust`，无需复制密码或数据库。若已开启开机启动，正常启动新版时会核对旧路径，仅当它指向本项目原来的 `rust\out\jlu-connect.exe --tray` 时才更新为新路径。演示模式、便携模式和其他安装路径不会触发这项迁移。
- 便携模式由程序同级的 `portable.flag` 启用。设置和历史位于 `data`。迁移便携目录前请退出托盘，备份并一同迁移该标记与数据。凭据仍属于当前 Windows 用户，移动目录后可能需要重新输入。
- 旧版只保存一个账号时，原计费资料和提醒会迁入该账号。存在多个账号或归属不明时，旧资料保留在设置的 `unassigned` 项里，不会套用给任一账号。请在对应账号连接后重新从营业厅导入或校准。
- [原 C# 工程](legacy/csharp/README.md) 已完整移至 `legacy/csharp/`，保留原解决方案、构建脚本、说明和测试。Rust 主程序不依赖它，两个版本不能同时认证。

## 0.9.0 新增与改进

| 模块 | 当前行为 |
| --- | --- |
| 诊断一键修复 | 诊断页自动探测本机系统代理端口存活状态（区分正常代理与失效死代理），提供显式触发的「刷新 DNS」「续约 DHCP」「关闭失效代理」「网络设置」一键修复 |
| 营业厅内嵌手登同步 | 账户页新增独立内置 WebView 窗口打开 `https://ip.jlu.edu.cn/pay/`，由用户手动输入校园卡密码与验证码登录（不保存密码、不绕验证码），进入信息页后自动识别余额与登记 MAC 并关闭窗口 |
| 统计与配置备份 | 流量图支持「日 / 7 日 / 30 日」切换，新增近 30 日网络质量日历、30 日流量 CSV 导出，以及不含账号密码的偏好配置 JSON 备份与恢复 |
| 无线场景自动协同 | 低频识别 `JLU.WIFI` / `JLU.PC` 与个人无线/热点场景：连校园无线时引导网页认证，连个人热点时静默待机 |
| 安装包与代码签名 | 新增 Inno Setup 6 安装包脚本（`installer/JLUConnect.iss`）、`scripts/Build-Installer.ps1` 与 Authenticode 代码签名脚本 `scripts/Sign-Binaries.ps1` |
| 跨平台架构与 CI 矩阵 | 解耦 `core/src/platform/{windows,unix}.rs`、`core/src/ipc.rs`（命名管道 / Unix Socket）与 `src-tauri/src/native.rs`，CI 矩阵覆盖 Windows x64（含安装包）、Windows ARM64、Linux x64 与 macOS ARM64 |

## 0.8.0 新增与改进

| 模块 | 当前行为 |
| --- | --- |
| 智能联网检测 | 首页与诊断区分校内、外网、DNS 和 IPv6，结合系统代理、Clash/Mihomo 与 TUN/VPN 路由提示；外网检测异常仅提示诊断，不触发断连或重连 |
| 校园网测速 | 仅在点击“开始测速”后运行，支持“校内（`speedtest.jlu.edu.cn`）”“教育网（CERNET 北京）”与“国际（Cloudflare）”三档切换；采用 6 路并发下载 / 4 路并发上传 + 预热稳态窗口计时，测速过程实时展示动态速率、阶段进度、曲线与 ICMP 延迟/抖动/丢包，同步显示 `Mbps` 与 `MB/s` 及最近 10 次同节点对比 |
| 计费来源与时效 | 明确标示网关、营业厅导入或手动校准来源；网关余额 15 分钟有效，超时回退到本地估算；本地校准超过 30 天提示更新并暂停余额不足提醒；支持小数余额与仅修改登记 MAC |
| 模块化拆分与 CI | 后端引擎拆分为 `core/src/engine/` 子模块，前端页面拆分为 `frontend/src/views/` 独立视图；新增 `.github/workflows/windows.yml` 自动构建与测试工作流 |
| 预发布与安全切换 | 旧版运行时自动输出至 `out\next\` 并生成 SHA-256 校验清单，通过 `Install-Next.ps1` / `out\切换到新版.lnk` 原子替换并保留 `out\.previous` 回退 |

## 0.7.1 修复

| 场景 | 当前行为 |
| --- | --- |
| 保存的凭据损坏或缺失 | 只读取指定账号的凭据并核对账号身份。失败时停止自动登录并提示重新输入 |
| 多账号 | 当前会话与下次默认账号分开。余额校准、登记 MAC、续费提醒按账号隔离。网关快照随会话失效，临时登录只保留当次资料 |
| 清除凭据 | 登录页的“管理账号”支持单个移除和全部清除。删除失败的项目保留供重试，恢复设置备份不会恢复刚移除的账号 |
| 链路变化 | 两次连续采样均偏离建连时的网卡或 IPv4 地址才结束旧会话。一次抖动或仅默认路由变化不会主动断开 |
| 掉线统计 | 仅将已在线会话的异常中断计一次。认证失败、重试、手动断开和正常休眠不计入掉线 |
| 窗口与托盘 | 关闭窗口后释放页面。低频采样携带时间和采样间隔，重新打开后只展示最近 60 秒的有效区间 |
| 诊断与休眠 | 网络探测及手动网关查询不再占用会话命令队列。休眠和关机仍受系统时限影响，注销尽力完成 |
| 更新 | 先编译和自检，再校验目标文件。保留上一版文件，替换中途失败时尝试回退。输出目录固定，不自动打包 |

## 开发与构建

Windows x64 环境需要 PowerShell 5.1 或 7、Node.js 22.12 以上兼容版本、稳定版 Rust、对应的本机编译工具、WebView2 和 Edge。使用其他 Chromium 浏览器时，可通过环境变量 `JLU_BROWSER` 指定其可执行文件。项目不下载浏览器。

```powershell
# 在仓库根目录执行。首次构建会下载锁定的依赖。
.\Build-Rust.ps1

# 缓存齐全时离线构建
.\Build-Rust.ps1 -Offline

# 输出到单独的测试目录
.\Build-Rust.ps1 -Offline -Destination .\target\preview
```

本机可用不纳入版本控制的 `tools.local` 指向独立的 Rust、LLVM-MinGW 和依赖缓存目录。使用系统工具链的环境无需此文件。编译脚本只设置当前进程的环境变量，结束时恢复。

构建脚本执行前端类型检查与生产构建、Edge 模拟界面测试、更新回退测试、Rust 核心测试、工作区编译，以及桌面程序的 `--check-cli` 和 `--check-ui` 自检。隐藏窗口自检使用独立的模拟会话。运行构建前请退出其他离线演示，以免占用模拟管道。若目标目录中的程序仍在运行，部署会停止，不会强制关闭程序。

已成功更新过的目录可在 `out\.previous` 找到上一次替换的文件。需要手动回退时，先从托盘退出，备份本地数据，再将上一版的配套程序文件一起恢复到 `out`。不要覆盖 `data` 和 `portable.flag`。

## 代码索引

| 路径 | 内容 |
| --- | --- |
| [core](core/src) | Rust、Tokio。认证会话、重连状态、Windows 网卡与凭据、诊断、JSON 设置和 SQLite 历史 |
| [src-tauri](src-tauri/src) | Tauri 2 窗口、托盘、通知、右侧停靠、快捷键与系统事件 |
| [frontend](frontend/src) | Vue 3、TypeScript、Tailwind CSS、Reka UI、Lucide 和 ECharts |
| [cli](cli/src/main.rs) | 当前 Windows 用户、同目录可执行文件之间的本机命令行控制 |
| [tests](tests) | 离线界面和部署测试。Rust 单元测试在 `core/src`，可单独执行 `cargo test -p jlu-core --locked` |
| [scripts](scripts) | 经过校验的文件替换和失败回退，以及 Inno Setup 安装包与代码签名脚本 |
| [installer](installer/JLUConnect.iss) | Windows Inno Setup 6 安装包脚本 |
| [Install-Next.ps1](Install-Next.ps1) | 校验 `out\next\release.json` 的 SHA-256 哈希并安全切换到新版 |
| [windows.yml](.github/workflows/windows.yml) | GitHub Actions 多平台 CI（Windows x64/ARM64、Linux x64、macOS ARM64）与安装包构建 |
| [使用说明](使用说明.txt) | 随程序一起发布的简明说明 |

## 使用边界

- 真实连接请选择物理有线网卡。顶号、欠费、凭据错误和端口占用等情况会暂停自动重连。主动断开后保持离线，手动连接可恢复。
- 设置存入 `settings.json`，历史存入启用 WAL 的 `history.db`。密码仅在勾选记住且认证成功后写入 Windows 凭据管理器。不要公开本地设置、日志和命令行原始输出。
- 近 7 日流量、月累计和连接事件按本机统计。校方网关返回的用量单独展示，未提供余额时可导入营业厅文本进行估算。真实余额、计费和到期日以校方为准。
- `jlu-cli.exe` 支持 `show`、`status`、`doctor`、`login` 和 `logout`。除 `show` 外须先启动同目录的桌面端。实网 `doctor` 会进行 DNS、校内和外部网络连通性检查。命令行不接收密码。
- 本版验证范围包含本地 UDP 回环和模拟故障。实际校网长时间保活、物理拔插网线和系统睡眠恢复仍需在真实环境观察。
