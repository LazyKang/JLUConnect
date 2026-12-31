using System.Threading.Channels;
using JLUConnect.Core.Auth;
using JLUConnect.Core.Interfaces;
using JLUConnect.Core.Models;
using Microsoft.Extensions.Logging;

namespace JLUConnect.Core.Connection;

public sealed class SessionCoordinator : ISessionCoordinator
{
    public const string DefaultCredentialKey = "campus-default";
    private static readonly TimeSpan[] BackoffSchedule =
    [
        TimeSpan.FromSeconds(3),
        TimeSpan.FromSeconds(5),
        TimeSpan.FromSeconds(10),
        TimeSpan.FromSeconds(20),
        TimeSpan.FromSeconds(40),
        TimeSpan.FromSeconds(60)
    ];

    private static readonly TimeSpan StableResetDuration = TimeSpan.FromSeconds(60);
    private static readonly TimeSpan LateLoginLogoutBudget = TimeSpan.FromMilliseconds(800);

    private readonly IAuthenticationProvider _provider;
    private readonly ISettingsStore _settingsStore;
    private readonly ICredentialStore _credentialStore;
    private readonly INetworkAdapterService _adapterService;
    private readonly IHistoryRepository _historyRepository;
    private readonly ILogger<SessionCoordinator> _logger;
    private readonly TimeProvider _timeProvider;
    private readonly Func<double> _jitterUnit; // Returns [-1.0, 1.0]

    private readonly Channel<Func<Task>> _commandQueue = Channel.CreateUnbounded<Func<Task>>(
        new UnboundedChannelOptions { SingleReader = true, SingleWriter = false });
    private readonly Task _processorTask;
    private readonly object _snapshotGate = new();
    private readonly object _activeOpGate = new();

    private SessionSnapshot _snapshot;
    private long _generation;
    private bool _userIntentionWantsConnected;
    private bool _isSuspended;
    private bool _isPaused;
    private AuthFailureReason? _pauseReason;
    private bool _kickedNotificationSent;
    private int _retryAttempt;
    private DateTimeOffset? _connectedSince;
    private TimeSpan? _lastHeartbeatRtt;
    private int _consecutiveHeartbeatMisses;
    private DateTimeOffset? _nextRetryAt;
    private AuthFailure? _lastFailure;
    private string? _statusMessage;
    private string? _suggestion;
    private string? _activeAdapterGuid;
    private string? _activeAdapterName;
    private string? _activeLocalIp;
    private SessionState _state = SessionState.Disconnected;
    private Guid? _activeSessionId;

    private IAuthSession? _activeSession;
    private CancellationTokenSource? _activeSessionReaderCts;
    private Task? _activeSessionReaderTask;
    private CancellationTokenSource? _activeLoginCts;
    private long _activeLoginGeneration;
    private CancellationTokenSource? _retryTimerCts;
    private CancellationTokenSource? _stableTimerCts;
    private int _suspendAttempted;
    private int _disposed;

    public SessionCoordinator(
        IAuthenticationProvider provider,
        ISettingsStore settingsStore,
        ICredentialStore credentialStore,
        INetworkAdapterService adapterService,
        IHistoryRepository historyRepository,
        ILogger<SessionCoordinator> logger,
        TimeProvider? timeProvider = null,
        Func<double>? jitterUnit = null)
    {
        _provider = provider;
        _settingsStore = settingsStore;
        _credentialStore = credentialStore;
        _adapterService = adapterService;
        _historyRepository = historyRepository;
        _logger = logger;
        _timeProvider = timeProvider ?? TimeProvider.System;
        _jitterUnit = jitterUnit ?? (() => (Random.Shared.NextDouble() * 2.0) - 1.0);

        _snapshot = BuildSnapshot();
        _processorTask = Task.Run(ProcessCommandsAsync);
    }

    public event EventHandler<SessionSnapshot>? SnapshotChanged;
    public event EventHandler<CoordinatorNotification>? NotificationRaised;

    public SessionSnapshot Snapshot
    {
        get
        {
            lock (_snapshotGate)
            {
                return _snapshot;
            }
        }
    }

    public Task InitializeAsync(CancellationToken ct = default) =>
        EnqueueAsync(async () =>
        {
            var settings = _settingsStore.Current;
            if (settings.PauseReason.HasValue)
            {
                _isPaused = true;
                _pauseReason = settings.PauseReason;
                _state = SessionState.Paused;
                _lastFailure = new AuthFailure(settings.PauseReason.Value, settings.PauseSafeCode);
                var (title, suggestion) = AuthFailureMessages.Describe(_lastFailure);
                _statusMessage = settings.PauseMessage ?? title;
                _suggestion = suggestion;
                PublishSnapshot();
                return;
            }

            if (settings.ManuallyDisconnected)
            {
                _statusMessage = "已手动断开，点击连接后恢复自动连接";
                PublishSnapshot();
                return;
            }
            _statusMessage = "未连接";
            PublishSnapshot();

            if (settings.AutoConnectOnStartup)
            {
                await EvaluateAutoConnectInternalAsync(AutoConnectTrigger.Startup, ct).ConfigureAwait(false);
            }
        }, ct);

