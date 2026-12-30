using System.Diagnostics;
using System.Net;
using System.Net.Sockets;
using JLUConnect.Core.Auth;
using JLUConnect.Core.Interfaces;
using JLUConnect.Core.Models;
using Microsoft.Extensions.Logging;

namespace JLUConnect.Infrastructure.Auth;

public sealed record JluDrcomOptions(
    string? ServerAddressOverride = null,
    int? ServerPortOverride = null,
    int? LocalBindPortOverride = null,
    TimeSpan? KeepAliveIntervalOverride = null,
    TimeSpan? PacketTimeoutOverride = null,
    int MaxConsecutiveFailedRounds = 3);

/// <summary>
/// Real Jilin University Dr.COM D-version (UDP 61440) authentication provider.
/// Uses only the user's stored credentials and real physical wired adapter IP/MAC.
/// Never spoofs MAC addresses or terminates other processes.
/// </summary>
public sealed class JluDrcomAuthProvider : IAuthenticationProvider
{
    private readonly ISettingsStore _settingsStore;
    private readonly ICredentialStore _credentialStore;
    private readonly IPortDiagnosticsService _portDiagnostics;
    private readonly ILogger<JluDrcomAuthProvider> _logger;
    private readonly JluDrcomOptions? _options;
    private int _challengeCounter = 1;

    public JluDrcomAuthProvider(
        ISettingsStore settingsStore,
        ICredentialStore credentialStore,
        IPortDiagnosticsService portDiagnostics,
        ILogger<JluDrcomAuthProvider> logger,
        JluDrcomOptions? options = null)
    {
        _settingsStore = settingsStore;
        _credentialStore = credentialStore;
        _portDiagnostics = portDiagnostics;
        _logger = logger;
        _options = options;
    }

    public AuthProviderDescriptor Descriptor => new(
        Name: "吉林大学 Dr.COM 有线认证 (UDP)",
        IsSimulated: false,
        RequiredLocalUdpPort: _options?.LocalBindPortOverride ?? _settingsStore.Current.DrcomServerPort,
        SupportsActiveVerify: false,
        SupportsAccountQuery: false);

