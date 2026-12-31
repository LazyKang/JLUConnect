using System.Diagnostics;
using System.Text.Json;
using JLUConnect.Core.Auth;
using JLUConnect.Core.Connection;
using JLUConnect.Core.Interfaces;
using JLUConnect.Core.Models;
using JLUConnect.Infrastructure.Auth;
using JLUConnect.Infrastructure.Credentials;
using JLUConnect.Infrastructure.Ipc;
using JLUConnect.Infrastructure.Network;
using JLUConnect.Infrastructure.Storage;
using Microsoft.Extensions.Logging;
using Serilog;

namespace JLUConnect.Agent;

internal sealed class AgentRuntime : IAsyncDisposable
{
    private const string Key = SessionCoordinator.DefaultCredentialKey;
    private readonly ICredentialStore _credentials;
    private readonly IHistoryRepository _history;
    private readonly MockAuthProvider _mock;
    private readonly DiagnosticService _doctor;
    private readonly bool _isolated;
    private long _revision;
    private bool _remembered;
    private bool _monitorRunning;
    private int _disposed;
    internal ISettingsStore Settings { get; }
    internal NetworkMonitorService Monitor { get; }
    internal SessionCoordinator Coordinator { get; }
    internal event Action? PreferencesChanged;
    internal bool CanConnect => Coordinator.Snapshot.IsSimulatedProvider ||
        (Coordinator.Snapshot.LastFailure?.Reason != AuthFailureReason.WrongPassword && _credentials.HasCredential(Key));

    public AgentRuntime(IAppPaths paths, ILoggerFactory logger, OfflineFixture? fixture = null)
    {
        _isolated = fixture is not null;
        Settings = new JsonSettingsStore(paths, logger.CreateLogger<JsonSettingsStore>());
        _history = new SqliteHistoryRepository(paths, logger.CreateLogger<SqliteHistoryRepository>());
        _credentials = (ICredentialStore?)fixture ?? new WindowsCredentialStore(paths);
        INetworkAdapterService adapters = (INetworkAdapterService?)fixture ?? new WindowsNetworkAdapterService();
        IConnectivityProbeService probes = (IConnectivityProbeService?)fixture ?? new BoundConnectivityProbeService();
        var ports = new WindowsPortDiagnosticsService();
        _mock = new MockAuthProvider(heartbeatInterval: _isolated ? TimeSpan.FromMilliseconds(400) : null);
        IAuthenticationProvider provider = _isolated ? _mock :
            new DelegatingAuthProvider(Settings,
                new JluDrcomAuthProvider(Settings, _credentials, ports, logger.CreateLogger<JluDrcomAuthProvider>()), _mock);
        Coordinator = new SessionCoordinator(provider, Settings, _credentials, adapters, _history,
            logger.CreateLogger<SessionCoordinator>());
        Monitor = new NetworkMonitorService(adapters, probes, Settings, _history, logger.CreateLogger<NetworkMonitorService>());
        _doctor = new DiagnosticService(adapters, ports, probes, Settings, provider);
        Monitor.NetworkChanged += OnNetworkChanged;
        Monitor.TrafficSaved += (_, _) => Interlocked.Increment(ref _revision);
    }

    public async Task StartAsync()
    {
        var cfg = await Settings.LoadAsync().ConfigureAwait(false);
        if (_isolated)
        {
            cfg = cfg with { AuthMode = AuthProviderMode.Mock, AutoConnectOnStartup = false };
            await Settings.SaveAsync(cfg).ConfigureAwait(false);
        }
        _mock.Scenario = cfg.MockScenario;
        await _history.InitializeAsync().ConfigureAwait(false);
        await _history.PruneOlderThanAsync(cfg.HistoryRetentionDays).ConfigureAwait(false);
        if (_isolated) Monitor.RefreshAdapterSelection();
        else { Monitor.Start(); _monitorRunning = true; }
        await Coordinator.InitializeAsync().ConfigureAwait(false);
    }

    private void OnNetworkChanged(object? sender, EventArgs e) =>
        _ = Coordinator.HandleNetworkChangedAsync();