    public Task<SessionSnapshot> ConnectAsync(bool isManual, CancellationToken ct = default)
    {
        // Only manual connect can clear pause state immediately; cancellation of in-flight login happens inside serialized handler.
        return EnqueueAsync(async () =>
        {
            // A retry in progress and the wait before it share the Reconnecting label.
            // Only an actual pending timer can be superseded by a manual connect.
            if (_isSuspended || _activeLoginCts is not null || _activeSession is not null
                || (!isManual && (!_userIntentionWantsConnected || _settingsStore.Current.ManuallyDisconnected)))
                return Snapshot;

            if (isManual)
            {
                await ClearPauseStateAsync().ConfigureAwait(false);
                _kickedNotificationSent = false;
                _userIntentionWantsConnected = true;
            }

            if (_state is SessionState.Connected or SessionState.Connecting)
            {
                return Snapshot;
            }

            if (_isPaused)
            {
                return Snapshot;
            }

            CancelRetryTimer();
            await StartLoginInternalAsync(isRetry: false, ct).ConfigureAwait(false);
            return Snapshot;
        }, ct);
    }

    public Task<SessionSnapshot> DisconnectAsync(bool isManual = true, CancellationToken ct = default)
    {
        if (ct.IsCancellationRequested) return Task.FromCanceled<SessionSnapshot>(ct);
        // Immediately signal cancellation of any in-flight login so user disconnect does not wait behind network timeout.
        lock (_activeOpGate)
        {
            _activeLoginCts?.Cancel();
            _retryTimerCts?.Cancel();
        }

        return EnqueueAsync(async () =>
        {
            if (isManual)
            {
                _userIntentionWantsConnected = false;
                _credentialStore.ClearSessionOnly(DefaultCredentialKey);
            }

            _generation++;
            CancelRetryTimer();
            CancelStableTimer();
            CancelInFlightLogin();
            await TeardownActiveSessionAsync(logout: true, TimeSpan.FromSeconds(2)).ConfigureAwait(false);

            _retryAttempt = 0;
            _nextRetryAt = null;
            _connectedSince = null;
            _lastHeartbeatRtt = null;
            _consecutiveHeartbeatMisses = 0;

            if (!_isPaused)
            {
                _state = SessionState.Disconnected;
                _lastFailure = null;
                _statusMessage = "已断开连接";
                _suggestion = null;
            }

            PublishSnapshot();
            if (isManual && !_settingsStore.Current.ManuallyDisconnected)
            {
                try
                {
                    await _settingsStore.UpdateAsync(s => s with { ManuallyDisconnected = true }).ConfigureAwait(false);
                }
                catch (Exception ex)
                {
                    _logger.LogWarning(ex, "Could not persist manual disconnect");
                    RaiseNotification("设置未保存", "本次已断开，重启后可能自动连接。请检查数据目录。", NotificationSeverity.Warning);
                }
            }
            await TryRecordEventAsync("Disconnect", _state.ToString(), null, _activeAdapterGuid, isManual ? "Manual" : "System").ConfigureAwait(false);
            return Snapshot;
        }, CancellationToken.None); // Once accepted, a disconnect must finish even if the caller exits.
    }

    public Task<SessionSnapshot> EvaluateAutoConnectAsync(AutoConnectTrigger trigger, CancellationToken ct = default) =>
        EnqueueAsync(async () =>
        {
            await EvaluateAutoConnectInternalAsync(trigger, ct).ConfigureAwait(false);
            return Snapshot;
        }, ct);

    public Task ChangeAuthModeAsync(AuthProviderMode mode) =>
        EnqueueAsync(async () =>
        {
            if (mode == _settingsStore.Current.AuthMode) return;
            _userIntentionWantsConnected = false;
            _generation++;
            CancelRetryTimer();
            CancelStableTimer();
            CancelInFlightLogin();
            await TeardownActiveSessionAsync(logout: true, TimeSpan.FromSeconds(2)).ConfigureAwait(false);
            _credentialStore.ClearSessionOnly(DefaultCredentialKey);
            _connectedSince = null;
            _lastHeartbeatRtt = null;
            _state = _isPaused ? SessionState.Paused : SessionState.Disconnected;
            _statusMessage = "已断开，请手动连接";
            try
            {
                await _settingsStore.UpdateAsync(s => s with { AuthMode = mode, ManuallyDisconnected = true })
                    .ConfigureAwait(false);
                await TryRecordEventAsync("ModeChanged", _state.ToString(), null, _activeAdapterGuid,
                    mode.ToString()).ConfigureAwait(false);
            }
            finally { PublishSnapshot(); }
        }, CancellationToken.None);

    public Task SetAutoReconnectAsync(bool enabled) =>
        EnqueueAsync(async () =>
        {
            await _settingsStore.UpdateAsync(s => s with { AutoReconnect = enabled }).ConfigureAwait(false);
            if (!enabled && _retryTimerCts is not null && _activeLoginCts is null)
                StopPendingRetry();
        }, CancellationToken.None);

    private void StopPendingRetry()
    {
        CancelRetryTimer();
        _retryAttempt = 0;
        _nextRetryAt = null;
        _state = SessionState.Disconnected;
        _statusMessage = "已关闭自动重连";
        _suggestion = null;
        PublishSnapshot();
    }