    public async Task<LoginResult> LoginAsync(LoginRequest request, CancellationToken ct)
    {
        var credential = _credentialStore.Read(request.CredentialKey);
        if (credential is null || string.IsNullOrWhiteSpace(credential.Username) || string.IsNullOrEmpty(credential.Password))
        {
            return new LoginResult.Failure(new AuthFailure(
                AuthFailureReason.WrongPassword,
                "NO_CREDENTIAL",
                "尚未保存校园网账号或密码，请先前往「账户」页面填写并安全保存。"));
        }

        if (string.IsNullOrWhiteSpace(request.LocalIpAddress) ||
            !IPAddress.TryParse(request.LocalIpAddress, out var localIp) ||
            localIp.AddressFamily != AddressFamily.InterNetwork)
        {
            return new LoginResult.Failure(new AuthFailure(
                AuthFailureReason.NetworkUnavailable,
                "INVALID_LOCAL_IP",
                "未获取到有效的有线网卡 IPv4 地址，请检查网线与 DHCP 配置。"));
        }

        byte[] mac;
        try
        {
            mac = JluDrcomPacketCodec.ParseMacAddress(request.MacAddress ?? string.Empty);
        }
        catch (FormatException)
        {
            return new LoginResult.Failure(new AuthFailure(
                AuthFailureReason.MacMismatch,
                "INVALID_LOCAL_MAC",
                "无法读取目标有线网卡的物理 MAC 地址。"));
        }

        var settings = _settingsStore.Current;
        var serverHost = string.IsNullOrWhiteSpace(_options?.ServerAddressOverride)
            ? (string.IsNullOrWhiteSpace(settings.DrcomServerAddress) ? JluDrcomPacketCodec.DefaultServerAddress : settings.DrcomServerAddress.Trim())
            : _options.ServerAddressOverride;
        var serverPort = _options?.ServerPortOverride ?? settings.DrcomServerPort;
        var localBindPort = _options?.LocalBindPortOverride ?? serverPort;
        var packetTimeout = _options?.PacketTimeoutOverride ?? TimeSpan.FromSeconds(2);
        var keepAliveInterval = _options?.KeepAliveIntervalOverride
            ?? TimeSpan.FromSeconds(Math.Clamp(settings.DrcomKeepAliveIntervalSeconds, 5, 60));

        IPAddress serverIp;
        try
        {
            if (!IPAddress.TryParse(serverHost, out serverIp!))
            {
                var addrs = await Dns.GetHostAddressesAsync(serverHost, AddressFamily.InterNetwork, ct).ConfigureAwait(false);
                if (addrs.Length == 0)
                {
                    return new LoginResult.Failure(new AuthFailure(
                        AuthFailureReason.NetworkTimeout,
                        "DNS_RESOLVE_EMPTY",
                        $"未能解析认证服务器地址 {serverHost}。"));
                }
                serverIp = addrs[0];
            }
        }
        catch (Exception ex) when (ex is SocketException or OperationCanceledException)
        {
            if (ct.IsCancellationRequested) throw;
            return new LoginResult.Failure(new AuthFailure(
                AuthFailureReason.NetworkTimeout,
                "DNS_RESOLVE_FAIL",
                $"无法解析认证服务器地址 {serverHost}。"));
        }

        var serverEp = new IPEndPoint(serverIp, serverPort);
        var socket = new Socket(AddressFamily.InterNetwork, SocketType.Dgram, ProtocolType.Udp);
        try
        {
            socket.Bind(new IPEndPoint(localIp, localBindPort));
        }
        catch (SocketException ex) when (ex.SocketErrorCode is SocketError.AddressAlreadyInUse or SocketError.AccessDenied)
        {
            socket.Dispose();
            var hint = BuildPortConflictHint(localBindPort, ex.ErrorCode);
            _logger.LogWarning("Failed to bind local UDP {Ip}:{Port} (WSA {Code}). {Hint}", localIp, localBindPort, ex.ErrorCode, hint);
            return new LoginResult.Failure(new AuthFailure(AuthFailureReason.PortOccupied, $"WSA_{ex.ErrorCode}", hint));
        }
        catch (Exception ex)
        {
            socket.Dispose();
            _logger.LogWarning(ex, "Unexpected error binding UDP {Ip}:{Port}", localIp, localBindPort);
            return new LoginResult.Failure(new AuthFailure(AuthFailureReason.NetworkUnavailable, "BIND_ERROR", ex.Message));
        }

        try
        {
            // Step 1: Challenge (up to 3 attempts)
            byte[]? salt = null;
            byte[] clientIpBytes = localIp.GetAddressBytes();
            for (int attempt = 1; attempt <= 3; attempt++)
            {
                ct.ThrowIfCancellationRequested();
                var times = NextChallengeTimes();
                var challengePkt = JluDrcomPacketCodec.BuildChallengePacket(times, RandomByte(), RandomByte());
                var resp = await SendAndReceiveAsync(socket, serverEp, challengePkt, expectType: 0x02, packetTimeout, ct).ConfigureAwait(false);
                if (resp is not null && JluDrcomPacketCodec.TryParseChallengeResponse(resp, out var parsedSalt, out var serverSeenIp))
                {
                    salt = parsedSalt;
                    if (serverSeenIp is not null)
                    {
                        clientIpBytes = serverSeenIp;
                    }
                    break;
                }
            }

            if (salt is null)
            {
                socket.Dispose();
                return new LoginResult.Failure(new AuthFailure(
                    AuthFailureReason.NetworkTimeout,
                    "CHALLENGE_TIMEOUT",
                    $"连接认证服务器 {serverIp}:{serverPort} 握手超时。"));
            }

            // Step 2: Login (up to 2 attempts on timeout only)
            var rand1 = RandomByte();
            var rand2 = RandomByte();
            var loginPkt = JluDrcomPacketCodec.BuildLoginPacket(
                credential.Username,
                credential.Password,
                salt,
                clientIpBytes,
                mac,
                Environment.MachineName,
                rand1,
                rand2,
                out var md5a);

            byte[]? loginResp = null;
            var loginTimeout = packetTimeout < TimeSpan.FromSeconds(3) ? packetTimeout : TimeSpan.FromSeconds(3);
            for (int attempt = 1; attempt <= 2; attempt++)
            {
                ct.ThrowIfCancellationRequested();
                loginResp = await SendAndReceiveAsync(socket, serverEp, loginPkt, expectType: null, loginTimeout, ct).ConfigureAwait(false);
                if (loginResp is not null) break;
            }

            if (loginResp is null)
            {
                socket.Dispose();
                return new LoginResult.Failure(new AuthFailure(
                    AuthFailureReason.NetworkTimeout,
                    "LOGIN_TIMEOUT",
                    "已发送登录请求但未收到服务端应答。"));
            }

            if (!JluDrcomPacketCodec.TryParseLoginResponse(loginResp, out var tail1, out var failure) || tail1 is null)
            {
                socket.Dispose();
                return new LoginResult.Failure(failure ?? new AuthFailure(AuthFailureReason.Unknown, "LOGIN_FAIL"));
            }

            _logger.LogInformation("JLU Dr.COM login succeeded via {LocalIp} -> {ServerIp}:{Port}", localIp, serverIp, serverPort);

            var session = new JluDrcomSession(
                socket,
                serverEp,
                credential.Username,
                credential.Password,
                clientIpBytes,
                mac,
                md5a,
                tail1,
                keepAliveInterval,
                packetTimeout,
                _options?.MaxConsecutiveFailedRounds ?? 3,
                NextChallengeTimes,
                _logger);

            return new LoginResult.Success(session);
        }
        catch (OperationCanceledException)
        {
            socket.Dispose();
            throw;
        }
        catch (Exception ex)
        {
            socket.Dispose();
            _logger.LogWarning(ex, "Unhandled exception during JLU Dr.COM login");
            return new LoginResult.Failure(new AuthFailure(AuthFailureReason.NetworkTimeout, "UDP_ERROR", ex.Message));
        }
    }

