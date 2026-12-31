using JLUConnect.Infrastructure.Storage;
using System.Diagnostics;
using System.Runtime.InteropServices;

namespace JLUConnect.Launcher;

internal static class Launcher
{
    private static readonly string Root = AppContext.BaseDirectory;

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern int MessageBoxW(nint parent, string text, string caption, uint type);

    [STAThread]
    private static int Main(string[] args)
    {
        var check = args.Contains("--check");
        var current = LocalInstallation.Resolve(Root, "active.txt");
        var selected = current ?? LocalInstallation.Resolve(Root, "previous.txt");
        // Validation mode has no UI, IPC, networking or account access. 2 indicates fallback.
        if (check) return selected is null ? 1 : current is null ? 2 : 0;
        try
        {
            if (selected is null) throw new IOException("未找到完整的吉连版本，请重新执行本地更新。");
            var hasAgent = Version.TryParse(Path.GetFileName(selected).Split('-')[0], out var version)
                && version >= new Version(0, 4, 0);
            var start = new ProcessStartInfo(Path.Combine(selected, hasAgent ? "JLUConnect.Agent.exe" : "JLUConnect.App.exe"))
            {
                UseShellExecute = false,
                WorkingDirectory = selected
            };
            if (args.Contains("--tray", StringComparer.OrdinalIgnoreCase)) start.ArgumentList.Add("--tray");
            using var process = Process.Start(start);
            if (process is null) throw new IOException("无法启动吉连。");
            return 0;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or System.ComponentModel.Win32Exception)
        {
            MessageBoxW(0, ex.Message, "吉连 · 启动失败", 0x10);
            return 1;
        }
    }
}
