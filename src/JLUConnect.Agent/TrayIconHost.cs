using System.Runtime.InteropServices;
using JLUConnect.Core.Auth;
using JLUConnect.Core.Models;
using Drawing = System.Drawing;
using Drawing2D = System.Drawing.Drawing2D;
using Forms = System.Windows.Forms;

namespace JLUConnect.Agent;

public sealed class TrayIconHost : IDisposable
{
    private readonly Forms.NotifyIcon _notifyIcon;
    private readonly Forms.ContextMenuStrip _menu;
    private readonly Forms.ToolStripMenuItem _statusItem;
    private readonly Forms.ToolStripMenuItem _connectItem;
    private readonly Forms.ToolStripMenuItem _disconnectItem;
    private readonly Dictionary<SessionState, Drawing.Icon> _icons = new();
    private (SessionState State, bool Simulated, bool Retry)? _lastStatus;
    private bool _disposed;
    private bool _dark;
    private string _tip = "吉连";
    private readonly Forms.Timer _click = new() { Interval = Math.Min(350, Forms.SystemInformation.DoubleClickTime) };
    private string _speed = "";

    public TrayIconHost(
        Action onOpenWindow,
        Action onOpenMini,
        Action onConnect,
        Action onDisconnect,
        Action onReconnect,
        Func<bool> updateAvailable,
        Action onRestart,
        Action onExit)
    {
        _icons[SessionState.Connected] = CreateBadgeIcon(Drawing.Color.FromArgb(34, 197, 94));
        _icons[SessionState.Connecting] = CreateBadgeIcon(Drawing.Color.FromArgb(245, 158, 11));
        _icons[SessionState.Reconnecting] = CreateBadgeIcon(Drawing.Color.FromArgb(245, 158, 11));
        _icons[SessionState.CheckingNetwork] = CreateBadgeIcon(Drawing.Color.FromArgb(245, 158, 11));
        _icons[SessionState.WaitingForNetwork] = CreateBadgeIcon(Drawing.Color.FromArgb(148, 163, 184));
        _icons[SessionState.Paused] = CreateBadgeIcon(Drawing.Color.FromArgb(239, 68, 68));
        _icons[SessionState.Suspended] = CreateBadgeIcon(Drawing.Color.FromArgb(148, 163, 184));
        _icons[SessionState.Disconnected] = CreateBadgeIcon(Drawing.Color.FromArgb(148, 163, 184));

        _menu = new Forms.ContextMenuStrip
        {
            ShowImageMargin = false,
            Font = new Drawing.Font("Segoe UI", 9.5f, Drawing.FontStyle.Regular),
            Padding = new Forms.Padding(4)
        };

        _statusItem = CreateMenuItem("吉连 JLU Connect · 未连接", enabled: false);
        var openItem = CreateMenuItem("打开吉连", () => onOpenWindow(), bold: true);
        _connectItem = CreateMenuItem("连接校园网", () => onConnect());
        _disconnectItem = CreateMenuItem("断开连接", () => onDisconnect());
        var exitItem = CreateMenuItem("退出吉连", () => onExit());

        _menu.Items.Add(_statusItem);
        _menu.Items.Add(new Forms.ToolStripSeparator());
        _menu.Items.Add(openItem);
        _menu.Items.Add(_connectItem);
        _menu.Items.Add(_disconnectItem);
        var reconnect = CreateMenuItem("重新连接", onReconnect);
        _menu.Items.Add(reconnect);
        _menu.Opening += (_, _) => reconnect.Enabled = _lastStatus?.State == SessionState.Connected;
        _menu.Items.Add(new Forms.ToolStripSeparator());
        var restartItem = CreateMenuItem("重启并切换版本", onRestart);
        restartItem.Visible = false;
        _menu.Items.Add(restartItem);
        _menu.Items.Add(exitItem);
        _menu.Opening += (_, _) => restartItem.Visible = !_disposed && updateAvailable();

        ApplyTheme(_dark);


        _notifyIcon = new Forms.NotifyIcon
        {
            Text = "吉连 JLU Connect - 未连接",
            Icon = _icons[SessionState.Disconnected],
            ContextMenuStrip = _menu,
            Visible = true
        };
        _click.Tick += (_, _) => { _click.Stop(); if (!_disposed) onOpenMini(); };
        _notifyIcon.MouseClick += (_, e) =>
        {
            if (!_disposed && e.Button == Forms.MouseButtons.Left) _click.Start();
        };
        _notifyIcon.MouseDoubleClick += (_, e) =>
        {
            if (!_disposed && e.Button == Forms.MouseButtons.Left) { _click.Stop(); onOpenWindow(); }
        };
    }

