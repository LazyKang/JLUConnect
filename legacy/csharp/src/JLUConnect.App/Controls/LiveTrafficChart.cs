using System.Globalization;
using System.Windows;
using System.Windows.Input;
using System.Windows.Media;
using JLUConnect.App.Services;
using JLUConnect.Core.Models;
using Media = System.Windows.Media;

namespace JLUConnect.App.Controls;

/// <summary>
/// Pure-WPF interactive real-time traffic chart:
/// - Smooth monotone-clamped cubic Bezier curves with vertical gradient fills
/// - Human-rounded Y-axis ceilings
/// - Real DateTimeOffset X-axis (never fabricates missing samples)
/// - Mouse hover vertical guide line, highlighted nodes, and floating tooltip pill
/// - Dynamic Light/Dark theme awareness
/// </summary>
public sealed class LiveTrafficChart : FrameworkElement
{
    public static readonly DependencyProperty SamplesProperty = DependencyProperty.Register(
        nameof(Samples),
        typeof(IReadOnlyList<TrafficSample>),
        typeof(LiveTrafficChart),
        new FrameworkPropertyMetadata(null, FrameworkPropertyMetadataOptions.AffectsRender));

    public static readonly DependencyProperty WindowSecondsProperty = DependencyProperty.Register(
        nameof(WindowSeconds),
        typeof(double),
        typeof(LiveTrafficChart),
        new FrameworkPropertyMetadata(60.0, FrameworkPropertyMetadataOptions.AffectsRender));

    private static readonly Typeface LabelTypeface = new("Segoe UI");
    private static readonly Typeface MonoTypeface = new("Cascadia Mono, Consolas, Segoe UI");

    private System.Windows.Point? _hoverPos;
    private List<(TrafficSample Sample, System.Windows.Point DlPt, System.Windows.Point UlPt)> _lastPlotted = [];

    public LiveTrafficChart()
    {
        ClipToBounds = true;
        Loaded += (_, _) => AppThemeService.ThemeChanged += OnThemeChanged;
        Unloaded += (_, _) => AppThemeService.ThemeChanged -= OnThemeChanged;
    }

    public IReadOnlyList<TrafficSample>? Samples
    {
        get => (IReadOnlyList<TrafficSample>?)GetValue(SamplesProperty);
        set => SetValue(SamplesProperty, value);
    }

    public double WindowSeconds
    {
        get => (double)GetValue(WindowSecondsProperty);
        set => SetValue(WindowSecondsProperty, value);
    }

    private void OnThemeChanged(object? sender, bool isDark)
    {
        Dispatcher.BeginInvoke(InvalidateVisual);
    }

    protected override void OnMouseMove(System.Windows.Input.MouseEventArgs e)
    {
        base.OnMouseMove(e);
        _hoverPos = e.GetPosition(this);
        InvalidateVisual();
    }

    protected override void OnMouseLeave(System.Windows.Input.MouseEventArgs e)
    {
        base.OnMouseLeave(e);
        _hoverPos = null;
        InvalidateVisual();
    }

