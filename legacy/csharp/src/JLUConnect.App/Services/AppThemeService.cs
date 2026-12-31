using System.Globalization;
using System.Windows;
using System.Windows.Data;
using JLUConnect.Core.Models;
using Wpf.Ui.Appearance;
using Wpf.Ui.Controls;
using Media = System.Windows.Media;

namespace JLUConnect.App.Services;

public static class AppThemeService
{
    public static event EventHandler<bool>? ThemeChanged;

    public static bool IsDark { get; private set; }

    public static void Apply(AppThemeMode mode, AppAccent palette = AppAccent.Blue)
    {
        var resolved = mode switch
        {
            AppThemeMode.Dark => ApplicationTheme.Dark,
            AppThemeMode.Light => ApplicationTheme.Light,
            _ => ApplicationThemeManager.GetSystemTheme() == SystemTheme.Dark
                ? ApplicationTheme.Dark
                : ApplicationTheme.Light
        };

        var dark = resolved == ApplicationTheme.Dark;
        IsDark = dark;

        ApplicationThemeManager.Apply(resolved, WindowBackdropType.Mica, updateAccent: false);
        var accent = (palette, dark) switch
        {
            (AppAccent.Teal, true) => Media.Color.FromRgb(51, 204, 179),
            (AppAccent.Teal, false) => Media.Color.FromRgb(0, 112, 102),
            (AppAccent.Violet, true) => Media.Color.FromRgb(172, 149, 254),
            (AppAccent.Violet, false) => Media.Color.FromRgb(104, 65, 181),
            (_, true) => Media.Color.FromRgb(59, 130, 246),
            _ => Media.Color.FromRgb(0, 82, 165)
        };
        ApplicationAccentColorManager.Apply(accent, resolved);

        var res = System.Windows.Application.Current?.Resources;
        if (res is not null)
        {
            SetBrush(res, "Paper", dark ? Media.Color.FromRgb(31, 42, 59) : Media.Colors.White);
            SetBrush(res, "Surface", dark ? Media.Color.FromRgb(19, 29, 45) : Media.Color.FromRgb(242, 245, 250));
            SetBrush(res, "Ink", dark ? Media.Color.FromRgb(235, 242, 255) : Media.Color.FromRgb(18, 36, 62));
            SetBrush(res, "InkMuted", dark ? Media.Color.FromRgb(172, 192, 216) : Media.Color.FromRgb(81, 100, 125));
            SetBrush(res, "LinkInk", palette != AppAccent.Blue ? accent : dark ? Media.Color.FromRgb(128, 192, 255) : Media.Color.FromRgb(23, 92, 192));
            SetBrush(res, "AppAccentBrush", accent);
            SetBrush(res, "AppTealBrush", dark ? Media.Color.FromRgb(45, 212, 191) : Media.Color.FromRgb(13, 148, 136));
            SetBrush(res, "AppMutedTextBrush", dark ? Media.Color.FromArgb(180, 226, 232, 240) : Media.Color.FromArgb(165, 51, 65, 85));
            SetBrush(res, "AppSubtleCardBrush", dark ? Media.Color.FromArgb(18, 255, 255, 255) : Media.Color.FromArgb(12, 15, 23, 42));
            SetBrush(res, "AppCardBorderBrush", dark ? Media.Color.FromArgb(26, 255, 255, 255) : Media.Color.FromArgb(20, 15, 23, 42));

            // Semantic status pill colors
            SetBrush(res, "AppStatusSuccessBg", dark ? Media.Color.FromArgb(46, 34, 197, 94) : Media.Color.FromArgb(26, 16, 124, 16));
            SetBrush(res, "AppStatusSuccessFg", dark ? Media.Color.FromRgb(74, 222, 128) : Media.Color.FromRgb(16, 124, 16));
            SetBrush(res, "AppStatusWarnBg", dark ? Media.Color.FromArgb(46, 250, 204, 21) : Media.Color.FromArgb(30, 217, 119, 6));
            SetBrush(res, "AppStatusWarnFg", dark ? Media.Color.FromRgb(253, 224, 71) : Media.Color.FromRgb(180, 83, 9));
            SetBrush(res, "AppStatusErrorBg", dark ? Media.Color.FromArgb(48, 248, 113, 113) : Media.Color.FromArgb(26, 220, 38, 38));
            SetBrush(res, "AppStatusErrorFg", dark ? Media.Color.FromRgb(252, 165, 165) : Media.Color.FromRgb(185, 28, 28));
            SetBrush(res, "AppStatusNeutralBg", dark ? Media.Color.FromArgb(36, 148, 163, 184) : Media.Color.FromArgb(24, 100, 116, 139));
            SetBrush(res, "AppStatusNeutralFg", dark ? Media.Color.FromRgb(203, 213, 225) : Media.Color.FromRgb(71, 85, 105));

            // Chart resources
            SetBrush(res, "ChartGridBrush", dark ? Media.Color.FromArgb(28, 255, 255, 255) : Media.Color.FromArgb(26, 15, 23, 42));
            SetBrush(res, "ChartLabelBrush", dark ? Media.Color.FromArgb(145, 203, 213, 225) : Media.Color.FromArgb(150, 71, 85, 105));
            SetBrush(res, "ChartGuideBrush", dark ? Media.Color.FromArgb(90, 148, 163, 184) : Media.Color.FromArgb(90, 71, 85, 105));
            SetBrush(res, "ChartTooltipBg", dark ? Media.Color.FromArgb(242, 30, 34, 42) : Media.Color.FromArgb(248, 255, 255, 255));
            SetBrush(res, "ChartTooltipBorder", dark ? Media.Color.FromArgb(48, 255, 255, 255) : Media.Color.FromArgb(34, 15, 23, 42));
            SetBrush(res, "ChartTooltipText", dark ? Media.Color.FromRgb(241, 245, 249) : Media.Color.FromRgb(15, 23, 42));
        }

        ThemeChanged?.Invoke(null, dark);
    }

    private static void SetBrush(ResourceDictionary resources, string key, Media.Color color)
    {
        var brush = new Media.SolidColorBrush(color);
        brush.Freeze();
        resources[key] = brush;
    }
}

public sealed class InverseBoolConverter : IValueConverter
{
    public object Convert(object value, Type targetType, object parameter, CultureInfo culture) =>
        value is true ? false : true;

    public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture) =>
        value is true ? false : true;
}

public sealed class InverseBoolToVisibilityConverter : IValueConverter
{
    public object Convert(object value, Type targetType, object parameter, CultureInfo culture) =>
        value is true ? Visibility.Collapsed : Visibility.Visible;

    public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture) =>
        throw new NotSupportedException();
}

public sealed class StringNotEmptyToVisibilityConverter : IValueConverter
{
    public object Convert(object value, Type targetType, object parameter, CultureInfo culture) =>
        value is string s && !string.IsNullOrWhiteSpace(s) ? Visibility.Visible : Visibility.Collapsed;

    public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture) =>
        throw new NotSupportedException();
}
