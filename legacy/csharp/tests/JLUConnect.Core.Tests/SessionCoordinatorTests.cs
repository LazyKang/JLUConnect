using JLUConnect.Core.Auth;
using JLUConnect.Infrastructure.Network;
using JLUConnect.Core.Connection;
using JLUConnect.Core.Interfaces;
using JLUConnect.Core.Models;
using Microsoft.Extensions.Logging.Abstractions;
using Xunit;

namespace JLUConnect.Core.Tests;

public sealed class SessionCoordinatorTests
{
    private static readonly WiredAdapterInfo ReadyAdapter = new(
        Guid: "{11111111-1111-1111-1111-111111111111}",
        Name: "以太网",
        Description: "Intel Ethernet",
        MacAddress: "AA:BB:CC:DD:EE:FF",
        IsEnabled: true,
        IsLinkUp: true,
        IsVirtualLikely: false,
        LinkSpeedBps: 1_000_000_000,
        Ipv4Address: "10.10.10.10",
        Ipv6Address: null,
        DefaultGatewayIpv4: "10.10.10.1",
        DnsServersText: "10.10.10.2");

    private static (SessionCoordinator Coord, FakeSettingsStore Settings, FakeAdapterService Adapters, FakeHistoryRepo History)
        CreateHarness(IAuthenticationProvider provider, AppSettings? initial = null, Func<double>? jitter = null,
            FakeCredentialStore? credentials = null, TimeProvider? timeProvider = null)
    {
        var settings = new FakeSettingsStore(initial ?? new AppSettings { SelectedAdapterGuid = ReadyAdapter.Guid });
        var creds = credentials ?? new FakeCredentialStore();
        var adapters = new FakeAdapterService(ReadyAdapter);
        var history = new FakeHistoryRepo();
        var coord = new SessionCoordinator(
            provider, settings, creds, adapters, history,
            NullLogger<SessionCoordinator>.Instance,
            timeProvider ?? TimeProvider.System,
            jitter ?? (() => 0.0));
        return (coord, settings, adapters, history);
    }

    private static async Task WaitUntilAsync(Func<bool> predicate, int timeoutMs = 4000)
    {
        var deadline = DateTime.UtcNow.AddMilliseconds(timeoutMs);
        while (DateTime.UtcNow < deadline)
        {
            if (predicate()) return;
            await Task.Delay(15);
        }
        Assert.True(predicate(), $"Condition was not met within {timeoutMs}ms.");
    }

    [Fact]
    public async Task NormalLogin_DeliversInitialConnectedEvent_AndDisconnectLogsOutCleanly()
    {
        var provider = new MockAuthProvider(loginDelay: TimeSpan.FromMilliseconds(20), heartbeatInterval: TimeSpan.FromSeconds(30));
        var (coord, _, _, _) = CreateHarness(provider);
        await using var _ = coord;

        await coord.InitializeAsync();
        await coord.ConnectAsync(isManual: true);
        await WaitUntilAsync(() => coord.Snapshot.State == SessionState.Connected);

        Assert.Equal(1, provider.LoginCallCount);
        Assert.Equal(1, provider.ActiveSessionsCount);
        Assert.NotNull(coord.Snapshot.SessionId);

        await coord.DisconnectAsync(isManual: true);
        Assert.Equal(SessionState.Disconnected, coord.Snapshot.State);
        Assert.False(coord.Snapshot.UserIntentionWantsConnected);
        Assert.Equal(1, provider.LogoutCallCount);
        Assert.Equal(0, provider.ActiveSessionsCount);
    }

