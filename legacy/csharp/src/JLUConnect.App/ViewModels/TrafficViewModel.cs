using System.Collections.ObjectModel;
using System.Windows;
using System.Windows.Threading;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using JLUConnect.App.Controls;
using JLUConnect.Core.Interfaces;
using JLUConnect.Core.Auth;
using JLUConnect.Core.Models;
using Wpf.Ui;
using Wpf.Ui.Controls;

namespace JLUConnect.App.ViewModels;

public sealed record QualityBar(double Height, string Color, string Hint);

public sealed record ConnectionEventRow(
    string TimeText,
    string TypeLabel,
    string StateLabel,
    string BadgeFgHex,
    string BadgeBgHex,
    string DetailText);

public sealed partial class TrafficViewModel : ObservableObject, IDisposable
{
    private readonly IHistoryRepository _historyRepo;
    private readonly INetworkMonitorService _monitor;
    private readonly ISessionCoordinator _coordinator;
    private readonly ISnackbarService _snackbar;
    private readonly Dispatcher _dispatcher;

    private int _loadGeneration;
    private SessionSnapshot _lastSnapshot;
    private long _dbTodayRx;
    private long _dbTodayTx;
    private DateTimeOffset _lastLiveUiUpdate = DateTimeOffset.MinValue;
    private bool _disposed;

    public TrafficViewModel(
        IHistoryRepository historyRepo,
        INetworkMonitorService monitor,
        ISessionCoordinator coordinator,
        ISnackbarService snackbar)
    {
        _historyRepo = historyRepo;
        _monitor = monitor;
        _coordinator = coordinator;
        _snackbar = snackbar;
        _dispatcher = System.Windows.Application.Current.Dispatcher;

        _lastSnapshot = coordinator.Snapshot;
        _monitor.SampleCollected += OnSampleCollected;
        _monitor.TrafficSaved += OnTrafficSaved;
        _coordinator.SnapshotChanged += OnSnapshotChanged;

        _ = LoadAsync();
    }

    public ObservableCollection<ConnectionEventRow> Events { get; } = [];
    [ObservableProperty] private IReadOnlyList<QualityBar> _qualityBars = [];
    [ObservableProperty] private string _qualityMode = "实网认证";
    [ObservableProperty] private string _qualityCount = "等待心跳样本";
    [ObservableProperty] private string _averageDelay = "—";
    [ObservableProperty] private string _averageJitter = "—";
    [ObservableProperty] private string _missRate = "—";
    [ObservableProperty] private string _lastRecovery = "";

    [ObservableProperty] private IReadOnlyList<DailyTrafficSummary> _dailySummaries = [];
    [ObservableProperty] private string _sessionTotalText = "0 B";
    [ObservableProperty] private string _sessionBreakdownText = "↓ 0 B  ·  ↑ 0 B";
    [ObservableProperty] private string _todayTotalText = "0 B";
    [ObservableProperty] private string _todayBreakdownText = "↓ 0 B  ·  ↑ 0 B";
    [ObservableProperty] private string _weekTotalText = "0 B";
    [ObservableProperty] private string _weekBreakdownText = "↓ 0 B  ·  ↑ 0 B";
    [ObservableProperty] private bool _hasEvents;
    [ObservableProperty] private string _lastUpdatedText = "数据源自本地网卡计数器（与校方计费系统可能存在差异）";

    [RelayCommand]
    public async Task RefreshAsync()
    {
        await LoadAsync();
        _snackbar.Show("已刷新", "流量统计与连接事件已更新。", ControlAppearance.Secondary,
            new SymbolIcon(SymbolRegular.ArrowSync24), TimeSpan.FromSeconds(1.8));
    }

    [RelayCommand]
    private async Task ClearHistoryAsync()
    {
        var result = System.Windows.MessageBox.Show(
            "确定要清空全部本地流量、连接质量和事件记录吗？此操作无法撤销。",
            "清空历史记录",
            System.Windows.MessageBoxButton.YesNo,
            MessageBoxImage.Question);

        if (result != System.Windows.MessageBoxResult.Yes) return;

        await _historyRepo.ClearAllAsync();
        await LoadAsync();
        _snackbar.Show("已清空", "本地流量、连接质量和事件记录已清除。", ControlAppearance.Success,
            new SymbolIcon(SymbolRegular.Delete24), TimeSpan.FromSeconds(2.5));
    }