    protected override void OnRender(DrawingContext dc)
    {
        base.OnRender(dc);
        var w = ActualWidth;
        var h = ActualHeight;
        if (w < 60 || h < 40) return;

        // Invisible hit-test surface so mouse hover works everywhere over the chart area.
        dc.DrawRectangle(Media.Brushes.Transparent, null, new Rect(0, 0, w, h));

        const double padTop = 12;
        const double padBottom = 22;
        const double padLeft = 60;
        const double padRight = 10;

        var plotW = w - padLeft - padRight;
        var plotH = h - padTop - padBottom;
        if (plotW <= 20 || plotH <= 20) return;

        var accentColor = GetColor("AppAccentBrush", Media.Color.FromRgb(0, 82, 165));
        var tealColor = GetColor("AppTealBrush", Media.Color.FromRgb(13, 148, 136));
        var gridBrush = GetBrush("ChartGridBrush", Media.Color.FromArgb(26, 15, 23, 42));
        var labelBrush = GetBrush("ChartLabelBrush", Media.Color.FromArgb(150, 71, 85, 105));
        var guideBrush = GetBrush("ChartGuideBrush", Media.Color.FromArgb(90, 71, 85, 105));
        var tooltipBg = GetBrush("ChartTooltipBg", Media.Color.FromArgb(248, 255, 255, 255));
        var tooltipBorder = GetBrush("ChartTooltipBorder", Media.Color.FromArgb(34, 15, 23, 42));
        var tooltipText = GetBrush("ChartTooltipText", Media.Color.FromRgb(15, 23, 42));

        var gridPen = new Media.Pen(gridBrush, 1);
        gridPen.Freeze();

        var samples = Samples;
        var windowSec = Math.Max(10, WindowSeconds);
        var now = DateTimeOffset.UtcNow;
        var startTime = now.AddSeconds(-windowSec);

        double rawPeak = 0;
        var visible = new List<TrafficSample>();
        if (samples is { Count: > 0 })
        {
            foreach (var s in samples)
            {
                if (s.Timestamp < startTime) continue;
                visible.Add(s);
                var peak = Math.Max(s.DownloadBytesPerSec, s.UploadBytesPerSec);
                if (peak > rawPeak) rawPeak = peak;
            }
            visible.Sort((a, b) => a.Timestamp.CompareTo(b.Timestamp));
        }

        double maxBps = ComputeNiceCeiling(rawPeak);
        var dpi = VisualTreeHelper.GetDpi(this).PixelsPerDip;

        // Horizontal gridlines + Y labels (3 levels)
        for (int i = 0; i <= 2; i++)
        {
            var frac = i / 2.0;
            var y = padTop + plotH * (1 - frac);
            dc.DrawLine(gridPen, new System.Windows.Point(padLeft, y), new System.Windows.Point(padLeft + plotW, y));

            var label = FormatRateShort(maxBps * frac);
            var ft = new FormattedText(label, CultureInfo.CurrentCulture, System.Windows.FlowDirection.LeftToRight,
                LabelTypeface, 10.5, labelBrush, dpi);
            dc.DrawText(ft, new System.Windows.Point(Math.Max(0, padLeft - ft.Width - 8), y - ft.Height / 2));
        }

        // X axis labels
        DrawAxisLabel(dc, $"-{windowSec:0}s", padLeft, h - 16, labelBrush, dpi, alignRight: false);
        DrawAxisLabel(dc, $"-{windowSec / 2:0}s", padLeft + plotW / 2 - 12, h - 16, labelBrush, dpi, alignRight: false);
        DrawAxisLabel(dc, "现在", padLeft + plotW, h - 16, labelBrush, dpi, alignRight: true);

        if (visible.Count < 2)
        {
            _lastPlotted = [];
            var msg = visible.Count == 0
                ? "等待流量采样，有线网活动后将自动绘制曲线"
                : "正在收集更多采样点…";
            var ft = new FormattedText(msg, CultureInfo.CurrentCulture, System.Windows.FlowDirection.LeftToRight,
                LabelTypeface, 12, labelBrush, dpi);
            dc.DrawText(ft, new System.Windows.Point(padLeft + (plotW - ft.Width) / 2, padTop + (plotH - ft.Height) / 2));
            return;
        }

        System.Windows.Point MapPoint(DateTimeOffset ts, double bps)
        {
            var xRatio = Math.Clamp((ts - startTime).TotalSeconds / windowSec, 0, 1);
            var yRatio = Math.Clamp(bps / maxBps, 0, 1);
            return new System.Windows.Point(padLeft + xRatio * plotW, padTop + plotH * (1 - yRatio));
        }

        var dlPts = new List<System.Windows.Point>(visible.Count);
        var ulPts = new List<System.Windows.Point>(visible.Count);
        var plotted = new List<(TrafficSample, System.Windows.Point, System.Windows.Point)>(visible.Count);

        foreach (var s in visible)
        {
            var pDl = MapPoint(s.Timestamp, s.DownloadBytesPerSec);
            var pUl = MapPoint(s.Timestamp, s.UploadBytesPerSec);
            dlPts.Add(pDl);
            ulPts.Add(pUl);
            plotted.Add((s, pDl, pUl));
        }
        _lastPlotted = plotted;

        var baselineY = padTop + plotH;

        // Soft vertical gradient fills
        var dlFill = new LinearGradientBrush(
            Media.Color.FromArgb(62, accentColor.R, accentColor.G, accentColor.B),
            Media.Color.FromArgb(2, accentColor.R, accentColor.G, accentColor.B),
            new System.Windows.Point(0, 0), new System.Windows.Point(0, 1));
        dlFill.Freeze();

        var ulFill = new LinearGradientBrush(
            Media.Color.FromArgb(40, tealColor.R, tealColor.G, tealColor.B),
            Media.Color.FromArgb(2, tealColor.R, tealColor.G, tealColor.B),
            new System.Windows.Point(0, 0), new System.Windows.Point(0, 1));
        ulFill.Freeze();

        var dlPen = new Media.Pen(new Media.SolidColorBrush(accentColor), 2.1) { LineJoin = PenLineJoin.Round, StartLineCap = PenLineCap.Round, EndLineCap = PenLineCap.Round };
        dlPen.Freeze();
        var ulPen = new Media.Pen(new Media.SolidColorBrush(tealColor), 1.8) { LineJoin = PenLineJoin.Round, StartLineCap = PenLineCap.Round, EndLineCap = PenLineCap.Round };
        ulPen.Freeze();

        var dlFillGeom = BuildSmoothGeometry(dlPts, baselineY, closeArea: true, padTop);
        var ulFillGeom = BuildSmoothGeometry(ulPts, baselineY, closeArea: true, padTop);
        var dlLineGeom = BuildSmoothGeometry(dlPts, baselineY, closeArea: false, padTop);
        var ulLineGeom = BuildSmoothGeometry(ulPts, baselineY, closeArea: false, padTop);

        dc.DrawGeometry(ulFill, null, ulFillGeom);
        dc.DrawGeometry(dlFill, null, dlFillGeom);
        dc.DrawGeometry(null, ulPen, ulLineGeom);
        dc.DrawGeometry(null, dlPen, dlLineGeom);

        // Hover crosshair + nodes + floating tooltip
        if (_hoverPos.HasValue && _lastPlotted.Count > 0)
        {
            var hx = _hoverPos.Value.X;
            if (hx >= padLeft - 4 && hx <= padLeft + plotW + 4)
            {
                var nearest = _lastPlotted.MinBy(item => Math.Abs(item.DlPt.X - hx));
                var guidePen = new Media.Pen(guideBrush, 1) { DashStyle = DashStyles.Dash };
                guidePen.Freeze();
                dc.DrawLine(guidePen, new System.Windows.Point(nearest.DlPt.X, padTop), new System.Windows.Point(nearest.DlPt.X, baselineY));

                var ringBrush = tooltipBg;
                var dlDotBrush = new Media.SolidColorBrush(accentColor); dlDotBrush.Freeze();
                var ulDotBrush = new Media.SolidColorBrush(tealColor); ulDotBrush.Freeze();
                var ringPen = new Media.Pen(ringBrush, 2); ringPen.Freeze();

                dc.DrawEllipse(ulDotBrush, ringPen, nearest.UlPt, 4, 4);
                dc.DrawEllipse(dlDotBrush, ringPen, nearest.DlPt, 4.5, 4.5);

                // Floating tooltip pill
                var localTs = nearest.Sample.Timestamp.ToLocalTime();
                var tipStr = $"{localTs:HH:mm:ss}   ↓ {FormatRateCompact(nearest.Sample.DownloadBytesPerSec)}   ↑ {FormatRateCompact(nearest.Sample.UploadBytesPerSec)}";
                var tipText = new FormattedText(tipStr, CultureInfo.CurrentCulture, System.Windows.FlowDirection.LeftToRight,
                    MonoTypeface, 10.5, tooltipText, dpi);

                var tipW = tipText.Width + 16;
                var tipH = tipText.Height + 10;
                var tipX = nearest.DlPt.X + 12;
                if (tipX + tipW > padLeft + plotW) tipX = nearest.DlPt.X - tipW - 12;
                if (tipX < padLeft) tipX = padLeft;
                var tipY = Math.Max(padTop, Math.Min(nearest.DlPt.Y, nearest.UlPt.Y) - tipH - 6);

                var tipPen = new Media.Pen(tooltipBorder, 1); tipPen.Freeze();
                dc.DrawRoundedRectangle(tooltipBg, tipPen, new Rect(tipX, tipY, tipW, tipH), 6, 6);
                dc.DrawText(tipText, new System.Windows.Point(tipX + 8, tipY + 5));
            }
        }
    }