    public Task HandleNetworkChangedAsync(CancellationToken ct = default) =>
        EnqueueAsync(async () =>
        {
            var adapter = _adapterService.ResolveSelectedAdapter(_settingsStore.Current.SelectedAdapterGuid, out var missingSaved);
            if (adapter is null && !missingSaved && _adapterService.GetWiredCandidates().Count > 1
                && _state is SessionState.Connected or SessionState.Connecting or SessionState.Reconnecting or SessionState.WaitingForNetwork)
            {
                _generation++;
                CancelRetryTimer();
                CancelStableTimer();
                CancelInFlightLogin();
                await TeardownActiveSessionAsync(logout: true, TimeSpan.FromSeconds(1)).ConfigureAwait(false);
                RequestAdapterSelection();
                return;
            }
            if (missingSaved || adapter is null || !adapter.IsEnabled || !adapter.IsLinkUp || string.IsNullOrWhiteSpace(adapter.Ipv4Address))
            {
                if (_state is SessionState.Connected or SessionState.Connecting or SessionState.Reconnecting or SessionState.CheckingNetwork)
                {
                    _generation++;
                    CancelRetryTimer();
                    CancelStableTimer();
                    CancelInFlightLogin();
                    await TeardownActiveSessionAsync(logout: false, TimeSpan.FromMilliseconds(300)).ConfigureAwait(false);

                    _state = SessionState.WaitingForNetwork;
                    _connectedSince = null;
                    _lastHeartbeatRtt = null;
                    _statusMessage = missingSaved
                        ? "已保存的有线网卡未找到，请重新选择"
                        : "等待有线网络就绪";
                    _suggestion = missingSaved
                        ? "为避免将凭据发往错误网络，已停止自动切换网卡。"
                        : "请检查网线是否插好以及网卡是否已启用。";
                    PublishSnapshot();
                    await TryRecordEventAsync("NetworkLost", _state.ToString(), null, _activeAdapterGuid, _statusMessage).ConfigureAwait(false);
                }
                return;
            }

            if (_state == SessionState.WaitingForNetwork)
            {
                await EvaluateAutoConnectInternalAsync(AutoConnectTrigger.NetworkReady, ct).ConfigureAwait(false);
            }
        }, ct);

    public Task HandleAdapterSelectionChangedAsync(CancellationToken ct = default) =>
        EnqueueAsync(async () =>
        {
            var oldGuid = _activeAdapterGuid;
            _generation++;
            CancelRetryTimer();
            CancelStableTimer();
            CancelInFlightLogin();
            await TeardownActiveSessionAsync(logout: true, TimeSpan.FromSeconds(1)).ConfigureAwait(false);

            var adapter = _adapterService.ResolveSelectedAdapter(_settingsStore.Current.SelectedAdapterGuid, out var missingSaved);
            _activeAdapterGuid = adapter?.Guid;
            _activeAdapterName = adapter?.Name;
            _activeLocalIp = adapter?.Ipv4Address;
            _connectedSince = null;
            _lastHeartbeatRtt = null;
            _state = _isPaused ? SessionState.Paused : SessionState.Disconnected;
            _userIntentionWantsConnected = false;
            _lastFailure = _isPaused ? _lastFailure : null;
            if (!_isPaused) _suggestion = null;
            _statusMessage = missingSaved ? "已保存的网卡不存在，请重新选择" : "网卡已切换，请重新连接";
            PublishSnapshot();
            await TryRecordEventAsync("AdapterChanged", _state.ToString(), null, _activeAdapterGuid, $"From {oldGuid ?? "none"}").ConfigureAwait(false);
        }, ct);

    public Task HandleSuspendOrShutdownAsync(TimeSpan budget, CancellationToken ct = default)
    {
        if (ct.IsCancellationRequested) return Task.FromCanceled(ct);
        if (Interlocked.Exchange(ref _suspendAttempted, 1) != 0)
        {
            return Task.CompletedTask;
        }

        // Cancel retry/login immediately before awaiting queue.
        lock (_activeOpGate)
        {
            _activeLoginCts?.Cancel();
            _retryTimerCts?.Cancel();
        }

        return EnqueueAsync(async () =>
        {
            _isSuspended = true;
            _generation++;
            CancelRetryTimer();
            CancelStableTimer();
            CancelInFlightLogin();

            // Preserve _userIntentionWantsConnected so wake can restore cleanly.
            var boundedBudget = budget <= TimeSpan.Zero ? TimeSpan.FromMilliseconds(800) : budget;
            await TeardownActiveSessionAsync(logout: true, boundedBudget).ConfigureAwait(false);

            _connectedSince = null;
            _lastHeartbeatRtt = null;
            _state = SessionState.Suspended;
            _statusMessage = "系统挂起中，已暂停保活";
            PublishSnapshot();
            await TryRecordEventAsync("Suspend", _state.ToString(), null, _activeAdapterGuid, null).ConfigureAwait(false);
        }, CancellationToken.None);
    }

