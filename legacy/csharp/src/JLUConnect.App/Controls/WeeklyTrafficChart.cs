using System.Globalization;
using System.Windows;
using System.Windows.Media;
using JLUConnect.App.Services;
using JLUConnect.Core.Models;
using Media = System.Windows.Media;

namespace JLUConnect.App.Controls;

/// <summary>
/// Pure-WPF 7-day grouped rounded-top bar chart (Download / Upload) with hover highlight and tooltip.
/// Theme-aware via AppThemeService.
/// </summary>
public sealed class WeeklyTrafficChart : FrameworkElement
{
    public static readonly DependencyProperty DailyDataProperty = DependencyProperty.Register(
        nameof(DailyData),
        typeof(IReadOnlyList<DailyTrafficSummary>),
        typeof(WeeklyTrafficChart),
        new FrameworkPropertyMetadata(null, FrameworkPropertyMetadataOptions.AffectsRender));

    private static readonly Typeface LabelTypeface = new("Segoe UI");
    private static readonly Typeface MonoTypeface = new("Cascadia Mono, Consolas, Segoe UI");

    private int _hoveredIndex = -1;
    private readonly List<Rect> _groupBounds = [];

    public WeeklyTrafficChart()
    {
        ClipToBounds = true;
        Loaded += (_, _) => AppThemeService.ThemeChanged += OnThemeChanged;
        Unloaded += (_, _) => AppThemeService.ThemeChanged -= OnThemeChanged;
    }

    public IReadOnlyList<DailyTrafficSummary>? DailyData
    {
        get => (IReadOnlyList<DailyTrafficSummary>?)GetValue(DailyDataProperty);
        set => SetValue(DailyDataProperty, value);
    }

    private void OnThemeChanged(object? sender, bool isDark) => Dispatcher.BeginInvoke(InvalidateVisual);

    protected override void OnMouseMove(System.Windows.Input.MouseEventArgs e)
    {
        base.OnMouseMove(e);
        var pos = e.GetPosition(this);
        var found = -1;
        for (int i = 0; i < _groupBounds.Count; i++)
        {
            if (_groupBounds[i].Contains(pos))
            {
                found = i;
                break;
            }
        }
        if (found != _hoveredIndex)
        {
            _hoveredIndex = found;
            InvalidateVisual();
        }
    }

    protected override void OnMouseLeave(System.Windows.Input.MouseEventArgs e)
    {
        base.OnMouseLeave(e);
        if (_hoveredIndex != -1)
        {
            _hoveredIndex = -1;
            InvalidateVisual();
        }
    }

    protected override void OnRender(DrawingContext dc)
    {
        base.OnRender(dc);
        var w = ActualWidth;
        var h = ActualHeight;
        if (w < 80 || h < 60) return;

        dc.DrawRectangle(Media.Brushes.Transparent, null, new Rect(0, 0, w, h));

        const double padTop = 14;
        const double padBottom = 26;
        const double padLeft = 58;
        const double padRight = 12;

        var plotW = w - padLeft - padRight;
        var plotH = h - padTop - padBottom;
        if (plotW <= 20 || plotH <= 20) return;

        var accent = GetBrush("AppAccentBrush", Media.Color.FromRgb(0, 82, 165));
        var teal = GetBrush("AppTealBrush", Media.Color.FromRgb(13, 148, 136));
        var gridBrush = GetBrush("ChartGridBrush", Media.Color.FromArgb(26, 15, 23, 42));
        var labelBrush = GetBrush("ChartLabelBrush", Media.Color.FromArgb(150, 71, 85, 105));
        var hoverBg = GetBrush("AppSubtleCardBrush", Media.Color.FromArgb(16, 15, 23, 42));
        var tooltipBg = GetBrush("ChartTooltipBg", Media.Color.FromArgb(248, 255, 255, 255));
        var tooltipBorder = GetBrush("ChartTooltipBorder", Media.Color.FromArgb(34, 15, 23, 42));
        var tooltipText = GetBrush("ChartTooltipText", Media.Color.FromRgb(15, 23, 42));

        var gridPen = new Media.Pen(gridBrush, 1);
        gridPen.Freeze();

        var data = DailyData;
        double rawMax = 0;
        if (data is { Count: > 0 })
        {
            foreach (var d in data)
            {
                var peak = Math.Max(d.RxBytes, d.TxBytes);
                if (peak > rawMax) rawMax = peak;
            }
        }

        double maxBytes = ComputeNiceByteCeiling(rawMax);
        var dpi = VisualTreeHelper.GetDpi(this).PixelsPerDip;

        // Horizontal gridlines
        for (int i = 0; i <= 2; i++)
        {
            var frac = i / 2.0;
            var y = padTop + plotH * (1 - frac);
            dc.DrawLine(gridPen, new System.Windows.Point(padLeft, y), new System.Windows.Point(padLeft + plotW, y));
            var ft = new FormattedText(FormatBytesShort(maxBytes * frac), CultureInfo.CurrentCulture,
                System.Windows.FlowDirection.LeftToRight, LabelTypeface, 10.5, labelBrush, dpi);
            dc.DrawText(ft, new System.Windows.Point(Math.Max(0, padLeft - ft.Width - 8), y - ft.Height / 2));
        }

        _groupBounds.Clear();
        if (data is not { Count: > 0 })
        {
            var empty = new FormattedText("暂无每日流量统计", CultureInfo.CurrentCulture,
                System.Windows.FlowDirection.LeftToRight, LabelTypeface, 12, labelBrush, dpi);
            dc.DrawText(empty, new System.Windows.Point(padLeft + (plotW - empty.Width) / 2, padTop + (plotH - empty.Height) / 2));
            return;
        }

        var groupW = plotW / data.Count;
        var barW = Math.Clamp(groupW * 0.24, 6, 22);
        var gap = Math.Clamp(groupW * 0.06, 2, 6);
        var baselineY = padTop + plotH;

        for (int i = 0; i < data.Count; i++)
        {
            var d = data[i];
            var gx = padLeft + i * groupW;
            var gRect = new Rect(gx, padTop, groupW, plotH + padBottom);
            _groupBounds.Add(gRect);

            if (i == _hoveredIndex)
            {
                dc.DrawRoundedRectangle(hoverBg, null, new Rect(gx + 4, padTop - 2, groupW - 8, plotH + 4), 6, 6);
            }

            var centerX = gx + groupW / 2;
            var rxH = d.RxBytes <= 0 ? 0 : Math.Max(3, plotH * (d.RxBytes / maxBytes));
            var txH = d.TxBytes <= 0 ? 0 : Math.Max(3, plotH * (d.TxBytes / maxBytes));

            var rxRect = new Rect(centerX - barW - gap / 2, baselineY - rxH, barW, rxH);
            var txRect = new Rect(centerX + gap / 2, baselineY - txH, barW, txH);

            if (rxH > 0) dc.DrawGeometry(accent, null, BuildTopRoundedBar(rxRect, Math.Min(4, barW / 2)));
            if (txH > 0) dc.DrawGeometry(teal, null, BuildTopRoundedBar(txRect, Math.Min(4, barW / 2)));

            var dateText = i == data.Count - 1 ? "今天" : d.Date.ToString("MM-dd");
            var dt = new FormattedText(dateText, CultureInfo.CurrentCulture, System.Windows.FlowDirection.LeftToRight,
                LabelTypeface, 10.5, labelBrush, dpi);
            dc.DrawText(dt, new System.Windows.Point(centerX - dt.Width / 2, baselineY + 6));
        }

        // Hover tooltip
        if (_hoveredIndex >= 0 && _hoveredIndex < data.Count)
        {
            var item = data[_hoveredIndex];
            var tipStr = $"{item.Date:yyyy-MM-dd}   ↓ {FormatBytesCompact(item.RxBytes)}   ↑ {FormatBytesCompact(item.TxBytes)}";
            var tipFt = new FormattedText(tipStr, CultureInfo.CurrentCulture, System.Windows.FlowDirection.LeftToRight,
                MonoTypeface, 10.5, tooltipText, dpi);
            var tipW = tipFt.Width + 16;
            var tipH = tipFt.Height + 10;
            var groupCenter = padLeft + (_hoveredIndex + 0.5) * groupW;
            var tipX = Math.Clamp(groupCenter - tipW / 2, padLeft, padLeft + plotW - tipW);
            var tipY = padTop;

            var tipPen = new Media.Pen(tooltipBorder, 1); tipPen.Freeze();
            dc.DrawRoundedRectangle(tooltipBg, tipPen, new Rect(tipX, tipY, tipW, tipH), 6, 6);
            dc.DrawText(tipFt, new System.Windows.Point(tipX + 8, tipY + 5));
        }
    }