    [Fact]
    public async Task ConcurrentDoubleConnect_OnlyCallsLoginOnce()
    {
        var provider = new MockAuthProvider(loginDelay: TimeSpan.FromMilliseconds(150), heartbeatInterval: TimeSpan.FromSeconds(30));
        var (coord, _, _, _) = CreateHarness(provider);
        await using var _ = coord;

        await coord.InitializeAsync();
        var t1 = coord.ConnectAsync(isManual: true);
        var t2 = coord.ConnectAsync(isManual: true);
        await Task.WhenAll(t1, t2);
        await WaitUntilAsync(() => coord.Snapshot.State == SessionState.Connected);

        Assert.Equal(1, provider.LoginCallCount);
    }

    [Fact]
    public async Task KickedByOtherDevice_PausesOnce_PersistsAcrossRestartAndWake_ResumesOnlyManually()
    {
        var provider = new MockAuthProvider(
            scenario: MockAuthScenario.KickedAfterConnected,
            loginDelay: TimeSpan.FromMilliseconds(10),
            scenarioEventDelay: TimeSpan.FromMilliseconds(40));

        var (coord, settings, _, _) = CreateHarness(provider);
        var notifications = new List<CoordinatorNotification>();
        coord.NotificationRaised += (_, n) => notifications.Add(n);

        await coord.InitializeAsync();
        await coord.ConnectAsync(isManual: true);
        await WaitUntilAsync(() => coord.Snapshot.State == SessionState.Paused);

        Assert.Equal(AuthFailureReason.KickedByOtherDevice, settings.Current.PauseReason);
        Assert.Single(notifications);

        // Simulate restart: startup & wake must NOT clear pause flag.
        await coord.DisposeAsync();
        provider.Scenario = MockAuthScenario.Normal;
        settings.Current = settings.Current with { AutoConnectOnStartup = true, ReconnectAfterWake = true };
        var (coord2, settings2, _, _) = CreateHarness(provider, settings.Current);
        await using var _2 = coord2;

        await coord2.InitializeAsync();
        await coord2.EvaluateAutoConnectAsync(AutoConnectTrigger.Startup);
        await coord2.HandleResumeAsync();
        await Task.Delay(80);

        Assert.Equal(SessionState.Paused, coord2.Snapshot.State);
        Assert.Equal(1, provider.LoginCallCount);

        // Explicit manual Connect clears pause flag and succeeds.
        await coord2.ConnectAsync(isManual: true);
        await WaitUntilAsync(() => coord2.Snapshot.State == SessionState.Connected);
        Assert.Null(settings2.Current.PauseReason);
        Assert.Equal(2, provider.LoginCallCount);
    }

    [Theory]
    [InlineData(MockAuthScenario.WrongPassword, AuthFailureReason.WrongPassword)]
    [InlineData(MockAuthScenario.Arrears, AuthFailureReason.Arrears)]
    [InlineData(MockAuthScenario.MacMismatch, AuthFailureReason.MacMismatch)]
    [InlineData(MockAuthScenario.PortOccupied, AuthFailureReason.PortOccupied)]
    public async Task NonRetriableFailures_PauseWithoutRetrying(MockAuthScenario scenario, AuthFailureReason expectedReason)
    {
        var provider = new MockAuthProvider(scenario: scenario, loginDelay: TimeSpan.FromMilliseconds(10));
        var (coord, settings, _, _) = CreateHarness(provider);
        await using var _ = coord;

        await coord.InitializeAsync();
        await coord.ConnectAsync(isManual: true);
        await WaitUntilAsync(() => coord.Snapshot.State == SessionState.Paused);

        await Task.Delay(120);
        Assert.Equal(1, provider.LoginCallCount);
        Assert.Equal(expectedReason, coord.Snapshot.LastFailure?.Reason);
        Assert.Equal(expectedReason, settings.Current.PauseReason);
    }

