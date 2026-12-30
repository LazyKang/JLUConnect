using System.Collections.ObjectModel;
using System.Diagnostics;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using JLUConnect.App.Services;
using JLUConnect.Core.Auth;
using JLUConnect.Core.Connection;
using JLUConnect.Core.Interfaces;
using JLUConnect.Core.Models;
using Wpf.Ui;
using Wpf.Ui.Controls;

namespace JLUConnect.App.ViewModels;

public sealed partial class DiagnosticViewModel : ObservableObject
{
    private readonly IDiagnosticService _diagnosticService;
    private readonly ISessionCoordinator _coordinator;
    private readonly ISnackbarService _snackbar;
    private DiagnosticReport? _lastReport;

    public DiagnosticViewModel(
        IDiagnosticService diagnosticService,
        ISessionCoordinator coordinator,
        ISnackbarService snackbar)
    {
        _diagnosticService = diagnosticService;
        _coordinator = coordinator;
        _snackbar = snackbar;
    }

    public ObservableCollection<DiagnosticCheckRow> Items { get; } = [];
    public ObservableCollection<PortConflictRow> PortConflicts { get; } = [];

    [ObservableProperty] private bool _isRunning;
    [ObservableProperty] private bool _hasReport;
    [ObservableProperty] private bool _hasPortConflicts;
    [ObservableProperty] private bool _canExport;
    [ObservableProperty] private string _summaryText = "一键检测有线网卡、IP/DNS、系统代理、UDP 端口及绑定出站连通性。";
    [ObservableProperty] private int _passCount;
    [ObservableProperty] private int _warnCount;
    [ObservableProperty] private int _failCount;
    [ObservableProperty] private int _unverifiedCount;

    [RelayCommand]
    private async Task RunDiagnosticsAsync()
    {
        if (IsRunning) return;
        IsRunning = true;
        SummaryText = "正在检测各项指标…";
        try
        {
            var report = await _diagnosticService.RunAsync(_coordinator.Snapshot);
            _lastReport = report;
            Items.Clear();
            foreach (var item in report.Items)
            {
                Items.Add(new DiagnosticCheckRow(
                    item.Name,
                    item.Status switch
                    {
                        DiagnosticStatus.Pass => "正常",
                        DiagnosticStatus.Warning => "警告",
                        DiagnosticStatus.Fail => "异常",
                        _ => "未验证"
                    },
                    item.Status switch
                    {
                        DiagnosticStatus.Pass => "#16A34A",
                        DiagnosticStatus.Warning => "#D97706",
                        DiagnosticStatus.Fail => "#DC2626",
                        _ => "#64748B"
                    },
                    item.Status switch
                    {
                        DiagnosticStatus.Pass => "#1F16A34A",
                        DiagnosticStatus.Warning => "#24D97706",
                        DiagnosticStatus.Fail => "#20DC2626",
                        _ => "#1E64748B"
                    },
                    item.Summary,
                    item.Suggestion,
                    item.Detail ?? string.Empty));
            }

            PassCount = report.Items.Count(i => i.Status == DiagnosticStatus.Pass);
            WarnCount = report.Items.Count(i => i.Status == DiagnosticStatus.Warning);
            FailCount = report.Items.Count(i => i.Status == DiagnosticStatus.Fail);
            UnverifiedCount = report.Items.Count(i => i.Status == DiagnosticStatus.Unverified);

            PortConflicts.Clear();
            foreach (var c in report.PortConflicts)
            {
                PortConflicts.Add(new PortConflictRow(
                    $"{c.Protocol} {c.LocalAddress}:{c.Port}",
                    $"{c.ProcessName} (PID {c.ProcessId})",
                    c.IsSelfProcess ? "本进程" : "外部进程",
                    c.IsSelfProcess ? "#16A34A" : "#D97706",
                    c.IsSelfProcess ? "#1F16A34A" : "#24D97706"));
            }
            HasPortConflicts = PortConflicts.Count > 0;

            SummaryText = $"最近检测：{report.GeneratedAt:HH:mm:ss} · 网卡：{report.AdapterName ?? "未选定"}";
            HasReport = true;
            CanExport = true;
        }
        finally
        {
            IsRunning = false;
        }
    }

