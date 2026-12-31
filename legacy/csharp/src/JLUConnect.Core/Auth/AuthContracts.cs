namespace JLUConnect.Core.Auth;

public sealed record AuthProviderDescriptor(
    string Name,
    bool IsSimulated,
    int? RequiredLocalUdpPort,
    bool SupportsActiveVerify,
    bool SupportsAccountQuery);

public sealed record LoginRequest(
    string CredentialKey,
    string AdapterGuid,
    string? LocalIpAddress,
    string? MacAddress,
    long Generation);

public interface IAuthenticationProvider
{
    AuthProviderDescriptor Descriptor { get; }
    Task<LoginResult> LoginAsync(LoginRequest request, CancellationToken ct);
    Task<AccountInfo?> GetAccountInfoAsync(CancellationToken ct) => Task.FromResult<AccountInfo?>(null);
}

public abstract record LoginResult
{
    public sealed record Success(IAuthSession Session) : LoginResult;
    public sealed record Failure(AuthFailure Error) : LoginResult;
}

public interface IAuthSession : IAsyncDisposable
{
    Guid SessionId { get; }
    IAsyncEnumerable<SessionEvent> ReadEventsAsync(CancellationToken ct);
    Task LogoutAsync(CancellationToken ct);
    Task<bool?> VerifyAliveAsync(CancellationToken ct) => Task.FromResult<bool?>(null);
}

public enum AuthFailureReason
{
    Unknown,
    WrongPassword,
    Arrears,
    MacMismatch,
    PortOccupied,
    KickedByOtherDevice,
    NetworkTimeout,
    HeartbeatTimeout,
    NetworkUnavailable,
    ServerBusy,
    ServerRejected
}

public sealed record AuthFailure(
    AuthFailureReason Reason,
    string? SafeCode = null,
    string? Hint = null);

public enum SessionState
{
    Disconnected,
    WaitingForNetwork,
    CheckingNetwork,
    Connecting,
    Connected,
    Reconnecting,
    Paused,
    Suspended
}

public abstract record SessionEvent(Guid SessionId, DateTimeOffset At);

public sealed record SessionChanged(
    Guid SessionId,
    DateTimeOffset At,
    SessionState State,
    AuthFailure? Failure) : SessionEvent(SessionId, At);

public sealed record HeartbeatMeasured(
    Guid SessionId,
    DateTimeOffset At,
    TimeSpan? RoundTrip,
    int ConsecutiveMisses) : SessionEvent(SessionId, At);

public sealed record AccountInfo(
    string? MaskedAccount,
    string? BalanceText,
    string? ExpireDateText,
    string? StatusText,
    bool IsAvailable);

public static class AuthFailureMessages
{
    public static (string Title, string Suggestion) Describe(AuthFailure failure)
    {
        return failure.Reason switch
        {
            AuthFailureReason.WrongPassword =>
                ("账号或密码错误", "请前往「账户」页面重新填写并保存凭据后手动连接。"),
            AuthFailureReason.Arrears =>
                ("校园网账户已欠费或停机", "请前往吉林大学自助营业厅（http://ip.jlu.edu.cn）缴费后手动重试。"),
            AuthFailureReason.MacMismatch =>
                ("本机 MAC 地址与登记信息不一致", "请核对绑定的有线网卡或前往自助平台检查 MAC 绑定。"),
            AuthFailureReason.PortOccupied =>
                ("认证所需的本地 UDP 端口被占用", "请检查是否仍有原版 Dr.COM 或其他认证程序正在运行，释放后手动重试。"),
            AuthFailureReason.KickedByOtherDevice =>
                ("当前会话已被其他设备顶下线", "已自动暂停重连以避免互顶。确认需要在此设备使用后再手动点击连接。"),
            AuthFailureReason.NetworkTimeout =>
                ("连接认证服务器超时", "将按退避间隔自动重试；若持续失败请运行「诊断」。"),
            AuthFailureReason.HeartbeatTimeout =>
                ("保活心跳超时", "确认会话失效后将按退避间隔自动重连。"),
            AuthFailureReason.NetworkUnavailable =>
                ("有线网络未就绪", "请检查网线连接与网卡状态，网络恢复后将自动继续。"),
            AuthFailureReason.ServerBusy =>
                ("认证服务器繁忙", "将按退避间隔自动重试。"),
            AuthFailureReason.ServerRejected =>
                ("认证服务器拒绝了本次请求", "已暂停自动重试，请查看错误码并前往「诊断」排查。"),
            _ =>
                ("出现未知认证错误", "已暂停自动重试，请查看脱敏错误码并运行「诊断」。")
        };
    }
}