    private async Task LoadAsync()
    {
        try
        {
            int generation = Interlocked.Increment(ref _loadGeneration);
            var todayStartUtc = new DateTimeOffset(DateTime.Today).ToUniversalTime();

            var daily = await _historyRepo.GetDailyTrafficAsync(7);
            var todayTotals = await _historyRepo.GetTotalTrafficSinceAsync(todayStartUtc);
            var events = await _historyRepo.GetRecentEventsAsync(50);
            var mock = _coordinator.Snapshot.IsSimulatedProvider;
            var quality = _historyRepo is IConnectionQuality source
                ? await source.GetQualityAsync(mock, DateTimeOffset.UtcNow) : Array.Empty<QualitySlot>();

            var pendingRx = _monitor.PendingTodayRxBytes;
            var pendingTx = _monitor.PendingTodayTxBytes;

            // Add live unflushed delta to today's bar so the chart feels alive.
            var enrichedDaily = daily.Select((d, idx) =>
                idx == daily.Count - 1
                    ? new DailyTrafficSummary(d.Date, d.RxBytes + pendingRx, d.TxBytes + pendingTx)
                    : d).ToList();

            var weekRx = enrichedDaily.Sum(d => d.RxBytes);
            var weekTx = enrichedDaily.Sum(d => d.TxBytes);

            await _dispatcher.InvokeAsync(() =>
            {
                if (_disposed || generation != Volatile.Read(ref _loadGeneration)) return;
                _dbTodayRx = todayTotals.RxBytes;
                _dbTodayTx = todayTotals.TxBytes;
                DailySummaries = enrichedDaily;
                WeekTotalText = WeeklyTrafficChart.FormatBytesCompact(weekRx + weekTx);
                WeekBreakdownText = $"↓ {WeeklyTrafficChart.FormatBytesCompact(weekRx)}  ·  ↑ {WeeklyTrafficChart.FormatBytesCompact(weekTx)}";
                UpdateLiveCounters();

                ShowQuality(quality, mock);
                LastRecovery = DescribeLastRecovery(events);
                Events.Clear();
                foreach (var ev in events)
                {
                    Events.Add(MapEventRow(ev));
                }
                HasEvents = Events.Count > 0;
                LastUpdatedText = $"更新于 {DateTime.Now:HH:mm:ss} · 本地网卡计数器（与校方计费系统可能存在差异）";
            });
        }
        catch
        {
            // Keep existing UI state if DB query fails during shutdown.
        }
    }

    private void OnSampleCollected(object? sender, TrafficSample e)
    {
        var now = DateTimeOffset.UtcNow;
        if ((now - _lastLiveUiUpdate).TotalSeconds < 2) return;
        _lastLiveUiUpdate = now;

        _dispatcher.BeginInvoke(() =>
        {
            if (!_disposed) UpdateLiveCounters();
        });
    }

    private void OnTrafficSaved(object? sender, EventArgs e)
    {
        if (!_disposed) _ = LoadAsync();
    }

    internal static bool RequiresHistoryRefresh(SessionSnapshot previous, SessionSnapshot next) =>
        previous.State != next.State || previous.SessionId != next.SessionId ||
        previous.RetryAttempt != next.RetryAttempt || previous.LastFailure?.Reason != next.LastFailure?.Reason ||
        previous.IsSimulatedProvider != next.IsSimulatedProvider ||
        (next.State == SessionState.Connected && ((previous.LastHeartbeatRtt == null && next.LastHeartbeatRtt != null)
            || previous.ConsecutiveHeartbeatMisses != next.ConsecutiveHeartbeatMisses));

    private void OnSnapshotChanged(object? sender, SessionSnapshot e)
    {
        var previous = Interlocked.Exchange(ref _lastSnapshot, e);
        if (!_disposed && RequiresHistoryRefresh(previous, e)) _ = LoadAsync();
    }

    private void UpdateLiveCounters()
    {
        var sRx = _monitor.SessionRxBytes;
        var sTx = _monitor.SessionTxBytes;
        SessionTotalText = WeeklyTrafficChart.FormatBytesCompact(sRx + sTx);
        SessionBreakdownText = $"↓ {WeeklyTrafficChart.FormatBytesCompact(sRx)}  ·  ↑ {WeeklyTrafficChart.FormatBytesCompact(sTx)}";

        var tRx = _dbTodayRx + _monitor.PendingTodayRxBytes;
        var tTx = _dbTodayTx + _monitor.PendingTodayTxBytes;
        TodayTotalText = WeeklyTrafficChart.FormatBytesCompact(tRx + tTx);
        TodayBreakdownText = $"↓ {WeeklyTrafficChart.FormatBytesCompact(tRx)}  ·  ↑ {WeeklyTrafficChart.FormatBytesCompact(tTx)}";
    }

