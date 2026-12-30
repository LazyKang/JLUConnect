using JLUConnect.Core.Auth;
using JLUConnect.Core.Models;
using JLUConnect.Infrastructure.Ipc;
using JLUConnect.Infrastructure.Network;
using JLUConnect.Infrastructure.Storage;
using JLUConnect.Infrastructure.Windows;
using Microsoft.Extensions.Logging.Abstractions;
using Xunit;

namespace JLUConnect.Core.Tests;

public sealed class InfrastructureTests : IDisposable
{
    private readonly string _tempRoot = Path.Combine(Path.GetTempPath(), $"JLUConnectTests_{Guid.NewGuid():N}");

    public InfrastructureTests()
    {
        Directory.CreateDirectory(_tempRoot);
    }

    [Fact]
    public async Task QualityCountsMissesOnceAndSeparatesModesAndSessionsAcrossRestarts()
    {
        var paths = new AppPaths(_tempRoot, _tempRoot);
        var now = DateTimeOffset.UtcNow.AddMinutes(-1);
        var t = DateTimeOffset.FromUnixTimeSeconds(now.ToUnixTimeSeconds() / 60 * 60);
        var id = Guid.NewGuid();
        await using (var db = new SqliteHistoryRepository(paths, NullLogger<SqliteHistoryRepository>.Instance))
        {
            await db.InitializeAsync();
            db.RecordHeartbeat(new(id, t, TimeSpan.FromMilliseconds(10), 0), false);
            db.RecordHeartbeat(new(id, t.AddSeconds(5), TimeSpan.FromMilliseconds(30), 0), false);
            await db.FlushAsync();
            db.RecordHeartbeat(new(id, t.AddSeconds(10), null, 1), false);
            db.RecordHeartbeat(new(id, t.AddSeconds(15), null, 2), false);
            db.RecordHeartbeat(new(id, t.AddSeconds(20), TimeSpan.FromMilliseconds(14), 0), false);
            db.RecordHeartbeat(new(Guid.NewGuid(), t.AddSeconds(25), TimeSpan.FromMilliseconds(26), 0), false);
            db.RecordHeartbeat(new(Guid.NewGuid(), t.AddSeconds(30), TimeSpan.FromMilliseconds(72), 0), true);
            var before = await db.GetQualityAsync(false, now);
            Assert.Equal(24, before.Count);
            Assert.Equal(4, before[^1].Received);
            Assert.Equal(2, before[^1].Missed);
            Assert.Equal(1, before[^1].Pairs);
            Assert.Equal(20d, before[^1].Average);
            Assert.Equal(20d, before[^1].Jitter);
            Assert.Equal(100d / 3, before[^1].MissPercent!.Value, 5);
            await db.FlushAsync();
            Assert.Equal(before[^1], (await db.GetQualityAsync(false, now))[^1]);
        }
        await using var reopened = new SqliteHistoryRepository(paths, NullLogger<SqliteHistoryRepository>.Instance);
        await reopened.InitializeAsync();
        Assert.Equal(72d, (await reopened.GetQualityAsync(true, now))[^1].Average);
        Assert.Equal(4, (await reopened.GetQualityAsync(false, now))[^1].Received);
        reopened.RecordHeartbeat(new(id, t.AddSeconds(31), null, 1), false);
        await reopened.ClearAllAsync();
        foreach (var mode in new[] {false, true})
            Assert.All(await reopened.GetQualityAsync(mode, now), slot => Assert.Null(slot.MissPercent));
    }

    [Fact]
    public async Task QualityRollsOverADayWithNoExtraSamplesAtWindowBoundary()
    {
        var paths = new AppPaths(_tempRoot, _tempRoot);
        await using var db = new SqliteHistoryRepository(paths, NullLogger<SqliteHistoryRepository>.Instance);
        await db.InitializeAsync();
        var now = DateTimeOffset.UtcNow;
        var id = Guid.NewGuid();
        for (int i = 1444; i >= 0; --i)
            db.RecordHeartbeat(new(id, now.AddMinutes(-i), TimeSpan.FromMilliseconds(25), 0), false);
        var slots = await db.GetQualityAsync(false, now);
        Assert.Equal(24, slots.Count);
        Assert.All(slots, slot => Assert.Equal(60, slot.Received));
        await db.FlushAsync();
        Assert.Equal(slots.ToArray(), (await db.GetQualityAsync(false, now)).ToArray());
    }