    private static StreamGeometry BuildSmoothGeometry(
        IReadOnlyList<System.Windows.Point> pts,
        double baselineY,
        bool closeArea,
        double minY)
    {
        var geom = new StreamGeometry();
        using var ctx = geom.Open();

        if (closeArea)
        {
            ctx.BeginFigure(new System.Windows.Point(pts[0].X, baselineY), isFilled: true, isClosed: true);
            ctx.LineTo(pts[0], isStroked: false, isSmoothJoin: false);
        }
        else
        {
            ctx.BeginFigure(pts[0], isFilled: false, isClosed: false);
        }

        for (int i = 0; i < pts.Count - 1; i++)
        {
            var p0 = pts[i];
            var p1 = pts[i + 1];
            var dx = (p1.X - p0.X) * 0.42;
            var c1 = new System.Windows.Point(p0.X + dx, Math.Clamp(p0.Y, minY, baselineY));
            var c2 = new System.Windows.Point(p1.X - dx, Math.Clamp(p1.Y, minY, baselineY));
            ctx.BezierTo(c1, c2, p1, isStroked: true, isSmoothJoin: true);
        }

        if (closeArea)
        {
            ctx.LineTo(new System.Windows.Point(pts[^1].X, baselineY), isStroked: false, isSmoothJoin: false);
        }

        geom.Freeze();
        return geom;
    }

