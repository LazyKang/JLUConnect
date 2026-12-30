using System.Collections.Concurrent;
using System.IO;
using System.Text.Json;
using JLUConnect.Core.Auth;
using JLUConnect.Core.Interfaces;
using JLUConnect.Core.Models;
using JLUConnect.Infrastructure.Ipc;
using JLUConnect.Infrastructure.Network;

namespace JLUConnect.App.Services;

// Presentation-only adapters. The pipe reader never runs on the WPF dispatcher.
internal sealed class DesktopClient(DesktopWire wire, DesktopState initial) :
    ISessionCoordinator, INetworkMonitorService, ICredentialStore, ISettingsStore, IDiagnosticService, IHistoryRepository, IConnectionQuality
{
    private readonly ConcurrentDictionary<long, TaskCompletionSource<DesktopPacket>> _pending = new();
    private readonly CancellationTokenSource _stop = new();
    private readonly SemaphoreSlim _saveGate = new(1, 1);
    private DesktopState _state = initial;
    private long _nextId;
    private int _closing;
    public DesktopState State => Volatile.Read(ref _state);
    public SessionSnapshot Snapshot => State.Session;
    public AppSettings Current => State.Settings;
    public bool WasRecoveredFromBackup => State.SettingsRecovered;
    public string? LastLoadWarning => WasRecoveredFromBackup ? "已从备份恢复。" : null;
    public TrafficSample? LatestSample => State.Latest;
    public ConnectivityProbeResult? LatestInternetProbe => State.Internet;
    public WiredAdapterInfo? CurrentAdapter => State.Adapter;
    public bool IsSavedAdapterMissing => State.MissingAdapter;
    public long SessionRxBytes => State.Rx;
    public long SessionTxBytes => State.Tx;
    public long PendingTodayRxBytes => State.PendingRx;
    public long PendingTodayTxBytes => State.PendingTx;

    public event EventHandler<SessionSnapshot>? SnapshotChanged;
    public event EventHandler<TrafficSample>? SampleCollected;
    public event EventHandler? TrafficSaved;
    public event EventHandler<ConnectivityProbeResult>? InternetProbeUpdated;
    public event EventHandler? NetworkChanged;
    public event EventHandler<CoordinatorNotification>? NotificationRaised { add { } remove { } }
    public event Action<string>? OpenRequested;
    public event Action? Closed;

    public async Task ListenAsync()
    {
        try
        {
            while (!_stop.IsCancellationRequested)
            {
                var packet = await wire.ReceiveAsync(_stop.Token).ConfigureAwait(false);
                switch (packet.Kind)
                {
                    case "state": Apply(packet.As<DesktopState>()); break;
                    case "open": OpenRequested?.Invoke(packet.As<string>()); break;
                    case "reply":
                        if (_pending.TryRemove(packet.Id, out var task)) task.TrySetResult(packet);
                        break;
                }
            }
        }
        catch (Exception ex) when (ex is IOException or OperationCanceledException or ObjectDisposedException or JsonException or InvalidDataException) { }
        finally
        {
            _stop.Cancel();
            foreach (var item in _pending.Values) item.TrySetException(new IOException("吉连后台已退出。"));
            if (Volatile.Read(ref _closing) == 0) Closed?.Invoke();
        }
    }

    private void Apply(DesktopState frame)
    {
        var old = Interlocked.Exchange(ref _state, frame);
        if (old.Session != frame.Session || old.SessionOnly != frame.SessionOnly ||
            old.Remembered != frame.Remembered || old.Settings != frame.Settings)
            SnapshotChanged?.Invoke(this, frame.Session);
        if (frame.Latest is not null && frame.Latest != old.Latest) SampleCollected?.Invoke(this, frame.Latest);
        if (frame.Internet is not null && frame.Internet != old.Internet) InternetProbeUpdated?.Invoke(this, frame.Internet);
        if (frame.HistoryRevision != old.HistoryRevision) TrafficSaved?.Invoke(this, EventArgs.Empty);
        if (frame.Adapter != old.Adapter) NetworkChanged?.Invoke(this, EventArgs.Empty);
    }

    private async Task<DesktopPacket> Request(string kind, object? data = null, CancellationToken ct = default)
    {
        var id = Interlocked.Increment(ref _nextId);
        var response = new TaskCompletionSource<DesktopPacket>(TaskCreationOptions.RunContinuationsAsynchronously);
        _pending[id] = response;
        try
        {
            using var timeout = CancellationTokenSource.CreateLinkedTokenSource(ct, _stop.Token);
            timeout.CancelAfter(TimeSpan.FromSeconds(kind == "backup" ? 60 : 18));
            await wire.SendAsync(kind, id, data, timeout.Token).ConfigureAwait(false);
            var reply = await response.Task.WaitAsync(timeout.Token).ConfigureAwait(false);
            if (reply.Error is not null) throw new IOException(reply.Error);
            return reply;
        }
        catch (OperationCanceledException) when (!ct.IsCancellationRequested)
        {
            throw new IOException("后台未及时响应，请重新打开吉连。");
        }
        finally { _pending.TryRemove(id, out _); }
    }

    public async Task<SessionSnapshot> ConnectAsync(bool isManual, CancellationToken ct = default)
    {
        await Request("connect", ct: ct).ConfigureAwait(false);
        return Snapshot;
    }
    public async Task<SessionSnapshot> DisconnectAsync(bool isManual = true, CancellationToken ct = default)
    {
        await Request("disconnect", ct: ct).ConfigureAwait(false);
        return Snapshot;
    }
    public Task ChangeAuthModeAsync(AuthProviderMode mode) => Request("mode", mode);
    public Task SetAutoReconnectAsync(bool enabled) => Request("reconnect", enabled);
    public Task ProbeNowAsync(CancellationToken ct = default) => Request("probe", ct: ct);
    public IReadOnlyList<TrafficSample> GetRecentSamples(TimeSpan window)
    {
        var cutoff = DateTimeOffset.UtcNow - window;
        return State.Samples.Where(s => s.Timestamp >= cutoff).ToArray();
    }

    public Task<AppSettings> LoadAsync(CancellationToken ct = default) => Task.FromResult(Current);
    public Task SaveAsync(AppSettings settings, CancellationToken ct = default) => UpdateAsync(_ => settings, ct);
    public async Task UpdateAsync(Func<AppSettings, AppSettings> updater, CancellationToken ct = default)
    {
        await _saveGate.WaitAsync(ct).ConfigureAwait(false);
        try { await Request("preferences", updater(Current), ct).ConfigureAwait(false); }
        finally { _saveGate.Release(); }
    }

    public bool HasCredential(string key) => State.Remembered || State.SessionOnly;
    public bool HasPersistentCredential(string key) => State.Remembered;
    public bool HasSessionOnly(string key) => State.SessionOnly;
    public SavedCredentialInfo? Read(string key) => throw new NotSupportedException("界面无法读取后台密码。");
    public void Save(string key, string username, string password) =>
        Request("store", new { Username = username, Password = password, Remember = true }).GetAwaiter().GetResult();
    public void SaveSessionOnly(string key, string username, string password) =>
        Request("store", new { Username = username, Password = password, Remember = false }).GetAwaiter().GetResult();
    public void Delete(string key) => Request("forget").GetAwaiter().GetResult();
    public void ClearSessionOnly(string key) => Request("forget-session").GetAwaiter().GetResult();

    public async Task<DiagnosticReport> RunAsync(SessionSnapshot? snapshot, CancellationToken ct = default) =>
        (await Request("diagnose", ct: ct).ConfigureAwait(false)).As<DiagnosticReport>();
    public string ExportRedactedReport(DiagnosticReport report) => DiagnosticService.FormatForSharing(report);
    public async Task<IReadOnlyList<QualitySlot>> GetQualityAsync(bool simulated, DateTimeOffset end, CancellationToken ct = default) =>
        (await Request("quality", simulated, ct).ConfigureAwait(false)).As<QualitySlot[]>();
    public async Task<IReadOnlyList<ConnectionEventRecord>> GetRecentEventsAsync(int limit = 100, CancellationToken ct = default) =>
        (await Request("events", limit, ct).ConfigureAwait(false)).As<ConnectionEventRecord[]>();
    public async Task<IReadOnlyList<DailyTrafficSummary>> GetDailyTrafficAsync(int days = 7, CancellationToken ct = default) =>
        (await Request("daily", days, ct).ConfigureAwait(false)).As<DailyTrafficSummary[]>();
    public async Task<TrafficTotals> GetTotalTrafficSinceAsync(DateTimeOffset since, CancellationToken ct = default) =>
        (await Request("totals", since, ct).ConfigureAwait(false)).As<TrafficTotals>();
    public Task ClearAllAsync(CancellationToken ct = default) => Request("clear-history", ct: ct);
    public Task PruneOlderThanAsync(int days, CancellationToken ct = default) => Request("prune", days, ct);
    public Task BackupToAsync(string path, CancellationToken ct = default) => Request("backup", path, ct);

    // The agent owns these operations. Selecting an adapter is handled atomically with its preference update.
    public void SetWindowVisible(bool visible) { }
    public void RefreshAdapterSelection() { }
    public Task HandleAdapterSelectionChangedAsync(CancellationToken ct = default) => Task.CompletedTask;
    public Task InitializeAsync(CancellationToken ct = default) => Task.CompletedTask;
    public Task FlushAsync(CancellationToken ct = default) => Task.CompletedTask;
    public Task<SessionSnapshot> EvaluateAutoConnectAsync(AutoConnectTrigger trigger, CancellationToken ct = default) => throw new NotSupportedException();
    public Task HandleNetworkChangedAsync(CancellationToken ct = default) => throw new NotSupportedException();
    public Task HandleSuspendOrShutdownAsync(TimeSpan budget, CancellationToken ct = default) => throw new NotSupportedException();
    public Task HandleResumeAsync(CancellationToken ct = default) => throw new NotSupportedException();
    public Task AddConnectionEventAsync(ConnectionEventRecord record, CancellationToken ct = default) => throw new NotSupportedException();
    public Task AddTrafficRollupsAsync(IReadOnlyList<TrafficRollupRecord> rollups, CancellationToken ct = default) => throw new NotSupportedException();

    public async ValueTask DisposeAsync()
    {
        if (Interlocked.Exchange(ref _closing, 1) != 0) return;
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(2));
        try
        {
            while ((!_pending.IsEmpty || _saveGate.CurrentCount == 0) && !_stop.IsCancellationRequested)
                await Task.Delay(20, timeout.Token).ConfigureAwait(false);
            await wire.SendAsync("closing", 0, null, timeout.Token).ConfigureAwait(false);
        }
        catch (Exception ex) when (ex is IOException or ObjectDisposedException or OperationCanceledException) { }
        _stop.Cancel();
        wire.Dispose();
    }
}