    [Fact]
    public void SharedDiagnosticsAllowOnlyKnownLabelsAndNeverIncludeRawFields()
    {
        const string secret = "private-中文-user 192.0.2.45 custom.exe";
        var report = new DiagnosticReport(DateTimeOffset.UtcNow, false, secret, secret,
            [new("port", secret, DiagnosticStatus.Fail, secret, secret, secret),
             new(secret, secret, DiagnosticStatus.Warning, secret, secret, secret)],
            [new(61440, "udp", "192.0.2.45", 906123, secret, false, false)]);
        var text = DiagnosticService.FormatForSharing(report);
        Assert.Contains("认证端口", text);
        Assert.Contains("其他检查", text);
        foreach (var value in new[] {"private", "192.0.2.45", "custom.exe", "906123"}) Assert.DoesNotContain(value, text);
    }

    [Fact]
    public void AppPaths_InstalledVsPortable_ProduceDifferentProfiles()
    {
        var baseDir = Path.Combine(_tempRoot, "app");
        var localApp = Path.Combine(_tempRoot, "localapp");
        Directory.CreateDirectory(baseDir);

        var installed = new AppPaths(baseDir, localApp);
        Assert.False(installed.IsPortable);

        File.WriteAllText(Path.Combine(baseDir, AppPaths.PortableFlagFileName), "1");
        var portable = new AppPaths(baseDir, localApp);
        Assert.True(portable.IsPortable);
        Assert.StartsWith(baseDir, portable.DataDirectory, StringComparison.OrdinalIgnoreCase);
        Assert.NotEqual(installed.ProfileId, portable.ProfileId);
    }

    [Fact]
    public async Task JsonSettingsStore_AtomicReplace_AndRecoversFromBackupOnCorruption()
    {
        var baseDir = Path.Combine(_tempRoot, "settings-test");
        Directory.CreateDirectory(baseDir);
        File.WriteAllText(Path.Combine(baseDir, AppPaths.PortableFlagFileName), "1");
        var paths = new AppPaths(baseDir, _tempRoot);
        var store = new JsonSettingsStore(paths, NullLogger<JsonSettingsStore>.Instance);

        await store.SaveAsync(new AppSettings { AutoConnectOnStartup = true, HistoryRetentionDays = 14 });
        await store.SaveAsync(new AppSettings { AutoConnectOnStartup = true, HistoryRetentionDays = 45 });

        Assert.True(File.Exists(paths.SettingsBackupPath));

        // Corrupt primary settings.json
        await File.WriteAllTextAsync(paths.SettingsPath, "{ invalid json !!!");

        var recovered = await store.LoadAsync();
        Assert.True(store.WasRecoveredFromBackup);
        Assert.Equal(14, recovered.HistoryRetentionDays);
    }

    [Fact]
    public async Task SqliteHistoryRepository_WalMode_BatchInsert_AndBackup()
    {
        var baseDir = Path.Combine(_tempRoot, "db-test");
        Directory.CreateDirectory(baseDir);
        File.WriteAllText(Path.Combine(baseDir, AppPaths.PortableFlagFileName), "1");
        var paths = new AppPaths(baseDir, _tempRoot);

        await using var repo = new SqliteHistoryRepository(paths, NullLogger<SqliteHistoryRepository>.Instance);
        await repo.InitializeAsync();
        await repo.AddConnectionEventAsync(new ConnectionEventRecord(DateTimeOffset.UtcNow, "Connected", "Connected", null, "guid1", "ok"));
        await repo.AddTrafficRollupsAsync(
        [
            new TrafficRollupRecord(DateTimeOffset.UtcNow, "guid1", 1024, 512, 2),
            new TrafficRollupRecord(DateTimeOffset.UtcNow, "guid1", 2048, 256, 3)
        ]);
        await repo.FlushAsync();

        var events = await repo.GetRecentEventsAsync(10);
        Assert.Single(events);

        var backupPath = Path.Combine(_tempRoot, "backup", "history-bak.db");
        await repo.BackupToAsync(backupPath);
        Assert.True(File.Exists(backupPath));
        Assert.True(new FileInfo(backupPath).Length > 0);
    }

