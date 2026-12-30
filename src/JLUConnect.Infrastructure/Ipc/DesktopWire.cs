using System.Diagnostics;
using System.IO.Pipes;
using System.Runtime.InteropServices;
using System.Text.Json;
using JLUConnect.Core.Models;
using Microsoft.Win32.SafeHandles;

namespace JLUConnect.Infrastructure.Ipc;

// This private, per-window-process channel does not share commands or framing with CLI requests.
// The only launch arguments are the endpoint identifier and the parent process ID.
public sealed record DesktopState(
    SessionSnapshot Session, AppSettings Settings, WiredAdapterInfo? Adapter, bool MissingAdapter,
    TrafficSample? Latest, IReadOnlyList<TrafficSample> Samples, ConnectivityProbeResult? Internet,
    long Rx, long Tx, long PendingRx, long PendingTx, long HistoryRevision,
    bool SessionOnly, bool Remembered, bool SettingsRecovered, bool Isolated, long AgentPrivateBytes, long AgentWorkingSet);

public sealed record DesktopPacket(string Kind, long Id, JsonElement Data, string? Error)
{
    public T As<T>() => Data.Deserialize<T>() ?? throw new InvalidDataException("后台数据不完整。");
}

public sealed class DesktopWire(PipeStream stream) : IDisposable
{
    private readonly SemaphoreSlim _writeGate = new(1, 1);
    public static string PipeName(Guid token) => $"JLUConnect.View.{token:N}";

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetNamedPipeClientProcessId(SafePipeHandle pipe, out uint pid);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetNamedPipeServerProcessId(SafePipeHandle pipe, out uint pid);

    public static void VerifyChild(NamedPipeServerStream pipe, int childId)
    {
        if (!GetNamedPipeClientProcessId(pipe.SafePipeHandle, out var pid) || pid != childId)
            throw new UnauthorizedAccessException("无法确认界面进程。");
    }

    public static async Task<DesktopWire> ConnectAsync(Guid token, int parentId, CancellationToken ct)
    {
        var pipe = new NamedPipeClientStream(".", PipeName(token), PipeDirection.InOut,
            PipeOptions.CurrentUserOnly | PipeOptions.Asynchronous);
        try
        {
            await pipe.ConnectAsync(8000, ct).ConfigureAwait(false);
            if (!GetNamedPipeServerProcessId(pipe.SafePipeHandle, out var pid) || pid != parentId)
                throw new UnauthorizedAccessException("无法确认后台进程。");
            using var parent = Process.GetProcessById(parentId);
            if (!string.Equals(parent.MainModule?.FileName, Path.Combine(AppContext.BaseDirectory, "JLUConnect.Agent.exe"),
                    StringComparison.OrdinalIgnoreCase))
                throw new UnauthorizedAccessException("后台与界面来自不同版本目录。");
            return new DesktopWire(pipe);
        }
        catch { pipe.Dispose(); throw; }
    }

    public async Task SendAsync(string kind, long id, object? data, CancellationToken ct, string? error = null)
    {
        await _writeGate.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            var bytes = JsonSerializer.SerializeToUtf8Bytes(new { Kind = kind, Id = id, Data = data, Error = error });
            try { await NamedPipeIpcServer.WriteLengthPrefixedAsync(stream, bytes, ct).ConfigureAwait(false); }
            finally { if (kind == "store") Array.Clear(bytes); }
        }
        finally { _writeGate.Release(); }
    }

    public async Task<DesktopPacket> ReceiveAsync(CancellationToken ct)
    {
        var bytes = await NamedPipeIpcServer.ReadLengthPrefixedAsync(stream, ct).ConfigureAwait(false)
            ?? throw new EndOfStreamException();
        try { return JsonSerializer.Deserialize<DesktopPacket>(bytes) ?? throw new InvalidDataException(); }
        finally { Array.Clear(bytes); }
    }

    public void Dispose() => stream.Dispose();
}