    public void UpdateSpeed(TrafficSample? sample)
    {
        static string Rate(double bytes) => bytes >= 1048576 ? $"{bytes / 1048576:0.#} MB/s" : $"{bytes / 1024:0.#} KB/s";
        if (_disposed) return;
        _speed = sample is null ? "" : $"  ↓ {Rate(sample.DownloadBytesPerSec)}  ↑ {Rate(sample.UploadBytesPerSec)}";
        _notifyIcon.Text = (_tip + _speed)[..Math.Min(63, _tip.Length + _speed.Length)];
        _statusItem.Text = _tip + _speed;
    }

    public void ApplyTheme(bool isDark)
    {
        if (_disposed) return;
        _dark = isDark;
        var palette = new ModernTrayColorTable(isDark);
        _menu.Renderer = new ModernTrayMenuRenderer(palette, isDark);
        _menu.BackColor = palette.MenuBackground;
        _menu.ForeColor = palette.TextColor;

        foreach (Forms.ToolStripItem item in _menu.Items)
        {
            if (item is Forms.ToolStripMenuItem mi)
            {
                mi.ForeColor = mi.Enabled ? palette.TextColor : palette.MutedTextColor;
            }
        }
    }

    public void UpdateSnapshot(SessionSnapshot snapshot)
    {
        if (_disposed) return;

        var status = (snapshot.State, snapshot.IsSimulatedProvider, snapshot.NextRetryAt.HasValue);
        if (_lastStatus == status) return;
        _lastStatus = status;
        var simTag = snapshot.IsSimulatedProvider ? " [模拟]" : "";
        var stateLabel = snapshot.State switch
        {
            SessionState.Connected => "已连接",
            SessionState.Connecting => "正在连接",
            SessionState.CheckingNetwork => "检查网络",
            SessionState.Reconnecting => "正在重连",
            SessionState.WaitingForNetwork => "等待有线网",
            SessionState.Paused => "已暂停",
            SessionState.Suspended => "挂起中",
            _ => "未连接"
        };

        var tip = $"吉连{simTag} · {stateLabel}";
        if (tip.Length > 63) tip = tip[..63];

        _tip = tip;
        _notifyIcon.Text = (_tip + _speed)[..Math.Min(63, _tip.Length + _speed.Length)];
        _statusItem.Text = _tip + _speed;
        if (_icons.TryGetValue(snapshot.State, out var icon))
        {
            _notifyIcon.Icon = icon;
        }

        _connectItem.Enabled = snapshot.State is SessionState.Disconnected or SessionState.Paused
            or SessionState.WaitingForNetwork || snapshot.NextRetryAt.HasValue;
        _disconnectItem.Enabled = snapshot.State is SessionState.Connected or SessionState.Connecting or SessionState.CheckingNetwork or SessionState.Reconnecting or SessionState.WaitingForNetwork;
        ApplyTheme(_dark);
    }

    public void ShowBalloon(string title, string message, NotificationSeverity severity)
    {
        if (_disposed) return;
        var tipIcon = severity switch
        {
            NotificationSeverity.Error => Forms.ToolTipIcon.Error,
            NotificationSeverity.Warning => Forms.ToolTipIcon.Warning,
            _ => Forms.ToolTipIcon.Info
        };
        _notifyIcon.ShowBalloonTip(4000, title, message, tipIcon);
    }

    private static Forms.ToolStripMenuItem CreateMenuItem(string text, Action? onClick = null, bool enabled = true, bool bold = false)
    {
        var item = new Forms.ToolStripMenuItem(text)
        {
            Enabled = enabled,
            Padding = new Forms.Padding(8, 5, 16, 5)
        };
        if (bold)
        {
            item.Font = new Drawing.Font("Segoe UI", 9.5f, Drawing.FontStyle.Bold);
        }
        if (onClick is not null)
        {
            item.Click += (_, _) => onClick();
        }
        return item;
    }

    private static Drawing.Icon CreateBadgeIcon(Drawing.Color dotColor)
    {
        using var bmp = new Drawing.Bitmap(32, 32, Drawing.Imaging.PixelFormat.Format32bppArgb);
        using (var g = Drawing.Graphics.FromImage(bmp))
        {
            g.SmoothingMode = Drawing2D.SmoothingMode.HighQuality;
            g.PixelOffsetMode = Drawing2D.PixelOffsetMode.HighQuality;
            g.Clear(Drawing.Color.Transparent);

            using var rectPath = RoundedRect(2, 2, 26, 26, 6.5f);
            using var grad = new Drawing2D.LinearGradientBrush(
                new Drawing.PointF(2, 2), new Drawing.PointF(28, 28),
                Drawing.Color.FromArgb(0, 82, 165),
                Drawing.Color.FromArgb(37, 99, 235));
            g.FillPath(grad, rectPath);

            using var stroke = new Drawing.Pen(Drawing.Color.White, 3.45f)
            {
                StartCap = Drawing2D.LineCap.Round,
                EndCap = Drawing2D.LineCap.Round
            };
            using var hook = new Drawing2D.GraphicsPath();
            hook.AddLine(17.5f, 9.4f, 17.5f, 17);
            hook.AddBezier(17.5f, 17, 17.5f, 23, 10.4f, 24, 8.4f, 18.7f);
            g.DrawPath(stroke, hook);
            g.DrawLine(stroke, 11, 9.4f, 21.6f, 9.4f);
            using var node = new Drawing.SolidBrush(Drawing.Color.FromArgb(116, 247, 226));
            g.FillEllipse(node, 6, 7, 4.8f, 4.8f);

            // Bottom-right crisp status dot ringed in white
            using var ringBrush = new Drawing.SolidBrush(Drawing.Color.White);
            g.FillEllipse(ringBrush, 19, 19, 12, 12);
            using var dotBrush = new Drawing.SolidBrush(dotColor);
            g.FillEllipse(dotBrush, 20.5f, 20.5f, 9, 9);
        }

        var hIcon = bmp.GetHicon();
        try
        {
            return (Drawing.Icon)Drawing.Icon.FromHandle(hIcon).Clone();
        }
        finally
        {
            DestroyIcon(hIcon);
        }
    }