    internal void ShowQuality(IReadOnlyList<QualitySlot> slots, bool simulated)
    {
        static string Ms(double? value) => value is null ? "—" : $"{value:0.#} ms";
        QualityMode = simulated ? "模拟会话" : "实网认证";
        var received = slots.Sum(s => s.Received);
        var missed = slots.Sum(s => s.Missed);
        var pairs = slots.Sum(s => s.Pairs);
        var count = received + missed;
        AverageDelay = Ms(received == 0 ? null : slots.Sum(s => s.TotalMs) / received);
        AverageJitter = Ms(pairs == 0 ? null : slots.Sum(s => s.DifferenceMs) / pairs);
        MissRate = count == 0 ? "—" : $"{100d * missed / count:0.##}%";
        QualityCount = count == 0 ? "尚无心跳数据" : $"共 {count} 次心跳 · 超时 {missed} 次";
        var max = Math.Max(1, slots.Select(x => x.Average ?? 0).DefaultIfEmpty().Max());
        QualityBars = slots.Select(s =>
        {
            var empty = s.Received + s.Missed == 0;
            var range = $"{s.Start.ToLocalTime():HH:mm} – {s.Start.AddHours(1).ToLocalTime():HH:mm}";
            var text = empty ? "无采样" : $"延迟 {Ms(s.Average)} · 抖动 {Ms(s.Jitter)} · 超时 {s.Missed}/{s.Received + s.Missed}";
            return new QualityBar(empty ? 3 : 7 + (s.Average ?? 0) / max * 43,
                empty ? "#5096A6BD" : s.Missed > 0 ? "#ED9942" : "#4385E9", $"{range}   {text}");
        }).ToArray();
    }

    // Events arrive newest first. Only time a disruption if both online boundaries are present.
    internal static string DescribeLastRecovery(IReadOnlyList<ConnectionEventRecord> events)
    {
        bool online = false;
        DateTimeOffset? lost = null;
        int attempts = 0;
        string reason = "连接中断";
        string result = "近期未记录到完整的掉线与恢复过程";
        foreach (var ev in events.Reverse())
        {
            switch (ev.EventType)
            {
                case "Connected":
                    if (lost is { } t && ev.Timestamp >= t)
                    {
                        var span = ev.Timestamp - t;
                        var duration = span.TotalMinutes < 1 ? $"{Math.Ceiling(span.TotalSeconds)} 秒" :
                            $"{(int)span.TotalMinutes} 分 {span.Seconds} 秒";
                        result = $"最近恢复  ·  {t.ToLocalTime():MM-dd HH:mm:ss} {reason}，{ev.Timestamp.ToLocalTime():HH:mm:ss} 恢复，历时 {duration}，自动重试 {attempts} 次";
                    }
                    online = true;
                    lost = null;
                    attempts = 0;
                    break;
                case "Failure" or "NetworkLost" when online:
                    if (lost is null)
                    {
                        lost = ev.Timestamp;
                        reason = ev.EventType == "NetworkLost" ? "有线网络中断" : ev.State switch
                        {
                            "HeartbeatTimeout" => "心跳超时",
                            "NetworkTimeout" => "网络超时",
                            "KickedByOtherDevice" => "其他设备登录",
                            _ => "认证中断"
                        };
                    }
                    break;
                case "Retry" when lost.HasValue: attempts++; break;
                case "Disconnect" or "Suspend" or "AdapterChanged" or "ModeChanged":
                    online = false;
                    lost = null;
                    attempts = 0;
                    break;
            }
        }
        return result;
    }

    internal static ConnectionEventRow MapEventRow(ConnectionEventRecord ev)
    {
        var (typeLabel, fg, bg) = ev.EventType switch
        {
            "Connected" => ("已连接", "#16A34A", "#1F16A34A"),
            "Disconnect" => ("已断开", "#64748B", "#1E64748B"),
            "Failure" => ("认证异常", "#DC2626", "#20DC2626"),
            "Retry" => ("自动重试", "#D97706", "#24D97706"),
            "ModeChanged" => ("切换模式", "#64748B", "#1E64748B"),
            "NetworkLost" => ("网络断开", "#D97706", "#24D97706"),
            "Suspend" => ("系统挂起", "#64748B", "#1E64748B"),
            "AdapterChanged" => ("切换网卡", "#0052A5", "#1F0052A5"),
            _ => (ev.EventType, "#64748B", "#1E64748B")
        };

        var detail = string.IsNullOrWhiteSpace(ev.SafeCode)
            ? (ev.Detail ?? "")
            : (string.IsNullOrWhiteSpace(ev.Detail) ? ev.SafeCode : $"{ev.Detail} ({ev.SafeCode})");

        detail = detail switch
        {
            "Real" => "校园网认证成功", "Simulated" => "模拟会话已建立",
            "Manual" => "手动断开连接", "System" => "系统断开连接",
            "JluDrcom" => "切换到校园网认证", "Mock" => "切换到模拟会话",
            _ when ev.EventType == "AdapterChanged" => "已重新选择有线网卡",
            _ => detail
        };
        return new ConnectionEventRow(
            ev.Timestamp.ToLocalTime().ToString("MM-dd HH:mm:ss"),
            typeLabel,
            ev.State,
            fg,
            bg,
            detail);
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        _monitor.SampleCollected -= OnSampleCollected;
        _monitor.TrafficSaved -= OnTrafficSaved;
        _coordinator.SnapshotChanged -= OnSnapshotChanged;
    }
}