    [Fact]
    public async Task SqliteHistoryRepository_DailyTraffic_Totals_AndClearAll()
    {
        var baseDir = Path.Combine(_tempRoot, "db-daily-test");
        Directory.CreateDirectory(baseDir);
        File.WriteAllText(Path.Combine(baseDir, AppPaths.PortableFlagFileName), "1");
        var paths = new AppPaths(baseDir, _tempRoot);

        await using var repo = new SqliteHistoryRepository(paths, NullLogger<SqliteHistoryRepository>.Instance);
        await repo.InitializeAsync();

        var now = DateTimeOffset.UtcNow;
        await repo.AddConnectionEventAsync(new ConnectionEventRecord(now, "Connected", "Connected", null, "guid1", "ok"));
        await repo.AddTrafficRollupsAsync(
        [
            new TrafficRollupRecord(now, "guid1", 1000, 400, 1),
            new TrafficRollupRecord(now, "guid1", 2000, 600, 1),
            new TrafficRollupRecord(now.AddDays(-2), "guid1", 5000, 1500, 2)
        ]);

        var daily = await repo.GetDailyTrafficAsync(7);
        Assert.Equal(7, daily.Count);
        Assert.Equal(8000, daily.Sum(d => d.RxBytes));
        Assert.Equal(2500, daily.Sum(d => d.TxBytes));

        var recent = await repo.GetTotalTrafficSinceAsync(now.AddHours(-1));
        Assert.Equal(3000, recent.RxBytes);
        Assert.Equal(1000, recent.TxBytes);

        await repo.ClearAllAsync();
        Assert.Empty(await repo.GetRecentEventsAsync(10));
        var afterClear = await repo.GetTotalTrafficSinceAsync(now.AddDays(-10));
        Assert.Equal(0, afterClear.RxBytes);
        Assert.Equal(0, afterClear.TxBytes);
    }

    [Fact]
    public async Task NamedPipeIpc_RoundTrip_AndProfileMismatchRejected()
    {
        var pipeName = IpcProtocol.BuildPipeName($"Test_{Guid.NewGuid():N}");
        await using var server = new NamedPipeIpcServer(
            pipeName,
            expectedProfileId: "profile-a",
            editionLabel: "便携版",
            handler: (req, _) => Task.FromResult(new IpcResponse(IpcProtocol.CurrentVersion, req.RequestId, true, Message: $"echo:{req.Command}")),
            NullLogger<NamedPipeIpcServer>.Instance);
        server.Start();

        var client = new NamedPipeIpcClient(pipeName);
        var okResp = await client.SendAsync("profile-a", "status");
        Assert.NotNull(okResp);
        Assert.True(okResp!.Ok);
        Assert.Equal("echo:status", okResp.Message);

        var mismatchResp = await client.SendAsync("profile-b", "status");
        Assert.NotNull(mismatchResp);
        Assert.False(mismatchResp!.Ok);
        Assert.Equal(IpcProtocol.ErrorProfileMismatch, mismatchResp.ErrorCode);
    }

    [Fact]
    public void SingleInstance_ClosingSecondaryAllowsRetryWhenOriginalExits()
    {
        var suffix = $"Test_{Guid.NewGuid():N}";
        Assert.False(SingleInstanceGuard.IsPresent(suffix));
        using (var primary = SingleInstanceGuard.TryAcquire(suffix))
        {
            Assert.True(primary.IsPrimaryInstance);
            using (var secondary = SingleInstanceGuard.TryAcquire(suffix))
                Assert.False(secondary.IsPrimaryInstance);
            Assert.True(SingleInstanceGuard.IsPresent(suffix));
        }
        Assert.False(SingleInstanceGuard.IsPresent(suffix));
        using var retry = SingleInstanceGuard.TryAcquire(suffix);
        Assert.True(retry.IsPrimaryInstance);
    }

