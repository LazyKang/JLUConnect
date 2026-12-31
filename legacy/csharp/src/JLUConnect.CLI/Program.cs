using System.Diagnostics;
using System.Text;
using System.Text.Json;
using JLUConnect.Core.Auth;
using JLUConnect.Core.Connection;
using JLUConnect.Core.Models;
using JLUConnect.Infrastructure.Auth;
using JLUConnect.Infrastructure.Credentials;
using JLUConnect.Infrastructure.Ipc;
using JLUConnect.Infrastructure.Network;
using JLUConnect.Infrastructure.Storage;
using Microsoft.Extensions.Logging.Abstractions;

Console.OutputEncoding = Encoding.UTF8;

var argsList = args.ToList();
var asJson = argsList.Remove("--json");
var cmd = argsList.Count > 0 ? argsList[0].Trim().ToLowerInvariant() : "--help";

if (cmd is "--help" or "-h" or "help")
{
    Console.WriteLine("""
        吉连 JLU Connect CLI
        用法:
          JLUConnect.CLI status [--json]   查询主程序会话快照
          JLUConnect.CLI login  [--json]   请求主程序发起连接（未运行时自动以托盘模式启动）
          JLUConnect.CLI logout [--json]   请求主程序取消重连并注销
          JLUConnect.CLI doctor [--json]   运行网络与端口诊断（主程序未运行时只读执行）
        """);
    return 0;
}

var paths = new AppPaths();
var editionLabel = paths.IsPortable ? "便携版" : "安装版";
var pipeName = IpcProtocol.BuildPipeName();
var ipcClient = new NamedPipeIpcClient(pipeName);
var jsonOptions = new JsonSerializerOptions { PropertyNamingPolicy = JsonNamingPolicy.CamelCase, WriteIndented = true };

// Distinguish no listener from a running client whose pipe is unavailable. Only the
// former may start a new process. The startup polling loop below already owns its retry.
async Task<IpcResponse?> SendToExistingAsync(string command, int connectMs, int replySeconds)
{
    var reply = await ipcClient.SendAsync(paths.ProfileId, command,
        TimeSpan.FromMilliseconds(connectMs), TimeSpan.FromSeconds(replySeconds));
    if (reply is not null || !SingleInstanceGuard.IsPresent()) return reply;
    return new IpcResponse(IpcProtocol.CurrentVersion, string.Empty, false,
        IpcProtocol.ErrorNoResponse, IpcProtocol.NoResponseMessage);
}