    private static Drawing2D.GraphicsPath RoundedRect(float x, float y, float w, float h, float r)
    {
        var path = new Drawing2D.GraphicsPath();
        var d = r * 2;
        path.AddArc(x, y, d, d, 180, 90);
        path.AddArc(x + w - d, y, d, d, 270, 90);
        path.AddArc(x + w - d, y + h - d, d, d, 0, 90);
        path.AddArc(x, y + h - d, d, d, 90, 90);
        path.CloseFigure();
        return path;
    }

    [DllImport("user32.dll", SetLastError = true)]
    private static extern bool DestroyIcon(IntPtr hIcon);

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        _click.Dispose();
        _notifyIcon.Visible = false;
        _menu.Dispose();
        _notifyIcon.Dispose();
        foreach (var icon in _icons.Values)
        {
            icon.Dispose();
        }
        _icons.Clear();
    }

    private sealed class ModernTrayColorTable(bool isDark) : Forms.ProfessionalColorTable
    {
        public Drawing.Color MenuBackground { get; } = isDark ? Drawing.Color.FromArgb(36, 36, 38) : Drawing.Color.FromArgb(252, 252, 253);
        public Drawing.Color TextColor { get; } = isDark ? Drawing.Color.FromArgb(241, 245, 249) : Drawing.Color.FromArgb(24, 24, 27);
        public Drawing.Color MutedTextColor { get; } = isDark ? Drawing.Color.FromArgb(148, 163, 184) : Drawing.Color.FromArgb(100, 116, 139);
        public Drawing.Color HoverFill { get; } = isDark ? Drawing.Color.FromArgb(56, 56, 62) : Drawing.Color.FromArgb(238, 242, 248);
        public Drawing.Color BorderLine { get; } = isDark ? Drawing.Color.FromArgb(62, 62, 68) : Drawing.Color.FromArgb(226, 232, 240);

        public override Drawing.Color ToolStripDropDownBackground => MenuBackground;
        public override Drawing.Color MenuBorder => BorderLine;
        public override Drawing.Color SeparatorDark => BorderLine;
        public override Drawing.Color SeparatorLight => Drawing.Color.Transparent;
        public override Drawing.Color ImageMarginGradientBegin => MenuBackground;
        public override Drawing.Color ImageMarginGradientMiddle => MenuBackground;
        public override Drawing.Color ImageMarginGradientEnd => MenuBackground;
        public override Drawing.Color MenuItemSelected => HoverFill;
        public override Drawing.Color MenuItemBorder => Drawing.Color.Transparent;
    }

    private sealed class ModernTrayMenuRenderer(ModernTrayColorTable colors, bool isDark) : Forms.ToolStripProfessionalRenderer(colors)
    {
        protected override void OnRenderMenuItemBackground(Forms.ToolStripItemRenderEventArgs e)
        {
            if (e.Item.Selected && e.Item.Enabled)
            {
                var rect = new Drawing.Rectangle(4, 1, e.Item.Width - 8, e.Item.Height - 2);
                e.Graphics.SmoothingMode = Drawing2D.SmoothingMode.AntiAlias;
                using var path = RoundedRect(rect.X, rect.Y, rect.Width, rect.Height, 5f);
                using var brush = new Drawing.SolidBrush(colors.HoverFill);
                e.Graphics.FillPath(brush, path);
            }
        }

        protected override void OnRenderSeparator(Forms.ToolStripSeparatorRenderEventArgs e)
        {
            var y = e.Item.Height / 2;
            using var pen = new Drawing.Pen(isDark ? Drawing.Color.FromArgb(56, 56, 62) : Drawing.Color.FromArgb(226, 232, 240));
            e.Graphics.DrawLine(pen, 12, y, e.Item.Width - 12, y);
        }

        protected override void OnRenderItemText(Forms.ToolStripItemTextRenderEventArgs e)
        {
            e.TextColor = e.Item.Enabled ? colors.TextColor : colors.MutedTextColor;
            base.OnRenderItemText(e);
        }
    }
}
