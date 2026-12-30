using System.Windows.Threading;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using JLUConnect.App.Services;
using JLUConnect.App.Views;
using JLUConnect.Core.Auth;
using JLUConnect.Core.Connection;
using JLUConnect.Core.Interfaces;
using JLUConnect.Core.Models;
using Wpf.Ui;
using Wpf.Ui.Controls;

namespace JLUConnect.App.ViewModels;

public sealed partial class HomeViewModel : ObservableObject, IDisposable
{
    private readonly ISessionCoordinator _coordinator;
    private readonly INetworkMonitorService _monitor;
    private readonly ICredentialStore _credentialStore;
    private readonly ISettingsStore _settingsStore;
    private readonly ISnackbarService _snackbar;
    private readonly INavigationHelper _nav;
    private readonly Dispatcher _dispatcher;
    private readonly DispatcherTimer _clockTimer;
    private DateTimeOffset? _connectedSince;
    private AuthFailureReason? _lastFailureReason;
    private bool _userRequestedSwitchAccount;
    private bool _disposed;

    public HomeViewModel(
        ISessionCoordinator coordinator,
        INetworkMonitorService monitor,
        ICredentialStore credentialStore,
        ISettingsStore settingsStore,
        ISnackbarService snackbar,
        INavigationHelper nav)
    {
        _coordinator = coordinator;
        _monitor = monitor;
        _credentialStore = credentialStore;
        _settingsStore = settingsStore;
        _snackbar = snackbar;
        _nav = nav;
        _dispatcher = System.Windows.Application.Current.Dispatcher;

        _clockTimer = new DispatcherTimer(DispatcherPriority.Background, _dispatcher)
        {
            Interval = TimeSpan.FromSeconds(1)
        };
        _clockTimer.Tick += (_, _) => { if (!_disposed) UpdateDurationOnly(); };
        _clockTimer.Start();

        _coordinator.SnapshotChanged += OnSnapshotChanged;
        _monitor.SampleCollected += OnSampleCollected;
        _monitor.InternetProbeUpdated += OnInternetProbeUpdated;

        ApplySnapshot(_coordinator.Snapshot);
        ApplyAdapter(_monitor.CurrentAdapter, _monitor.IsSavedAdapterMissing);
        ApplySample(_monitor.LatestSample);
        ApplyInternetProbe(_monitor.LatestInternetProbe);
        Samples = _monitor.GetRecentSamples(TimeSpan.FromSeconds(60));
    }

    [ObservableProperty] private bool _isOnline;
    [ObservableProperty] private bool _isSimulation;
    [ObservableProperty] private string _sessionLine = "";
    [ObservableProperty] private string _stateTitle = "未连接";
    [ObservableProperty] private string _stateBadgeText = "离线";
    [ObservableProperty] private string _stateAccentHex = "#94A3B8";
    [ObservableProperty] private string _stateHaloHex = "#2294A3B8";
    [ObservableProperty] private SymbolRegular _stateIcon = SymbolRegular.PlugDisconnected24;
    [ObservableProperty] private string _statusDetail = "";
    [ObservableProperty] private string _suggestionText = "";
    [ObservableProperty] private bool _hasSuggestion;
    [ObservableProperty] private string _suggestionActionText = "前往诊断";
    [ObservableProperty] private string _onlineDurationText = "00:00:00";
    [ObservableProperty] private string _primaryButtonText = "连接校园网";
    [ObservableProperty] private ControlAppearance _primaryButtonAppearance = ControlAppearance.Primary;
    [ObservableProperty] private bool _isConnectedOrConnecting;
    [ObservableProperty] private string _downloadSpeedText = "0 KB/s";
    [ObservableProperty] private string _uploadSpeedText = "0 KB/s";
    [ObservableProperty] private string _heartbeatRttText = "--";
    [ObservableProperty] private string _wiredLinkText = "未检测";
    [ObservableProperty] private string _wiredLinkDotHex = "#94A3B8";
    [ObservableProperty] private string _authSessionText = "离线";
    [ObservableProperty] private string _authSessionDotHex = "#94A3B8";
    [ObservableProperty] private string _internetProbeText = "检测中…";
    [ObservableProperty] private string _internetProbeDotHex = "#94A3B8";
    [ObservableProperty] private string _adapterNameText = "未选定有线网卡";
    [ObservableProperty] private string _adapterMacText = "--";
    [ObservableProperty] private string _ipv4Text = "--";
    [ObservableProperty] private string _ipv6Text = "--";
    [ObservableProperty] private bool _hasIpv4;
    [ObservableProperty] private bool _showInlineLogin;
    [ObservableProperty] private bool _canCancelSwitchAccount;
    [ObservableProperty] private string _loginUsername = string.Empty;
    [ObservableProperty] private bool _rememberPassword = true;
    [ObservableProperty] private bool _isBusyConnecting;
    [ObservableProperty] private string _accountBadgeCaption = string.Empty;
    [ObservableProperty] private IReadOnlyList<TrafficSample> _samples = [];

