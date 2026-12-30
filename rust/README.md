# 吉连 0.5.0 · Rust 版

面向 Windows 11 x64 的吉林大学有线校园网客户端。程序由 Rust、Tokio、Tauri 2 和 Vue 3 实现，运行时需要 WebView2。桌面端独立管理会话，不依赖原有 C# 程序或官方客户端进程。已有的 C# 版可以保留。

## 先体验

在此目录打开 PowerShell，运行 `.\out\jlu-connect.exe --demo`。演示模式使用独立的本地控制通道、模拟网卡和内存数据库。无需账号，可模拟超时和顶号，观察重连、暂停和托盘恢复。演示不会发出校园网认证请求，不保存账号或修改开机启动。

准备实际连接时，请先保存联网中的工作，退出旧版吉连并确认官方客户端没有占用认证端口。切换期间会暂时断网。

1. 打开 `out\jlu-connect.exe`，在“偏好设置”确认有线网卡。自动选择会检查物理网卡和路由，手选后按网卡 GUID 记忆。
2. 在“网络概览”输入校园网账号和密码。首次运行默认不自动登录。选择“记住密码”后，客户端在首次认证成功时将凭据保存到当前用户的 Windows 凭据管理器。旧版密码不会迁移。
3. 关闭窗口会释放窗口和页面，托盘继续管理会话。单击托盘图标可恢复窗口。主动断开后会保持离线。遇到顶号、欠费、密码错误、绑定失败或端口冲突时，先查看“网络诊断”和连接事件，再按提示处理。
4. 如需切回旧版，从 Rust 版托盘退出，再启动原有的吉连。若启用了开机启动，切换前请在设置中关闭，避免同时启动两个版本。

## 代码结构

| 目录 | 职责 |
| --- | --- |
| `core/src/auth.rs` | 有线网登录、保活、注销、错误分类与本地模拟会话 |
| `core/src/engine.rs` | 串行处理命令和会话事件，管理重连、采样、休眠与恢复 |
| `core/src/platform.rs` | Windows 网卡、路由、端口占用、凭据与单实例检查 |
| `core/src/store.rs` | JSON 设置和备份、SQLite 历史与统计 |
| `core/src/ipc.rs` 与 `cli/` | 桌面端和命令行共用一条会话，通过本机命名管道通信 |
| `src-tauri/` | Tauri 桌面窗口、托盘、快捷键、系统事件和命令入口 |
| `frontend/` | Vue 3、TypeScript、Tailwind CSS、Reka UI、本地组件、Lucide 与 ECharts |
| `tests/ui.cjs` | 用模拟数据验证编译后的界面、图表、紧凑模式和登录表单 |

## 本地数据

常规模式在 `%LOCALAPPDATA%\JLUConnect-Rust` 保存 `settings.json`、设置备份和 `history.db`。程序目录中存在 `portable.flag` 时，应用设置和历史改存同级 `data` 子目录。请确保该目录可写。SQLite 采用 WAL 模式，复制数据前请退出托盘。便携模式的密码仍留在当前 Windows 用户的凭据管理器中。

首页显示最近 60 秒的网卡速率。历史页提供近 7 日流量、近 24 小时心跳质量和连接事件。网卡统计可能包含其他程序流量，心跳延迟仅反映认证会话。计费、余额和套餐以学校自助营业厅为准。账户页提供营业厅入口和手动设置的续费提醒。分享诊断时请使用界面中的分享版，命令行输出可能含有本机信息。

## 命令行

```powershell
.\out\jlu-cli.exe show --demo
.\out\jlu-cli.exe status --demo --json
.\out\jlu-cli.exe doctor --demo
.\out\jlu-cli.exe logout --demo
.\out\jlu-cli.exe login --demo
```

去掉 `--demo` 可控制实网版。`show` 可以启动同目录下的桌面端，其余命令要求对应的客户端已运行。实网 `login` 仅使用本版已保存的凭据，命令行不接收密码。

## 构建与更新

在当前计算机上使用 PowerShell 7 和本地缓存，可在此目录直接执行下列命令。

```powershell
.\Build-Rust.ps1 -Offline
```

脚本先构建前端，再跑核心测试、编译 Rust 工作区，并用独立模拟会话检查命令行和隐藏的 WebView2 窗口。验证成功后更新固定的 `out` 目录，不生成压缩包。若该目录中的程序仍在运行，脚本会提示退出，保留正在使用的程序。请勿将 `WebView2Loader.dll` 和可执行文件分开。

本机的 `tools.local` 指向独立工具链和依赖缓存，不纳入版本控制。在新的 Windows x64 开发环境中请先安装 PowerShell 7、Node.js 22.12 或更高兼容版本、稳定版 Rust、匹配的 Windows 本机编译工具及 WebView2。使用系统工具链时无需 `tools.local`，第一次执行 `.\Build-Rust.ps1` 时需联网获取锁定的依赖。可用 `-Destination` 指定另一输出目录。

额外界面测试需要 Node 能加载 `playwright`，并有可运行的 Chromium 或 Edge。完成前端构建后可执行以下命令，按实际安装位置调整浏览器路径。

```powershell
$env:JLU_BROWSER = 'C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe'
$env:JLU_PREVIEW_DIR = Join-Path $PWD 'out\previews'
node .\tests\ui.cjs
```

本版为未签名的开发构建。已覆盖离线协议样例、本机 UDP 回环和模拟会话，仍需在实际校园网验证首次认证、长时间保活及真实睡眠唤醒。当前范围限有线网，未接入校方余额查询接口、无线认证、独立测速或自动更新。