    private static StreamGeometry BuildTopRoundedBar(Rect rect, double r)
    {
        r = Math.Min(r, Math.Min(rect.Width / 2, rect.Height));
        var geom = new StreamGeometry();
        using var ctx = geom.Open();
        ctx.BeginFigure(new System.Windows.Point(rect.Left, rect.Bottom), true, true);
        ctx.LineTo(new System.Windows.Point(rect.Left, rect.Top + r), true, false);
        ctx.ArcTo(new System.Windows.Point(rect.Left + r, rect.Top), new System.Windows.Size(r, r), 0, false, SweepDirection.Clockwise, true, false);
        ctx.LineTo(new System.Windows.Point(rect.Right - r, rect.Top), true, false);
        ctx.ArcTo(new System.Windows.Point(rect.Right, rect.Top + r), new System.Windows.Size(r, r), 0, false, SweepDirection.Clockwise, true, false);
        ctx.LineTo(new System.Windows.Point(rect.Right, rect.Bottom), true, false);
        geom.Freeze();
        return geom;
    }

    private static double ComputeNiceByteCeiling(double rawPeak)
    {
        const double mb = 1024.0 * 1024.0;
        const double gb = 1024.0 * mb;
        double[] steps =
        [
            10 * mb, 50 * mb, 100 * mb, 250 * mb, 500 * mb,
            1 * gb, 2 * gb, 5 * gb, 10 * gb, 20 * gb, 50 * gb, 100 * gb
        ];
        var padded = rawPeak * 1.18;
        foreach (var step in steps)
        {
            if (padded <= step) return step;
        }
        return Math.Ceiling(padded / (50 * gb)) * (50 * gb);
    }

    private static string FormatBytesShort(double bytes)
    {
        if (bytes <= 0) return "0";
        const double gb = 1024.0 * 1024.0 * 1024.0;
        const double mb = 1024.0 * 1024.0;
        if (bytes >= gb) return $"{bytes / gb:0.#} GB";
        return $"{bytes / mb:0.#} MB";
    }

    public static string FormatBytesCompact(long bytes)
    {
        const double gb = 1024.0 * 1024.0 * 1024.0;
        const double mb = 1024.0 * 1024.0;
        const double kb = 1024.0;
        if (bytes >= gb) return $"{bytes / gb:0.00} GB";
        if (bytes >= mb) return $"{bytes / mb:0.0} MB";
        if (bytes >= kb) return $"{bytes / kb:0} KB";
        return $"{bytes} B";
    }

    private static Media.Brush GetBrush(string key, Media.Color fallback)
    {
        if (System.Windows.Application.Current?.TryFindResource(key) is Media.Brush b) return b;
        var sb = new Media.SolidColorBrush(fallback);
        sb.Freeze();
        return sb;
    }
}
