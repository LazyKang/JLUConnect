using System.Diagnostics;
using JLUConnect.Core.Interfaces;
using JLUConnect.Infrastructure.Ipc;
using JLUConnect.Infrastructure.Storage;
using JLUConnect.Infrastructure.Windows;
using Serilog;
using Serilog.Extensions.Logging;

namespace JLUConnect.Agent;

internal static class Program
{
    [STAThread]
    private static int Main(string[] args)
    {
        if (args is ["--check-agent"]) return OfflineFixture.RunAsync().GetAwaiter().GetResult();
        ApplicationConfiguration.Initialize();
        try
        {
            var trayOnly = args.Contains("--tray", StringComparer.OrdinalIgnoreCase);
            var paths = new AppPaths();
            using var guard = AcquireOrActivate(paths.ProfileId, trayOnly);
            if (guard is null) return 0;
            if (!paths.IsDataDirectoryWritable)
                throw new IOException("吉连的数据目录不可写，请检查目录权限。");

            Log.Logger = LoggingConfiguration.CreateLogger(paths);
            using var logger = new SerilogLoggerFactory(Log.Logger, dispose: false);
            var runtime = new AgentRuntime(paths, logger);
            string? restart = null;
            try
            {
                runtime.StartAsync().GetAwaiter().GetResult();
                using var tray = new AgentTray(paths, runtime, logger);
                if (!trayOnly && !runtime.Settings.Current.StartMinimizedToTray) tray.ShowMainWindow();
                Application.Run(tray);
                restart = tray.RestartEntry;
            }
            finally
            {
                runtime.DisposeAsync().AsTask().GetAwaiter().GetResult();
            }
            guard.Dispose();
            if (restart is not null)
            {
                using var child = Process.Start(new ProcessStartInfo(restart)
                {
                    WorkingDirectory = Path.GetDirectoryName(restart)!,
                    UseShellExecute = false
                });
            }
            return 0;
        }
        catch (Exception ex)
        {
            Log.Error("Agent startup or shutdown failed ({ExceptionType})", ex.GetType().Name);
            MessageBox.Show("无法启动吉连后台，请检查数据目录及程序文件。可从固定入口重新打开。",
                "吉连 · 启动失败", MessageBoxButtons.OK, MessageBoxIcon.Warning);
            return 1;
        }
        finally { Log.CloseAndFlush(); }
    }

    private static SingleInstanceGuard? AcquireOrActivate(string profile, bool trayOnly)
    {
        var client = new NamedPipeIpcClient(IpcProtocol.BuildPipeName());
        while (true)
        {
            var guard = SingleInstanceGuard.TryAcquire();
            if (guard.IsPrimaryInstance) return guard;
            guard.Dispose();
            if (trayOnly) return null;
            var reply = client.SendAsync(profile, "show-window", TimeSpan.FromSeconds(2), TimeSpan.FromSeconds(4))
                .GetAwaiter().GetResult();
            if (reply?.Ok == true) return null;
            if (reply is not null && reply.ErrorCode != IpcProtocol.ErrorNoResponse)
            {
                MessageBox.Show(reply.Message ?? "请检查运行中的吉连版本。", "吉连 · 无法打开窗口",
                    MessageBoxButtons.OK, MessageBoxIcon.Warning);
                return null;
            }
            if (MessageBox.Show("吉连可能仍在启动，请稍等片刻，或双击托盘里的吉连图标。\n\n" +
                "如果正在切换版本，请在方便断网时从旧版托盘退出，再点「重试」。取消不会中断已有连接。",
                "吉连 · 后台暂未响应", MessageBoxButtons.RetryCancel, MessageBoxIcon.Information)
                != DialogResult.Retry) return null;
        }
    }
}