    public Task HandleResumeAsync(CancellationToken ct = default) =>
        EnqueueAsync(async () =>
        {
            _isSuspended = false;
            Interlocked.Exchange(ref _suspendAttempted, 0);

            if (_isPaused)
            {
                _state = SessionState.Paused;
                _statusMessage = _settingsStore.Current.PauseMessage
                    ?? (_lastFailure is null ? "已暂停" : AuthFailureMessages.Describe(_lastFailure).Item1);
                PublishSnapshot();
                return;
            }

            if (_state == SessionState.Suspended)
            {
                _state = SessionState.Disconnected;
                _statusMessage = _settingsStore.Current.ManuallyDisconnected
                    ? "已手动断开，点击连接后恢复自动连接" : "未连接";
                PublishSnapshot();
            }

            if (_settingsStore.Current.ReconnectAfterWake)
            {
                await EvaluateAutoConnectInternalAsync(AutoConnectTrigger.Wake, ct).ConfigureAwait(false);
            }
        }, ct);

    public async ValueTask DisposeAsync()
    {
        if (Interlocked.Exchange(ref _disposed, 1) != 0)
        {
            return;
        }

        CancelRetryTimer();
        CancelStableTimer();
        CancelInFlightLogin();
        await TeardownActiveSessionAsync(logout: false, TimeSpan.FromMilliseconds(500)).ConfigureAwait(false);

        _commandQueue.Writer.TryComplete();
        try
        {
            await _processorTask.ConfigureAwait(false);
        }
        catch
        {
            // Ignore shutdown errors.
        }
    }

    private void RequestAdapterSelection()
    {
        _activeAdapterGuid = _activeAdapterName = _activeLocalIp = null;
        _connectedSince = null;
        _lastHeartbeatRtt = null;
        _userIntentionWantsConnected = false;
        _state = SessionState.Disconnected;
        _statusMessage = "检测到多张有线网卡";
        _suggestion = "请前往「设置」选择校园网使用的有线网卡，再手动连接。";
        _lastFailure = new AuthFailure(AuthFailureReason.NetworkUnavailable, "ADAPTER_SELECTION_REQUIRED");
        PublishSnapshot();
    }

    private async Task EvaluateAutoConnectInternalAsync(AutoConnectTrigger trigger, CancellationToken ct)
    {
        // Gate 1: manual disconnect or persisted pause flag (never cleared by startup/wake/networkReady).
        if (_isPaused || _settingsStore.Current.PauseReason.HasValue || _settingsStore.Current.ManuallyDisconnected)
        {
            return;
        }

        // Gate 2: user intention (startup respects AutoConnectOnStartup).
        if (trigger == AutoConnectTrigger.Startup)
        {
            if (!_settingsStore.Current.AutoConnectOnStartup)
            {
                return;
            }
            _userIntentionWantsConnected = true;
        }
        else if (!_userIntentionWantsConnected)
        {
            return;
        }

        if (!_settingsStore.Current.AutoReconnect && trigger == AutoConnectTrigger.NetworkReady)
        {
            return;
        }

        // Never skip a backoff or replace an in-flight retry on duplicate OS events.
        if (_isSuspended || _activeLoginCts is not null || _activeSession is not null
            || _retryTimerCts is not null)
            return;

        // The same adapter and link validation is performed for manual and automatic starts.
        await StartLoginInternalAsync(isRetry: false, ct).ConfigureAwait(false);
    }

    private async Task StartLoginInternalAsync(bool isRetry, CancellationToken outerCt)
    {
        if (_isSuspended || _isPaused || _activeLoginCts is not null || _activeSession is not null)
            return;

        _state = SessionState.CheckingNetwork;
        _statusMessage = "正在检查有线网卡";
        _suggestion = null;
        PublishSnapshot();

        var adapter = _adapterService.ResolveSelectedAdapter(_settingsStore.Current.SelectedAdapterGuid, out var missingSaved);
        if (missingSaved || adapter is null || !adapter.IsEnabled || !adapter.IsLinkUp || string.IsNullOrWhiteSpace(adapter.Ipv4Address))
        {
            if (adapter is null && !missingSaved && _adapterService.GetWiredCandidates().Count > 1)
            {
                RequestAdapterSelection();
                return;
            }
            _state = SessionState.WaitingForNetwork;
            _activeAdapterGuid = adapter?.Guid;
            _activeAdapterName = adapter?.Name;
            _activeLocalIp = adapter?.Ipv4Address;
            _statusMessage = missingSaved ? "已保存的有线网卡未找到，请重新选择" : "有线网络未就绪";
            _suggestion = missingSaved
                ? "请前往「设置」重新选择网卡；不会自动向其他网络发送凭据。"
                : "请检查网线连接与 IPv4 配置。";
            PublishSnapshot();
            return;
        }

        _activeAdapterGuid = adapter.Guid;
        _activeAdapterName = adapter.Name;
        _activeLocalIp = adapter.Ipv4Address;

        // Ensure single in-flight login.
        CancelInFlightLogin();
        var gen = ++_generation;
        var loginCts = CancellationTokenSource.CreateLinkedTokenSource(outerCt);
        lock (_activeOpGate)
        {
            _activeLoginCts = loginCts;
            _activeLoginGeneration = gen;
        }

        _state = isRetry ? SessionState.Reconnecting : SessionState.Connecting;
        _nextRetryAt = null;
        _statusMessage = isRetry ? $"正在重试连接（第 {_retryAttempt} 次）" : "正在连接校园网";
        if (isRetry)
            await TryRecordEventAsync("Retry", _state.ToString(), null, _activeAdapterGuid, _statusMessage).ConfigureAwait(false);
        PublishSnapshot();

        var request = new LoginRequest(
            CredentialKey: DefaultCredentialKey,
            AdapterGuid: adapter.Guid,
            LocalIpAddress: adapter.Ipv4Address,
            MacAddress: adapter.MacAddress,
            Generation: gen);

        var loginToken = loginCts.Token;
        // Run provider login outside the command queue reader so DisconnectAsync can execute immediately.
        _ = Task.Run(async () =>
        {
            LoginResult result;
            try
            {
                result = await _provider.LoginAsync(request, loginToken).ConfigureAwait(false);
            }
            catch (OperationCanceledException)
            {
                await EnqueueSafeAsync(() => HandleLoginCancelledAsync(gen)).ConfigureAwait(false);
                return;
            }
            catch (Exception ex)
            {
                _logger.LogWarning(ex, "Authentication provider threw unexpectedly on generation {Generation}", gen);
                result = new LoginResult.Failure(new AuthFailure(AuthFailureReason.Unknown, "PROVIDER_EXCEPTION"));
            }

            await EnqueueSafeAsync(() => HandleLoginCompletedAsync(gen, result)).ConfigureAwait(false);
        });
    }