    private static double ComputeNiceCeiling(double rawPeakBps)
    {
        const double kb = 1024;
        const double mb = 1024 * 1024;
        double[] steps =
        [
            64 * kb, 128 * kb, 256 * kb, 512 * kb,
            1 * mb, 2 * mb, 5 * mb, 10 * mb, 20 * mb, 50 * mb, 100 * mb, 200 * mb, 500 * mb
        ];
        var padded = rawPeakBps * 1.18;
        foreach (var step in steps)
        {
            if (padded <= step) return step;
        }
        return Math.Ceiling(padded / (100 * mb)) * (100 * mb);
    }

    private static void DrawAxisLabel(DrawingContext dc, string text, double x, double y, Media.Brush brush, double dpi, bool alignRight)
    {
        var ft = new FormattedText(text, CultureInfo.CurrentCulture, System.Windows.FlowDirection.LeftToRight,
            LabelTypeface, 10, brush, dpi);
        dc.DrawText(ft, new System.Windows.Point(alignRight ? x - ft.Width : x, y));
    }

    private static string FormatRateShort(double bps)
    {
        if (bps <= 0) return "0";
        if (bps >= 1024 * 1024) return $"{bps / (1024 * 1024):0.#} MB/s";
        if (bps >= 1024) return $"{bps / 1024:0} KB/s";
        return $"{bps:0} B/s";
    }

    private static string FormatRateCompact(double bps)
    {
        if (bps >= 1024 * 1024) return $"{bps / (1024 * 1024):0.0} MB/s";
        if (bps >= 1024) return $"{bps / 1024:0.0} KB/s";
        return $"{bps:0} B/s";
    }

    private static Media.Color GetColor(string key, Media.Color fallback) =>
        System.Windows.Application.Current?.TryFindResource(key) is Media.SolidColorBrush b ? b.Color : fallback;

    private static Media.Brush GetBrush(string key, Media.Color fallback)
    {
        if (System.Windows.Application.Current?.TryFindResource(key) is Media.Brush b) return b;
        var sb = new Media.SolidColorBrush(fallback);
        sb.Freeze();
        return sb;
    }
}
