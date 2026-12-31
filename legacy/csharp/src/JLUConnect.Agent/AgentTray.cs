using System.Runtime.InteropServices;
using JLUConnect.Core.Auth;
using JLUConnect.Core.Interfaces;
using JLUConnect.Core.Models;
using JLUConnect.Infrastructure.Ipc;
using JLUConnect.Infrastructure.Storage;
using Microsoft.Extensions.Logging;
using Microsoft.Win32;
using Serilog;

namespace JLUConnect.Agent;

internal sealed class AgentTray : ApplicationContext
{
    private readonly IAppPaths _paths;
    private readonly AgentRuntime _runtime;
    private readonly DesktopHost _desktop;
    private readonly TrayIconHost _tray;
    private readonly NamedPipeIpcServer _ipc;
    private readonly TrayDispatcher _dispatcher;
    private readonly System.Windows.Forms.Timer _clock = new() { Interval = 60_000 };
    private bool _closing;
    private bool _disposed;
    private DateOnly? _reminded;
    public string? RestartEntry { get; private set; }

    public AgentTray(IAppPaths paths, AgentRuntime runtime, ILoggerFactory logger)
    {
        _paths = paths;
        _runtime = runtime;
        _desktop = new DesktopHost(runtime);
        _dispatcher = new TrayDispatcher(ShowMainWindow);
        _ = _dispatcher.Handle;
        _tray = new TrayIconHost(
            onOpenWindow: ShowMainWindow,
            onOpenMini: () => _desktop.Open("mini"),
            onConnect: () =>
            {
                if (!_runtime.CanConnect) _desktop.Open("login");
                else _ = _runtime.Coordinator.ConnectAsync(true);
            },
            onDisconnect: () => _ = _runtime.Coordinator.DisconnectAsync(true),
            onReconnect: Reconnect,
            updateAvailable: () => LocalInstallation.PendingEntry(paths.BaseDirectory, paths.IsPortable) is not null,
            onRestart: Restart, onExit: Exit);
        _ipc = new NamedPipeIpcServer(IpcProtocol.BuildPipeName(), paths.ProfileId, paths.IsPortable ? "便携版" : "安装版",
            (req, ct) => runtime.HandlePublicAsync(req, ct, () => _dispatcher.InvokeAsync(ShowMainWindow, ct)),
            logger.CreateLogger<NamedPipeIpcServer>());
        _desktop.LaunchFailed += ViewFailed;
        _runtime.PreferencesChanged += ApplyPreferences;
        runtime.Coordinator.SnapshotChanged += OnSnapshot;
        runtime.Coordinator.NotificationRaised += Notify;
        runtime.Monitor.SampleCollected += OnSample;
        SystemEvents.PowerModeChanged += PowerChanged;
        SystemEvents.SessionEnding += SessionEnding;
        SystemEvents.UserPreferenceChanged += ThemeChanged;
        _clock.Tick += (_, _) => CheckReminder();
        _clock.Start();
        _tray.UpdateSnapshot(runtime.Coordinator.Snapshot);
        ApplyPreferences();
        _ipc.Start();
    }

    public void ShowMainWindow() { if (!_closing) _desktop.Open(); }

    private void Dispatch(Action action)
    {
        if (_closing || _dispatcher.IsDisposed) return;
        try { _dispatcher.BeginInvoke(() => { if (!_closing) action(); }); }
        catch (InvalidOperationException) when (_closing || _dispatcher.IsDisposed) { }
    }

    private void ViewFailed() => Dispatch(() => _tray.ShowBalloon("窗口未能打开",
        "后台仍在运行。请双击托盘图标重新打开，或检查版本目录。", NotificationSeverity.Warning));

    private async void Reconnect()
    {
        if (_runtime.Coordinator.Snapshot.State != SessionState.Connected) return;
        if (MessageBox.Show("本次操作会断开当前会话并重新连接。临时登录需要再次输入账号。是否继续？",
            "吉连 · 重新连接", MessageBoxButtons.YesNo, MessageBoxIcon.Question, MessageBoxDefaultButton.Button2) != DialogResult.Yes) return;
        try
        {
            await _runtime.Coordinator.DisconnectAsync(true);
            if (!_runtime.CanConnect) _desktop.Open("login");
            else await _runtime.Coordinator.ConnectAsync(true);
        }
        catch (Exception) { _tray.ShowBalloon("重新连接失败", "请打开主窗口检查连接状态。", NotificationSeverity.Warning); }
    }

    private void OnSnapshot(object? sender, SessionSnapshot e) => Dispatch(() => _tray.UpdateSnapshot(e));
    private void OnSample(object? sender, TrafficSample e)
    {
        if (_runtime.Settings.Current.ShowTraySpeed) Dispatch(() => _tray.UpdateSpeed(e));
    }

    [DllImport("shell32.dll")]
    private static extern int SHQueryUserNotificationState(out int state);
    private bool Quiet => _runtime.Settings.Current.QuietInFullScreen &&
        SHQueryUserNotificationState(out var state) == 0 && state is 2 or 3 or 4;
    private void Notify(object? sender, CoordinatorNotification n) => Dispatch(() =>
    {
        if (!Quiet) _tray.ShowBalloon(n.Title, n.Message, n.Severity);
    });

