using System.Windows.Threading;
using CommunityToolkit.Mvvm.ComponentModel;
using JLUConnect.Core.Auth;
using JLUConnect.Core.Interfaces;
using JLUConnect.Core.Models;

namespace JLUConnect.App.ViewModels;

public sealed partial class ShellViewModel : ObservableObject, IDisposable
{
    private readonly ISessionCoordinator _coordinator;
    private readonly INetworkMonitorService _monitor;
    private readonly Dispatcher _dispatcher;
    private bool _disposed;

    public ShellViewModel(
        ISessionCoordinator coordinator,
        INetworkMonitorService monitor,
        IAppPaths paths)
    {
        _coordinator = coordinator;
        _monitor = monitor;
        _dispatcher = System.Windows.Application.Current.Dispatcher;

        EditionShortLabel = paths.IsPortable ? "便携版" : "安装版";
        _coordinator.SnapshotChanged += OnSnapshotChanged;
        _monitor.SampleCollected += OnSampleCollected;

        ApplySnapshot(_coordinator.Snapshot);
        ApplySample(_monitor.LatestSample);
    }

    [ObservableProperty] private bool _isSimulatedProvider;
    [ObservableProperty] private string _modeLabel = string.Empty;
    [ObservableProperty] private string _statusLabel = "未连接";
    [ObservableProperty] private string _statusDotHex = "#94A3B8";
    [ObservableProperty] private string _miniRateText = "↓ 0 KB/s";
    [ObservableProperty] private string _editionShortLabel = "安装版";

    private void OnSnapshotChanged(object? sender, SessionSnapshot snapshot)
    {
        _dispatcher.BeginInvoke(() =>
        {
            if (!_disposed) ApplySnapshot(snapshot);
        });
    }

    private void OnSampleCollected(object? sender, TrafficSample sample)
    {
        _dispatcher.BeginInvoke(() =>
        {
            if (!_disposed) ApplySample(sample);
        });
    }

    private void ApplySnapshot(SessionSnapshot s)
    {
        IsSimulatedProvider = s.IsSimulatedProvider;
        ModeLabel = s.IsSimulatedProvider ? "本地模拟" : "实网认证";
        (StatusLabel, StatusDotHex) = s.State switch
        {
            SessionState.Connected => ("已连接", "#22C55E"),
            SessionState.Connecting => ("正在连接", "#F59E0B"),
            SessionState.CheckingNetwork => ("检查网络", "#F59E0B"),
            SessionState.Reconnecting => ("正在重连", "#F59E0B"),
            SessionState.WaitingForNetwork => ("等待网络", "#94A3B8"),
            SessionState.Paused => ("已暂停", "#EF4444"),
            SessionState.Suspended => ("挂起中", "#94A3B8"),
            _ => ("未连接", "#94A3B8")
        };
    }

    private void ApplySample(TrafficSample? sample)
    {
        if (sample is null) return;
        var bps = sample.DownloadBytesPerSec;
        MiniRateText = bps >= 1024 * 1024
            ? $"↓ {bps / (1024 * 1024):0.0} MB/s"
            : bps >= 1024
                ? $"↓ {bps / 1024:0} KB/s"
                : $"↓ {bps:0} B/s";
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        _coordinator.SnapshotChanged -= OnSnapshotChanged;
        _monitor.SampleCollected -= OnSampleCollected;
    }
}