    [RelayCommand]
    private void CopyReport()
    {
        if (_lastReport is null) return;
        System.Windows.Clipboard.SetText(_diagnosticService.ExportRedactedReport(_lastReport));
        _snackbar.Show("已复制", "脱敏诊断报告已复制到剪贴板。", ControlAppearance.Success,
            new SymbolIcon(SymbolRegular.Copy24), TimeSpan.FromSeconds(2));
    }

    [RelayCommand]
    private void SaveReport()
    {
        if (_lastReport is null) return;
        var dlg = new Microsoft.Win32.SaveFileDialog
        {
            Title = "导出脱敏诊断报告",
            Filter = "Markdown 文件 (*.md)|*.md|文本文件 (*.txt)|*.txt",
            FileName = $"jluconnect-diagnostic-{DateTime.Now:yyyyMMdd-HHmmss}.md"
        };
        if (dlg.ShowDialog() == true)
        {
            System.IO.File.WriteAllText(dlg.FileName, _diagnosticService.ExportRedactedReport(_lastReport));
            _snackbar.Show("导出成功", System.IO.Path.GetFileName(dlg.FileName), ControlAppearance.Success,
                new SymbolIcon(SymbolRegular.Save24), TimeSpan.FromSeconds(3));
        }
    }
}

public sealed record DiagnosticCheckRow(
    string Name,
    string StatusText,
    string StatusFgHex,
    string StatusBgHex,
    string Summary,
    string Suggestion,
    string Detail);

public sealed record PortConflictRow(
    string Endpoint,
    string ProcessInfo,
    string TagText,
    string TagFgHex,
    string TagBgHex);

public sealed record AuthModeOption(AuthProviderMode Mode, string Label);

public sealed partial class AccountViewModel : ObservableObject
{
    private readonly ICredentialStore _credentialStore;
    private readonly ISettingsStore _settingsStore;
    private readonly ISessionCoordinator _coordinator;
    private readonly ISnackbarService _snackbar;
    private bool _initializing;

    public AccountViewModel(
        ICredentialStore credentialStore,
        ISettingsStore settingsStore,
        ISessionCoordinator coordinator,
        ISnackbarService snackbar)
    {
        _credentialStore = credentialStore;
        _settingsStore = settingsStore;
        _coordinator = coordinator;
        _snackbar = snackbar;

        AuthModeOptions =
        [
            new AuthModeOption(AuthProviderMode.JluDrcom, "吉林大学 Dr.COM 有线认证（实网）"),
            new AuthModeOption(AuthProviderMode.Mock, "本地模拟模式（开发测试）")
        ];

        _initializing = true;
        SelectedAuthMode = AuthModeOptions.FirstOrDefault(o => o.Mode == settingsStore.Current.AuthMode) ?? AuthModeOptions[0];
        ServerAddress = settingsStore.Current.DrcomServerAddress;
        IsSimulatedProvider = settingsStore.Current.AuthMode == AuthProviderMode.Mock;
        SelectedScenario = settingsStore.Current.MockScenario;
        RenewalDate = settingsStore.Current.RenewalReminderDate?.ToDateTime(TimeOnly.MinValue);
        RefreshSavedState();
        _initializing = false;
    }

    public IReadOnlyList<AuthModeOption> AuthModeOptions { get; }
    public IReadOnlyList<MockAuthScenario> AvailableScenarios { get; } = Enum.GetValues<MockAuthScenario>();

    [ObservableProperty] private string _username = string.Empty;
    [ObservableProperty] private bool _hasSavedCredential;
    [ObservableProperty] private string _savedBadgeText = "未保存";
    [ObservableProperty] private string _savedStateText = "尚未保存校园网凭据";
    [ObservableProperty] private string _savedAccountSubtitle = "保存后仅存放在当前用户的 Windows 凭据管理器中。";
    [ObservableProperty] private AuthModeOption _selectedAuthMode;
    [ObservableProperty] private string _serverAddress = JluDrcomPacketCodec.DefaultServerAddress;
    [ObservableProperty] private bool _isSimulatedProvider;
    [ObservableProperty] private MockAuthScenario _selectedScenario;
    [ObservableProperty] private DateTime? _renewalDate;