    [Fact]
    public async Task DisconnectDuringInFlightLogin_CancelsImmediatelyAndDoesNotStayConnected()
    {
        var provider = new MockAuthProvider(loginDelay: TimeSpan.FromSeconds(10));
        var (coord, _, _, _) = CreateHarness(provider);
        await using var _ = coord;

        await coord.InitializeAsync();
        await coord.ConnectAsync(isManual: true);
        await WaitUntilAsync(() => coord.Snapshot.State == SessionState.Connecting);

        var sw = System.Diagnostics.Stopwatch.StartNew();
        await coord.DisconnectAsync(isManual: true);
        sw.Stop();

        Assert.True(sw.ElapsedMilliseconds < 1500, $"Disconnect waited too long: {sw.ElapsedMilliseconds}ms");
        Assert.Equal(SessionState.Disconnected, coord.Snapshot.State);
        Assert.Equal(0, provider.ActiveSessionsCount);
    }

    [Fact]
    public async Task LateLoginSuccess_AfterRevokedGeneration_RunsBoundedLogoutAndDispose()
    {
        var lateProvider = new UncancellableLateSuccessProvider();
        var (coord, _, _, _) = CreateHarness(lateProvider);
        await using var _ = coord;

        await coord.InitializeAsync();
        await coord.ConnectAsync(isManual: true);
        await WaitUntilAsync(() => lateProvider.LoginEntered.Task.IsCompleted);

        // User disconnects while provider ignores CancellationToken and later returns Success.
        await coord.DisconnectAsync(isManual: true);
        lateProvider.ReleaseSuccess();

        await WaitUntilAsync(() => lateProvider.LateSessionDisposed.Task.IsCompleted);
        Assert.True(lateProvider.LateSessionLogoutCalled);
        Assert.Equal(SessionState.Disconnected, coord.Snapshot.State);
        Assert.Null(coord.Snapshot.SessionId);
    }

    [Fact]
    public async Task UnexpectedEventStreamEnd_LeavesConnectedAndEntersReconnecting()
    {
        var provider = new MockAuthProvider(
            scenario: MockAuthScenario.UnexpectedStreamEnd,
            loginDelay: TimeSpan.FromMilliseconds(10),
            scenarioEventDelay: TimeSpan.FromMilliseconds(40));

        var (coord, _, _, _) = CreateHarness(provider);
        await using var _ = coord;

        await coord.InitializeAsync();
        await coord.ConnectAsync(isManual: true);
        await WaitUntilAsync(() => coord.Snapshot.State == SessionState.Reconnecting);

        Assert.Equal(1, coord.Snapshot.RetryAttempt);
        Assert.NotNull(coord.Snapshot.NextRetryAt);

        // Manual disconnect during backoff cancels retry cleanly.
        await coord.DisconnectAsync(isManual: true);
        Assert.Equal(SessionState.Disconnected, coord.Snapshot.State);
        Assert.Equal(0, coord.Snapshot.RetryAttempt);
    }

    [Fact]
    public async Task SuspendAndResume_PreservesIntention_AndRespectsBudget()
    {
        var provider = new MockAuthProvider(loginDelay: TimeSpan.FromMilliseconds(10), heartbeatInterval: TimeSpan.FromSeconds(30));
        var (coord, _, _, _) = CreateHarness(provider);
        await using var _ = coord;

        await coord.InitializeAsync();
        await coord.ConnectAsync(isManual: true);
        await WaitUntilAsync(() => coord.Snapshot.State == SessionState.Connected);

        await coord.HandleSuspendOrShutdownAsync(TimeSpan.FromMilliseconds(800));
        Assert.Equal(SessionState.Suspended, coord.Snapshot.State);
        Assert.True(coord.Snapshot.UserIntentionWantsConnected);
        Assert.Equal(1, provider.LogoutCallCount);

        // Calling suspend again is idempotent.
        await coord.HandleSuspendOrShutdownAsync(TimeSpan.FromMilliseconds(800));
        Assert.Equal(1, provider.LogoutCallCount);

        await coord.HandleResumeAsync();
        await WaitUntilAsync(() => coord.Snapshot.State == SessionState.Connected);
        Assert.Equal(2, provider.LoginCallCount);
    }