    private Task HandleLoginCancelledAsync(long gen)
    {
        if (gen == _activeLoginGeneration && gen == _generation && _activeLoginCts is not null)
        {
            ClearInFlightLoginFields();
            _state = SessionState.Disconnected;
            _nextRetryAt = null;
            _statusMessage = "连接已取消";
            if (Volatile.Read(ref _suspendAttempted) == 0)
                _userIntentionWantsConnected = false;
            PublishSnapshot();
        }
        return Task.CompletedTask;
    }

    private async Task HandleLoginCompletedAsync(long gen, LoginResult result)
    {
        if (gen == _activeLoginGeneration)
        {
            if (_activeLoginCts?.IsCancellationRequested == true && gen == _generation)
            {
                await HandleLoginCancelledAsync(gen).ConfigureAwait(false);
                if (result is LoginResult.Success cancelled)
                    await BoundedLogoutAndDisposeAsync(cancelled.Session, LateLoginLogoutBudget).ConfigureAwait(false);
                return;
            }
            ClearInFlightLoginFields();
        }

        // Stale generation check: if revoked while LoginAsync was in flight, bounded LogoutAsync then DisposeAsync.
        if (gen != _generation || _isSuspended || !_userIntentionWantsConnected)
        {
            if (result is LoginResult.Success lateSuccess)
            {
                _logger.LogInformation("Discarding late login success for revoked generation {Generation} (current {Current})", gen, _generation);
                await BoundedLogoutAndDisposeAsync(lateSuccess.Session, LateLoginLogoutBudget).ConfigureAwait(false);
            }
            return;
        }

        if (result is LoginResult.Failure failure)
        {
            await ApplyFailureAsync(failure.Error).ConfigureAwait(false);
            return;
        }

        var success = (LoginResult.Success)result;
        var session = success.Session;

        await TeardownActiveSessionAsync(logout: false, TimeSpan.FromMilliseconds(300)).ConfigureAwait(false);

        _activeSession = session;
        _activeSessionId = session.SessionId;
        _state = SessionState.Connected;
        _connectedSince = _timeProvider.GetUtcNow();
        _consecutiveHeartbeatMisses = 0;
        _lastFailure = null;
        _nextRetryAt = null;
        _statusMessage = _provider.Descriptor.IsSimulated ? "已连接（模拟模式）" : "连接正常";
        _suggestion = null;
        await TryRecordEventAsync("Connected", _state.ToString(), null, _activeAdapterGuid, _provider.Descriptor.IsSimulated ? "Simulated" : "Real").ConfigureAwait(false);
        PublishSnapshot();

        StartStableOnlineTimer(gen);
        StartSessionEventReader(gen, session);
    }

    private void StartSessionEventReader(long gen, IAuthSession session)
    {
        var readerCts = new CancellationTokenSource();
        var readerToken = readerCts.Token;
        _activeSessionReaderCts = readerCts;
        _activeSessionReaderTask = Task.Run(async () =>
        {
            Exception? streamError = null;
            try
            {
                await foreach (var evt in session.ReadEventsAsync(readerToken).ConfigureAwait(false))
                {
                    await EnqueueSafeAsync(() => HandleSessionEventAsync(gen, evt)).ConfigureAwait(false);
                }
            }
            catch (OperationCanceledException) when (readerCts.IsCancellationRequested)
            {
                return;
            }
            catch (Exception ex)
            {
                streamError = ex;
            }

            if (!readerCts.IsCancellationRequested)
            {
                await EnqueueSafeAsync(() => HandleSessionStreamEndedAsync(gen, streamError)).ConfigureAwait(false);
            }
        });
    }

