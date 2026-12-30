using System.Security.Cryptography;
using System.Text;
using JLUConnect.Core.Interfaces;

namespace JLUConnect.Infrastructure.Storage;

public sealed class AppPaths : IAppPaths
{
    public const string PortableFlagFileName = "portable.flag";

    public AppPaths(string? baseDirectoryOverride = null, string? localAppDataOverride = null)
    {
        BaseDirectory = Path.GetFullPath(baseDirectoryOverride ?? AppContext.BaseDirectory);
        IsPortable = File.Exists(Path.Combine(BaseDirectory, PortableFlagFileName));

        if (IsPortable)
        {
            DataDirectory = Path.Combine(BaseDirectory, "data");
        }
        else
        {
            var localAppData = localAppDataOverride
                ?? Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
            DataDirectory = Path.Combine(localAppData, "JLUConnect");
        }

        SettingsPath = Path.Combine(DataDirectory, "settings.json");
        SettingsBackupPath = Path.Combine(DataDirectory, "settings.json.bak");
        HistoryDatabasePath = Path.Combine(DataDirectory, "history.db");
        LogDirectory = Path.Combine(DataDirectory, "logs");

        ProfileId = ComputeProfileId(IsPortable, DataDirectory);
        (IsDataDirectoryWritable, WritableError) = CheckWritable(DataDirectory);
    }

    public bool IsPortable { get; }
    public string BaseDirectory { get; }
    public string DataDirectory { get; }
    public string SettingsPath { get; }
    public string SettingsBackupPath { get; }
    public string HistoryDatabasePath { get; }
    public string LogDirectory { get; }
    public string ProfileId { get; }
    public bool IsDataDirectoryWritable { get; }
    public string? WritableError { get; }

    public static string ComputeProfileId(bool isPortable, string dataDirectory)
    {
        var normalized = Path.GetFullPath(dataDirectory).TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar).ToUpperInvariant();
        var raw = $"{(isPortable ? "portable" : "installed")}|{normalized}";
        var hash = SHA256.HashData(Encoding.UTF8.GetBytes(raw));
        return Convert.ToHexString(hash)[..16].ToLowerInvariant();
    }

    private static (bool Ok, string? Error) CheckWritable(string directory)
    {
        try
        {
            Directory.CreateDirectory(directory);
            var probe = Path.Combine(directory, $".write-probe-{Guid.NewGuid():N}.tmp");
            File.WriteAllText(probe, "ok");
            File.Delete(probe);
            return (true, null);
        }
        catch (Exception ex)
        {
            return (false, ex.Message);
        }
    }
}