    private byte NextChallengeTimes()
    {
        var next = Interlocked.Increment(ref _challengeCounter);
        return (byte)((next % 0xFE) + 2);
    }

    private string BuildPortConflictHint(int port, int wsaError)
    {
        try
        {
            var listeners = _portDiagnostics.FindUdpListeners(port, Environment.ProcessId);
            var external = listeners.Where(l => !l.IsSelfProcess).ToList();
            if (external.Count > 0)
            {
                var names = string.Join("、", external.Select(e => $"{e.ProcessName} (PID {e.ProcessId})").Distinct());
                return $"本地 UDP {port} 端口正被 {names} 占用。请先正常退出原客户端后再连接（本工具不会自动结束其他进程）。";
            }
        }
        catch
        {
            // Fall through to generic WSA explanation.
        }

        return wsaError == 10013
            ? $"无法绑定本地 UDP {port}（WSA 10013）：可能被系统保留端口区间或代理/VPN 软件占用。"
            : $"本地 UDP {port} 端口已被占用（WSA {wsaError}），请先退出其他认证客户端。";
    }

    internal static async Task<byte[]?> SendAndReceiveAsync(
        Socket socket,
        IPEndPoint serverEp,
        byte[] payload,
        byte? expectType,
        TimeSpan timeout,
        CancellationToken ct)
    {
        await socket.SendToAsync(payload, SocketFlags.None, serverEp, ct).ConfigureAwait(false);

        using var deadlineCts = CancellationTokenSource.CreateLinkedTokenSource(ct);
        deadlineCts.CancelAfter(timeout);

        var recvBuf = new byte[2048];
        while (!deadlineCts.IsCancellationRequested)
        {
            try
            {
                var res = await socket.ReceiveFromAsync(recvBuf, SocketFlags.None, new IPEndPoint(IPAddress.Any, 0), deadlineCts.Token).ConfigureAwait(false);
                if (res.ReceivedBytes <= 0) continue;

                // Ignore packets from unexpected remote endpoints.
                if (res.RemoteEndPoint is IPEndPoint remote && (!remote.Address.Equals(serverEp.Address) || remote.Port != serverEp.Port))
                {
                    continue;
                }

                // Ignore benign server announcement packets (0x4D 0x38).
                if (res.ReceivedBytes >= 2 && recvBuf[0] == 0x4D && recvBuf[1] == 0x38)
                {
                    continue;
                }

                if (expectType is null || recvBuf[0] == expectType.Value)
                {
                    return recvBuf.AsSpan(0, res.ReceivedBytes).ToArray();
                }
            }
            catch (OperationCanceledException) when (!ct.IsCancellationRequested)
            {
                return null;
            }
            catch (SocketException)
            {
                return null;
            }
        }

        return null;
    }

    internal static byte RandomByte() => (byte)Random.Shared.Next(1, 255);

    private sealed class JluDrcomSession : IAuthSession
    {
        private readonly Socket _socket;
        private readonly IPEndPoint _serverEp;
        private readonly string _username;
        private readonly string _password;
        private readonly byte[] _clientIp;
        private readonly byte[] _mac;
        private readonly byte[] _md5a;
        private readonly byte[] _tail1;
        private readonly TimeSpan _keepAliveInterval;
        private readonly TimeSpan _packetTimeout;
        private readonly int _maxFailedRounds;
        private readonly Func<byte> _nextChallengeTimes;
        private readonly ILogger _logger;

