using System.Net.NetworkInformation;
using JLUConnect.Core.Interfaces;
using JLUConnect.Core.Models;
using Microsoft.Extensions.Logging;

namespace JLUConnect.Infrastructure.Network;

public sealed class NetworkMonitorService : INetworkMonitorService, IDisposable
{
    private static readonly TimeSpan VisibleSampleInterval = TimeSpan.FromSeconds(1);
    private static readonly TimeSpan BackgroundSampleInterval = TimeSpan.FromSeconds(5);
    private static readonly TimeSpan HistoryFlushInterval = TimeSpan.FromSeconds(45);
    private static readonly TimeSpan RetentionWindow = TimeSpan.FromSeconds(90);

    private readonly INetworkAdapterService _adapterService;
    private readonly IConnectivityProbeService _probeService;
    private readonly ISettingsStore _settingsStore;
    private readonly IHistoryRepository _historyRepository;
    private readonly ILogger<NetworkMonitorService> _logger;

    private readonly object _sampleGate = new();
    private readonly List<TrafficSample> _recentSamples = new();
    private readonly List<TrafficRollupRecord> _pendingRollups = new();
    private readonly CancellationTokenSource _cts = new();

    private Task? _sampleLoopTask;
    private Task _backgroundProbe = Task.CompletedTask;
    private Timer? _debounceTimer;
    private volatile bool _windowVisible;
    private volatile bool _disposed;

    private string? _trackedGuid;
    private long _probeGeneration;
    private long _lastRxBytes;
    private long _lastTxBytes;
    private DateTimeOffset _lastSampleTime;
    private long _bucketRxDelta;
    private long _bucketTxDelta;
    private long _sessionRxBytes;
    private long _sessionTxBytes;
    private int _bucketSampleCount;
    private DateTimeOffset _bucketStartUtc = DateTimeOffset.UtcNow;
    private DateTimeOffset _lastFlushUtc = DateTimeOffset.UtcNow;

    private WiredAdapterInfo? _currentAdapter;
    private bool _isSavedAdapterMissing;
    private TrafficSample? _latestSample;
    private ConnectivityProbeResult? _latestInternetProbe;

    public NetworkMonitorService(
        INetworkAdapterService adapterService,
        IConnectivityProbeService probeService,
        ISettingsStore settingsStore,
        IHistoryRepository historyRepository,
        ILogger<NetworkMonitorService> logger)
    {
        _adapterService = adapterService;
        _probeService = probeService;
        _settingsStore = settingsStore;
        _historyRepository = historyRepository;
        _logger = logger;
    }

    public event EventHandler<TrafficSample>? SampleCollected;
    public event EventHandler? TrafficSaved;
    public event EventHandler<ConnectivityProbeResult>? InternetProbeUpdated;
    public event EventHandler? NetworkChanged;

    public TrafficSample? LatestSample => Volatile.Read(ref _latestSample);
    public ConnectivityProbeResult? LatestInternetProbe => Volatile.Read(ref _latestInternetProbe);
    public WiredAdapterInfo? CurrentAdapter => Volatile.Read(ref _currentAdapter);
    public bool IsSavedAdapterMissing => _isSavedAdapterMissing;
    public long SessionRxBytes => Interlocked.Read(ref _sessionRxBytes);
    public long SessionTxBytes => Interlocked.Read(ref _sessionTxBytes);
    public long PendingTodayRxBytes
    {
        get { lock (_sampleGate) return _bucketRxDelta + _pendingRollups.Sum(x => x.RxBytesDelta); }
    }
    public long PendingTodayTxBytes
    {
        get { lock (_sampleGate) return _bucketTxDelta + _pendingRollups.Sum(x => x.TxBytesDelta); }
    }

    public void Start()
    {
        RefreshAdapterSelection();
        NetworkChange.NetworkAvailabilityChanged += OnSystemNetworkChanged;
        NetworkChange.NetworkAddressChanged += OnSystemNetworkChanged;
        _sampleLoopTask = Task.Run(SampleLoopAsync);
    }