    [ObservableProperty] private bool _compactHome;

    public void RefreshCredentialState()
    {
        CompactHome = _settingsStore.Current.CompactHome;
        if (IsSimulation)
        {
            AccountBadgeCaption = "";
            UpdateInlineLoginVisibility();
            return;
        }
        var masked = _settingsStore.Current.AccountDisplayName;
        var key = SessionCoordinator.DefaultCredentialKey;
        AccountBadgeCaption = _credentialStore.HasSessionOnly(key)
            ? " · 临时登录"
            : _credentialStore.HasPersistentCredential(key) && !string.IsNullOrWhiteSpace(masked)
                ? $" · 账号 {masked}" : string.Empty;

        UpdateInlineLoginVisibility();
    }

    public async Task LoginFromHomeAsync(string password)
    {
        if (IsSimulation || IsConnectedOrConnecting || IsBusyConnecting) return;
        var user = (LoginUsername ?? string.Empty).Trim();
        if (string.IsNullOrWhiteSpace(user))
        {
            _snackbar.Show("请填写账号", "请输入吉林大学校园网账号（邮箱前缀）。",
                ControlAppearance.Caution, new SymbolIcon(SymbolRegular.Warning24), TimeSpan.FromSeconds(2.5));
            return;
        }
        if (string.IsNullOrEmpty(password))
        {
            _snackbar.Show("请填写密码", "请输入校园网密码。",
                ControlAppearance.Caution, new SymbolIcon(SymbolRegular.Warning24), TimeSpan.FromSeconds(2.5));
            return;
        }

        IsBusyConnecting = true;
        try
        {
            if (RememberPassword)
            {
                _credentialStore.Save(SessionCoordinator.DefaultCredentialKey, user, password);
                await _settingsStore.UpdateAsync(s => s with { AccountDisplayName = MaskAccount(user) });
            }
            else
            {
                _credentialStore.SaveSessionOnly(SessionCoordinator.DefaultCredentialKey, user, password);
            }
            _userRequestedSwitchAccount = false;
            _lastFailureReason = null;
            RefreshCredentialState();
            await _coordinator.ConnectAsync(isManual: true);
        }
        catch (Exception ex) when (ex is System.ComponentModel.Win32Exception or System.IO.IOException
            or UnauthorizedAccessException or InvalidOperationException)
        {
            if (!_disposed)
                _snackbar.Show("未能提交登录", "请检查设置目录和 Windows 凭据管理器，或取消记住密码后重试。",
                    ControlAppearance.Danger, new SymbolIcon(SymbolRegular.Warning24), TimeSpan.FromSeconds(4));
        }
        finally
        {
            IsBusyConnecting = _coordinator.Snapshot.State is SessionState.CheckingNetwork or SessionState.Connecting;
        }
    }

    [RelayCommand]
    private void OpenSwitchAccount()
    {
        _userRequestedSwitchAccount = true;
        UpdateInlineLoginVisibility();
    }

    [RelayCommand]
    private void CancelSwitchAccount()
    {
        _userRequestedSwitchAccount = false;
        UpdateInlineLoginVisibility();
    }