    private async Task HandleSessionEventAsync(long gen, SessionEvent evt)
    {
        // Ignore stale events from revoked generations or previous sessions.
        if (gen != _generation || evt.SessionId != _activeSessionId)
        {
            return;
        }

        switch (evt)
        {
            case HeartbeatMeasured hb:
                if (_historyRepository is IHeartbeatRecorder quality)
                    quality.RecordHeartbeat(hb, _provider.Descriptor.IsSimulated);
                _lastHeartbeatRtt = hb.RoundTrip;
                _consecutiveHeartbeatMisses = hb.ConsecutiveMisses;
                PublishSnapshot();
                break;

            case SessionChanged sc:
                if (sc.State == SessionState.Connected)
                {
                    if (_state != SessionState.Connected)
                    {
                        _state = SessionState.Connected;
                        _connectedSince ??= _timeProvider.GetUtcNow();
                        _statusMessage = _provider.Descriptor.IsSimulated ? "已连接（模拟模式）" : "连接正常";
                        _suggestion = null;
                        PublishSnapshot();
                    }
                    return;
                }

                if (sc.Failure is not null)
                {
                    await TeardownActiveSessionAsync(logout: false, TimeSpan.FromMilliseconds(300)).ConfigureAwait(false);
                    await ApplyFailureAsync(sc.Failure).ConfigureAwait(false);
                }
                else if (sc.State == SessionState.Disconnected && _state == SessionState.Connected)
                {
                    await TeardownActiveSessionAsync(logout: false, TimeSpan.FromMilliseconds(300)).ConfigureAwait(false);
                    _connectedSince = null;
                    _lastHeartbeatRtt = null;
                    if (_userIntentionWantsConnected && !_isPaused && !_isSuspended)
                    {
                        await ApplyFailureAsync(new AuthFailure(AuthFailureReason.NetworkTimeout, "SESSION_DISCONNECTED")).ConfigureAwait(false);
                    }
                    else
                    {
                        _state = SessionState.Disconnected;
                        _statusMessage = "已断开连接";
                        PublishSnapshot();
                    }
                }
                break;
        }
    }

    private async Task HandleSessionStreamEndedAsync(long gen, Exception? streamError)
    {
        if (gen != _generation || _state != SessionState.Connected)
        {
            return;
        }

        _logger.LogWarning(streamError, "Session event stream ended unexpectedly on generation {Generation}", gen);
        await TeardownActiveSessionAsync(logout: false, TimeSpan.FromMilliseconds(300)).ConfigureAwait(false);
        _connectedSince = null;
        _lastHeartbeatRtt = null;

        if (!_userIntentionWantsConnected || _isPaused || _isSuspended)
        {
            _state = _isPaused ? SessionState.Paused : SessionState.Disconnected;
            _statusMessage = "会话已结束";
            PublishSnapshot();
            return;
        }

        await ApplyFailureAsync(new AuthFailure(AuthFailureReason.HeartbeatTimeout, "STREAM_ENDED")).ConfigureAwait(false);
    }

    private async Task ApplyFailureAsync(AuthFailure failure)
    {
        CancelStableTimer();
        _connectedSince = null;
        _lastHeartbeatRtt = null;
        _lastFailure = failure;

        var (title, suggestion) = AuthFailureMessages.Describe(failure);
        await TryRecordEventAsync("Failure", failure.Reason.ToString(), failure.SafeCode, _activeAdapterGuid, title).ConfigureAwait(false);

        switch (failure.Reason)
        {
            case AuthFailureReason.KickedByOtherDevice:
                await PauseWithReasonAsync(failure, title, suggestion, persist: true).ConfigureAwait(false);
                if (!_kickedNotificationSent)
                {
                    _kickedNotificationSent = true;
                    RaiseNotification(title, suggestion, NotificationSeverity.Warning);
                }
                return;

            case AuthFailureReason.WrongPassword:
            case AuthFailureReason.Arrears:
            case AuthFailureReason.MacMismatch:
            case AuthFailureReason.PortOccupied:
            case AuthFailureReason.ServerRejected:
            case AuthFailureReason.Unknown:
                await PauseWithReasonAsync(failure, title, suggestion, persist: true).ConfigureAwait(false);
                RaiseNotification(title, suggestion, NotificationSeverity.Error);
                return;

            case AuthFailureReason.NetworkUnavailable:
                _state = SessionState.WaitingForNetwork;
                _nextRetryAt = null;
                _statusMessage = title;
                _suggestion = suggestion;
                PublishSnapshot();
                return;

            case AuthFailureReason.NetworkTimeout:
            case AuthFailureReason.HeartbeatTimeout:
            case AuthFailureReason.ServerBusy:
                if (!_settingsStore.Current.AutoReconnect || !_userIntentionWantsConnected || _isSuspended)
                {
                    _state = SessionState.Disconnected;
                    _statusMessage = title;
                    _suggestion = suggestion;
                    PublishSnapshot();
                    return;
                }

                if (_retryAttempt >= BackoffSchedule.Length)
                {
                    await PauseWithReasonAsync(
                        failure,
                        "连续重试失败，已暂停自动重连",
                        "请检查网线、账号状态或运行「诊断」后手动连接。",
                        persist: false).ConfigureAwait(false);
                    RaiseNotification("已暂停自动重连", "连续 6 次重连失败，请检查网络后手动重试。", NotificationSeverity.Error);
                    return;
                }

                CancelRetryTimer();
                var baseDelay = BackoffSchedule[_retryAttempt];
                var jitterFactor = 1.0 + Math.Clamp(_jitterUnit(), -1.0, 1.0) * 0.1;
                var delay = TimeSpan.FromMilliseconds(Math.Max(100, baseDelay.TotalMilliseconds * jitterFactor));
                _retryAttempt++;
                _state = SessionState.Reconnecting;
                _nextRetryAt = _timeProvider.GetUtcNow().Add(delay);
                _statusMessage = $"{title}，将在 {Math.Ceiling(delay.TotalSeconds):0} 秒后第 {_retryAttempt} 次重试";
                _suggestion = suggestion;
                PublishSnapshot();

                ScheduleRetry(_generation, delay);
                return;
        }
    }