    [Fact]
    public async Task CoalescingEventQueue_CoalescesHeartbeats_NeverDropsSessionChanged()
    {
        var queue = new CoalescingSessionEventQueue();
        var sid = Guid.NewGuid();
        var now = DateTimeOffset.UtcNow;

        for (int i = 1; i <= 50; i++)
        {
            queue.Enqueue(new HeartbeatMeasured(sid, now.AddMilliseconds(i), TimeSpan.FromMilliseconds(i), 0));
        }
        queue.Enqueue(new SessionChanged(sid, now.AddMilliseconds(60), SessionState.Paused, new AuthFailure(AuthFailureReason.KickedByOtherDevice)));
        queue.Enqueue(new SessionChanged(sid, now.AddMilliseconds(70), SessionState.Disconnected, null));
        queue.Complete();

        var received = new List<SessionEvent>();
        await foreach (var e in queue.ReadAllAsync(CancellationToken.None))
        {
            received.Add(e);
        }

        var stateEvents = received.OfType<SessionChanged>().ToList();
        var heartbeats = received.OfType<HeartbeatMeasured>().ToList();

        Assert.Equal(2, stateEvents.Count);
        Assert.Equal(SessionState.Paused, stateEvents[0].State);
        Assert.Equal(SessionState.Disconnected, stateEvents[1].State);
        Assert.Single(heartbeats);
        Assert.Equal(TimeSpan.FromMilliseconds(50), heartbeats[0].RoundTrip);
    }

    [Fact]
    public async Task RetryBackoff_FirstFailureSchedulesThreeSeconds()
    {
        var fakeProvider = new AlwaysFailTimeoutProvider();
        var (coord, _, _, _) = CreateHarness(fakeProvider);
        await using var _ = coord;

        await coord.InitializeAsync();
        var before = DateTimeOffset.UtcNow;
        await coord.ConnectAsync(isManual: true);
        await WaitUntilAsync(() => coord.Snapshot.State == SessionState.Reconnecting);

        Assert.Equal(1, coord.Snapshot.RetryAttempt);
        var wait = coord.Snapshot.NextRetryAt!.Value - before;
        Assert.InRange(wait.TotalSeconds, 2.5, 4.0);
    }

    private sealed class AlwaysFailTimeoutProvider : IAuthenticationProvider
    {
        public AuthProviderDescriptor Descriptor => new("Timeout", true, null, false, false);
        public Task<LoginResult> LoginAsync(LoginRequest request, CancellationToken ct) =>
            Task.FromResult<LoginResult>(new LoginResult.Failure(new AuthFailure(AuthFailureReason.NetworkTimeout, "T")));
    }

    private sealed class UncancellableLateSuccessProvider : IAuthenticationProvider
    {
        private readonly TaskCompletionSource _gate = new(TaskCreationOptions.RunContinuationsAsynchronously);
        public TaskCompletionSource LoginEntered { get; } = new(TaskCreationOptions.RunContinuationsAsynchronously);
        public TaskCompletionSource LateSessionDisposed { get; } = new(TaskCreationOptions.RunContinuationsAsynchronously);
        public bool LateSessionLogoutCalled { get; private set; }

        public AuthProviderDescriptor Descriptor => new("Late", true, null, false, false);
        public void ReleaseSuccess() => _gate.TrySetResult();

        public async Task<LoginResult> LoginAsync(LoginRequest request, CancellationToken ct)
        {
            LoginEntered.TrySetResult();
            // Intentionally ignore ct to simulate a late provider response.
            await _gate.Task;
            return new LoginResult.Success(new StubSession(
                onLogout: () => LateSessionLogoutCalled = true,
                onDispose: () => LateSessionDisposed.TrySetResult()));
        }
    }

