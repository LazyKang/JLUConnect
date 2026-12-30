using System.Diagnostics;
using System.IO;
using System.Windows;
using System.Windows.Threading;
using JLUConnect.App.Services;
using JLUConnect.App.ViewModels;
using JLUConnect.App.Views;
using JLUConnect.Core.Interfaces;
using JLUConnect.Core.Models;
using JLUConnect.Infrastructure.Ipc;
using JLUConnect.Infrastructure.Network;
using JLUConnect.Infrastructure.Storage;
using JLUConnect.Infrastructure.Windows;
using Microsoft.Extensions.DependencyInjection;
using Wpf.Ui;

namespace JLUConnect.App;

public partial class App : System.Windows.Application
{
    private ServiceProvider? _services;
    private DesktopClient? _client;
    private WindowLifecycleManager? _windows;
    private bool _closing;
    private string? _checkFolder;

    internal static void RegisterViews(IServiceCollection services)
    {
        services.AddSingleton<WindowLifecycleManager>();

        // Per-window scoped services so closing MainWindow releases every view, toast presenter & viewmodel.
        services.AddScoped<ISnackbarService, SnackbarService>();
        services.AddScoped<NavigationHelper>();
        services.AddScoped<INavigationHelper>(sp => sp.GetRequiredService<NavigationHelper>());
        services.AddScoped<ShellViewModel>();
        services.AddScoped<HomeViewModel>();
        services.AddScoped<TrafficViewModel>();
        services.AddScoped<DiagnosticViewModel>();
        services.AddScoped<AccountViewModel>();
        services.AddScoped<SettingsViewModel>();
        services.AddScoped<HomePage>();
        services.AddScoped<TrafficPage>();
        services.AddScoped<DiagnosticPage>();
        services.AddScoped<AccountPage>();
        services.AddScoped<SettingsPage>();
        services.AddScoped<MainWindow>();
        services.AddScoped<MiniWindow>();
    }

    protected override void OnStartup(StartupEventArgs e)
    {
        base.OnStartup(e);
        if (e.Args is ["--check-ui"])
        {
            try
            {
                AppThemeService.Apply(AppThemeMode.Light);
                var view = new Controls.CampusView();
                view.Measure(new System.Windows.Size(360, 148));
                view.Arrange(new Rect(0, 0, 360, 148));
                Shutdown(view.ActualWidth > 0 && TryFindResource("SchoolSky") is System.Windows.Media.Brush ? 0 : 1);
            }
            catch { Shutdown(1); }
            return;
        }

        // Keep old shortcuts and launchers working. A direct start delegates to the agent.
        if (e.Args is not ["--view", var raw, var pid] || !Guid.TryParseExact(raw, "N", out var token) ||
            !int.TryParse(pid, out int parentId))
        {
            try
            {
                var start = new ProcessStartInfo(Path.Combine(AppContext.BaseDirectory, "JLUConnect.Agent.exe"))
                {
                    WorkingDirectory = AppContext.BaseDirectory, UseShellExecute = false
                };
                if (e.Args.Contains("--tray", StringComparer.OrdinalIgnoreCase)) start.ArgumentList.Add("--tray");
                using var agent = Process.Start(start) ?? throw new IOException();
                Shutdown();
            }
            catch
            {
                System.Windows.MessageBox.Show("找不到吉连后台组件，请从固定入口重新部署。", "吉连 · 无法启动");
                Shutdown(1);
            }
            return;
        }
        _ = AttachAsync(token, parentId);
    }

