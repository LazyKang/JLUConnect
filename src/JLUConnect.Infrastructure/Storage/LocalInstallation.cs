namespace JLUConnect.Infrastructure.Storage;

// Shared with the small bootstrap executable. No WPF, services, credentials or network required.
internal static class LocalInstallation
{
    public const string EntryName = "吉连.exe";

    public static string? EntryPath(string applicationDirectory, bool portable)
    {
        if (portable) return null;
        var builds = new DirectoryInfo(applicationDirectory).Parent;
        if (builds?.Name != "builds" || builds.Parent is not { } root) return null;
        var entry = Path.Combine(root.FullName, EntryName);
        return File.Exists(entry) && File.Exists(Path.Combine(root.FullName, "active.txt")) ? entry : null;
    }

    public static string? PendingEntry(string applicationDirectory, bool portable)
    {
        var entry = EntryPath(applicationDirectory, portable);
        if (entry is null) return null;
        var current = Resolve(Path.GetDirectoryName(entry)!, "active.txt");
        return current is not null && !string.Equals(Path.TrimEndingDirectorySeparator(applicationDirectory),
            current, StringComparison.OrdinalIgnoreCase) ? entry : null;
    }

    // Do not run arbitrary paths from a version marker, or cross the portable profile boundary.
    public static string? Resolve(string root, string marker)
    {
        try
        {
            var path = Path.Combine(root, marker);
            if (!File.Exists(path) || new FileInfo(path).Length > 128) return null;
            using var file = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read | FileShare.Delete);
            using var reader = new StreamReader(file);
            var id = reader.ReadToEnd().Trim();
            if (id.Length is < 1 or > 80 || !char.IsAsciiDigit(id[0]) ||
                id.Any(c => !char.IsAsciiLetterOrDigit(c) && c is not ('.' or '-'))) return null;

            var builds = Path.Combine(root, "builds");
            var dir = Path.Combine(builds, id);
            if (!Directory.Exists(dir) || File.Exists(Path.Combine(dir, "portable.flag")) ||
                File.GetAttributes(dir).HasFlag(FileAttributes.ReparsePoint) ||
                File.GetAttributes(builds).HasFlag(FileAttributes.ReparsePoint)) return null;
            foreach (var item in new[] { "JLUConnect.App.exe", "JLUConnect.App.dll", "JLUConnect.App.runtimeconfig.json",
                "JLUConnect.App.deps.json", "JLUConnect.Core.dll", "JLUConnect.Infrastructure.dll", "Wpf.Ui.dll", "e_sqlite3.dll" })
            {
                var info = new FileInfo(Path.Combine(dir, item));
                if (!info.Exists || info.Length == 0 || info.Attributes.HasFlag(FileAttributes.ReparsePoint)) return null;
            }
            if (Version.TryParse(id.Split('-')[0], out var version) && version >= new Version(0, 4, 0))
            {
                foreach (var item in new[] { "JLUConnect.Agent.exe", "JLUConnect.Agent.dll", "JLUConnect.Agent.deps.json",
                    "JLUConnect.Agent.runtimeconfig.json", "Serilog.Extensions.Logging.dll" })
                {
                    var info = new FileInfo(Path.Combine(dir, item));
                    if (!info.Exists || info.Length == 0 || info.Attributes.HasFlag(FileAttributes.ReparsePoint)) return null;
                }
            }
            return dir;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { return null; }
    }
}