    private sealed class StubSession(Action onLogout, Action onDispose) : IAuthSession
    {
        private readonly CoalescingSessionEventQueue _q = new();
        public Guid SessionId { get; } = Guid.NewGuid();
        public IAsyncEnumerable<SessionEvent> ReadEventsAsync(CancellationToken ct) => _q.ReadAllAsync(ct);
        public Task LogoutAsync(CancellationToken ct)
        {
            onLogout();
            _q.Complete();
            return Task.CompletedTask;
        }
        public ValueTask DisposeAsync()
        {
            onDispose();
            _q.Complete();
            return ValueTask.CompletedTask;
        }
    }

    private sealed class FakeSettingsStore(AppSettings initial) : ISettingsStore
    {
        public AppSettings Current { get; set; } = initial;
        public bool WasRecoveredFromBackup => false;
        public string? LastLoadWarning => null;
        public Task<AppSettings> LoadAsync(CancellationToken ct = default) => Task.FromResult(Current);
        public Task SaveAsync(AppSettings settings, CancellationToken ct = default) { Current = settings; return Task.CompletedTask; }
        public Task UpdateAsync(Func<AppSettings, AppSettings> updater, CancellationToken ct = default) { Current = updater(Current); return Task.CompletedTask; }
    }

    private sealed class FakeCredentialStore : ICredentialStore
    {
        public bool HasCredential(string credentialKey) => true;
        public bool HasPersistentCredential(string credentialKey) => true;
        public SavedCredentialInfo? Read(string credentialKey) => new("u", "p");
        public void Save(string credentialKey, string username, string password) { }
        public void SaveSessionOnly(string credentialKey, string username, string password) { }
        public bool Temporary { get; set; }
        public void ClearSessionOnly(string credentialKey) => Temporary = false;
        public void Delete(string credentialKey) { }
    }

    private sealed class FakeAdapterService(WiredAdapterInfo? adapter) : INetworkAdapterService
    {
        public WiredAdapterInfo? Adapter { get; set; } = adapter;
        public IReadOnlyList<WiredAdapterInfo> GetWiredCandidates(bool includeVirtual = false) => Adapter is null ? [] : [Adapter];
        public WiredAdapterInfo? ResolveSelectedAdapter(string? savedGuid, out bool isSavedGuidMissing)
        {
            isSavedGuidMissing = false;
            return Adapter;
        }
    }

    private sealed class FakeHistoryRepo : IHistoryRepository
    {
        public Task InitializeAsync(CancellationToken ct = default) => Task.CompletedTask;
        public Task AddConnectionEventAsync(ConnectionEventRecord record, CancellationToken ct = default) => Task.CompletedTask;
        public List<TrafficRollupRecord> Rollups { get; } = [];
        public Task AddTrafficRollupsAsync(IReadOnlyList<TrafficRollupRecord> rollups, CancellationToken ct = default)
        {
            Rollups.AddRange(rollups);
            return Task.CompletedTask;
        }
        public Task FlushAsync(CancellationToken ct = default) => Task.CompletedTask;
        public Task<IReadOnlyList<ConnectionEventRecord>> GetRecentEventsAsync(int limit = 100, CancellationToken ct = default) =>
            Task.FromResult<IReadOnlyList<ConnectionEventRecord>>([]);
        public Task<IReadOnlyList<DailyTrafficSummary>> GetDailyTrafficAsync(int days = 7, CancellationToken ct = default) =>
            Task.FromResult<IReadOnlyList<DailyTrafficSummary>>([]);
        public Task<TrafficTotals> GetTotalTrafficSinceAsync(DateTimeOffset sinceUtc, CancellationToken ct = default) =>
            Task.FromResult(new TrafficTotals(0, 0));
        public Task ClearAllAsync(CancellationToken ct = default) => Task.CompletedTask;
        public Task PruneOlderThanAsync(int days, CancellationToken ct = default) => Task.CompletedTask;
        public Task BackupToAsync(string destinationPath, CancellationToken ct = default) => Task.CompletedTask;
        public ValueTask DisposeAsync() => ValueTask.CompletedTask;
    }