    [RelayCommand]
    private async Task SaveReminderAsync()
    {
        DateOnly? date = RenewalDate.HasValue ? DateOnly.FromDateTime(RenewalDate.Value) : null;
        await _settingsStore.UpdateAsync(s => s with { RenewalReminderDate = date });
        _snackbar.Show("续费提醒", date.HasValue ? $"从 {date:yyyy-MM-dd} 起在本机提醒。" : "已取消提醒。",
            ControlAppearance.Secondary, new SymbolIcon(SymbolRegular.Alert24), TimeSpan.FromSeconds(2));
    }

    [RelayCommand]
    private async Task ClearReminderAsync()
    {
        RenewalDate = null;
        await SaveReminderAsync();
    }

    public async Task SaveCredentialAsync(string password)
    {
        if (string.IsNullOrWhiteSpace(Username))
        {
            _snackbar.Show("请填写账号", "请输入校园网账号（吉大邮箱前缀）。", ControlAppearance.Caution,
                new SymbolIcon(SymbolRegular.Warning24), TimeSpan.FromSeconds(2.5));
            return;
        }
        if (string.IsNullOrEmpty(password))
        {
            _snackbar.Show("请填写密码", "密码不能为空。", ControlAppearance.Caution,
                new SymbolIcon(SymbolRegular.Warning24), TimeSpan.FromSeconds(2.5));
            return;
        }

        _credentialStore.Save(SessionCoordinator.DefaultCredentialKey, Username.Trim(), password);
        await _settingsStore.UpdateAsync(s => s with { AccountDisplayName = MaskAccount(Username.Trim()) });
        RefreshSavedState();
        _snackbar.Show("保存成功", "凭据已安全存入 Windows 凭据管理器，未写入配置文件或日志。",
            ControlAppearance.Success, new SymbolIcon(SymbolRegular.ShieldCheckmark24), TimeSpan.FromSeconds(3));
    }

    [RelayCommand]
    private async Task ClearCredentialAsync()
    {
        _credentialStore.Delete(SessionCoordinator.DefaultCredentialKey);
        await _settingsStore.UpdateAsync(s => s with { AccountDisplayName = null });
        Username = string.Empty;
        RefreshSavedState();
        _snackbar.Show("已清除", "已移除当前发行模式下的已保存凭据。", ControlAppearance.Secondary,
            new SymbolIcon(SymbolRegular.Delete24), TimeSpan.FromSeconds(2.5));
    }

    [RelayCommand]
    private void OpenSelfServicePortal() => OpenUrl("https://ip.jlu.edu.cn/pay/");

    [RelayCommand]
    private void OpenNetworkCenterPortal() => OpenUrl("https://nic.jlu.edu.cn/");

    private void OpenUrl(string url)
    {
        try
        {
            Process.Start(new ProcessStartInfo(url) { UseShellExecute = true });
        }
        catch (Exception ex)
        {
            _snackbar.Show("打开失败", ex.Message, ControlAppearance.Danger,
                new SymbolIcon(SymbolRegular.ErrorCircle24), TimeSpan.FromSeconds(3));
        }
    }

    partial void OnSelectedAuthModeChanged(AuthModeOption value)
    {
        if (_initializing || value is null) return;
        _ = ApplyAuthModeAsync(value.Mode);
    }

    private async Task ApplyAuthModeAsync(AuthProviderMode mode)
    {
        try
        {
            await _coordinator.ChangeAuthModeAsync(mode);
        }
        catch (Exception ex)
        {
            _initializing = true;
            SelectedAuthMode = AuthModeOptions.First(x => x.Mode == _settingsStore.Current.AuthMode);
            _initializing = false;
            _snackbar.Show("认证模式切换失败", ex.Message, ControlAppearance.Danger,
                new SymbolIcon(SymbolRegular.ErrorCircle24), TimeSpan.FromSeconds(3));
            return;
        }
        IsSimulatedProvider = mode == AuthProviderMode.Mock;
        _snackbar.Show("认证模式已切换",
            mode == AuthProviderMode.JluDrcom
                ? "已切换为实网认证。请确认网卡和账号后手动连接。"
                : "已切换为本地模拟模式（MockAuthProvider）。",
            ControlAppearance.Secondary, new SymbolIcon(SymbolRegular.Wrench24), TimeSpan.FromSeconds(2.5));
    }

