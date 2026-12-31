# 吉连 JLU Connect · Windows 11 有线版开发方案（v0.2 实施定稿）

本文档为 `d:\codex\2026-12-29\new-chat-4\outputs\JLUConnect-Win11-v0.2.md` 的工程落地参考，并纳入以下 5 项实现细化定稿：

1. **迟到登录成功清理顺序**：`LoginAsync` 返回 `LoginResult.Success(session)` 时若所属代号已被撤销，先执行带 800 ms 超时的 `LogoutAsync`，再执行 `DisposeAsync`，避免远端会话残留。
2. **事件背压隔离**：`SessionChanged` 走无损 FIFO 队列，绝不丢弃；`HeartbeatMeasured` 仅保留最新待消费槽位，允许合并。
3. **经有线网访问互联网探针**：通过 `SocketsHttpHandler.ConnectCallback` 显式将外发 Socket 绑定至目标有线网卡本地 IPv4；无有效地址或绑定失败时诚实返回 `Unverified`，不回退到默认 Wi-Fi 路由。
4. **挂起与关机预算**：`PowerModeChanged`（Suspend）与 `SessionEnding` 向协调器投递事件后，做有界等待（`<= 800 ms`），远低于 Windows 挂起超时上限，超时立即放行。
5. **单实例与原子保存**：单实例互斥量统一使用 `Local\JLUConnect.SingleInstance.<UserSidHash>`；`settings.json` 通过同目录临时文件 + `File.Replace` 原子替换并保留 `.bak` 供损坏恢复。

## 模拟与实网边界

- 首版使用 `MockAuthProvider` 验证 M1–M4 全部状态转换、IPC、网卡管理、诊断、托盘与持久化流程，并在界面中醒目标注“模拟模式”。
- 真实校园网认证（M5）通过实现 `IAuthenticationProvider` 与 `IAuthSession` 接入，无需修改状态机、UI、IPC 与诊断框架。
