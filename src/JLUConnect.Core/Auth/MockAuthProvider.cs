namespace JLUConnect.Core.Auth;

public enum MockAuthScenario
{
    Normal,
    WrongPassword,
    Arrears,
    MacMismatch,
    PortOccupied,
    KickedAfterConnected,
    HeartbeatTimeout,
    NetworkTimeout,
    SlowLogin,
    UnexpectedStreamEnd
}

public sealed class MockAuthProvider : IAuthenticationProvider
{
    private readonly TimeProvider _timeProvider;
    private readonly object _gate = new();
    private MockAuthScenario _scenario;
    private TimeSpan _loginDelay;
    private TimeSpan _heartbeatInterval;
    private TimeSpan _scenarioEventDelay;
    private int? _requiredLocalUdpPort;

    public MockAuthProvider(
        TimeProvider? timeProvider = null,
        MockAuthScenario scenario = MockAuthScenario.Normal,
        TimeSpan? loginDelay = null,
        TimeSpan? heartbeatInterval = null,
        TimeSpan? scenarioEventDelay = null,
        int? requiredLocalUdpPort = null)
    {
        _timeProvider = timeProvider ?? TimeProvider.System;
        _scenario = scenario;
        _loginDelay = loginDelay ?? TimeSpan.FromMilliseconds(250);
        _heartbeatInterval = heartbeatInterval ?? TimeSpan.FromSeconds(5);
        _scenarioEventDelay = scenarioEventDelay ?? TimeSpan.FromSeconds(3);
        _requiredLocalUdpPort = requiredLocalUdpPort;
    }

    public int LoginCallCount { get; private set; }
    public int LogoutCallCount { get; private set; }
    public int DisposeCallCount { get; private set; }
    public int ActiveSessionsCount { get; private set; }
    public Action<Guid>? OnSessionCreated { get; set; }
    public Action<Guid>? OnSessionLoggedOut { get; set; }
    public Action<Guid>? OnSessionDisposed { get; set; }

    public MockAuthScenario Scenario
    {
        get { lock (_gate) return _scenario; }
        set { lock (_gate) _scenario = value; }
    }

    public TimeSpan LoginDelay
    {
        get { lock (_gate) return _loginDelay; }
        set { lock (_gate) _loginDelay = value; }
    }

    public TimeSpan HeartbeatInterval
    {
        get { lock (_gate) return _heartbeatInterval; }
        set { lock (_gate) _heartbeatInterval = value; }
    }

    public TimeSpan ScenarioEventDelay
    {
        get { lock (_gate) return _scenarioEventDelay; }
        set { lock (_gate) _scenarioEventDelay = value; }
    }

    public int? RequiredLocalUdpPort
    {
        get { lock (_gate) return _requiredLocalUdpPort; }
        set { lock (_gate) _requiredLocalUdpPort = value; }
    }

    public AuthProviderDescriptor Descriptor => new(
        Name: "开发模拟认证（MockAuthProvider）",
        IsSimulated: true,
        RequiredLocalUdpPort: RequiredLocalUdpPort,
        SupportsActiveVerify: true,
        SupportsAccountQuery: false);

    public async Task<LoginResult> LoginAsync(LoginRequest request, CancellationToken ct)
    {
        MockAuthScenario scenario;
        TimeSpan delay;
        TimeSpan hbInterval;
        TimeSpan eventDelay;

        lock (_gate)
        {
            LoginCallCount++;
            scenario = _scenario;
            delay = scenario == MockAuthScenario.SlowLogin ? TimeSpan.FromSeconds(10) : _loginDelay;
            hbInterval = _heartbeatInterval;
            eventDelay = _scenarioEventDelay;
        }

        if (delay > TimeSpan.Zero)
        {
            await Task.Delay(delay, _timeProvider, ct).ConfigureAwait(false);
        }

        ct.ThrowIfCancellationRequested();

        switch (scenario)
        {
            case MockAuthScenario.WrongPassword:
                return new LoginResult.Failure(new AuthFailure(AuthFailureReason.WrongPassword, "MOCK_ERR_PWD"));
            case MockAuthScenario.Arrears:
                return new LoginResult.Failure(new AuthFailure(AuthFailureReason.Arrears, "MOCK_ERR_ARREARS"));
            case MockAuthScenario.MacMismatch:
                return new LoginResult.Failure(new AuthFailure(AuthFailureReason.MacMismatch, "MOCK_ERR_MAC"));
            case MockAuthScenario.PortOccupied:
                return new LoginResult.Failure(new AuthFailure(AuthFailureReason.PortOccupied, "MOCK_ERR_PORT"));
            case MockAuthScenario.NetworkTimeout:
                return new LoginResult.Failure(new AuthFailure(AuthFailureReason.NetworkTimeout, "MOCK_ERR_TIMEOUT"));
        }

        var session = new MockAuthSession(
            this,
            _timeProvider,
            scenario,
            hbInterval,
            eventDelay);

        lock (_gate)
        {
            ActiveSessionsCount++;
        }

        OnSessionCreated?.Invoke(session.SessionId);
        // Initial Connected event is already pre-buffered inside MockAuthSession constructor.
        return new LoginResult.Success(session);
    }

    internal void TrackLogout(Guid sessionId)
    {
        lock (_gate)
        {
            LogoutCallCount++;
        }
        OnSessionLoggedOut?.Invoke(sessionId);
    }