    [RelayCommand]
    private async Task SaveServerAddressAsync()
    {
        var addr = string.IsNullOrWhiteSpace(ServerAddress) ? JluDrcomPacketCodec.DefaultServerAddress : ServerAddress.Trim();
        ServerAddress = addr;
        await _settingsStore.UpdateAsync(s => s with { DrcomServerAddress = addr });
        _snackbar.Show("已保存服务器地址", $"认证服务器：{addr}", ControlAppearance.Success,
            new SymbolIcon(SymbolRegular.CheckmarkCircle24), TimeSpan.FromSeconds(2));
    }

    partial void OnSelectedScenarioChanged(MockAuthScenario value)
    {
        if (_initializing) return;
        _ = _settingsStore.UpdateAsync(s => s with { MockScenario = value });
        _snackbar.Show("模拟场景已切换", $"当前场景：{value}", ControlAppearance.Secondary,
            new SymbolIcon(SymbolRegular.Wrench24), TimeSpan.FromSeconds(2));
    }

    public void RefreshSavedState()
    {
        HasSavedCredential = _credentialStore.HasPersistentCredential(SessionCoordinator.DefaultCredentialKey);
        var masked = _settingsStore.Current.AccountDisplayName;
        if (HasSavedCredential)
        {
            SavedBadgeText = "已保护";
            SavedStateText = $"已安全保存（{masked ?? "校园网账号"}）";
            SavedAccountSubtitle = "使用 Windows 凭据管理器加密存储，按当前发行模式隔离，复制便携目录不会带走密码。";
        }
        else
        {
            SavedBadgeText = "未保存";
            SavedStateText = "尚未保存校园网凭据";
            SavedAccountSubtitle = "保存后仅存放在当前用户的 Windows 凭据管理器中，配置文件与日志均不记录密码。";
        }
    }

    private static string MaskAccount(string acc)
    {
        if (acc.Length <= 3) return "***";
        return $"{acc[..2]}***{acc[^1]}";
    }
}

public sealed record AccentOption(AppAccent Color, string Label);
public sealed record ThemeOption(AppThemeMode Mode, string Label);
public sealed record RetentionOption(int Days, string Label);

public sealed partial class SettingsViewModel : ObservableObject
{
    private readonly ISettingsStore _settingsStore;
    private readonly INetworkAdapterService _adapterService;
    private readonly INetworkMonitorService _monitor;
    private readonly ISessionCoordinator _coordinator;
    private readonly IAutoStartService _autoStartService;
    private readonly IHistoryRepository _historyRepository;
    private readonly IAppPaths _paths;
    private readonly ISnackbarService _snackbar;
    private readonly Services.WindowLifecycleManager _windowManager;
    private bool _initializing;

    public SettingsViewModel(
        ISettingsStore settingsStore,
        INetworkAdapterService adapterService,
        INetworkMonitorService monitor,
        ISessionCoordinator coordinator,
        IAutoStartService autoStart,
        IHistoryRepository historyRepository,
        IAppPaths paths,
        ISnackbarService snackbar,
        Services.WindowLifecycleManager windowManager)
    {
        _settingsStore = settingsStore;
        _adapterService = adapterService;
        _monitor = monitor;
        _coordinator = coordinator;
        _autoStartService = autoStart;
        _historyRepository = historyRepository;
        _paths = paths;
        _snackbar = snackbar;
        _windowManager = windowManager;

        ThemeOptions =
        [
            new ThemeOption(AppThemeMode.System, "跟随系统"),
            new ThemeOption(AppThemeMode.Light, "浅色"),
            new ThemeOption(AppThemeMode.Dark, "深色")
        ];

        RetentionOptions =
        [
            new RetentionOption(7, "7 天"),
            new RetentionOption(30, "30 天"),
            new RetentionOption(90, "90 天"),
            new RetentionOption(180, "180 天")
        ];

        _initializing = true;
        var s = settingsStore.Current;
        AutoStart = autoStart.IsEnabled();
        StartMinimizedToTray = s.StartMinimizedToTray;
        AutoConnectOnStartup = s.AutoConnectOnStartup;
        AutoReconnect = s.AutoReconnect;
        ReconnectAfterWake = s.ReconnectAfterWake;
        ShowNotifications = s.ShowNotifications;
        CompactHome = s.CompactHome;
        SelectedAccentOption = AccentOptions.FirstOrDefault(a => a.Color == s.Accent) ?? AccentOptions[0];
        ShowTraySpeed = s.ShowTraySpeed;
        QuietInFullScreen = s.QuietInFullScreen;
        EnableWindowHotkey = s.EnableWindowHotkey;
        SelectedThemeOption = ThemeOptions.FirstOrDefault(t => t.Mode == s.ThemeMode) ?? ThemeOptions[0];
        SelectedRetentionOption = RetentionOptions.FirstOrDefault(r => r.Days == s.HistoryRetentionDays) ?? RetentionOptions[1];
        HistoryRetentionDays = s.HistoryRetentionDays;
        EditionText = paths.IsPortable ? "便携版（portable.flag）" : "安装版";
        DataDirectoryText = paths.DataDirectory;
        ProfileIdText = paths.ProfileId;
        RefreshHealthSummary();
        LoadAdapters();
        _initializing = false;
    }