switch (cmd)
{
    case "status":
    {
        var resp = await SendToExistingAsync("status", 1200, 5);
        if (resp is null)
        {
            return PrintResult(asJson, new { ok = false, running = false, message = "主程序未运行（未推断校方会话状态）。" }, 0);
        }
        return PrintIpcResponse(asJson, resp);
    }

    case "logout":
    {
        var resp = await SendToExistingAsync("logout", 1200, 8);
        if (resp is null)
        {
            return PrintResult(asJson, new { ok = false, running = false, message = "主程序未运行，没有可操作的本地会话（不代表远端已下线）。" }, 0);
        }
        return PrintIpcResponse(asJson, resp);
    }

    case "login":
    {
        // Let a running instance validate its profile and any session-only credentials.
        var resp = await SendToExistingAsync("login", 1000, 10);
        if (resp is null)
        {
            var credStore = new WindowsCredentialStore(paths);
            if (!credStore.HasPersistentCredential(SessionCoordinator.DefaultCredentialKey))
                return PrintResult(asJson, new { ok = false, errorCode = IpcProtocol.ErrorMissingCredential, message = "尚未保存凭据，请在桌面端「账户」页面完成保存后重试。" }, 2);

            var appExe = Path.Combine(paths.BaseDirectory, "JLUConnect.App.exe");
            if (!File.Exists(appExe))
            {
                return PrintResult(asJson, new { ok = false, message = $"未找到同目录主程序：{appExe}（CLI 不会退化为第二个认证进程）。" }, 1);
            }

            try
            {
                Process.Start(new ProcessStartInfo
                {
                    FileName = appExe,
                    Arguments = "--tray",
                    WorkingDirectory = paths.BaseDirectory,
                    UseShellExecute = true
                });
            }
            catch (Exception ex)
            {
                return PrintResult(asJson, new { ok = false, message = $"启动主程序失败：{ex.Message}" }, 1);
            }

            // Poll pipe until ready (bounded 8s), never degrading into a second auth process.
            var deadline = DateTimeOffset.UtcNow.AddSeconds(8);
            while (DateTimeOffset.UtcNow < deadline)
            {
                await Task.Delay(250);
                resp = await ipcClient.SendAsync(paths.ProfileId, "login", TimeSpan.FromMilliseconds(800), TimeSpan.FromSeconds(10));
                if (resp is not null) break;
            }

            if (resp is null)
            {
                return PrintResult(asJson, new { ok = false, message = "已尝试启动主程序，但等待管道就绪超时。请检查是否已有另一发行模式在运行。" }, 1);
            }
        }

        return PrintIpcResponse(asJson, resp);
    }

    case "doctor":
    {
        var resp = await ipcClient.SendAsync(paths.ProfileId, "doctor", TimeSpan.FromMilliseconds(1200), TimeSpan.FromSeconds(15));
        if (resp is not null)
        {
            return PrintIpcResponse(asJson, resp);
        }

        // App not running -> run read-only diagnostics directly without binding any auth port.
        var settingsStore = new JsonSettingsStore(paths, NullLogger<JsonSettingsStore>.Instance);
        await settingsStore.LoadAsync();
        var adapterService = new WindowsNetworkAdapterService();
        var portService = new WindowsPortDiagnosticsService();
        var probeService = new BoundConnectivityProbeService();
        var credStore = new WindowsCredentialStore(paths);
        var realProvider = new JluDrcomAuthProvider(settingsStore, credStore, portService, NullLogger<JluDrcomAuthProvider>.Instance);
        var mockProvider = new MockAuthProvider { Scenario = settingsStore.Current.MockScenario };
        var provider = new DelegatingAuthProvider(settingsStore, realProvider, mockProvider);
        var diagService = new DiagnosticService(adapterService, portService, probeService, settingsStore, provider);
        var report = await diagService.RunAsync(currentSnapshot: null);

        if (asJson)
        {
            Console.WriteLine(JsonSerializer.Serialize(new { ok = true, mode = "cli-readonly", edition = editionLabel, report }, jsonOptions));
        }
        else
        {
            Console.WriteLine(diagService.ExportRedactedReport(report));
        }
        return 0;
    }

    default:
        Console.Error.WriteLine($"未知命令：{cmd}。运行 JLUConnect.CLI --help 查看用法。");
        return 1;
}

int PrintIpcResponse(bool json, IpcResponse resp)
{
    if (json)
    {
        Console.WriteLine(JsonSerializer.Serialize(resp, jsonOptions));
    }
    else
    {
        if (!resp.Ok)
        {
            Console.WriteLine($"[失败{(resp.ErrorCode is null ? "" : $" / {resp.ErrorCode}")}] {resp.Message}");
        }
        else
        {
            Console.WriteLine(resp.Message ?? "执行成功。");
            if (!string.IsNullOrWhiteSpace(resp.PayloadJson))
            {
                Console.WriteLine(resp.PayloadJson);
            }
        }
    }
    return resp.Ok ? 0 : resp.ErrorCode switch
    {
        IpcProtocol.ErrorProfileMismatch => 3,
        IpcProtocol.ErrorMissingCredential => 2,
        _ => 1
    };
}

int PrintResult(bool json, object obj, int exitCode)
{
    if (json)
    {
        Console.WriteLine(JsonSerializer.Serialize(obj, jsonOptions));
    }
    else
    {
        var prop = obj.GetType().GetProperty("message");
        Console.WriteLine(prop?.GetValue(obj)?.ToString() ?? obj.ToString());
    }
    return exitCode;
}