    public async Task StopAsync()
    {
        NetworkChange.NetworkAvailabilityChanged -= OnSystemNetworkChanged;
        NetworkChange.NetworkAddressChanged -= OnSystemNetworkChanged;
        _debounceTimer?.Dispose();
        _debounceTimer = null;

        _cts.Cancel();
        if (_sampleLoopTask is not null)
        {
            try
            {
                await _sampleLoopTask.ConfigureAwait(false);
            }
            catch
            {
                // Ignore cancellation.
            }
        }

        await _backgroundProbe.ConfigureAwait(false);
        await FlushRollupsAsync(CancellationToken.None).ConfigureAwait(false);
    }

    public void SetWindowVisible(bool visible)
    {
        _windowVisible = visible;
    }

    public void RefreshAdapterSelection()
    {
        var adapter = _adapterService.ResolveSelectedAdapter(_settingsStore.Current.SelectedAdapterGuid, out var missing);
        TrafficSample reset;
        ConnectivityProbeResult unknown;
        lock (_sampleGate)
        {
            var previous = _currentAdapter;
            _isSavedAdapterMissing = missing;
            Volatile.Write(ref _currentAdapter, adapter);
            if (previous == adapter) return;
            if (previous?.Guid == adapter?.Guid && previous?.Ipv4Address == adapter?.Ipv4Address &&
                previous?.IsLinkUp == adapter?.IsLinkUp && previous?.IsEnabled == adapter?.IsEnabled) return;

            // Attribute the last partial bucket to the previous card before changing its ID.
            var now = DateTimeOffset.UtcNow;
            SealBucket(now);
            _trackedGuid = adapter?.Guid;
            _lastSampleTime = default;
            _lastRxBytes = _lastTxBytes = 0;
            _recentSamples.Clear();
            reset = new TrafficSample(now, 0, 0, 0, 0, adapter?.Guid ?? string.Empty);
            unknown = new ConnectivityProbeResult(ConnectivityState.Unknown, null, "公网",
                adapter?.Ipv4Address, "网卡或地址已变更，需要重新检查。");
            _probeGeneration++;
            Volatile.Write(ref _latestSample, reset);
            Volatile.Write(ref _latestInternetProbe, unknown);
        }
        SampleCollected?.Invoke(this, reset);
        InternetProbeUpdated?.Invoke(this, unknown);
    }

    public IReadOnlyList<TrafficSample> GetRecentSamples(TimeSpan window)
    {
        var cutoff = DateTimeOffset.UtcNow - window;
        lock (_sampleGate)
        {
            return _recentSamples.Where(s => s.Timestamp >= cutoff).ToList();
        }
    }

    public async Task ProbeNowAsync(CancellationToken ct = default)
    {
        long generation;
        string? address;
        lock (_sampleGate)
        {
            generation = ++_probeGeneration;
            address = _currentAdapter?.Ipv4Address;
        }
        var res = await _probeService.ProbeInternetAsync(address, ct).ConfigureAwait(false);
        lock (_sampleGate)
        {
            if (generation != _probeGeneration) return;
            Volatile.Write(ref _latestInternetProbe, res);
        }
        InternetProbeUpdated?.Invoke(this, res);
    }

    private void OnSystemNetworkChanged(object? sender, EventArgs e)
    {
        // Debounce bursts of Windows address/link notifications.
        if (_disposed) return;
        _debounceTimer ??= new Timer(_ =>
        {
            try
            {
                RefreshAdapterSelection();
                NetworkChanged?.Invoke(this, EventArgs.Empty);
            }
            catch (Exception ex)
            {
                _logger.LogDebug(ex, "Error in debounced network change callback");
            }
        }, null, Timeout.Infinite, Timeout.Infinite);
        _debounceTimer.Change(500, Timeout.Infinite);
    }

    internal void ScheduleProbe(CancellationToken token)
    {
        // Called on the single sample loop. Do not let slow HTTP requests stall counters.
        if (_backgroundProbe.IsCompleted && !token.IsCancellationRequested)
            _backgroundProbe = BackgroundProbeAsync(token);
    }

    private async Task BackgroundProbeAsync(CancellationToken token)
    {
        try { await ProbeNowAsync(token).ConfigureAwait(false); }
        catch (OperationCanceledException) when (token.IsCancellationRequested) { }
        catch (Exception ex) { _logger.LogDebug(ex, "Background connectivity probe failed"); }
    }