    public string VersionDescription => $"版本 {typeof(SettingsViewModel).Assembly.GetName().Version?.ToString(3)} · 吉林大学有线校园网客户端";
    public ObservableCollection<WiredAdapterInfo> Adapters { get; } = [];
    public IReadOnlyList<ThemeOption> ThemeOptions { get; }
    public IReadOnlyList<RetentionOption> RetentionOptions { get; }

    [ObservableProperty] private bool _autoStart;
    [ObservableProperty] private bool _startMinimizedToTray;
    [ObservableProperty] private bool _autoConnectOnStartup;
    [ObservableProperty] private bool _autoReconnect;
    [ObservableProperty] private bool _reconnectAfterWake;
    [ObservableProperty] private bool _showNotifications;
    public IReadOnlyList<AccentOption> AccentOptions { get; } =
        [new(AppAccent.Blue, "吉大蓝"), new(AppAccent.Teal, "青绿"), new(AppAccent.Violet, "紫罗兰")];
    [ObservableProperty] private AccentOption _selectedAccentOption;
    [ObservableProperty] private bool _compactHome;
    [ObservableProperty] private bool _showTraySpeed;
    [ObservableProperty] private bool _quietInFullScreen;
    [ObservableProperty] private bool _enableWindowHotkey;
    [ObservableProperty] private ThemeOption _selectedThemeOption;
    [ObservableProperty] private RetentionOption _selectedRetentionOption;
    [ObservableProperty] private int _historyRetentionDays;
    [ObservableProperty] private WiredAdapterInfo? _selectedAdapter;
    [ObservableProperty] private bool _isSavedAdapterMissing;
    [ObservableProperty] private bool _needsAdapterChoice;
    [ObservableProperty] private string _editionText = string.Empty;
    [ObservableProperty] private string _dataDirectoryText = string.Empty;
    [ObservableProperty] private string _profileIdText = string.Empty;
    [ObservableProperty] private string _healthSummaryText = string.Empty;

    [RelayCommand]
    private void RefreshAdapters()
    {
        _initializing = true;
        LoadAdapters();
        _initializing = false;
        _snackbar.Show("已刷新网卡列表", $"共发现 {Adapters.Count} 个物理有线网卡候选。", ControlAppearance.Secondary,
            new SymbolIcon(SymbolRegular.ArrowSync24), TimeSpan.FromSeconds(2));
    }

    [RelayCommand]
    private void OpenLogFolder() => OpenDirectory(_paths.LogDirectory);

    [RelayCommand]
    private void OpenDataFolder() => OpenDirectory(_paths.DataDirectory);

    [RelayCommand]
    private void RefreshHealthSummary()
    {
        using var proc = Process.GetCurrentProcess();
        var privateMb = proc.PrivateMemorySize64 / (1024.0 * 1024.0);
        var recoverNote = _settingsStore.WasRecoveredFromBackup ? "（已从 .bak 恢复）" : "正常";
        HealthSummaryText = _coordinator is Services.DesktopClient client
            ? $"后台私有内存 {client.State.AgentPrivateBytes / 1048576d:0.0} MiB · 工作集 {client.State.AgentWorkingSet / 1048576d:0.0} MiB\n界面私有内存 {privateMb:0.0} MiB · 配置{recoverNote}"
            : $"私有内存 {privateMb:0.0} MiB · 窗口存活 {_windowManager.AliveWindowCount} · 配置{recoverNote}";
    }