    private async Task AttachAsync(Guid token, int parentId)
    {
        try
        {
            using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(12));
            var wire = await DesktopWire.ConnectAsync(token, parentId, timeout.Token);
            var hello = await wire.ReceiveAsync(timeout.Token);
            if (hello.Kind != "state") throw new InvalidDataException();
            var initial = hello.As<DesktopState>();
            if (initial.Isolated) _checkFolder = Directory.CreateTempSubdirectory("JluWindowCheck-").FullName;
            var paths = new AppPaths(_checkFolder, _checkFolder);
            _client = new DesktopClient(wire, initial);
            AppThemeService.Apply(initial.Settings.ThemeMode, initial.Settings.Accent);
            var services = new ServiceCollection();
            services.AddSingleton<IAppPaths>(paths);
            services.AddSingleton<ISettingsStore>(_client);
            services.AddSingleton<ICredentialStore>(_client);
            services.AddSingleton<IHistoryRepository>(_client);
            services.AddSingleton<ISessionCoordinator>(_client);
            services.AddSingleton<INetworkMonitorService>(_client);
            services.AddSingleton<IDiagnosticService>(_client);
            services.AddSingleton<INetworkAdapterService, WindowsNetworkAdapterService>();
            services.AddSingleton<IAutoStartService, RegistryAutoStartService>();
            RegisterViews(services);
            _services = services.BuildServiceProvider(new ServiceProviderOptions { ValidateScopes = true, ValidateOnBuild = true });
            _windows = _services.GetRequiredService<WindowLifecycleManager>();
            _windows.LastWindowClosed += () => Dispatcher.InvokeAsync(() =>
            {
                if (!_windows.HasWindow) _ = FinishAsync();
            }, DispatcherPriority.ApplicationIdle);
            _client.OpenRequested += page => Dispatcher.InvokeAsync(() => Present(page));
            _client.Closed += () => Dispatcher.InvokeAsync(() => _ = FinishAsync());
            DispatcherUnhandledException += (_, args) =>
            {
                if (args.Exception is not (IOException or OperationCanceledException)) return;
                args.Handled = true;
                if (!_closing && _checkFolder is null)
                    System.Windows.MessageBox.Show("操作未完成，请重新打开窗口检查连接状态。", "吉连 · 后台未响应");
            };
            _ = Task.Run(_client.ListenAsync);
        }
        catch
        {
            // The parent reports startup failure via its tray. Never launch a second coordinator.
            await FinishAsync(2);
        }
    }

    private void Present(string page)
    {
        if (_closing || _windows is null || _client is null) return;
        if (_client.State.Isolated)
        {
            _ = VerifyChildAsync(page);
            return;
        }
        if (page == "mini") _windows.ToggleMini();
        else _windows.ShowOrActivate(page == "login" ? typeof(HomePage) : null);
    }

    // Standalone deployment check, enabled only on an authenticated private link to a synthetic session.
    private async Task VerifyChildAsync(string step)
    {
        try
        {
            using var scope = _services!.CreateScope();
            var page = scope.ServiceProvider.GetRequiredService<HomePage>();
            page.Measure(new System.Windows.Size(810, 670));
            page.Arrange(new Rect(0, 0, 810, 670));
            var vm = (HomeViewModel)page.DataContext;
            if (!vm.IsSimulation || !vm.IsOnline || page.ActualWidth < 1) throw new InvalidOperationException();
            var totals = await _client!.GetRecentEventsAsync(8);
            if (!totals.Any(item => item.EventType == "Connected")) throw new InvalidOperationException();
            var quality = await _client.GetQualityAsync(true, DateTimeOffset.UtcNow);
            if (quality.Count != 24 || quality.Sum(s => s.Received) == 0) throw new InvalidOperationException();
            var showSpeed = !_client.Current.ShowTraySpeed;
            await _client.UpdateAsync(s => s with { ShowTraySpeed = showSpeed });
            if (_client.Current.ShowTraySpeed != showSpeed) throw new InvalidOperationException();
            if (step == "drop")
            {
                // Drop the transport without a close handshake, like a lost UI process.
                Shutdown(0);
                return;
            }
            await FinishAsync();
        }
        catch { await FinishAsync(3); }
    }

    private async Task FinishAsync(int code = 0)
    {
        if (_closing) return;
        _closing = true;
        _windows?.CloseActiveWindow();
        if (_client is not null) await _client.DisposeAsync();
        if (_services is not null) await _services.DisposeAsync();
        Shutdown(code);
    }

    protected override void OnExit(ExitEventArgs e)
    {
        if (_checkFolder is not null)
        {
            try { Directory.Delete(_checkFolder, true); } catch (IOException) { }
        }
        base.OnExit(e);
    }
}
