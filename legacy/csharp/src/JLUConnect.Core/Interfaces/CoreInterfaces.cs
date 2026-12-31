using JLUConnect.Core.Models;

namespace JLUConnect.Core.Interfaces;

public interface IAppPaths
{
    bool IsPortable { get; }
    string BaseDirectory { get; }
    string DataDirectory { get; }
    string SettingsPath { get; }
    string SettingsBackupPath { get; }
    string HistoryDatabasePath { get; }
    string LogDirectory { get; }
    string ProfileId { get; }
    bool IsDataDirectoryWritable { get; }
    string? WritableError { get; }
}

public interface ISettingsStore
{
    AppSettings Current { get; }
    bool WasRecoveredFromBackup { get; }
    string? LastLoadWarning { get; }
    Task<AppSettings> LoadAsync(CancellationToken ct = default);
    Task SaveAsync(AppSettings settings, CancellationToken ct = default);
    Task UpdateAsync(Func<AppSettings, AppSettings> updater, CancellationToken ct = default);
}

public interface ICredentialStore
{
    bool HasCredential(string credentialKey);
    bool HasPersistentCredential(string credentialKey);
    SavedCredentialInfo? Read(string credentialKey);
    void Save(string credentialKey, string username, string password);
    void SaveSessionOnly(string credentialKey, string username, string password);
    bool HasSessionOnly(string credentialKey) => false;
    void ClearSessionOnly(string credentialKey);
    void Delete(string credentialKey);
}

public interface IHistoryRepository : IAsyncDisposable
{
    Task InitializeAsync(CancellationToken ct = default);
    Task AddConnectionEventAsync(ConnectionEventRecord record, CancellationToken ct = default);
    Task AddTrafficRollupsAsync(IReadOnlyList<TrafficRollupRecord> rollups, CancellationToken ct = default);
    Task FlushAsync(CancellationToken ct = default);
    Task<IReadOnlyList<ConnectionEventRecord>> GetRecentEventsAsync(int limit = 100, CancellationToken ct = default);
    Task<IReadOnlyList<DailyTrafficSummary>> GetDailyTrafficAsync(int days = 7, CancellationToken ct = default);
    Task<TrafficTotals> GetTotalTrafficSinceAsync(DateTimeOffset sinceUtc, CancellationToken ct = default);
    Task ClearAllAsync(CancellationToken ct = default);
    Task PruneOlderThanAsync(int days, CancellationToken ct = default);
    Task BackupToAsync(string destinationPath, CancellationToken ct = default);
}

public interface INetworkAdapterService
{
    IReadOnlyList<WiredAdapterInfo> GetWiredCandidates(bool includeVirtual = false);
    WiredAdapterInfo? ResolveSelectedAdapter(string? savedGuid, out bool isSavedGuidMissing);
}

public interface IPortDiagnosticsService
{
    IReadOnlyList<PortConflictInfo> FindUdpListeners(int port, int currentProcessId);
}

public interface IConnectivityProbeService
{
    Task<ConnectivityProbeResult> ProbeCampusAsync(string? localIpv4, CancellationToken ct = default);
    Task<ConnectivityProbeResult> ProbeInternetAsync(string? localIpv4, CancellationToken ct = default);
}

public interface IDiagnosticService
{
    Task<DiagnosticReport> RunAsync(SessionSnapshot? currentSnapshot, CancellationToken ct = default);
    string ExportRedactedReport(DiagnosticReport report);
}

public interface IAutoStartService
{
    bool IsEnabled();
    void SetEnabled(bool enabled);
}

public interface INetworkMonitorService
{
    event EventHandler<TrafficSample>? SampleCollected;
    event EventHandler? TrafficSaved;
    event EventHandler<ConnectivityProbeResult>? InternetProbeUpdated;
    event EventHandler? NetworkChanged;

    TrafficSample? LatestSample { get; }
    ConnectivityProbeResult? LatestInternetProbe { get; }
    WiredAdapterInfo? CurrentAdapter { get; }
    bool IsSavedAdapterMissing { get; }
    long SessionRxBytes { get; }
    long SessionTxBytes { get; }
    long PendingTodayRxBytes { get; }
    long PendingTodayTxBytes { get; }
    IReadOnlyList<TrafficSample> GetRecentSamples(TimeSpan window);
    void SetWindowVisible(bool visible);
    void RefreshAdapterSelection();
    Task ProbeNowAsync(CancellationToken ct = default);
}

public interface ISessionCoordinator : IAsyncDisposable
{
    event EventHandler<SessionSnapshot>? SnapshotChanged;
    event EventHandler<CoordinatorNotification>? NotificationRaised;

    SessionSnapshot Snapshot { get; }
    Task InitializeAsync(CancellationToken ct = default);
    Task<SessionSnapshot> ConnectAsync(bool isManual, CancellationToken ct = default);
    Task<SessionSnapshot> DisconnectAsync(bool isManual = true, CancellationToken ct = default);
    Task<SessionSnapshot> EvaluateAutoConnectAsync(AutoConnectTrigger trigger, CancellationToken ct = default);
    Task ChangeAuthModeAsync(AuthProviderMode mode);
    Task SetAutoReconnectAsync(bool enabled);
    Task HandleNetworkChangedAsync(CancellationToken ct = default);
    Task HandleAdapterSelectionChangedAsync(CancellationToken ct = default);
    Task HandleSuspendOrShutdownAsync(TimeSpan budget, CancellationToken ct = default);
    Task HandleResumeAsync(CancellationToken ct = default);
}
