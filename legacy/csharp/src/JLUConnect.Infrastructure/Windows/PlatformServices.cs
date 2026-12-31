using JLUConnect.Infrastructure.Storage;
using System.Text.RegularExpressions;
using JLUConnect.Core.Interfaces;
using Microsoft.Win32;
using Serilog;
using Serilog.Events;

namespace JLUConnect.Infrastructure.Windows;

public sealed class RegistryAutoStartService : IAutoStartService
{
    private const string RunKeyPath = @"Software\Microsoft\Windows\CurrentVersion\Run";
    private readonly string _valueName;
    internal static string GetValueName(IAppPaths paths) =>
        paths.IsPortable ? $"JLUConnect.Portable.{paths.ProfileId}" : "JLUConnect";

    internal static bool OwnsEntry(string? command, string executable) =>
        string.Equals(command?.Trim(), $"\"{executable}\" --tray", StringComparison.OrdinalIgnoreCase);

    private readonly string _executablePath;

    public RegistryAutoStartService(IAppPaths paths, string? executablePath = null)
    {
        _valueName = GetValueName(paths);
        _executablePath = executablePath ?? StartupPath(paths, Environment.ProcessPath ?? AppContext.BaseDirectory);
    }

    internal static string StartupPath(IAppPaths paths, string fallback) =>
        LocalInstallation.EntryPath(paths.BaseDirectory, paths.IsPortable) ?? fallback;

    public bool IsEnabled()
    {
        try
        {
            using var key = Registry.CurrentUser.OpenSubKey(RunKeyPath, writable: false);
            var val = key?.GetValue(_valueName) as string;
            return OwnsEntry(val, _executablePath);
        }
        catch
        {
            return false;
        }
    }

    public void SetEnabled(bool enabled)
    {
        using var key = Registry.CurrentUser.CreateSubKey(RunKeyPath, writable: true);
        var existing = key.GetValue(_valueName) as string;
        if (!string.IsNullOrEmpty(existing) && !OwnsEntry(existing, _executablePath))
            throw new InvalidOperationException("该启动项属于其他路径，请先在原程序中关闭开机自启。");
        if (enabled)
        {
            key.SetValue(_valueName, $"\"{_executablePath}\" --tray");
        }
        else
        {
            key.DeleteValue(_valueName, throwOnMissingValue: false);
        }
    }
}

public static partial class LogRedactor
{
    [GeneratedRegex(@"(?i)(password|passwd|pwd|token|secret)\s*[:=]\s*[^\s,;""']+", RegexOptions.Compiled)]
    private static partial Regex SecretPattern();

    public static string Redact(string? text)
    {
        if (string.IsNullOrEmpty(text)) return string.Empty;
        return SecretPattern().Replace(text, "$1=[REDACTED]");
    }
}

public static class LoggingConfiguration
{
    public static Serilog.ILogger CreateLogger(IAppPaths paths)
    {
        var cfg = new LoggerConfiguration()
            .MinimumLevel.Information()
            .MinimumLevel.Override("Microsoft", LogEventLevel.Warning)
            .Enrich.FromLogContext();

        if (paths.IsDataDirectoryWritable)
        {
            Directory.CreateDirectory(paths.LogDirectory);
            var logFile = Path.Combine(paths.LogDirectory, "jluconnect-.log");
            cfg = cfg.WriteTo.File(
                logFile,
                rollingInterval: RollingInterval.Day,
                fileSizeLimitBytes: 1024 * 1024,
                rollOnFileSizeLimit: true,
                retainedFileCountLimit: 3,
                shared: true,
                outputTemplate: "{Timestamp:yyyy-MM-dd HH:mm:ss.fff} [{Level:u3}] {Message:lj}{NewLine}{Exception}");
        }

        return cfg.CreateLogger();
    }
}