    [Fact]
    public async Task Review_PausedStateSurvivesActualSuspendResume()
    {
        var provider = new MockAuthProvider();
        var (c, _, _, _) = CreateHarness(provider, new AppSettings { PauseReason = AuthFailureReason.KickedByOtherDevice });
        await using var guard = c;
        await c.InitializeAsync();
        await c.HandleSuspendOrShutdownAsync(TimeSpan.FromMilliseconds(800));
        await c.HandleResumeAsync();
        Assert.False(c.Snapshot.IsSuspended);
        Assert.Equal(0, provider.LoginCallCount);
        Assert.Equal(SessionState.Paused, c.Snapshot.State);
    }

    [Fact]
    public async Task Review_DisableAutoReconnectDuringBackoff()
    {
        var p = new MockAuthProvider(scenario:MockAuthScenario.NetworkTimeout, loginDelay:TimeSpan.FromMilliseconds(10));
        var (c, s, _, _) = CreateHarness(p);
        await using var guard = c;
        await c.InitializeAsync();
        await c.ConnectAsync(true);
        await WaitUntilAsync(() => c.Snapshot.NextRetryAt != null);
        s.Current = s.Current with { AutoReconnect = false };
        await Task.Delay(3700);
        Assert.Equal(1, p.LoginCallCount);
    }

    [Fact]
    public async Task Review_CancelInFlightAllowsAnotherManualConnect()
    {
        var p = new MockAuthProvider(scenario:MockAuthScenario.SlowLogin);
        var (c, _, _, _) = CreateHarness(p);
        await using var guard = c;
        await c.InitializeAsync();
        using var cts = new CancellationTokenSource();
        await c.ConnectAsync(true, cts.Token);
        await WaitUntilAsync(() => p.LoginCallCount == 1);
        cts.Cancel();
        await WaitUntilAsync(() => c.Snapshot.State == SessionState.Disconnected);
        p.Scenario = MockAuthScenario.Normal;
        await c.ConnectAsync(true);
        await WaitUntilAsync(() => c.Snapshot.State == SessionState.Connected);
        Assert.Equal(SessionState.Connected, c.Snapshot.State);
    }

    [Fact]
    public async Task Review_ManualDisconnectPersistsOverStartup()
    {
        var p = new MockAuthProvider(loginDelay: TimeSpan.FromMilliseconds(20));
        var (c, s, _, _) = CreateHarness(p, new AppSettings { AutoConnectOnStartup = true });
        await c.InitializeAsync();
        await WaitUntilAsync(() => c.Snapshot.State == SessionState.Connected);
        await c.DisconnectAsync(true);
        await c.DisposeAsync();
        var (c2, _, _, _) = CreateHarness(p,s.Current);
        await using var guard = c2;
        await c2.InitializeAsync();
        await Task.Delay(300);
        Assert.Equal(1,p.LoginCallCount);
    }

    [Fact]
    public async Task Review_RepeatedManualConnectDuringActiveRetry()
    {
        var p = new MockAuthProvider(scenario:MockAuthScenario.NetworkTimeout, loginDelay:TimeSpan.FromMilliseconds(10));
        var (c, _, _, _) = CreateHarness(p);
        await using var guard = c;
        await c.InitializeAsync();
        await c.ConnectAsync(true);
        await WaitUntilAsync(() => c.Snapshot.NextRetryAt != null);
        p.Scenario = MockAuthScenario.SlowLogin;
        await WaitUntilAsync(() => p.LoginCallCount == 2,5000);
        await c.ConnectAsync(true);
        await Task.Delay(250);
        Assert.Equal(2,p.LoginCallCount);
    }

    [Fact]
    public async Task ManualDisconnect_ClearsTemporaryEvenWhenPersistentCredentialExists()
    {
        var store = new FakeCredentialStore { Temporary = true };
        var (c, settings, _, _) = CreateHarness(new MockAuthProvider(), credentials: store);
        await using var guard = c;
        await c.InitializeAsync();
        await c.DisconnectAsync();
        Assert.False(store.Temporary);
        Assert.True(settings.Current.ManuallyDisconnected);
        await c.ConnectAsync(true);
        Assert.False(settings.Current.ManuallyDisconnected);
    }

