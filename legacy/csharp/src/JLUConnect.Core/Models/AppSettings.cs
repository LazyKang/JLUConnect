using JLUConnect.Core.Auth;

namespace JLUConnect.Core.Models;

public enum AppThemeMode
{
    System,
    Light,
    Dark
}

public enum AppAccent { Blue, Teal, Violet }

public enum AuthProviderMode
{
    JluDrcom,
    Mock
}

public sealed record AppSettings
{
    public const int CurrentSchemaVersion = 1;

    public int SchemaVersion { get; init; } = CurrentSchemaVersion;
    public string? SelectedAdapterGuid { get; init; }
    public AppThemeMode ThemeMode { get; init; } = AppThemeMode.System;
    public AppAccent Accent { get; init; }
    public bool CompactHome { get; init; }
    public bool AutoStart { get; init; }
    public bool StartMinimizedToTray { get; init; }
    public bool ManuallyDisconnected { get; init; }
    public bool AutoConnectOnStartup { get; init; }
    public bool AutoReconnect { get; init; } = true;
    public bool ReconnectAfterWake { get; init; } = true;
    public bool QuietInFullScreen { get; init; } = true;
    public bool ShowTraySpeed { get; init; } = true;
    public bool EnableWindowHotkey { get; init; }
    public DateOnly? RenewalReminderDate { get; init; }
    public bool ShowNotifications { get; init; } = true;
    public int HistoryRetentionDays { get; init; } = 30;
    public string? AccountDisplayName { get; init; }

    // Authentication provider settings (defaults to real JLU Dr.COM D-version UDP).
    public AuthProviderMode AuthMode { get; init; } = AuthProviderMode.JluDrcom;
    public string DrcomServerAddress { get; init; } = JluDrcomPacketCodec.DefaultServerAddress;
    public int DrcomServerPort { get; init; } = JluDrcomPacketCodec.DefaultPort;
    public int DrcomKeepAliveIntervalSeconds { get; init; } = 20;

    // Persisted pause state: startup & wake CANNOT clear these; only explicit manual Connect does.
    public AuthFailureReason? PauseReason { get; init; }
    public string? PauseSafeCode { get; init; }
    public string? PauseMessage { get; init; }

    // Development-only mock scenario selection.
    public MockAuthScenario MockScenario { get; init; } = MockAuthScenario.Normal;
}
