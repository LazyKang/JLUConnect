using System.Diagnostics;
using JLUConnect.Core.Auth;
using JLUConnect.Core.Interfaces;
using JLUConnect.Core.Models;
using JLUConnect.Infrastructure.Ipc;
using JLUConnect.Infrastructure.Storage;
using Microsoft.Extensions.Logging.Abstractions;

namespace JLUConnect.Agent;

// Release check with a fresh, disposable profile. No system adapter lookup, credential access,
// public production pipe, tray icon, system configuration changes or outgoing requests.
internal sealed class OfflineFixture : ICredentialStore, INetworkAdapterService, IConnectivityProbeService
{
    private readonly WiredAdapterInfo _device = new("TestOnly", "演示网卡", "Example", null, true, true,
        false, 1000000000, "192.0.2.10", null, null, null);
    public IReadOnlyList<WiredAdapterInfo> GetWiredCandidates(bool includeVirtual = false) => [_device];
    public WiredAdapterInfo ResolveSelectedAdapter(string? guid, out bool missing) { missing = false; return _device; }
    public bool HasCredential(string key) => false;
    public bool HasPersistentCredential(string key) => false;
    public SavedCredentialInfo? Read(string key) => null;
    public void Save(string key, string username, string password) => throw new NotSupportedException();
    public void SaveSessionOnly(string key, string username, string password) => throw new NotSupportedException();
    public void ClearSessionOnly(string key) { }
    public void Delete(string key) => throw new NotSupportedException();
    public Task<ConnectivityProbeResult> ProbeCampusAsync(string? localIpv4, CancellationToken ct = default) => throw new NotSupportedException();
    public Task<ConnectivityProbeResult> ProbeInternetAsync(string? localIpv4, CancellationToken ct = default) => throw new NotSupportedException();

    public static async Task<int> RunAsync()
    {
        using var writer = new StreamWriter(Console.OpenStandardOutput()) { AutoFlush = true };
        var folder = Directory.CreateTempSubdirectory("JluAgentCheck-");
        try
        {
            var paths = new AppPaths(folder.FullName, folder.FullName);
            await using var runtime = new AgentRuntime(paths, NullLoggerFactory.Instance, new OfflineFixture());
            await runtime.StartAsync();
            await using var desktop = new DesktopHost(runtime);
            var suffix = $"Check_{Guid.NewGuid():N}";
            var pipe = IpcProtocol.BuildPipeName(suffix);
            await using var ipc = new NamedPipeIpcServer(pipe, paths.ProfileId, "自检",
                (req, ct) => runtime.HandlePublicAsync(req, ct, () => Task.CompletedTask), NullLogger<NamedPipeIpcServer>.Instance);
            ipc.Start();
            var client = new NamedPipeIpcClient(pipe);
            if ((await client.SendAsync(paths.ProfileId, "login"))?.Ok != true) return 11;
            var wait = Stopwatch.StartNew();
            while (runtime.Coordinator.Snapshot.LastHeartbeatRtt is null && wait.Elapsed < TimeSpan.FromSeconds(5))
                await Task.Delay(20);
            var id = runtime.Coordinator.Snapshot.SessionId;
            if (!id.HasValue || runtime.Coordinator.Snapshot.LastHeartbeatRtt is null || !runtime.Coordinator.Snapshot.IsSimulatedProvider) return 12;
            var children = new HashSet<int>();
            foreach (var step in new[] { "verify", "drop", "verify" })
            {
                desktop.Open(step);
                var code = await desktop.WaitForExitAsync().WaitAsync(TimeSpan.FromSeconds(23));
                writer.WriteLine($"UI {step}, exit {code}, agent session intact = {runtime.Coordinator.Snapshot.SessionId == id}");
                if (code != 0 || !children.Add(desktop.ChildId)) return 13;
                var status = await client.SendAsync(paths.ProfileId, "status");
                if (status?.Ok != true || runtime.Coordinator.Snapshot.SessionId != id ||
                    runtime.Coordinator.Snapshot.State != SessionState.Connected) return 14;
            }
            if ((await client.SendAsync(paths.ProfileId, "store"))?.ErrorCode != IpcProtocol.ErrorUnsupportedCommand) return 15;
            var frame = runtime.Capture();
            writer.WriteLine($"Isolated agent: private={frame.AgentPrivateBytes/1048576.0:F1} MiB; working set={frame.AgentWorkingSet/1048576.0:F1} MiB");
            if ((await client.SendAsync(paths.ProfileId, "logout"))?.Ok != true) return 16;
            return runtime.Coordinator.Snapshot.State == SessionState.Disconnected ? 0 : 17;
        }
        catch (Exception ex) { writer.WriteLine(ex.ToString()); return 18; }
        finally
        {
            Microsoft.Data.Sqlite.SqliteConnection.ClearAllPools();
            try { folder.Delete(true); } catch (IOException) { }
        }
    }
}