    internal void RefreshCredentialFlag() => _remembered = _credentials.HasPersistentCredential(Key);
    internal DesktopState Capture()
    {
        using var proc = Process.GetCurrentProcess();
        return new DesktopState(Coordinator.Snapshot, Settings.Current, Monitor.CurrentAdapter, Monitor.IsSavedAdapterMissing,
            Monitor.LatestSample, Monitor.GetRecentSamples(TimeSpan.FromSeconds(60)), Monitor.LatestInternetProbe,
            Monitor.SessionRxBytes, Monitor.SessionTxBytes, Monitor.PendingTodayRxBytes, Monitor.PendingTodayTxBytes,
            Interlocked.Read(ref _revision), _credentials.HasSessionOnly(Key), _remembered,
            Settings.WasRecoveredFromBackup, _isolated, proc.PrivateMemorySize64, proc.WorkingSet64);
    }

    // Called only after verifying the identity of the child UI. No credential read or arbitrary method dispatch.
    internal async Task<object?> HandleDesktopAsync(DesktopPacket msg, CancellationToken ct)
    {
        switch (msg.Kind)
        {
            case "connect":
                if (!Coordinator.Snapshot.IsSimulatedProvider && !_credentials.HasCredential(Key)) throw new InvalidOperationException("请先填写账号和密码。");
                await Coordinator.ConnectAsync(true, ct).ConfigureAwait(false);
                break;
            case "disconnect": await Coordinator.DisconnectAsync(true, ct).ConfigureAwait(false); break;
            case "probe": await Monitor.ProbeNowAsync(ct).ConfigureAwait(false); break;
            case "diagnose" when !_isolated: return await _doctor.RunAsync(Coordinator.Snapshot, ct).ConfigureAwait(false);
            case "store":
                var username = msg.Data.GetProperty("Username").GetString();
                var password = msg.Data.GetProperty("Password").GetString();
                if (string.IsNullOrWhiteSpace(username) || string.IsNullOrEmpty(password))
                    throw new InvalidOperationException("账号或密码为空。");
                if (msg.Data.GetProperty("Remember").GetBoolean()) _credentials.Save(Key, username, password);
                else _credentials.SaveSessionOnly(Key, username, password);
                RefreshCredentialFlag();
                break;
            case "forget": _credentials.Delete(Key); RefreshCredentialFlag(); break;
            case "forget-session": _credentials.ClearSessionOnly(Key); break;
            case "mode" when !_isolated:
                var mode = msg.As<AuthProviderMode>();
                if (!Enum.IsDefined(mode)) throw new InvalidDataException();
                await Coordinator.ChangeAuthModeAsync(mode).ConfigureAwait(false);
                break;
            case "reconnect": await Coordinator.SetAutoReconnectAsync(msg.As<bool>()).ConfigureAwait(false); break;
            case "preferences":
                var requested = msg.As<AppSettings>();
                var before = Settings.Current;
                await Settings.UpdateAsync(current => EditablePreferences(current, requested), ct).ConfigureAwait(false);
                _mock.Scenario = Settings.Current.MockScenario;
                if (!string.Equals(before.SelectedAdapterGuid, Settings.Current.SelectedAdapterGuid, StringComparison.OrdinalIgnoreCase))
                {
                    Monitor.RefreshAdapterSelection();
                    await Coordinator.HandleAdapterSelectionChangedAsync().ConfigureAwait(false);
                }
                PreferencesChanged?.Invoke();
                break;
            case "quality": return await ((IConnectionQuality)_history).GetQualityAsync(msg.As<bool>(), DateTimeOffset.UtcNow, ct).ConfigureAwait(false);
            case "events": return await _history.GetRecentEventsAsync(Math.Clamp(msg.As<int>(), 1, 100), ct).ConfigureAwait(false);
            case "daily": return await _history.GetDailyTrafficAsync(Math.Clamp(msg.As<int>(), 1, 365), ct).ConfigureAwait(false);
            case "totals": return await _history.GetTotalTrafficSinceAsync(msg.As<DateTimeOffset>(), ct).ConfigureAwait(false);
            case "prune": await _history.PruneOlderThanAsync(Math.Clamp(msg.As<int>(), 1, 365), ct).ConfigureAwait(false); break;
            case "clear-history":
                await _history.ClearAllAsync(ct).ConfigureAwait(false);
                Interlocked.Increment(ref _revision);
                break;
            case "backup" when !_isolated: await _history.BackupToAsync(msg.As<string>(), ct).ConfigureAwait(false); break;
            default: throw new InvalidOperationException("未知的界面操作。");
        }
        return null;
    }

