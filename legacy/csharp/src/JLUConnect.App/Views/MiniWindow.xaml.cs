using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using JLUConnect.App.ViewModels;
using Drawing = System.Drawing;
using Forms = System.Windows.Forms;

namespace JLUConnect.App.Views;

public partial class MiniWindow : Window
{
    public event Action<Type>? OpenRequested;
    private readonly Drawing.Point _anchor;
    private bool _closing;

    public MiniWindow(HomeViewModel vm)
    {
        InitializeComponent();
        DataContext = vm;
        _anchor = Forms.Cursor.Position;
        SourceInitialized += (_, _) => PlaceAtTray();
        Loaded += (_, _) => PlaceAtTray();
        DpiChanged += (_, _) => Dispatcher.InvokeAsync(PlaceAtTray);
        Closing += (_, _) => _closing = true;
        Deactivated += (_, _) => { if (!_closing && IsVisible) Close(); };
        PreviewKeyDown += (_, e) => { if (e.Key == Key.Escape) Close(); };
    }

    private void OpenHome(object sender, RoutedEventArgs e) => OpenRequested?.Invoke(typeof(HomePage));
    private void OpenSettings(object sender, RoutedEventArgs e) => OpenRequested?.Invoke(typeof(SettingsPage));

    // WorkingArea, cursor and SetWindowPos all use screen pixels, including negative monitor origins.
    private void PlaceAtTray()
    {
        if (_closing) return;
        var handle = new WindowInteropHelper(this).Handle;
        if (handle == IntPtr.Zero) return;
        var dpi = VisualTreeHelper.GetDpi(this);
        var area = Forms.Screen.FromPoint(_anchor).WorkingArea;
        var (x, y) = Position(area, _anchor, (int)Math.Ceiling(Width * dpi.DpiScaleX),
            (int)Math.Ceiling(Height * dpi.DpiScaleY), (int)Math.Ceiling(3 * dpi.DpiScaleY));
        const uint keepSizeZOrderAndFocus = 0x0001 | 0x0004 | 0x0010;
        SetWindowPos(handle, IntPtr.Zero, x, y, 0, 0, keepSizeZOrderAndFocus);
    }

    internal static (int X, int Y) Position(Drawing.Rectangle area, Drawing.Point cursor, int width, int height, int gap)
    {
        int x = Math.Clamp(cursor.X - width / 2, area.Left, Math.Max(area.Left, area.Right - width));
        int y = cursor.Y - height - gap;
        if (y < area.Top) y = cursor.Y + gap;
        return (x, Math.Clamp(y, area.Top, Math.Max(area.Top, area.Bottom - height)));
    }

    [DllImport("user32.dll")]
    private static extern bool SetWindowPos(IntPtr window, IntPtr insertAfter, int x, int y, int width, int height, uint flags);
}