    private async Task PauseWithReasonAsync(AuthFailure failure, string title, string suggestion, bool persist)
    {
        CancelRetryTimer();
        _isPaused = true;
        _pauseReason = failure.Reason;
        _state = SessionState.Paused;
        _nextRetryAt = null;
        _statusMessage = title;
        _suggestion = suggestion;
        PublishSnapshot();

        if (persist)
        {
            await _settingsStore.UpdateAsync(s => s with
            {
                PauseReason = failure.Reason,
                PauseSafeCode = failure.SafeCode,
                PauseMessage = title
            }).ConfigureAwait(false);
        }
    }

    private async Task ClearPauseStateAsync()
    {
        _isPaused = false;
        _pauseReason = null;
        _retryAttempt = 0;
        _nextRetryAt = null;
        if (_settingsStore.Current.PauseReason.HasValue || _settingsStore.Current.ManuallyDisconnected)
        {
            await _settingsStore.UpdateAsync(s => s with
            {
                ManuallyDisconnected = false,
                PauseReason = null,
                PauseSafeCode = null,
                PauseMessage = null
            }).ConfigureAwait(false);
        }
    }

    private void ScheduleRetry(long gen, TimeSpan delay)
    {
        var cts = new CancellationTokenSource();
        lock (_activeOpGate)
        {
            _retryTimerCts = cts;
        }

        var timerToken = cts.Token;
        _ = Task.Run(async () =>
        {
            try
            {
                await Task.Delay(delay, _timeProvider, timerToken).ConfigureAwait(false);
            }
            catch (OperationCanceledException)
            {
                return;
            }

            await EnqueueSafeAsync(async () =>
            {
                if (gen != _generation || _isPaused || _isSuspended || !_userIntentionWantsConnected
                    || _retryTimerCts != cts || timerToken.IsCancellationRequested)
                {
                    return;
                }
                if (!_settingsStore.Current.AutoReconnect)
                {
                    StopPendingRetry();
                    return;
                }
                CancelRetryTimer();
                _nextRetryAt = null;
                await StartLoginInternalAsync(isRetry: true, CancellationToken.None).ConfigureAwait(false);
            }).ConfigureAwait(false);
        });
    }

    private void StartStableOnlineTimer(long gen)
    {
        CancelStableTimer();
        var cts = new CancellationTokenSource();
        _stableTimerCts = cts;

        var timerToken = cts.Token;
        _ = Task.Run(async () =>
        {
            try
            {
                await Task.Delay(StableResetDuration, _timeProvider, timerToken).ConfigureAwait(false);
            }
            catch (OperationCanceledException)
            {
                return;
            }

            await EnqueueSafeAsync(() =>
            {
                if (gen == _generation && _state == SessionState.Connected)
                {
                    _retryAttempt = 0;
                    PublishSnapshot();
                }
                return Task.CompletedTask;
            }).ConfigureAwait(false);
        });
    }

    private void CancelRetryTimer()
    {
        CancellationTokenSource? cts;
        lock (_activeOpGate)
        {
            cts = _retryTimerCts;
            _retryTimerCts = null;
            _nextRetryAt = null;
        }
        if (cts is not null)
        {
            cts.Cancel();
            cts.Dispose();
        }
    }

    private void CancelStableTimer()
    {
        var cts = _stableTimerCts;
        _stableTimerCts = null;
        if (cts is not null)
        {
            cts.Cancel();
            cts.Dispose();
        }
    }

    private void CancelInFlightLogin()
    {
        CancellationTokenSource? cts;
        lock (_activeOpGate)
        {
            cts = _activeLoginCts;
            _activeLoginCts = null;
        }
        if (cts is not null)
        {
            cts.Cancel();
            cts.Dispose();
        }
    }

    private void ClearInFlightLoginFields()
    {
        CancellationTokenSource? cts;
        lock (_activeOpGate)
        {
            cts = _activeLoginCts;
            _activeLoginCts = null;
        }
        cts?.Dispose();
    }

