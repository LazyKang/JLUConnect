using System.IO;
using JLUConnect.Core.Connection;
using JLUConnect.Infrastructure.Auth;
using JLUConnect.Infrastructure.Network;
using JLUConnect.Infrastructure.Windows;
using JLUConnect.Infrastructure.Credentials;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using JLUConnect.App.ViewModels;
using Drawing = System.Drawing;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Threading;
using JLUConnect.App.Services;
using JLUConnect.App.Views;
using JLUConnect.Core.Auth;
using JLUConnect.Core.Interfaces;
using JLUConnect.Core.Models;
using JLUConnect.Infrastructure.Storage;
using Microsoft.Extensions.DependencyInjection;
using Xunit;

namespace JLUConnect.Desktop.Tests;

public sealed class WindowTests
{
    [Fact]
    public void RecoveryTimingSkipsPlannedDisconnectionsAndCountsRetries()
    {
        var t = DateTimeOffset.UtcNow;
        ConnectionEventRecord E(int seconds, string type) => new(t.AddSeconds(seconds), type, "", null, null, null);
        var summary = TrafficViewModel.DescribeLastRecovery([E(21,"Connected"), E(10,"Retry"), E(6,"Retry"),
            E(3,"NetworkLost"), E(0,"Connected")]);
        Assert.Contains("18 秒", summary);
        Assert.Contains("自动重试 2 次", summary);
        foreach (var cause in new[] { "Disconnect", "ModeChanged", "Suspend", "AdapterChanged" })
            Assert.Contains("未记录", TrafficViewModel.DescribeLastRecovery([E(20,"Connected"), E(7,cause),
                E(2,"Failure"), E(0,"Connected")]));
    }

    // Keep crashes noninteractive only in this test process. VSTest still receives
    // the exception and a nonzero exit code, even when nobody can dismiss a dialog.
    [DllImport("kernel32.dll")]
    private static extern uint GetErrorMode();
    [DllImport("kernel32.dll")]
    private static extern uint SetErrorMode(uint mode);

    // No production startup, system tray, pipe, account access or network probes.
    [Fact]
    public async Task Desktop_ResolvesAndLaysOutFivePagesInFreshScopes()
    {
        const uint noFaultDialog = 0x0002;
        if (string.Equals(Path.GetFileName(Environment.ProcessPath), "testhost.exe", StringComparison.OrdinalIgnoreCase))
            SetErrorMode(GetErrorMode() | noFaultDialog);

        var finished = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var thread = new Thread(() =>
        {
            var dispatcher = Dispatcher.CurrentDispatcher;
            Exception? failure = null;
            // STA alone does not install WPF's synchronization context. Run the commands
            // in a real dispatcher frame so async CanExecuteChanged reaches the UI thread.
            dispatcher.UnhandledException += (_, e) =>
            {
                failure ??= e.Exception;
                e.Handled = true; // Report it as a test failure after dispatcher shutdown.
            };
            dispatcher.BeginInvoke(new Action(async () =>
            {
                try { await CheckWindowAsync(); }
                catch (Exception ex) { failure ??= ex; }
                finally
                {
                    if (!dispatcher.HasShutdownStarted)
                        dispatcher.BeginInvokeShutdown(DispatcherPriority.ApplicationIdle);
                }
            }));
            try { Dispatcher.Run(); }
            catch (Exception ex) { failure ??= ex; }
            if (failure is null) finished.TrySetResult();
            else finished.TrySetException(failure);
        }) { IsBackground = true };
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();
        await finished.Task.WaitAsync(TimeSpan.FromSeconds(25));
    }