    [RelayCommand]
    private async Task ToggleConnectionAsync()
    {
        var state = _coordinator.Snapshot.State;
        if (state is SessionState.Connected or SessionState.CheckingNetwork or SessionState.Connecting or SessionState.Reconnecting or SessionState.WaitingForNetwork)
        {
            await _coordinator.DisconnectAsync(isManual: true);
            RefreshCredentialState();
        }
        else
        {
            if (!IsSimulation && !_credentialStore.HasCredential(SessionCoordinator.DefaultCredentialKey))
            {
                _userRequestedSwitchAccount = true;
                UpdateInlineLoginVisibility();
                return;
            }
            await _coordinator.ConnectAsync(isManual: true);
        }
    }

    [RelayCommand]
    private void OpenDiagnostics() => _nav.NavigateTo(typeof(DiagnosticPage));

    [RelayCommand]
    private void OpenSettings() => _nav.NavigateTo(typeof(SettingsPage));

    [RelayCommand]
    private async Task ProbeInternetAsync()
    {
        InternetProbeText = "检测中…";
        InternetProbeDotHex = "#F59E0B";
        await _monitor.ProbeNowAsync();
        ApplyInternetProbe(_monitor.LatestInternetProbe);
        _snackbar.Show("连通性已刷新", InternetProbeText, ControlAppearance.Secondary,
            new SymbolIcon(SymbolRegular.Globe24), TimeSpan.FromSeconds(2));
    }

    [RelayCommand]
    private void CopyIpv4()
    {
        if (!HasIpv4 || string.IsNullOrWhiteSpace(Ipv4Text) || Ipv4Text == "--") return;
        System.Windows.Clipboard.SetText(Ipv4Text);
        _snackbar.Show("已复制", $"IPv4 地址 {Ipv4Text} 已复制到剪贴板。",
            ControlAppearance.Success, new SymbolIcon(SymbolRegular.Copy24), TimeSpan.FromSeconds(2));
    }

    [RelayCommand]
    private void OpenSuggestionTarget()
    {
        var target = _lastFailureReason switch
        {
            AuthFailureReason.WrongPassword or AuthFailureReason.Arrears => typeof(AccountPage),
            AuthFailureReason.NetworkUnavailable => typeof(SettingsPage),
            _ => typeof(DiagnosticPage)
        };
        _nav.NavigateTo(target);
    }

    private void OnSnapshotChanged(object? sender, SessionSnapshot snapshot)
    {
        _dispatcher.BeginInvoke(() =>
        {
            if (_disposed) return;
            ApplySnapshot(snapshot);
            ApplyAdapter(_monitor.CurrentAdapter, _monitor.IsSavedAdapterMissing);
        });
    }

    private void OnSampleCollected(object? sender, TrafficSample sample)
    {
        _dispatcher.BeginInvoke(() =>
        {
            if (_disposed) return;
            ApplySample(_monitor.LatestSample);
            Samples = _monitor.GetRecentSamples(TimeSpan.FromSeconds(60));
            ApplyAdapter(_monitor.CurrentAdapter, _monitor.IsSavedAdapterMissing);
        });
    }

    private void OnInternetProbeUpdated(object? sender, ConnectivityProbeResult result)
    {
        _dispatcher.BeginInvoke(() =>
        {
            if (_disposed) return;
            ApplyInternetProbe(_monitor.LatestInternetProbe);
        });
    }