    [Fact]
    public async Task DisableAutoReconnect_ImmediatelyClearsWaitingTimer()
    {
        var (c, settings, _, _) = CreateHarness(new AlwaysFailTimeoutProvider());
        await using var guard = c;
        await c.InitializeAsync();
        await c.ConnectAsync(true);
        await WaitUntilAsync(() => c.Snapshot.NextRetryAt.HasValue);
        await c.SetAutoReconnectAsync(false);
        Assert.Null(c.Snapshot.NextRetryAt);
        Assert.False(settings.Current.AutoReconnect);
        Assert.Equal(SessionState.Disconnected, c.Snapshot.State);
    }

    [Fact]
    public async Task RetryBackoff_PausesAfterAllSixRetries()
    {
        var clock = new RetryClock();
        var (c, _, _, _) = CreateHarness(new AlwaysFailTimeoutProvider(), timeProvider: clock);
        await using var guard = c;
        await c.InitializeAsync();
        await c.ConnectAsync(true);
        foreach (var seconds in new[] { 3, 5, 10, 20, 40, 60 })
        {
            var timer = await clock.Timers.Reader.ReadAsync().AsTask().WaitAsync(TimeSpan.FromSeconds(3));
            Assert.Equal(TimeSpan.FromSeconds(seconds), timer.Delay);
            timer.Fire();
        }
        await WaitUntilAsync(() => c.Snapshot.IsPaused);
        Assert.Null(c.Snapshot.NextRetryAt);
        Assert.Equal(6, c.Snapshot.RetryAttempt);
    }

    private sealed class RetryClock : TimeProvider
    {
        internal readonly global::System.Threading.Channels.Channel<StepTimer> Timers =
            global::System.Threading.Channels.Channel.CreateUnbounded<StepTimer>();
        public override ITimer CreateTimer(TimerCallback callback, object? state, TimeSpan dueTime, TimeSpan period)
        {
            var timer = new StepTimer(callback, state, dueTime);
            Timers.Writer.TryWrite(timer);
            return timer;
        }

        internal sealed class StepTimer(TimerCallback callback, object? state, TimeSpan delay) : ITimer
        {
            public TimeSpan Delay { get; } = delay;
            private int _complete;
            public void Fire()
            {
                if (Interlocked.Exchange(ref _complete, 1) == 0) callback(state);
            }
            public bool Change(TimeSpan dueTime, TimeSpan period) => throw new NotSupportedException();
            public void Dispose() => Interlocked.Exchange(ref _complete, 1);
            public ValueTask DisposeAsync() { Dispose(); return ValueTask.CompletedTask; }
        }
    }

    [Fact]
    public async Task ModeChange_ClearsTemporaryAndStopsAutomaticWake()
    {
        var p = new MockAuthProvider();
        var creds = new FakeCredentialStore { Temporary = true };
        var (c, settings, _, _) = CreateHarness(p, credentials: creds);
        await using var guard = c;
        await c.InitializeAsync();
        await c.ConnectAsync(true);
        await WaitUntilAsync(() => c.Snapshot.State == SessionState.Connected);
        await c.ChangeAuthModeAsync(AuthProviderMode.Mock);
        Assert.Equal(AuthProviderMode.Mock, settings.Current.AuthMode);
        Assert.False(creds.Temporary);
        Assert.False(c.Snapshot.UserIntentionWantsConnected);
        Assert.Equal(SessionState.Disconnected, c.Snapshot.State);
        Assert.Equal(0, p.ActiveSessionsCount);
    }