    [RelayCommand]
    private async Task BackupDatabaseAsync()
    {
        var dlg = new Microsoft.Win32.SaveFileDialog
        {
            Title = "备份本地历史数据库",
            Filter = "SQLite 数据库 (*.db)|*.db",
            FileName = $"jluconnect-history-{DateTime.Now:yyyyMMdd-HHmmss}.db"
        };
        if (dlg.ShowDialog() != true) return;

        try
        {
            await _historyRepository.BackupToAsync(dlg.FileName);
            _snackbar.Show("备份成功", System.IO.Path.GetFileName(dlg.FileName), ControlAppearance.Success,
                new SymbolIcon(SymbolRegular.Save24), TimeSpan.FromSeconds(3));
        }
        catch (Exception ex)
        {
            _snackbar.Show("备份失败", ex.Message, ControlAppearance.Danger,
                new SymbolIcon(SymbolRegular.ErrorCircle24), TimeSpan.FromSeconds(3));
        }
    }

    [RelayCommand]
    private async Task ClearHistoryAsync()
    {
        var confirm = System.Windows.MessageBox.Show(
            "确定要清空全部本地流量、连接质量和事件记录吗？此操作无法撤销。",
            "清空历史记录",
            System.Windows.MessageBoxButton.YesNo,
            System.Windows.MessageBoxImage.Question);
        if (confirm != System.Windows.MessageBoxResult.Yes) return;

        await _historyRepository.ClearAllAsync();
        _snackbar.Show("已清空", "本地历史数据已清除。", ControlAppearance.Success,
            new SymbolIcon(SymbolRegular.Delete24), TimeSpan.FromSeconds(2.5));
    }

    private void OpenDirectory(string dir)
    {
        try
        {
            System.IO.Directory.CreateDirectory(dir);
            Process.Start(new ProcessStartInfo(dir) { UseShellExecute = true });
        }
        catch (Exception ex)
        {
            _snackbar.Show("打开失败", ex.Message, ControlAppearance.Danger,
                new SymbolIcon(SymbolRegular.ErrorCircle24), TimeSpan.FromSeconds(3));
        }
    }

    partial void OnAutoStartChanged(bool value)
    {
        if (_initializing) return;
        try
        {
            _autoStartService.SetEnabled(value);
            _ = _settingsStore.UpdateAsync(s => s with { AutoStart = value });
            _snackbar.Show("开机自启", value ? "已启用开机静默启动到托盘。" : "已关闭开机自启。",
                ControlAppearance.Secondary, new SymbolIcon(SymbolRegular.Power24), TimeSpan.FromSeconds(2));
        }
        catch (Exception ex)
        {
            _initializing = true;
            AutoStart = _autoStartService.IsEnabled();
            _initializing = false;
            _snackbar.Show("设置失败", ex.Message, ControlAppearance.Danger,
                new SymbolIcon(SymbolRegular.ErrorCircle24), TimeSpan.FromSeconds(3));
        }
    }

    partial void OnStartMinimizedToTrayChanged(bool value) => SaveToggle(s => s with { StartMinimizedToTray = value });
    partial void OnAutoConnectOnStartupChanged(bool value) => SaveToggle(s => s with { AutoConnectOnStartup = value });
    partial void OnAutoReconnectChanged(bool value)
    {
        if (!_initializing) _ = SaveAutoReconnectAsync(value);
    }