    private void ApplySnapshot(SessionSnapshot s)
    {
        _connectedSince = s.ConnectedSince;
        IsSimulation = s.IsSimulatedProvider;
        IsOnline = s.State == SessionState.Connected;

        (StateTitle, StateBadgeText, StateAccentHex, StateHaloHex, StateIcon, AuthSessionText, AuthSessionDotHex) = s.State switch
        {
            SessionState.Connected => (
                s.IsSimulatedProvider ? "模拟会话在线" : "校园网已连接",
                "在线", "#16A34A", "#2616A34A", SymbolRegular.CheckmarkCircle24,
                s.IsSimulatedProvider ? "模拟在线" : "已认证", "#22C55E"),
            SessionState.Connecting => (
                "正在连接", "连接中", "#D97706", "#26D97706", SymbolRegular.ArrowSync24,
                "认证中", "#F59E0B"),
            SessionState.CheckingNetwork => (
                "正在检查网络", "检查中", "#D97706", "#26D97706", SymbolRegular.Globe24,
                "准备中", "#F59E0B"),
            SessionState.Reconnecting => (
                "正在自动重连", "重连中", "#D97706", "#26D97706", SymbolRegular.ArrowSync24,
                $"重试 #{s.RetryAttempt}", "#F59E0B"),
            SessionState.WaitingForNetwork => (
                "等待有线网络", "待机", "#64748B", "#2264748B", SymbolRegular.PlugDisconnected24,
                "等待链路", "#94A3B8"),
            SessionState.Paused => (
                "已暂停自动重连", "已暂停", "#DC2626", "#26DC2626", SymbolRegular.Warning24,
                "已暂停", "#EF4444"),
            SessionState.Suspended => (
                "系统挂起中", "挂起", "#64748B", "#2264748B", SymbolRegular.WeatherMoon24,
                "已挂起", "#94A3B8"),
            _ => (
                "校园网未连接", "离线", "#64748B", "#2264748B", SymbolRegular.PlugDisconnected24,
                "离线", "#94A3B8")
        };

        StatusDetail = s.State == SessionState.Disconnected && (string.IsNullOrWhiteSpace(s.StatusMessage) || s.StatusMessage is "未连接" or "已断开连接")
            ? "使用吉大邮箱账号连接有线网络"
            : (s.StatusMessage ?? string.Empty);

        _lastFailureReason = s.LastFailure?.Reason;
        SuggestionText = s.Suggestion ?? string.Empty;
        HasSuggestion = !string.IsNullOrWhiteSpace(SuggestionText);
        SuggestionActionText = _lastFailureReason switch
        {
            AuthFailureReason.WrongPassword or AuthFailureReason.Arrears => "前往账户",
            AuthFailureReason.NetworkUnavailable => "前往设置",
            _ => "前往诊断"
        };

        IsConnectedOrConnecting = s.State is SessionState.Connected or SessionState.Connecting or SessionState.CheckingNetwork
            or SessionState.Reconnecting or SessionState.WaitingForNetwork;
        IsBusyConnecting = s.State is SessionState.Connecting or SessionState.CheckingNetwork;
        PrimaryButtonText = IsOnline ? "断开连接"
            : IsConnectedOrConnecting ? "取消连接" : IsSimulation ? "模拟连接" : "连接校园网";
        PrimaryButtonAppearance = IsConnectedOrConnecting ? ControlAppearance.Secondary : ControlAppearance.Primary;

        HeartbeatRttText = s.LastHeartbeatRtt.HasValue
            ? $"{s.LastHeartbeatRtt.Value.TotalMilliseconds:0} ms"
            : "--";

        if (s.State is SessionState.Disconnected or SessionState.Paused)
            RefreshCredentialState();
        else
            UpdateInlineLoginVisibility();
        UpdateDurationOnly();
    }

    private void UpdateInlineLoginVisibility()
    {
        if (IsSimulation || IsConnectedOrConnecting)
        {
            _userRequestedSwitchAccount = false;
            ShowInlineLogin = false;
            CanCancelSwitchAccount = false;
            return;
        }

        var hasCred = _credentialStore.HasCredential(SessionCoordinator.DefaultCredentialKey);
        ShowInlineLogin = _userRequestedSwitchAccount
            || !hasCred
            || _lastFailureReason == AuthFailureReason.WrongPassword;
        CanCancelSwitchAccount = _userRequestedSwitchAccount && hasCred;
    }

    private static string MaskAccount(string acc)
    {
        if (acc.Length <= 3) return "***";
        return $"{acc[..2]}***{acc[^1]}";
    }