    // Background state (disconnect intention, pauses, mode, retry policy) is never overwritten by a stale view.
    internal static AppSettings EditablePreferences(AppSettings current, AppSettings requested) => current with
    {
        SelectedAdapterGuid = requested.SelectedAdapterGuid,
        ThemeMode = requested.ThemeMode,
        Accent = requested.Accent,
        CompactHome = requested.CompactHome,
        AutoStart = requested.AutoStart,
        StartMinimizedToTray = requested.StartMinimizedToTray,
        AutoConnectOnStartup = requested.AutoConnectOnStartup,
        ReconnectAfterWake = requested.ReconnectAfterWake,
        ShowNotifications = requested.ShowNotifications,
        QuietInFullScreen = requested.QuietInFullScreen,
        ShowTraySpeed = requested.ShowTraySpeed,
        EnableWindowHotkey = requested.EnableWindowHotkey,
        RenewalReminderDate = requested.RenewalReminderDate,
        HistoryRetentionDays = Math.Clamp(requested.HistoryRetentionDays, 1, 365),
        AccountDisplayName = requested.AccountDisplayName,
        DrcomServerAddress = requested.DrcomServerAddress,
        MockScenario = requested.MockScenario
    };

    public async Task<IpcResponse> HandlePublicAsync(IpcRequest req, CancellationToken ct, Func<Task> showWindow)
    {
        IpcResponse Ok(string message, object? data = null) => new(IpcProtocol.CurrentVersion, req.RequestId, true,
            Message: message, PayloadJson: data is null ? null : JsonSerializer.Serialize(data, JsonSerializerOptions.Web));
        switch (req.Command.Trim().ToLowerInvariant())
        {
            case "show-window": await showWindow().ConfigureAwait(false); return Ok("已请求显示主窗口。");
            case "status":
                var snapshot = Coordinator.Snapshot;
                return Ok($"状态：{snapshot.State}{(snapshot.IsSimulatedProvider ? " [模拟模式]" : "")} — {snapshot.StatusMessage}", snapshot);
            case "login":
                if (!CanConnect) return new(IpcProtocol.CurrentVersion, req.RequestId, false,
                    IpcProtocol.ErrorMissingCredential, "请先在桌面端填写正确的账号和密码。");
                return Ok("已提交连接请求。", await Coordinator.ConnectAsync(true, ct).ConfigureAwait(false));
            case "logout": return Ok("已断开连接并取消重连。", await Coordinator.DisconnectAsync(true, ct).ConfigureAwait(false));
            case "doctor" when !_isolated:
                var report = await _doctor.RunAsync(Coordinator.Snapshot, ct).ConfigureAwait(false);
                return Ok(_doctor.ExportRedactedReport(report), report);
            default: return new(IpcProtocol.CurrentVersion, req.RequestId, false, IpcProtocol.ErrorUnsupportedCommand, "不支持的命令。");
        }
    }

    public async ValueTask DisposeAsync()
    {
        if (Interlocked.Exchange(ref _disposed, 1) != 0) return;
        Monitor.NetworkChanged -= OnNetworkChanged;
        try { await Coordinator.HandleSuspendOrShutdownAsync(TimeSpan.FromMilliseconds(1000)).ConfigureAwait(false); }
        catch (Exception ex) { Log.Warning(ex, "Session shutdown incomplete"); }
        if (_monitorRunning) await Monitor.StopAsync().ConfigureAwait(false);
        Monitor.Dispose();
        await Coordinator.DisposeAsync().ConfigureAwait(false);
        await _history.DisposeAsync().ConfigureAwait(false);
    }
}