    private async Task SampleLoopAsync()
    {
        var token = _cts.Token;
        int tickCount = 0;

        while (!token.IsCancellationRequested)
        {
            try
            {
                SampleOnce();
                if (tickCount % 15 == 0 || LatestInternetProbe?.State == ConnectivityState.Unknown)
                {
                    ScheduleProbe(token);
                }
                tickCount++;

                if (DateTimeOffset.UtcNow - _lastFlushUtc >= HistoryFlushInterval)
                {
                    await FlushRollupsAsync(token).ConfigureAwait(false);
                }

                var delay = _windowVisible ? VisibleSampleInterval : BackgroundSampleInterval;
                await Task.Delay(delay, token).ConfigureAwait(false);
            }
            catch (OperationCanceledException)
            {
                break;
            }
            catch (Exception ex)
            {
                _logger.LogDebug(ex, "Error in network sample loop");
                try { await Task.Delay(TimeSpan.FromSeconds(2), token).ConfigureAwait(false); } catch { break; }
            }
        }
    }

    private void SampleOnce()
    {
        var adapter = CurrentAdapter;
        if (adapter is null) return;

        var native = WindowsNetworkAdapterService.FindNativeInterfaceByGuid(adapter.Guid);
        if (native is null) return;

        var stats = native.GetIPStatistics();
        RecordCounters(adapter, DateTimeOffset.UtcNow, stats.BytesReceived, stats.BytesSent);
    }

    internal void RecordCounters(WiredAdapterInfo adapter, DateTimeOffset now, long rx, long tx)
    {
        TrafficSample sample;
        lock (_sampleGate)
        {
            if (!ReferenceEquals(adapter, _currentAdapter)) return;
            double downBps = 0;
            double upBps = 0;
            var elapsed = (now - _lastSampleTime).TotalSeconds;
            if (_lastSampleTime != default && elapsed > 0.2)
            {
                var rxDelta = Math.Max(0, rx - _lastRxBytes);
                var txDelta = Math.Max(0, tx - _lastTxBytes);
                downBps = rxDelta / elapsed;
                upBps = txDelta / elapsed;
                Interlocked.Add(ref _sessionRxBytes, rxDelta);
                Interlocked.Add(ref _sessionTxBytes, txDelta);
                _bucketRxDelta += rxDelta;
                _bucketTxDelta += txDelta;
                _bucketSampleCount++;
            }
            _lastRxBytes = rx;
            _lastTxBytes = tx;
            _lastSampleTime = now;
            sample = new TrafficSample(now, downBps, upBps, rx, tx, adapter.Guid);
            Volatile.Write(ref _latestSample, sample);
            _recentSamples.Add(sample);
            var cutoff = now - RetentionWindow;
            _recentSamples.RemoveAll(s => s.Timestamp < cutoff);
        }
        SampleCollected?.Invoke(this, sample);
    }

    // Caller holds _sampleGate.
    private void SealBucket(DateTimeOffset now)
    {
        if (_bucketSampleCount > 0 && !string.IsNullOrEmpty(_trackedGuid))
            _pendingRollups.Add(new TrafficRollupRecord(
                _bucketStartUtc, _trackedGuid, _bucketRxDelta, _bucketTxDelta, _bucketSampleCount));
        _bucketRxDelta = _bucketTxDelta = 0;
        _bucketSampleCount = 0;
        _bucketStartUtc = now;
    }

    private async Task FlushRollupsAsync(CancellationToken ct)
    {
        List<TrafficRollupRecord>? batch = null;
        lock (_sampleGate)
        {
            SealBucket(DateTimeOffset.UtcNow);

            if (_pendingRollups.Count > 0)
            {
                batch = _pendingRollups.ToList();
                _pendingRollups.Clear();
            }
            _lastFlushUtc = DateTimeOffset.UtcNow;
        }

        if (batch is not null)
        {
            try
            {
                await _historyRepository.AddTrafficRollupsAsync(batch, ct).ConfigureAwait(false);
            }
            catch (Exception ex)
            {
                lock (_sampleGate)
                {
                    // Keep the most recent day of unsaved samples if storage remains unavailable.
                    _pendingRollups.InsertRange(0, batch);
                    if (_pendingRollups.Count > 1920)
                        _pendingRollups.RemoveRange(0, _pendingRollups.Count - 1920);
                }
                _logger.LogWarning(ex, "Could not save traffic rollups, retrying on next flush");
                return;
            }
            TrafficSaved?.Invoke(this, EventArgs.Empty);
        }
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        _debounceTimer?.Dispose();
        _cts.Cancel();
        _cts.Dispose();
    }
}