    private void ApplyAdapter(WiredAdapterInfo? adapter, bool missingSaved)
    {
        if (missingSaved)
        {
            AdapterNameText = "已保存网卡缺失";
            AdapterMacText = "--";
            WiredLinkText = "网卡缺失（请在设置重选）";
            WiredLinkDotHex = "#EF4444";
            Ipv4Text = "--";
            Ipv6Text = "--";
            HasIpv4 = false;
            return;
        }

        if (adapter is null)
        {
            AdapterNameText = "未选定有线网卡，请检查设置";
            AdapterMacText = "--";
            WiredLinkText = "未连接";
            WiredLinkDotHex = "#94A3B8";
            Ipv4Text = "--";
            Ipv6Text = "--";
            HasIpv4 = false;
            return;
        }

        AdapterNameText = adapter.Name;
        AdapterMacText = adapter.MacAddress ?? "--";
        if (adapter.IsLinkUp)
        {
            var speed = adapter.LinkSpeedBps >= 1_000_000_000
                ? $"{adapter.LinkSpeedBps / 1_000_000_000.0:0.#} Gbps"
                : $"{adapter.LinkSpeedBps / 1_000_000.0:0.#} Mbps";
            WiredLinkText = $"已连接 · {speed}";
            WiredLinkDotHex = "#22C55E";
        }
        else
        {
            WiredLinkText = "网线未连接";
            WiredLinkDotHex = "#94A3B8";
        }

        Ipv4Text = string.IsNullOrWhiteSpace(adapter.Ipv4Address) ? "未获取" : adapter.Ipv4Address;
        HasIpv4 = !string.IsNullOrWhiteSpace(adapter.Ipv4Address);
        Ipv6Text = string.IsNullOrWhiteSpace(adapter.Ipv6Address) ? "未获取" : adapter.Ipv6Address;
    }

    private void ApplySample(TrafficSample? sample)
    {
        if (sample is null) return;
        DownloadSpeedText = FormatRate(sample.DownloadBytesPerSec);
        UploadSpeedText = FormatRate(sample.UploadBytesPerSec);
    }

    private void ApplyInternetProbe(ConnectivityProbeResult? probe)
    {
        if (probe is null) return;
        (InternetProbeText, InternetProbeDotHex) = probe.State switch
        {
            ConnectivityState.Online => ($"可达 · {probe.RoundTrip?.TotalMilliseconds ?? 0:0} ms", "#22C55E"),
            ConnectivityState.Offline => ("不可达", "#EF4444"),
            ConnectivityState.Unverified => ("未验证，请查看诊断", "#F59E0B"),
            _ => ("未检测", "#94A3B8")
        };
    }

    private void UpdateDurationOnly()
    {
        if (_connectedSince.HasValue)
        {
            var elapsed = DateTimeOffset.UtcNow - _connectedSince.Value;
            if (elapsed < TimeSpan.Zero) elapsed = TimeSpan.Zero;
            OnlineDurationText = $"{(int)elapsed.TotalHours:00}:{elapsed.Minutes:00}:{elapsed.Seconds:00}";
            SessionLine = $"在线时长   {OnlineDurationText}";
        }
        else
        {
            OnlineDurationText = "00:00:00";
            var retryAt = _coordinator.Snapshot.NextRetryAt;
            SessionLine = retryAt.HasValue
                ? $"{Math.Max(0, Math.Ceiling((retryAt.Value - DateTimeOffset.UtcNow).TotalSeconds))} 秒后重试"
                : IsSimulation && !IsConnectedOrConnecting ? "仅在本机模拟，不提交账号" : StatusDetail;
        }
    }

    private static string FormatRate(double bps)
    {
        if (bps >= 1024 * 1024) return $"{bps / (1024 * 1024):0.0} MB/s";
        if (bps >= 1024) return $"{bps / 1024:0.0} KB/s";
        return $"{bps:0} B/s";
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        _clockTimer.Stop();
        _coordinator.SnapshotChanged -= OnSnapshotChanged;
        _monitor.SampleCollected -= OnSampleCollected;
        _monitor.InternetProbeUpdated -= OnInternetProbeUpdated;
    }
}