    private async Task TeardownActiveSessionAsync(bool logout, TimeSpan logoutBudget)
    {
        var readerCts = _activeSessionReaderCts;
        var readerTask = _activeSessionReaderTask;
        var session = _activeSession;

        _activeSessionReaderCts = null;
        _activeSessionReaderTask = null;
        _activeSession = null;
        _activeSessionId = null;

        if (readerCts is not null)
        {
            readerCts.Cancel();
            readerCts.Dispose();
        }

        if (session is not null)
        {
            if (logout)
            {
                await BoundedLogoutAndDisposeAsync(session, logoutBudget).ConfigureAwait(false);
            }
            else
            {
                try
                {
                    await session.DisposeAsync().ConfigureAwait(false);
                }
                catch (Exception ex)
                {
                    _logger.LogDebug(ex, "Error disposing session");
                }
            }
        }

        if (readerTask is not null)
        {
            try
            {
                await readerTask.WaitAsync(TimeSpan.FromMilliseconds(300)).ConfigureAwait(false);
            }
            catch
            {
                // Ignore reader cancellation / timeout on teardown.
            }
        }
    }

    private async Task BoundedLogoutAndDisposeAsync(IAuthSession session, TimeSpan budget)
    {
        using var cts = new CancellationTokenSource(budget);
        try
        {
            await session.LogoutAsync(cts.Token).WaitAsync(budget).ConfigureAwait(false);
        }
        catch (Exception ex)
        {
            _logger.LogDebug(ex, "Bounded logout ended early or failed within {BudgetMs}ms", budget.TotalMilliseconds);
        }
        finally
        {
            try
            {
                await session.DisposeAsync().ConfigureAwait(false);
            }
            catch (Exception ex)
            {
                _logger.LogDebug(ex, "Error disposing session after logout");
            }
        }
    }

    private async Task TryRecordEventAsync(string eventType, string state, string? safeCode, string? adapterGuid, string? detail)
    {
        try
        {
            await _historyRepository.AddConnectionEventAsync(new ConnectionEventRecord(
                _timeProvider.GetUtcNow(),
                eventType,
                state,
                safeCode,
                adapterGuid,
                detail)).ConfigureAwait(false);
        }
        catch (Exception ex)
        {
            _logger.LogDebug(ex, "Failed to persist connection event {EventType}", eventType);
        }
    }

    private SessionSnapshot BuildSnapshot() => new(
        State: _state,
        Generation: _generation,
        SessionId: _activeSessionId,
        UserIntentionWantsConnected: _userIntentionWantsConnected,
        IsSuspended: _isSuspended,
        IsPaused: _isPaused,
        IsSimulatedProvider: _provider.Descriptor.IsSimulated,
        ProviderName: _provider.Descriptor.Name,
        ConnectedSince: _connectedSince,
        LastHeartbeatRtt: _lastHeartbeatRtt,
        ConsecutiveHeartbeatMisses: _consecutiveHeartbeatMisses,
        RetryAttempt: _retryAttempt,
        NextRetryAt: _nextRetryAt,
        LastFailure: _lastFailure,
        StatusMessage: _statusMessage,
        Suggestion: _suggestion,
        ActiveAdapterGuid: _activeAdapterGuid,
        ActiveAdapterName: _activeAdapterName,
        ActiveLocalIp: _activeLocalIp);

    private void PublishSnapshot()
    {
        var snap = BuildSnapshot();
        lock (_snapshotGate)
        {
            _snapshot = snap;
        }
        SnapshotChanged?.Invoke(this, snap);
    }

    private void RaiseNotification(string title, string message, NotificationSeverity severity)
    {
        if (!_settingsStore.Current.ShowNotifications)
        {
            return;
        }
        NotificationRaised?.Invoke(this, new CoordinatorNotification(title, message, severity, _timeProvider.GetUtcNow()));
    }

    private async Task ProcessCommandsAsync()
    {
        await foreach (var work in _commandQueue.Reader.ReadAllAsync().ConfigureAwait(false))
        {
            try
            {
                await work().ConfigureAwait(false);
            }
            catch (Exception ex)
            {
                _logger.LogError(ex, "Unhandled exception inside SessionCoordinator command loop");
            }
        }
    }

    private Task<T> EnqueueAsync<T>(Func<Task<T>> work, CancellationToken ct)
    {
        var tcs = new TaskCompletionSource<T>(TaskCreationOptions.RunContinuationsAsynchronously);
        if (!_commandQueue.Writer.TryWrite(async () =>
        {
            if (ct.IsCancellationRequested)
            {
                tcs.TrySetCanceled(ct);
                return;
            }
            try
            {
                var result = await work().ConfigureAwait(false);
                tcs.TrySetResult(result);
            }
            catch (Exception ex)
            {
                tcs.TrySetException(ex);
            }
        }))
        {
            tcs.TrySetException(new ObjectDisposedException(nameof(SessionCoordinator)));
        }
        return tcs.Task;
    }

    private Task EnqueueAsync(Func<Task> work, CancellationToken ct) =>
        EnqueueAsync<bool>(async () =>
        {
            await work().ConfigureAwait(false);
            return true;
        }, ct);

    private void EnqueueSafe(Func<Task> work) =>
        _commandQueue.Writer.TryWrite(work);

    private Task EnqueueSafeAsync(Func<Task> work)
    {
        EnqueueSafe(work);
        return Task.CompletedTask;
    }
}