    private async Task SaveAutoReconnectAsync(bool enabled)
    {
        try { await _coordinator.SetAutoReconnectAsync(enabled); }
        catch (Exception ex)
        {
            _initializing = true;
            AutoReconnect = _settingsStore.Current.AutoReconnect;
            _initializing = false;
            _snackbar.Show("自动重连设置未保存", ex.Message, ControlAppearance.Danger,
                new SymbolIcon(SymbolRegular.ErrorCircle24), TimeSpan.FromSeconds(3));
        }
    }
    partial void OnReconnectAfterWakeChanged(bool value) => SaveToggle(s => s with { ReconnectAfterWake = value });
    partial void OnQuietInFullScreenChanged(bool value) => SaveToggle(s => s with { QuietInFullScreen = value });
    partial void OnShowTraySpeedChanged(bool value) => SaveToggle(s => s with { ShowTraySpeed = value });
    partial void OnEnableWindowHotkeyChanged(bool value) => SaveToggle(s => s with { EnableWindowHotkey = value });
    partial void OnShowNotificationsChanged(bool value) => SaveToggle(s => s with { ShowNotifications = value });

    partial void OnHistoryRetentionDaysChanged(int value) =>
        SaveToggle(s => s with { HistoryRetentionDays = Math.Clamp(value, 1, 365) });

    partial void OnCompactHomeChanged(bool value) => SaveToggle(s => s with { CompactHome = value });

    partial void OnSelectedAccentOptionChanged(AccentOption value)
    {
        if (_initializing || value is null) return;
        AppThemeService.Apply(SelectedThemeOption.Mode, value.Color);
        SaveToggle(s => s with { Accent = value.Color });
    }

    partial void OnSelectedThemeOptionChanged(ThemeOption value)
    {
        if (_initializing || value is null) return;
        AppThemeService.Apply(value.Mode, SelectedAccentOption.Color);
        SaveToggle(s => s with { ThemeMode = value.Mode });
    }

    partial void OnSelectedRetentionOptionChanged(RetentionOption value)
    {
        if (_initializing || value is null) return;
        HistoryRetentionDays = value.Days;
        _ = PruneAndNotifyAsync(value.Days);
    }

    private async Task PruneAndNotifyAsync(int days)
    {
        await _historyRepository.PruneOlderThanAsync(days);
        _snackbar.Show("已更新保留周期", $"本地历史将保留最近 {days} 天。", ControlAppearance.Secondary,
            new SymbolIcon(SymbolRegular.Database24), TimeSpan.FromSeconds(2));
    }

    partial void OnSelectedAdapterChanged(WiredAdapterInfo? value)
    {
        if (_initializing || value is null) return;
        IsSavedAdapterMissing = false;
        NeedsAdapterChoice = false;
        _ = SaveAdapterAndNotifyAsync(value);
    }

    private async Task SaveAdapterAndNotifyAsync(WiredAdapterInfo adapter)
    {
        await _settingsStore.UpdateAsync(s => s with { SelectedAdapterGuid = adapter.Guid });
        _monitor.RefreshAdapterSelection();
        await _coordinator.HandleAdapterSelectionChangedAsync();
        _snackbar.Show("已切换网卡", $"当前绑定：{adapter.Name}", ControlAppearance.Success,
            new SymbolIcon(SymbolRegular.CheckmarkCircle24), TimeSpan.FromSeconds(2.5));
    }

    private async void SaveToggle(Func<AppSettings, AppSettings> updater)
    {
        if (_initializing) return;
        try { await _settingsStore.UpdateAsync(updater); }
        catch (Exception ex) when (ex is System.IO.IOException or UnauthorizedAccessException or OperationCanceledException)
        {
            _snackbar.Show("设置未保存", "请重新打开窗口，检查后台和数据目录。", ControlAppearance.Danger,
                new SymbolIcon(SymbolRegular.Warning24), TimeSpan.FromSeconds(4));
        }
    }

    private void LoadAdapters()
    {
        Adapters.Clear();
        var list = _adapterService.GetWiredCandidates(includeVirtual: false);
        foreach (var item in list)
        {
            Adapters.Add(item);
        }

        var saved = _settingsStore.Current.SelectedAdapterGuid;
        var resolved = _adapterService.ResolveSelectedAdapter(saved, out var missing);
        IsSavedAdapterMissing = missing;
        NeedsAdapterChoice = !missing && resolved is null && list.Count > 1;
        SelectedAdapter = resolved is null
            ? null
            : Adapters.FirstOrDefault(a => string.Equals(a.Guid, resolved.Guid, StringComparison.OrdinalIgnoreCase));
    }
}