    private void ApplyPreferences() => Dispatch(() =>
    {
        var cfg = _runtime.Settings.Current;
        var dark = cfg.ThemeMode == AppThemeMode.Dark || (cfg.ThemeMode == AppThemeMode.System &&
            Registry.GetValue(@"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
                "AppsUseLightTheme", 1) is 0);
        _tray.ApplyTheme(dark);
        _tray.UpdateSpeed(cfg.ShowTraySpeed ? _runtime.Monitor.LatestSample : null);
        if (!_dispatcher.SetHotkey(cfg.EnableWindowHotkey))
            _tray.ShowBalloon("快捷键已被占用", "Ctrl + Alt + J 不可用，仍可双击托盘打开窗口。", NotificationSeverity.Warning);
        CheckReminder();
    });

    private void CheckReminder()
    {
        var cfg = _runtime.Settings.Current;
        var today = DateOnly.FromDateTime(DateTime.Today);
        if (!cfg.ShowNotifications || cfg.RenewalReminderDate is not DateOnly date || date > today ||
            _reminded == today || Quiet) return;
        _reminded = today;
        _tray.ShowBalloon("校园网续费提醒", $"你设置的提醒日期为 {date:MM月dd日}，请到校方自助服务核对套餐。",
            NotificationSeverity.Info);
    }
    private void ThemeChanged(object sender, UserPreferenceChangedEventArgs e) => ApplyPreferences();
    private void PowerChanged(object sender, PowerModeChangedEventArgs e)
    {
        if (e.Mode is PowerModes.Resume or PowerModes.Suspend) _ = PowerAsync(e.Mode == PowerModes.Resume);
    }
    private void SessionEnding(object sender, SessionEndingEventArgs e)
    {
        // Give the running session a bounded opportunity to sign out while Windows is ending this session.
        if (!e.Cancel && !_closing) PowerAsync(false).GetAwaiter().GetResult();
    }
    private async Task PowerAsync(bool resume)
    {
        if (_closing) return;
        try
        {
            if (resume) await _runtime.Coordinator.HandleResumeAsync().ConfigureAwait(false);
            else await _runtime.Coordinator.HandleSuspendOrShutdownAsync(TimeSpan.FromSeconds(1))
                .WaitAsync(TimeSpan.FromMilliseconds(1200)).ConfigureAwait(false);
        }
        catch (Exception ex) { Log.Warning("Power transition interrupted ({Reason})", ex.GetType().Name); }
    }

    private void Restart()
    {
        var entry = LocalInstallation.PendingEntry(_paths.BaseDirectory, _paths.IsPortable);
        if (entry is null || _closing) return;
        if (_runtime.Coordinator.Snapshot.State is not (SessionState.Disconnected or SessionState.Paused) &&
            MessageBox.Show("切换版本会中断当前会话并清除临时登录。现在切换吗？", "吉连 · 更新",
                MessageBoxButtons.YesNo, MessageBoxIcon.Question, MessageBoxDefaultButton.Button2) != DialogResult.Yes) return;
        RestartEntry = entry;
        Exit();
    }

    private void Exit()
    {
        if (_closing) return;
        _closing = true;
        ExitThread();
    }

    protected override void Dispose(bool disposing)
    {
        if (disposing && !_disposed)
        {
            _closing = _disposed = true;
            SystemEvents.PowerModeChanged -= PowerChanged;
            SystemEvents.SessionEnding -= SessionEnding;
            SystemEvents.UserPreferenceChanged -= ThemeChanged;
            _runtime.Coordinator.SnapshotChanged -= OnSnapshot;
            _runtime.Coordinator.NotificationRaised -= Notify;
            _runtime.Monitor.SampleCollected -= OnSample;
            _runtime.PreferencesChanged -= ApplyPreferences;
            _clock.Dispose();
            _tray.Dispose();
            _ipc.DisposeAsync().AsTask().GetAwaiter().GetResult();
            _desktop.DisposeAsync().AsTask().GetAwaiter().GetResult();
            _dispatcher.Dispose();
        }
        base.Dispose(disposing);
    }

    private sealed class TrayDispatcher(Action show) : Control
    {
        private bool _registered;
        [DllImport("user32.dll")] private static extern bool RegisterHotKey(IntPtr target, int id, uint flags, uint key);
        [DllImport("user32.dll")] private static extern bool UnregisterHotKey(IntPtr target, int id);
        internal bool SetHotkey(bool enable)
        {
            if (enable == _registered) return true;
            if (_registered) UnregisterHotKey(Handle, 1);
            _registered = enable && RegisterHotKey(Handle, 1, 0x4003, (uint)Keys.J);
            return _registered == enable;
        }
        protected override void WndProc(ref Message m)
        {
            if (m.Msg == 0x0312 && m.WParam == 1) show();
            base.WndProc(ref m);
        }
        protected override void Dispose(bool disposing)
        {
            if (disposing && _registered) SetHotkey(false);
            base.Dispose(disposing);
        }
    }
}