        private readonly CoalescingSessionEventQueue _queue = new();
        private readonly CancellationTokenSource _cts = new();
        private readonly SemaphoreSlim _socketGate = new(1, 1);
        private readonly Task _keepAliveTask;

        private byte[] _keepAliveVer = [.. JluDrcomPacketCodec.DefaultKeepAliveVersion];
        private byte[] _tail2 = new byte[4];
        private byte _keep40Count;
        private int _loggedOut;
        private int _disposed;

        public JluDrcomSession(
            Socket socket,
            IPEndPoint serverEp,
            string username,
            string password,
            byte[] clientIp,
            byte[] mac,
            byte[] md5a,
            byte[] tail1,
            TimeSpan keepAliveInterval,
            TimeSpan packetTimeout,
            int maxFailedRounds,
            Func<byte> nextChallengeTimes,
            ILogger logger)
        {
            _socket = socket;
            _serverEp = serverEp;
            _username = username;
            _password = password;
            _clientIp = clientIp;
            _mac = mac;
            _md5a = md5a;
            _tail1 = tail1;
            _keepAliveInterval = keepAliveInterval;
            _packetTimeout = packetTimeout;
            _maxFailedRounds = Math.Max(1, maxFailedRounds);
            _nextChallengeTimes = nextChallengeTimes;
            _logger = logger;
            SessionId = Guid.NewGuid();

            // Pre-buffer initial Connected state BEFORE returning LoginResult.Success.
            _queue.Enqueue(new SessionChanged(SessionId, DateTimeOffset.UtcNow, SessionState.Connected, null));

            _keepAliveTask = Task.Run(RunKeepAliveLoopAsync);
        }

        public Guid SessionId { get; }

        public IAsyncEnumerable<SessionEvent> ReadEventsAsync(CancellationToken ct) =>
            _queue.ReadAllAsync(ct);

        public async Task LogoutAsync(CancellationToken ct)
        {
            if (Interlocked.Exchange(ref _loggedOut, 1) != 0)
            {
                return;
            }

            _cts.Cancel();
            try
            {
                await _keepAliveTask.WaitAsync(TimeSpan.FromMilliseconds(300)).ConfigureAwait(false);
            }
            catch
            {
                // Ignore keepalive cancellation/timeout during logout.
            }

            var lockAcquired = false;
            try
            {
                lockAcquired = await _socketGate.WaitAsync(TimeSpan.FromMilliseconds(300), ct).ConfigureAwait(false);
                if (lockAcquired && Volatile.Read(ref _disposed) == 0)
                {
                    var challengePkt = JluDrcomPacketCodec.BuildChallengePacket(_nextChallengeTimes(), RandomByte(), RandomByte());
                    var chalResp = await SendAndReceiveAsync(_socket, _serverEp, challengePkt, expectType: 0x02, TimeSpan.FromMilliseconds(400), ct).ConfigureAwait(false);
                    if (chalResp is not null && JluDrcomPacketCodec.TryParseChallengeResponse(chalResp, out var logoutSalt, out _))
                    {
                        var logoutPkt = JluDrcomPacketCodec.BuildLogoutPacket(_username, _password, logoutSalt, _mac, _tail1);
                        var logoutResp = await SendAndReceiveAsync(_socket, _serverEp, logoutPkt, expectType: 0x04, TimeSpan.FromMilliseconds(500), ct).ConfigureAwait(false);
                        _logger.LogInformation("JLU Dr.COM logout completed (ack={Ack})", logoutResp is { Length: > 0 } && logoutResp[0] == 0x04);
                    }
                }
            }
            catch (Exception ex)
            {
                _logger.LogDebug(ex, "JLU Dr.COM logout ended early within budget");
            }
            finally
            {
                if (lockAcquired) _socketGate.Release();
                _queue.Enqueue(new SessionChanged(SessionId, DateTimeOffset.UtcNow, SessionState.Disconnected, null));
                _queue.Complete();
            }
        }

        public async ValueTask DisposeAsync()
        {
            if (Interlocked.Exchange(ref _disposed, 1) != 0)
            {
                return;
            }

            _cts.Cancel();
            _queue.Complete();
            try
            {
                await _keepAliveTask.WaitAsync(TimeSpan.FromMilliseconds(500)).ConfigureAwait(false);
            }
            catch
            {
                // Ignore cancellation.
            }

            try
            {
                _socket.Dispose();
            }
            catch
            {
                // Ignore socket dispose errors.
            }

            _cts.Dispose();
            _socketGate.Dispose();
        }