    private sealed class DeferredProbe : IConnectivityProbeService
    {
        public TaskCompletionSource<ConnectivityProbeResult> Result { get; } =
            new(TaskCreationOptions.RunContinuationsAsynchronously);
        public int Started { get; private set; }
        public Task<ConnectivityProbeResult> ProbeInternetAsync(string? ip, CancellationToken ct = default)
        {
            Started++;
            return Result.Task.WaitAsync(ct);
        }
        public Task<ConnectivityProbeResult> ProbeCampusAsync(string? ip, CancellationToken ct = default) =>
            throw new NotSupportedException();
    }

    [Fact]
    public async Task SlowProbe_DoesNotBlockSamplesOrDuplicateRequests()
    {
        var probe = new DeferredProbe();
        var history = new FakeHistoryRepo();
        using var monitor = new NetworkMonitorService(new FakeAdapterService(ReadyAdapter), probe,
            new FakeSettingsStore(new AppSettings()), history, NullLogger<NetworkMonitorService>.Instance);
        monitor.RefreshAdapterSelection();
        using var cancel = new CancellationTokenSource(TimeSpan.FromSeconds(5));
        monitor.ScheduleProbe(cancel.Token);
        monitor.ScheduleProbe(cancel.Token);
        var now = DateTimeOffset.UtcNow;
        monitor.RecordCounters(ReadyAdapter, now, 100, 20);
        monitor.RecordCounters(ReadyAdapter, now.AddSeconds(1), 310, 120);
        Assert.Equal(210, monitor.LatestSample!.DownloadBytesPerSec);
        Assert.Equal(1, probe.Started);
        Assert.False(probe.Result.Task.IsCompleted);
        var saved = 0;
        monitor.TrafficSaved += (_, _) => saved++;
        cancel.Cancel();
        await monitor.StopAsync().WaitAsync(TimeSpan.FromSeconds(1));
        Assert.Equal(1, saved);
        Assert.Equal(210, Assert.Single(history.Rollups).RxBytesDelta);
    }

    [Fact]
    public async Task ChangingAdapter_SplitsStatisticsAndDropsLateProbeAndOldCounters()
    {
        var adapters = new FakeAdapterService(ReadyAdapter);
        var probe = new DeferredProbe();
        var history = new FakeHistoryRepo();
        using var monitor = new NetworkMonitorService(adapters, probe, new FakeSettingsStore(new AppSettings()),
            history, NullLogger<NetworkMonitorService>.Instance);
        monitor.RefreshAdapterSelection();
        var now = DateTimeOffset.UtcNow;
        monitor.RecordCounters(ReadyAdapter, now, 1000, 100);
        monitor.RecordCounters(ReadyAdapter, now.AddSeconds(1), 1150, 150);
        var pending = monitor.ProbeNowAsync();
        var second = ReadyAdapter with { Guid = "other", Ipv4Address = "192.0.2.33" };
        adapters.Adapter = second;
        monitor.RefreshAdapterSelection();
        monitor.RecordCounters(ReadyAdapter, now.AddSeconds(2), 9000, 5000);
        probe.Result.SetResult(new ConnectivityProbeResult(ConnectivityState.Online, null, "Old", ReadyAdapter.Ipv4Address, ""));
        await pending;
        Assert.Equal(ConnectivityState.Unknown, monitor.LatestInternetProbe!.State);
        Assert.Equal(0, monitor.LatestSample!.DownloadBytesPerSec);
        monitor.RecordCounters(second, now.AddSeconds(3), 10, 20);
        monitor.RecordCounters(second, now.AddSeconds(4), 110, 70);
        Assert.Equal(250, monitor.PendingTodayRxBytes);
        await monitor.StopAsync();
        Assert.Collection(history.Rollups,
            r => { Assert.Equal(ReadyAdapter.Guid, r.AdapterGuid); Assert.Equal(150, r.RxBytesDelta); },
            r => { Assert.Equal(second.Guid, r.AdapterGuid); Assert.Equal(100, r.RxBytesDelta); });
    }
}