    [Theory]
    [InlineData(0, 0, 1920, 1040, 1900, 1060, 1.0)]
    [InlineData(-2560, -160, 2560, 1400, -110, 1250, 1.5)]
    [InlineData(1920, -1000, 1920, 1000, 1930, -1020, 2.0)]
    [InlineData(-1366, 60, 1366, 708, -1400, 379, 1.25)]
    public void MiniWindow_FitsTaskbarMonitor(int x, int y, int w, int h, int cx, int cy, double scale)
    {
        var area = new Drawing.Rectangle(x, y, w, h);
        var width = (int)Math.Ceiling(368 * scale);
        var height = (int)Math.Ceiling(312 * scale);
        var pos = MiniWindow.Position(area, new Drawing.Point(cx, cy), width, height, 4);
        Assert.True(area.Contains(new Drawing.Rectangle(pos.X, pos.Y, width, height)));
    }

    [MethodImpl(MethodImplOptions.NoInlining)]
    private static WeakReference CheckMini(IServiceProvider root, Application app, string? preview)
    {
        using var scope = root.CreateScope();
        var mini = scope.ServiceProvider.GetRequiredService<MiniWindow>();
        var vm = scope.ServiceProvider.GetRequiredService<HomeViewModel>();
        Assert.Same(vm, mini.DataContext);
        Assert.False(mini.ShowInTaskbar);
        var content = (FrameworkElement)mini.Content;
        content.DataContext = vm;
        Arrange(content, (int)mini.Width, (int)mini.Height);
        if (preview is not null)
        {
            FillExample(vm);
            Render(content, 368, 312, $"panel-{preview}");
        }
        mini.Close();
        app.MainWindow = null;
        return new WeakReference(vm);
    }

    private static void Arrange(FrameworkElement element, int width, int height)
    {
        element.Measure(new Size(width, height));
        element.Arrange(new Rect(0, 0, width, height));
        element.UpdateLayout();
        element.Dispatcher.Invoke(() => { }, DispatcherPriority.ApplicationIdle);
    }

    // Only used by the opt-in screenshots. No account or host data is used.
    private static void FillExample(HomeViewModel vm)
    {
        vm.IsSimulation = true;
        vm.StateTitle = "模拟会话在线";
        vm.StateIcon = Wpf.Ui.Controls.SymbolRegular.CheckmarkCircle24;
        vm.ShowInlineLogin = false;
        vm.SessionLine = "在线时长   01:23:45";
        vm.PrimaryButtonText = "断开连接";
        vm.IsConnectedOrConnecting = true;
        vm.DownloadSpeedText = "3.2 MB/s";
        vm.UploadSpeedText = "416 KB/s";
        vm.WiredLinkText = "已连接 · 1 Gbps";
        vm.AuthSessionText = "模拟在线";
        vm.InternetProbeText = "可达 · 22 ms";
        vm.WiredLinkDotHex = vm.AuthSessionDotHex = vm.InternetProbeDotHex = "#1EBC84";
        vm.HeartbeatRttText = "12 ms";
        vm.AdapterNameText = "以太网";
        var now = DateTimeOffset.UtcNow;
        vm.Samples = Enumerable.Range(0, 61).Select(i => new TrafficSample(now.AddSeconds(i-60),
            (1.68 + Math.Cos(i*.43)*.74 + Math.Sin(i*.16)*.62 + Math.Sin(i*.99)*.29 + (i>38 ? .94 : 0)) * 1048576,
            (312 + Math.Cos(i*.63)*102 + Math.Sin(i*.21)*145) * 1024, 0, 0, "DEMO")).ToList();
    }

    private static void Render(FrameworkElement element, int width, int height, string name)
    {
        var folder = Environment.GetEnvironmentVariable("JLU_PREVIEW_DIR");
        if (string.IsNullOrEmpty(folder)) return;
        Directory.CreateDirectory(folder);
        Arrange(element, width, height);
        var bitmap = new RenderTargetBitmap(width, height, 96, 96, PixelFormats.Pbgra32);
        bitmap.Render(element);
        var encoder = new PngBitmapEncoder();
        encoder.Frames.Add(BitmapFrame.Create(bitmap));
        using var output = File.Create(Path.Combine(folder, name + ".png"));
        encoder.Save(output);
    }

