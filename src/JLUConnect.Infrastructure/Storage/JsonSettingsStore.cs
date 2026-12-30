using System.Text.Json;
using System.Text.Json.Serialization;
using JLUConnect.Core.Interfaces;
using JLUConnect.Core.Models;
using Microsoft.Extensions.Logging;

namespace JLUConnect.Infrastructure.Storage;

public sealed class JsonSettingsStore : ISettingsStore
{
    private static readonly JsonSerializerOptions SerializerOptions = new()
    {
        WriteIndented = true,
        PropertyNamingPolicy = JsonNamingPolicy.CamelCase,
        Converters = { new JsonStringEnumConverter() }
    };

    private readonly IAppPaths _paths;
    private readonly ILogger<JsonSettingsStore> _logger;
    private readonly SemaphoreSlim _gate = new(1, 1);
    private AppSettings _current = new();

    public JsonSettingsStore(IAppPaths paths, ILogger<JsonSettingsStore> logger)
    {
        _paths = paths;
        _logger = logger;
    }

    public AppSettings Current => Volatile.Read(ref _current);
    public bool WasRecoveredFromBackup { get; private set; }
    public string? LastLoadWarning { get; private set; }

    public async Task<AppSettings> LoadAsync(CancellationToken ct = default)
    {
        await _gate.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            WasRecoveredFromBackup = false;
            LastLoadWarning = null;

            if (File.Exists(_paths.SettingsPath))
            {
                try
                {
                    var json = await File.ReadAllTextAsync(_paths.SettingsPath, ct).ConfigureAwait(false);
                    var loaded = JsonSerializer.Deserialize<AppSettings>(json, SerializerOptions);
                    if (loaded is not null)
                    {
                        Volatile.Write(ref _current, loaded);
                        return loaded;
                    }
                    LastLoadWarning = "主配置文件内容为空，尝试从备份恢复。";
                }
                catch (Exception ex)
                {
                    _logger.LogWarning(ex, "Primary settings.json corrupted; attempting .bak recovery");
                    LastLoadWarning = "主配置文件损坏，已尝试从备份恢复。";
                }

                if (File.Exists(_paths.SettingsBackupPath))
                {
                    try
                    {
                        var bakJson = await File.ReadAllTextAsync(_paths.SettingsBackupPath, ct).ConfigureAwait(false);
                        var bakLoaded = JsonSerializer.Deserialize<AppSettings>(bakJson, SerializerOptions);
                        if (bakLoaded is not null)
                        {
                            WasRecoveredFromBackup = true;
                            LastLoadWarning = "主配置文件损坏，已自动从 settings.json.bak 恢复。";
                            Volatile.Write(ref _current, bakLoaded);
                            await SaveCoreAsync(bakLoaded, ct).ConfigureAwait(false);
                            return bakLoaded;
                        }
                    }
                    catch (Exception ex)
                    {
                        _logger.LogWarning(ex, "Backup settings.json.bak also unreadable; using defaults");
                        LastLoadWarning = "主配置与备份文件均损坏，已使用默认设置。";
                    }
                }
            }

            var defaults = new AppSettings();
            Volatile.Write(ref _current, defaults);
            return defaults;
        }
        finally
        {
            _gate.Release();
        }
    }

    public async Task SaveAsync(AppSettings settings, CancellationToken ct = default)
    {
        ArgumentNullException.ThrowIfNull(settings);
        await _gate.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            await SaveCoreAsync(settings, ct).ConfigureAwait(false);
            Volatile.Write(ref _current, settings);
        }
        finally
        {
            _gate.Release();
        }
    }

    public async Task UpdateAsync(Func<AppSettings, AppSettings> updater, CancellationToken ct = default)
    {
        ArgumentNullException.ThrowIfNull(updater);
        await _gate.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            var next = updater(_current);
            await SaveCoreAsync(next, ct).ConfigureAwait(false);
            Volatile.Write(ref _current, next);
        }
        finally
        {
            _gate.Release();
        }
    }

    private async Task SaveCoreAsync(AppSettings settings, CancellationToken ct)
    {
        if (!_paths.IsDataDirectoryWritable)
        {
            throw new IOException($"数据目录不可写：{_paths.DataDirectory}（{_paths.WritableError}）");
        }

        Directory.CreateDirectory(_paths.DataDirectory);
        var tmpPath = _paths.SettingsPath + ".tmp";
        var json = JsonSerializer.Serialize(settings with { SchemaVersion = AppSettings.CurrentSchemaVersion }, SerializerOptions);

        await using (var fs = new FileStream(tmpPath, FileMode.Create, FileAccess.Write, FileShare.None, 4096, useAsync: true))
        await using (var writer = new StreamWriter(fs))
        {
            await writer.WriteAsync(json.AsMemory(), ct).ConfigureAwait(false);
            await writer.FlushAsync(ct).ConfigureAwait(false);
            fs.Flush(flushToDisk: true);
        }

        if (File.Exists(_paths.SettingsPath))
        {
            // Atomic replacement while retaining the previous valid version as .bak.
            File.Replace(tmpPath, _paths.SettingsPath, _paths.SettingsBackupPath, ignoreMetadataErrors: true);
        }
        else
        {
            File.Move(tmpPath, _paths.SettingsPath);
        }
    }
}
