using System.Windows;
using JLUConnect.App.Views;
using JLUConnect.Core.Interfaces;
using Microsoft.Extensions.DependencyInjection;

namespace JLUConnect.App.Services;

/// <summary>
/// Creates a fresh DI scope per MainWindow open and disposes it completely on Close
/// so zero WPF visual trees or view-model subscriptions remain pinned while hidden in tray.
/// </summary>
public sealed class WindowLifecycleManager
{
    private readonly IServiceProvider _rootProvider;
    private readonly INetworkMonitorService _networkMonitor;
    private readonly List<WeakReference<MainWindow>> _windowRefs = new();
    private IServiceScope? _activeScope;
    private MainWindow? _activeWindow;
    private MiniWindow? _mini;
    private IServiceScope? _miniScope;
    private long _lastMiniClose = -1000;

    public WindowLifecycleManager(
        IServiceProvider rootProvider,
        INetworkMonitorService networkMonitor)
    {
        _rootProvider = rootProvider;
        _networkMonitor = networkMonitor;
    }

    public event Action? LastWindowClosed;
    public bool HasWindow => _activeWindow is not null || _mini is not null;
    public int CreatedWindowCount { get; private set; }
    public int AliveWindowCount => _windowRefs.Count(r => r.TryGetTarget(out _));

    public void ToggleMini()
    {
        if (_mini is not null) { _mini.Close(); return; }
        // The taskbar may already have deactivated the popup on mouse down.
        if (Environment.TickCount64 - _lastMiniClose < 220) return;
        var scope = _rootProvider.CreateScope();
        try
        {
            var mini = scope.ServiceProvider.GetRequiredService<MiniWindow>();
            _miniScope = scope;
            _mini = mini;
            mini.Closed += MiniClosed;
            mini.OpenRequested += ShowOrActivate;
            _networkMonitor.SetWindowVisible(true);
            mini.Show();
            mini.Activate();
        }
        catch
        {
            if (_mini is not null) _mini.Close();
            else scope.Dispose();
            throw;
        }
    }

    private void MiniClosed(object? sender, EventArgs e)
    {
        if (sender is not MiniWindow mini) return;
        mini.Closed -= MiniClosed;
        mini.OpenRequested -= ShowOrActivate;
        var app = System.Windows.Application.Current;
        if (app is not null && ReferenceEquals(app.MainWindow, mini)) app.MainWindow = _activeWindow;
        _mini = null;
        _lastMiniClose = Environment.TickCount64;
        _miniScope?.Dispose();
        _miniScope = null;
        _networkMonitor.SetWindowVisible(_activeWindow is not null);
        if (!HasWindow) LastWindowClosed?.Invoke();
    }

    public void ShowOrActivate(Type? page = null)
    {
        _mini?.Close();
        if (_activeWindow is not null)
        {
            if (_activeWindow.WindowState == WindowState.Minimized)
            {
                _activeWindow.WindowState = WindowState.Normal;
            }
            _activeWindow.Activate();
            _activeWindow.Topmost = true;
            _activeWindow.Topmost = false;
            _activeWindow.Focus();
            if (page is not null) _activeWindow.NavigateTo(page);
            return;
        }

        var scope = _rootProvider.CreateScope();
        var window = scope.ServiceProvider.GetRequiredService<MainWindow>();
        _activeScope = scope;
        _activeWindow = window;
        CreatedWindowCount++;
        _windowRefs.Add(new WeakReference<MainWindow>(window));
        _windowRefs.RemoveAll(r => !r.TryGetTarget(out _));

        window.Closed += OnWindowClosed;
        System.Windows.Application.Current.MainWindow = window;
        _networkMonitor.SetWindowVisible(true);
        if (page is not null) window.NavigateTo(page);
        window.Show();
        window.Activate();
    }

    public void CloseActiveWindow()
    {
        _mini?.Close();
        _activeWindow?.Close();
    }

    private void OnWindowClosed(object? sender, EventArgs e)
    {
        if (sender is MainWindow window)
        {
            window.Closed -= OnWindowClosed;
            window.CleanupSubscriptions();
        }

        _networkMonitor.SetWindowVisible(_mini is not null);

        var app = System.Windows.Application.Current;
        if (app is not null && ReferenceEquals(app.MainWindow, _activeWindow))
        {
            app.MainWindow = null;
        }

        var scope = _activeScope;
        _activeScope = null;
        _activeWindow = null;
        scope?.Dispose();
        if (!HasWindow) LastWindowClosed?.Invoke();
    }
}