    [Fact]
    public async Task Ipc_NoListenerAndCallerCancellationAreDistinct()
    {
        var client = new NamedPipeIpcClient(IpcProtocol.BuildPipeName($"Test_{Guid.NewGuid():N}"));
        Assert.Null(await client.SendAsync("example", "show-window", TimeSpan.FromMilliseconds(80)));
        using var cancelled = new CancellationTokenSource();
        cancelled.Cancel();
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() =>
            client.SendAsync("example", "show-window", ct: cancelled.Token));
    }

    [Fact]
    public async Task Ipc_StalledWindowReturnsAnErrorWithoutResending()
    {
        var name = IpcProtocol.BuildPipeName($"Test_{Guid.NewGuid():N}");
        int count = 0;
        var received = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        await using var server = new NamedPipeIpcServer(name, "example", "测试",
            async (req, token) =>
            {
                Interlocked.Increment(ref count);
                received.TrySetResult();
                await Task.Delay(Timeout.Infinite, token);
                return new IpcResponse(IpcProtocol.CurrentVersion, req.RequestId, true);
            }, NullLogger<NamedPipeIpcServer>.Instance);
        server.Start();
        var result = new NamedPipeIpcClient(name).SendAsync("example", "show-window",
            responseTimeout: TimeSpan.FromMilliseconds(350));
        await received.Task.WaitAsync(TimeSpan.FromSeconds(3));
        var reply = await result.WaitAsync(TimeSpan.FromSeconds(3));
        Assert.NotNull(reply);
        Assert.False(reply.Ok);
        Assert.Equal(IpcProtocol.ErrorNoResponse, reply.ErrorCode);
        Assert.Equal(1, count);
    }

    [Fact]
    public async Task Ipc_UnrelatedReplyDoesNotCountAsOpeningTheWindow()
    {
        var name = IpcProtocol.BuildPipeName($"Test_{Guid.NewGuid():N}");
        await using var server = new NamedPipeIpcServer(name, "example", "测试",
            (_, _) => Task.FromResult(new IpcResponse(IpcProtocol.CurrentVersion, "another-request", true)),
            NullLogger<NamedPipeIpcServer>.Instance);
        server.Start();
        var reply = await new NamedPipeIpcClient(name).SendAsync("example", "show-window");
        Assert.NotNull(reply);
        Assert.False(reply.Ok);
        Assert.Equal(IpcProtocol.ErrorInvalidProtocol, reply.ErrorCode);
    }

    [Theory]
    [InlineData("vEthernet (WSL)", "Hyper-V Virtual Ethernet Adapter", true)]
    [InlineData("VMware Network Adapter VMnet8", "VMware Virtual Ethernet Adapter", true)]
    [InlineData("Clash", "Meta Tunnel Wintun", true)]
    [InlineData("Radmin VPN", "Famatech Radmin VPN Ethernet Adapter", true)]
    [InlineData("以太网", "Realtek PCIe GbE Family Controller", false)]
    [InlineData("Ethernet", "Intel(R) Ethernet Controller I225-V", false)]
    public void VirtualAdapterFilter_ClassifiesCorrectly(string name, string desc, bool expectedVirtual)
    {
        Assert.Equal(expectedVirtual, WindowsNetworkAdapterService.IsLikelyVirtualAdapter(name, desc));
    }

    [Fact]
    public void PortDiagnostics_QueriesWindowsUdpTableWithoutThrowing()
    {
        var svc = new WindowsPortDiagnosticsService();
        var list = svc.FindUdpListeners(61440, Environment.ProcessId);
        Assert.NotNull(list);
    }

    [Fact]
    public void LogRedactor_MasksSecrets()
    {
        var raw = "login user=demo password=SuperSecretPassword123 token=abcdef";
        var redacted = LogRedactor.Redact(raw);
        Assert.DoesNotContain("SuperSecretPassword123", redacted);
        Assert.DoesNotContain("abcdef", redacted);
        Assert.Contains("[REDACTED]", redacted);
    }

    [Fact]
    public void WindowsCredentialStore_SessionOnly_DoesNotPersistAndClearsCleanly()
    {
        var baseDir = Path.Combine(_tempRoot, "cred-test");
        Directory.CreateDirectory(baseDir);
        File.WriteAllText(Path.Combine(baseDir, AppPaths.PortableFlagFileName), "1");
        var paths = new AppPaths(baseDir, _tempRoot);
        var store = new JLUConnect.Infrastructure.Credentials.WindowsCredentialStore(paths);

        Assert.False(store.HasCredential("k"));
        Assert.False(store.HasPersistentCredential("k"));

        store.SaveSessionOnly("k", "tempUser", "tempPass");
        Assert.True(store.HasCredential("k"));
        Assert.False(store.HasPersistentCredential("k"));
        Assert.Equal("tempUser", store.Read("k")?.Username);

        store.ClearSessionOnly("k");
        Assert.False(store.HasCredential("k"));
        Assert.Null(store.Read("k"));
    }

    public void Dispose()
    {
        try
        {
            if (Directory.Exists(_tempRoot))
            {
                Directory.Delete(_tempRoot, recursive: true);
            }
        }
        catch
        {
            // Ignore temp cleanup issues on Windows.
        }
    }

    [Fact]
    public async Task HistoryRepository_DisposalIsIdempotent()
    {
        var paths = new AppPaths(_tempRoot, _tempRoot);
        var repo = new SqliteHistoryRepository(paths, NullLogger<SqliteHistoryRepository>.Instance);
        await repo.InitializeAsync();
        await repo.DisposeAsync();
        await repo.DisposeAsync();
    }

    [Theory]
    [InlineData(true, 204, ConnectivityState.Online)]
    [InlineData(true, 200, ConnectivityState.Unverified)]
    [InlineData(true, 302, ConnectivityState.Unverified)]
    [InlineData(true, 503, ConnectivityState.Offline)]
    [InlineData(false, 200, ConnectivityState.Online)]
    public void Probe_RejectsCaptivePortal(bool internet, int code, ConnectivityState expected)
    {
        Assert.Equal(expected, BoundConnectivityProbeService.ClassifyResponse(internet, code));
    }

    [Fact]
    public void Adapter_RequiresExplicitChoiceAndRejectsSavedVirtualInterface()
    {
        var a = new WiredAdapterInfo("a", "LAN", "Physical", null, true, true, false, 1000,
            "192.0.2.1", null, null, null);
        var b = a with { Guid = "b", IsLinkUp = false };
        var v = a with { Guid = "v", IsVirtualLikely = true };
        Assert.Null(WindowsNetworkAdapterService.ChooseAdapter([a,b], null, out var missing));
        Assert.False(missing);
        Assert.Same(a, WindowsNetworkAdapterService.ChooseAdapter([a,v], null, out _));
        Assert.Same(b, WindowsNetworkAdapterService.ChooseAdapter([a,b], "B", out _));
        Assert.Null(WindowsNetworkAdapterService.ChooseAdapter([a,v], "v", out missing));
        Assert.True(missing);
    }

    [Fact]
    public void HardwareLookup_CanReadWindowsInterfaceTable()
    {
        Assert.Equal(1352, WindowsInterfaceInfo.RowSize);
        var all = System.Net.NetworkInformation.NetworkInterface.GetAllNetworkInterfaces();
        Assert.Contains(all, nic => WindowsInterfaceInfo.Read(nic.Id).HasValue);
        _ = new WindowsNetworkAdapterService().GetWiredCandidates();
    }

    [Fact]
    public void Update_OnlyOffersAnIntactDifferentLocalBuild()
    {
        var from = Path.Combine(_tempRoot, "builds", "0.2.1-a");
        var to = Directory.CreateDirectory(Path.Combine(_tempRoot, "builds", "0.3.0-b")).FullName;
        var launcher = Path.Combine(_tempRoot, LocalInstallation.EntryName);
        var marker = Path.Combine(_tempRoot, "active.txt");
        File.WriteAllText(launcher, "fixture");
        File.WriteAllText(marker, "0.3.0-b");
        Assert.Null(LocalInstallation.PendingEntry(from, false));
        foreach (var file in new[] { "JLUConnect.App.exe", "JLUConnect.App.dll", "JLUConnect.App.deps.json",
            "JLUConnect.App.runtimeconfig.json", "JLUConnect.Core.dll", "JLUConnect.Infrastructure.dll", "Wpf.Ui.dll", "e_sqlite3.dll" })
            File.WriteAllText(Path.Combine(to, file), "fixture");
        Assert.Equal(launcher, LocalInstallation.PendingEntry(from, false));
        Assert.Null(LocalInstallation.PendingEntry(to + Path.DirectorySeparatorChar, false));
        Assert.Null(LocalInstallation.PendingEntry(from, true));
        File.WriteAllText(Path.Combine(to, "portable.flag"), "");
        Assert.Null(LocalInstallation.PendingEntry(from, false));
        File.WriteAllText(marker, "../other");
        Assert.Null(LocalInstallation.Resolve(_tempRoot, "active.txt"));
    }

    [Fact]
    public void LauncherRejectsSplitBuildUntilBackgroundComponentsArePresent()
    {
        const string id = "0.4.0-build";
        var dir = Directory.CreateDirectory(Path.Combine(_tempRoot, "builds", id)).FullName;
        File.WriteAllText(Path.Combine(_tempRoot, "active.txt"), id);
        foreach (var file in new[] { "JLUConnect.App.exe", "JLUConnect.App.dll", "JLUConnect.App.deps.json",
            "JLUConnect.App.runtimeconfig.json", "JLUConnect.Core.dll", "JLUConnect.Infrastructure.dll", "Wpf.Ui.dll", "e_sqlite3.dll" })
            File.WriteAllText(Path.Combine(dir, file), "fixture");
        foreach (var file in new[] { "JLUConnect.Agent.exe", "JLUConnect.Agent.dll", "JLUConnect.Agent.deps.json",
            "JLUConnect.Agent.runtimeconfig.json", "Serilog.Extensions.Logging.dll" })
        {
            Assert.Null(LocalInstallation.Resolve(_tempRoot, "active.txt"));
            File.WriteAllText(Path.Combine(dir, file), "fixture");
        }
        Assert.Equal(dir, LocalInstallation.Resolve(_tempRoot, "active.txt"));
    }

    [Fact]
    public void AutoStart_UsesFixedLauncherOnlyForManagedDesktopBuilds()
    {
        var folder = Directory.CreateDirectory(Path.Combine(_tempRoot, "builds", "0.3.0-1")).FullName;
        var stored = new AppPaths(folder, _tempRoot);
        const string fallback = "JLUConnect.App.exe";
        Assert.Equal(fallback, RegistryAutoStartService.StartupPath(stored, fallback));
        var launcher = Path.Combine(_tempRoot, "吉连.exe");
        File.WriteAllText(launcher, "fixture");
        File.WriteAllText(Path.Combine(_tempRoot, "active.txt"), "0.3.0-1");
        Assert.Equal(launcher, RegistryAutoStartService.StartupPath(stored, fallback));
        File.WriteAllText(Path.Combine(folder, "portable.flag"), "");
        Assert.Equal(fallback, RegistryAutoStartService.StartupPath(new AppPaths(folder, _tempRoot), fallback));
        Assert.Equal(stored.ProfileId, new AppPaths(Path.Combine(_tempRoot, "builds", "0.3.0-2"), _tempRoot).ProfileId);
    }

    [Fact]
    public void AutoStart_SeparatesProfilesAndChecksOwnership()
    {
        var first = new AppPaths(_tempRoot, _tempRoot);
        File.WriteAllText(Path.Combine(_tempRoot, "portable.flag"), "");
        var second = new AppPaths(_tempRoot, _tempRoot);
        Assert.NotEqual(RegistryAutoStartService.GetValueName(first), RegistryAutoStartService.GetValueName(second));
        var path = Path.Combine(_tempRoot, "Test Client.exe");
        Assert.True(RegistryAutoStartService.OwnsEntry($"\"{path}\" --tray", path));
        Assert.False(RegistryAutoStartService.OwnsEntry($"\"{path}\" --tray", path + ".other"));
    }
}