    private static async Task CheckWindowAsync()
    {
        Assert.IsType<DispatcherSynchronizationContext>(SynchronizationContext.Current);
        var folder = Directory.CreateTempSubdirectory("JluDesktopTest-");
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        app.Resources = new ResourceDictionary
        {
            Source = new Uri("/JLUConnect.App;component/AppResources.xaml", UriKind.Relative)
        };
        var services = new ServiceCollection();
        services.AddLogging();
        var paths = new AppPaths(folder.FullName, folder.FullName);
        services.AddSingleton<IAppPaths>(paths);
        services.AddSingleton<ISettingsStore, JsonSettingsStore>();
        services.AddSingleton<ICredentialStore, WindowsCredentialStore>();
        services.AddSingleton<IHistoryRepository, SqliteHistoryRepository>();
        services.AddSingleton<INetworkAdapterService, WindowsNetworkAdapterService>();
        services.AddSingleton<IPortDiagnosticsService, WindowsPortDiagnosticsService>();
        services.AddSingleton<IConnectivityProbeService, BoundConnectivityProbeService>();
        services.AddSingleton<IAutoStartService, RegistryAutoStartService>();
        services.AddSingleton<JluDrcomAuthProvider>();
        services.AddSingleton<MockAuthProvider>();
        services.AddSingleton<DelegatingAuthProvider>();
        services.AddSingleton<IAuthenticationProvider>(sp => sp.GetRequiredService<DelegatingAuthProvider>());
        services.AddSingleton<IDiagnosticService, DiagnosticService>();
        services.AddSingleton<NetworkMonitorService>();
        services.AddSingleton<INetworkMonitorService>(sp => sp.GetRequiredService<NetworkMonitorService>());
        services.AddSingleton<ISessionCoordinator, SessionCoordinator>();
        App.App.RegisterViews(services);
        services.AddSingleton<ICredentialStore>(new EmptyStore());
        services.AddSingleton<IAutoStartService>(new NoStartup());
        services.AddSingleton<IAuthenticationProvider, MockAuthProvider>();
        services.AddSingleton<INetworkAdapterService>(new TestAdapter());
        var root = services.BuildServiceProvider(new ServiceProviderOptions { ValidateScopes = true, ValidateOnBuild = true });
        try
        {
            await root.GetRequiredService<IHistoryRepository>().InitializeAsync();
            var current = root.GetRequiredService<ISessionCoordinator>().Snapshot;
            Assert.False(TrafficViewModel.RequiresHistoryRefresh(current,
                current with { LastHeartbeatRtt = TimeSpan.FromMilliseconds(12) }));
            Assert.True(TrafficViewModel.RequiresHistoryRefresh(current,
                current with { SessionId = Guid.NewGuid() }));
            foreach (var theme in new[] { AppThemeMode.Light, AppThemeMode.Dark })
            {
                AppThemeService.Apply(theme);
                using var scope = root.CreateScope();
                var sp = scope.ServiceProvider;
                var window = sp.GetRequiredService<MainWindow>();
                try
                {
                    foreach (var page in new Page[] {
                        sp.GetRequiredService<HomePage>(), sp.GetRequiredService<TrafficPage>(),
                        sp.GetRequiredService<DiagnosticPage>(), sp.GetRequiredService<AccountPage>(),
                        sp.GetRequiredService<SettingsPage>() })
                    {
                        Assert.NotNull(page.DataContext);
                        page.Measure(new Size(780, 600));
                        page.Arrange(new Rect(0, 0, 780, 600));
                        page.UpdateLayout();
                        Assert.True(page.ActualWidth > 0);
                    }
                    app.Dispatcher.Invoke(() => { }, DispatcherPriority.ApplicationIdle);
                    var home = sp.GetRequiredService<HomePage>();
                    var vm = sp.GetRequiredService<HomeViewModel>();
                    Assert.Same(vm, home.DataContext);
                    Assert.False(vm.IsOnline);
                    if (!string.IsNullOrEmpty(Environment.GetEnvironmentVariable("JLU_PREVIEW_DIR")))
                    {
                        vm.IsSimulation = false;
                        vm.ShowInlineLogin = true;
                        vm.SessionLine = "使用吉大邮箱账号连接有线网络";
                        Render(home, 780, 850, $"login-{theme}");
                        FillExample(vm);
                        Render(home, 780, 712, $"home-{theme}");
                        vm.CompactHome = true;
                        Render(home, 590, 580, $"compact-{theme}");
                        var trafficPage = sp.GetRequiredService<TrafficPage>();
                        var traffic = (TrafficViewModel)trafficPage.DataContext;
                        var slots = Enumerable.Range(0,24).Select(i => new QualitySlot(DateTimeOffset.UtcNow.AddHours(i-23),
                            180, i == 7 || i == 15 ? 2 : 0, (new[] { 11, 12, 9, 11, 14, 12, 13, 32, 21, 17, 10, 8, 9, 12, 15, 27, 16, 14, 12, 15, 17, 15, 12, 11 })[i]*180, 179, 360)).ToArray();
                        traffic.ShowQuality(slots, true);
                        traffic.LastUpdatedText = "界面预览 · 以下为模拟数据";
                        traffic.SessionTotalText = "1.2 GB";
                        traffic.SessionBreakdownText = "↓ 1.0 GB  ·  ↑ 0.2 GB";
                        traffic.TodayTotalText = "3.6 GB";
                        traffic.TodayBreakdownText = "↓ 3.0 GB  ·  ↑ 0.6 GB";
                        traffic.WeekTotalText = "25.2 GB";
                        traffic.WeekBreakdownText = "↓ 21 GB  ·  ↑ 4.2 GB";
                        traffic.DailySummaries = new[] { 2, 4, 3, 1, 6, 2, 3 }.Select((n,i) =>
                            new DailyTrafficSummary(DateOnly.FromDateTime(DateTime.Today).AddDays(i-6),
                                n * 1073741824L, n * 1073741824L / 5)).ToArray();
                        var now = DateTimeOffset.Now.AddMinutes(-20);
                        ConnectionEventRecord Ev(int sec, string kind, string detail) =>
                            new(now.AddSeconds(sec), kind, "", null, null, detail);
                        ConnectionEventRecord[] recent = [Ev(12,"Connected","Simulated"),
                            Ev(9,"Retry","第 1 次自动重试"), Ev(0,"NetworkLost","有线链路断开"), Ev(-4000,"Connected","Simulated")];
                        traffic.LastRecovery = TrafficViewModel.DescribeLastRecovery(recent);
                        traffic.Events.Clear();
                        foreach (var ev in recent) traffic.Events.Add(TrafficViewModel.MapEventRow(ev));
                        traffic.HasEvents = true;
                        Render(trafficPage, 780, 892, $"quality-{theme}");
                    }
                }
                finally
                {
                    window.CleanupSubscriptions();
                    window.Close();
                    app.MainWindow = null;
                }
                CheckMini(root, app, theme.ToString());
            }
            await CheckSharedSessionAsync(root, app);
            var refs = Enumerable.Range(0, 30).Select(_ => CheckMini(root, app, null)).ToArray();
            for (int i = 0; i < 3; i++)
            {
                app.Dispatcher.Invoke(() => { }, DispatcherPriority.ApplicationIdle);
                GC.Collect();
                GC.WaitForPendingFinalizers();
            }
            Assert.DoesNotContain(refs, r => r.IsAlive);
        }
        finally
        {
            await root.DisposeAsync();
            app.Shutdown();
            Microsoft.Data.Sqlite.SqliteConnection.ClearAllPools();
            folder.Delete(recursive: true);
        }
    }