        private async Task RunKeepAliveLoopAsync()
        {
            var token = _cts.Token;
            int cycle = 0;
            int consecutiveMisses = 0;

            try
            {
                while (!token.IsCancellationRequested)
                {
                    var sw = Stopwatch.StartNew();
                    bool ok;
                    try
                    {
                        ok = await ExecuteKeepAliveRoundAsync(cycle, token).ConfigureAwait(false);
                    }
                    catch (OperationCanceledException)
                    {
                        break;
                    }
                    sw.Stop();

                    if (ok)
                    {
                        consecutiveMisses = 0;
                        cycle++;
                        _queue.Enqueue(new HeartbeatMeasured(SessionId, DateTimeOffset.UtcNow, sw.Elapsed, 0));
                    }
                    else
                    {
                        consecutiveMisses++;
                        _queue.Enqueue(new HeartbeatMeasured(SessionId, DateTimeOffset.UtcNow, null, consecutiveMisses));
                        if (consecutiveMisses >= _maxFailedRounds)
                        {
                            _logger.LogWarning("JLU Dr.COM keepalive missed {Count} consecutive rounds; entering reconnect", consecutiveMisses);
                            _queue.Enqueue(new SessionChanged(
                                SessionId,
                                DateTimeOffset.UtcNow,
                                SessionState.Reconnecting,
                                new AuthFailure(AuthFailureReason.HeartbeatTimeout, "KEEPALIVE_TIMEOUT")));
                            _queue.Complete();
                            return;
                        }
                    }

                    await Task.Delay(_keepAliveInterval, token).ConfigureAwait(false);
                }
            }
            catch (OperationCanceledException)
            {
                // Normal shutdown.
            }
            catch (Exception ex)
            {
                _logger.LogWarning(ex, "Unexpected error inside JLU Dr.COM keepalive loop");
                _queue.Complete(ex);
            }
        }

        private async Task<bool> ExecuteKeepAliveRoundAsync(int cycle, CancellationToken ct)
        {
            await _socketGate.WaitAsync(ct).ConfigureAwait(false);
            try
            {
                // 1) Keep38
                var keep38 = JluDrcomPacketCodec.BuildKeep38Packet(_md5a, _tail1, RandomByte(), RandomByte());
                var r38 = await SendWithRetryAsync(keep38, ct).ConfigureAwait(false);
                if (r38 is null) return false;
                if (r38.Length >= 30 && (r38[28] != 0 || r38[29] != 0))
                {
                    _keepAliveVer = [r38[28], r38[29]];
                }

                // 2) Keep40_extra on first cycle and every 10th cycle
                if (cycle % 10 == 0)
                {
                    var extra = JluDrcomPacketCodec.BuildKeep40ExtraPacket(_keep40Count++, RandomByte(), RandomByte());
                    var rExtra = await SendWithRetryAsync(extra, ct).ConfigureAwait(false);
                    if (rExtra is null) return false;
                    if (rExtra.Length >= 8 && (rExtra[6] != 0 || rExtra[7] != 0))
                    {
                        _keepAliveVer = [rExtra[6], rExtra[7]];
                    }
                }

                // 3) Keep40_1
                var k40_1 = JluDrcomPacketCodec.BuildKeep40Packet1(_keep40Count++, _keepAliveVer, _tail2, RandomByte(), RandomByte());
                var r40_1 = await SendWithRetryAsync(k40_1, ct).ConfigureAwait(false);
                if (r40_1 is null) return false;
                if (r40_1.Length >= 20)
                {
                    _tail2 = r40_1.AsSpan(16, 4).ToArray();
                }

                // 4) Keep40_2
                var k40_2 = JluDrcomPacketCodec.BuildKeep40Packet2(_keep40Count++, _keepAliveVer, _tail2, _clientIp, RandomByte(), RandomByte());
                var r40_2 = await SendWithRetryAsync(k40_2, ct).ConfigureAwait(false);
                if (r40_2 is null) return false;
                if (r40_2.Length >= 20)
                {
                    _tail2 = r40_2.AsSpan(16, 4).ToArray();
                }

                return true;
            }
            finally
            {
                _socketGate.Release();
            }
        }

        private async Task<byte[]?> SendWithRetryAsync(byte[] packet, CancellationToken ct)
        {
            for (int attempt = 1; attempt <= 3; attempt++)
            {
                ct.ThrowIfCancellationRequested();
                var resp = await SendAndReceiveAsync(_socket, _serverEp, packet, expectType: 0x07, _packetTimeout, ct).ConfigureAwait(false);
                if (resp is not null) return resp;
            }
            return null;
        }
    }
}
