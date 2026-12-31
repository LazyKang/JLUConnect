using JLUConnect.Core.Auth;

namespace JLUConnect.Core.Models;

public enum ConnectivityState
{
    Unknown,
    Online,
    Offline,
    Unverified
}

public enum AutoConnectTrigger
{
    Startup,
    Wake,
    NetworkReady
}

public sealed record SessionSnapshot(
    SessionState State,
    long Generation,
    Guid? SessionId,
    bool UserIntentionWantsConnected,
    bool IsSuspended,
    bool IsPaused,
    bool IsSimulatedProvider,
    string ProviderName,
    DateTimeOffset? ConnectedSince,
    TimeSpan? LastHeartbeatRtt,
    int ConsecutiveHeartbeatMisses,
    int RetryAttempt,
    DateTimeOffset? NextRetryAt,
    AuthFailure? LastFailure,
    string? StatusMessage,
    string? Suggestion,
    string? ActiveAdapterGuid,
    string? ActiveAdapterName,
    string? ActiveLocalIp);

public sealed record CoordinatorNotification(
    string Title,
    string Message,
    NotificationSeverity Severity,
    DateTimeOffset At);

public enum NotificationSeverity
{
    Info,
    Warning,
    Error
}

public sealed record WiredAdapterInfo(
    string Guid,
    string Name,
    string Description,
    string? MacAddress,
    bool IsEnabled,
    bool IsLinkUp,
    bool IsVirtualLikely,
    long LinkSpeedBps,
    string? Ipv4Address,
    string? Ipv6Address,
    string? DefaultGatewayIpv4,
    string? DnsServersText);

public sealed record TrafficSample(
    DateTimeOffset Timestamp,
    double DownloadBytesPerSec,
    double UploadBytesPerSec,
    long TotalRxBytes,
    long TotalTxBytes,
    string AdapterGuid);

public sealed record ConnectivityProbeResult(
    ConnectivityState State,
    TimeSpan? RoundTrip,
    string TargetLabel,
    string? BoundLocalIp,
    string Detail);

public enum DiagnosticStatus
{
    Pass,
    Warning,
    Fail,
    Unverified
}

public sealed record PortConflictInfo(
    int Port,
    string Protocol,
    string LocalAddress,
    int ProcessId,
    string ProcessName,
    bool IsSelfProcess,
    bool IsWildcard);

public sealed record DiagnosticCheckItem(
    string Key,
    string Name,
    DiagnosticStatus Status,
    string Summary,
    string Suggestion,
    string? Detail = null);

public sealed record DiagnosticReport(
    DateTimeOffset GeneratedAt,
    bool IsSimulatedProvider,
    string? AdapterGuid,
    string? AdapterName,
    IReadOnlyList<DiagnosticCheckItem> Items,
    IReadOnlyList<PortConflictInfo> PortConflicts);

public sealed record ConnectionEventRecord(
    DateTimeOffset Timestamp,
    string EventType,
    string State,
    string? SafeCode,
    string? AdapterGuid,
    string? Detail);

public sealed record TrafficRollupRecord(
    DateTimeOffset BucketStartUtc,
    string AdapterGuid,
    long RxBytesDelta,
    long TxBytesDelta,
    int SampleCount);

public sealed record DailyTrafficSummary(
    DateOnly Date,
    long RxBytes,
    long TxBytes);

public sealed record TrafficTotals(
    long RxBytes,
    long TxBytes);

public sealed record SavedCredentialInfo(
    string Username,
    string Password);