    internal void TrackDispose(Guid sessionId)
    {
        lock (_gate)
        {
            DisposeCallCount++;
            if (ActiveSessionsCount > 0)
            {
                ActiveSessionsCount--;
            }
        }
        OnSessionDisposed?.Invoke(sessionId);
    }

    public sealed class MockAuthSession : IAuthSession
    {
        private readonly MockAuthProvider _owner;
        private readonly TimeProvider _timeProvider;
        private readonly MockAuthScenario _scenario;
        private readonly TimeSpan _heartbeatInterval;
        private readonly TimeSpan _scenarioEventDelay;
        private readonly CoalescingSessionEventQueue _queue = new();
        private readonly CancellationTokenSource _cts = new();
        private readonly Task _loopTask;
        private int _loggedOut;
        private int _disposed;

        internal MockAuthSession(
            MockAuthProvider owner,
            TimeProvider timeProvider,
            MockAuthScenario scenario,
            TimeSpan heartbeatInterval,
            TimeSpan scenarioEventDelay)
        {
            _owner = owner;
            _timeProvider = timeProvider;
            _scenario = scenario;
            _heartbeatInterval = heartbeatInterval;
            _scenarioEventDelay = scenarioEventDelay;
            SessionId = Guid.NewGuid();

            // Pre-buffer initial Connected state BEFORE returning LoginResult.Success.
            _queue.Enqueue(new SessionChanged(SessionId, _timeProvider.GetUtcNow(), SessionState.Connected, null));

            _loopTask = Task.Run(RunLoopAsync);
        }

        public Guid SessionId { get; }

        public IAsyncEnumerable<SessionEvent> ReadEventsAsync(CancellationToken ct) =>
            _queue.ReadAllAsync(ct);

        public Task<bool?> VerifyAliveAsync(CancellationToken ct) =>
            Task.FromResult<bool?>(Volatile.Read(ref _loggedOut) == 0 && Volatile.Read(ref _disposed) == 0);

        public Task LogoutAsync(CancellationToken ct)
        {
            if (Interlocked.Exchange(ref _loggedOut, 1) == 0)
            {
                _owner.TrackLogout(SessionId);
                _cts.Cancel();
                _queue.Enqueue(new SessionChanged(SessionId, _timeProvider.GetUtcNow(), SessionState.Disconnected, null));
                _queue.Complete();
            }
            return Task.CompletedTask;
        }

        public async ValueTask DisposeAsync()
        {
            if (Interlocked.Exchange(ref _disposed, 1) == 0)
            {
                _cts.Cancel();
                _queue.Complete();
                try
                {
                    await _loopTask.ConfigureAwait(false);
                }
                catch
                {
                    // Swallow cancellation/shutdown exceptions on dispose.
                }
                _cts.Dispose();
                _owner.TrackDispose(SessionId);
            }
        }

        /// <summary>Allows unit tests to inject synthetic events directly into this mock session.</summary>
        public void EmitTestEvent(SessionEvent evt) => _queue.Enqueue(evt);

        /// <summary>Allows unit tests to simulate an abrupt event stream end.</summary>
        public void CompleteTestStream(Exception? ex = null) => _queue.Complete(ex);

        private async Task RunLoopAsync()
        {
            var token = _cts.Token;
            try
            {
                if (_scenario == MockAuthScenario.KickedAfterConnected)
                {
                    await Task.Delay(_scenarioEventDelay, _timeProvider, token).ConfigureAwait(false);
                    _queue.Enqueue(new SessionChanged(
                        SessionId,
                        _timeProvider.GetUtcNow(),
                        SessionState.Paused,
                        new AuthFailure(AuthFailureReason.KickedByOtherDevice, "MOCK_KICKED")));
                    _queue.Complete();
                    return;
                }

                if (_scenario == MockAuthScenario.HeartbeatTimeout)
                {
                    await Task.Delay(_scenarioEventDelay, _timeProvider, token).ConfigureAwait(false);
                    _queue.Enqueue(new HeartbeatMeasured(SessionId, _timeProvider.GetUtcNow(), null, 3));
                    _queue.Enqueue(new SessionChanged(
                        SessionId,
                        _timeProvider.GetUtcNow(),
                        SessionState.Reconnecting,
                        new AuthFailure(AuthFailureReason.HeartbeatTimeout, "MOCK_HB_TIMEOUT")));
                    _queue.Complete();
                    return;
                }

                if (_scenario == MockAuthScenario.UnexpectedStreamEnd)
                {
                    await Task.Delay(_scenarioEventDelay, _timeProvider, token).ConfigureAwait(false);
                    _queue.Complete();
                    return;
                }

                int seq = 0;
                while (!token.IsCancellationRequested)
                {
                    await Task.Delay(_heartbeatInterval, _timeProvider, token).ConfigureAwait(false);
                    seq++;
                    var rtt = TimeSpan.FromMilliseconds(8 + (seq % 5));
                    _queue.Enqueue(new HeartbeatMeasured(SessionId, _timeProvider.GetUtcNow(), rtt, 0));
                }
            }
            catch (OperationCanceledException)
            {
                // Normal shutdown path.
            }
            catch (Exception ex)
            {
                _queue.Complete(ex);
            }
        }
    }
}