    private sealed class TestAdapter : INetworkAdapterService
    {
        private static readonly WiredAdapterInfo Device = new("DEMO", "以太网", "Example", null, true, true,
            false, 1000000000, "192.0.2.33", null, null, null);
        public IReadOnlyList<WiredAdapterInfo> GetWiredCandidates(bool includeVirtual = false) => [Device];
        public WiredAdapterInfo ResolveSelectedAdapter(string? savedGuid, out bool missing)
        {
            missing = false;
            return Device;
        }
    }

    private static async Task CheckSharedSessionAsync(IServiceProvider root, Application app)
    {
        var coordinator = root.GetRequiredService<ISessionCoordinator>();
        var provider = Assert.IsType<MockAuthProvider>(root.GetRequiredService<IAuthenticationProvider>());
        await coordinator.InitializeAsync().WaitAsync(TimeSpan.FromSeconds(3));
        Assert.True(app.Dispatcher.CheckAccess());
        Assert.IsType<DispatcherSynchronizationContext>(SynchronizationContext.Current);
        using var desktop = root.CreateScope();
        var home = desktop.ServiceProvider.GetRequiredService<HomeViewModel>();
        using var popup = root.CreateScope();
        var mini = popup.ServiceProvider.GetRequiredService<MiniWindow>();
        var compact = Assert.IsType<HomeViewModel>(mini.DataContext);
        Assert.NotSame(home, compact);
        Assert.True(compact.IsSimulation);
        Assert.False(compact.ShowInlineLogin);
        var notifications = new System.Collections.Concurrent.ConcurrentQueue<bool>();
        compact.ToggleConnectionCommand.CanExecuteChanged += (_, _) => notifications.Enqueue(app.Dispatcher.CheckAccess());
        home.ToggleConnectionCommand.CanExecuteChanged += (_, _) => notifications.Enqueue(app.Dispatcher.CheckAccess());
        async Task WaitForBothAsync(bool online)
        {
            var until = Environment.TickCount64 + 4000;
            while (Environment.TickCount64 < until && (home.IsOnline != online || compact.IsOnline != online))
                await Task.Delay(10);
            await Dispatcher.Yield(DispatcherPriority.ApplicationIdle);
            Assert.Equal(online, home.IsOnline);
            Assert.Equal(online, compact.IsOnline);
        }
        try
        {
            await compact.ToggleConnectionCommand.ExecuteAsync(null);
            await WaitForBothAsync(true);
            Assert.Equal(1, provider.LoginCallCount);
            Assert.Equal("断开连接", home.PrimaryButtonText);
            Assert.Equal("模拟会话在线", compact.StateTitle);
            await home.ToggleConnectionCommand.ExecuteAsync(null);
            await WaitForBothAsync(false);
            Assert.True(notifications.Count >= 2);
            Assert.All(notifications, calledOnUiThread => Assert.True(calledOnUiThread));
            Assert.Equal(1, provider.LogoutCallCount);
            Assert.Equal(0, provider.ActiveSessionsCount);
            Assert.Equal("模拟连接", compact.PrimaryButtonText);
        }
        finally { mini.Close(); app.MainWindow = null; }
    }

    private sealed class NoStartup : IAutoStartService
    {
        public bool IsEnabled() => false;
        public void SetEnabled(bool enabled) => throw new InvalidOperationException();
    }

    private sealed class EmptyStore : ICredentialStore
    {
        public bool HasCredential(string key) => false;
        public bool HasPersistentCredential(string key) => false;
        public SavedCredentialInfo? Read(string key) => null;
        public void Save(string key, string name, string password) => throw new InvalidOperationException();
        public void SaveSessionOnly(string key, string name, string password) => throw new InvalidOperationException();
        public void ClearSessionOnly(string key) { }
        public void Delete(string key) => throw new InvalidOperationException();
    }
}
