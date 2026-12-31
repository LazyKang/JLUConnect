using System.Diagnostics;
using System.IO.Pipes;
using System.Threading.Channels;
using JLUConnect.Infrastructure.Ipc;
using Serilog;

namespace JLUConnect.Agent;

// The window process is expendable. Its lifetime never owns a session or the public IPC server.
internal sealed class DesktopHost(AgentRuntime runtime) : IAsyncDisposable
{
    private readonly object _gate = new();
    private readonly CancellationTokenSource _stop = new();
    private Channel<string>? _events;
    private Task<int>? _child;
    private bool _closing;
    public event Action? LaunchFailed;
    public int ChildId { get; private set; }

    public void Open(string page = "main")
    {
        lock (_gate)
        {
            if (_stop.IsCancellationRequested) return;
            if (_events is not null && !_closing && _events.Writer.TryWrite(page)) return;
            var previous = _child;
            var events = Channel.CreateUnbounded<string>(new() { SingleReader = true });
            events.Writer.TryWrite(page);
            _events = events;
            _closing = false;
            _child = Task.Run(async () =>
            {
                if (previous is not null) await previous.ConfigureAwait(false);
                return await RunAsync(events, _stop.Token).ConfigureAwait(false);
            });
        }
    }

    public Task<int> WaitForExitAsync()
    {
        lock (_gate) return _child ?? Task.FromResult(0);
    }

    private async Task<int> RunAsync(Channel<string> events, CancellationToken stopping)
    {
        using var lifetime = CancellationTokenSource.CreateLinkedTokenSource(stopping);
        var ct = lifetime.Token;
        Process? child = null;
        Task? push = null;
        var stateQueued = 0;
        void Changed(object? sender, EventArgs e)
        {
            if (Interlocked.Exchange(ref stateQueued, 1) == 0) events.Writer.TryWrite("state");
        }
        void Update<T>(object? sender, T e) => Changed(sender, EventArgs.Empty);
        var ready = false;
        var closing = false;
        try
        {
            var token = Guid.NewGuid();
            using var pipe = new NamedPipeServerStream(DesktopWire.PipeName(token), PipeDirection.InOut, 1,
                PipeTransmissionMode.Byte, PipeOptions.Asynchronous | PipeOptions.CurrentUserOnly | PipeOptions.FirstPipeInstance);
            var start = new ProcessStartInfo(Path.Combine(AppContext.BaseDirectory, "JLUConnect.App.exe"))
            {
                WorkingDirectory = AppContext.BaseDirectory,
                UseShellExecute = false,
                ArgumentList = { "--view", token.ToString("N"), Environment.ProcessId.ToString() }
            };
            child = Process.Start(start) ?? throw new IOException("无法创建界面进程。");
            ChildId = child.Id;
            using (var timeout = CancellationTokenSource.CreateLinkedTokenSource(ct))
            {
                timeout.CancelAfter(TimeSpan.FromSeconds(12));
                await pipe.WaitForConnectionAsync(timeout.Token).ConfigureAwait(false);
            }
            DesktopWire.VerifyChild(pipe, child.Id);
            using var wire = new DesktopWire(pipe);
            runtime.RefreshCredentialFlag();
            runtime.Monitor.SetWindowVisible(true);
            runtime.Coordinator.SnapshotChanged += Update;
            runtime.Monitor.SampleCollected += Update;
            runtime.Monitor.InternetProbeUpdated += Update;
            runtime.Monitor.TrafficSaved += Changed;
            await wire.SendAsync("state", 0, runtime.Capture(), ct).ConfigureAwait(false);
            ready = true;
            push = Task.Run(async () =>
            {
                try
                {
                    await foreach (var kind in events.Reader.ReadAllAsync(ct).ConfigureAwait(false))
                    {
                        if (kind == "state")
                        {
                            Interlocked.Exchange(ref stateQueued, 0);
                            await wire.SendAsync("state", 0, runtime.Capture(), ct).ConfigureAwait(false);
                        }
                        else await wire.SendAsync("open", 0, kind, ct).ConfigureAwait(false);
                    }
                }
                finally { lifetime.Cancel(); }
            }, ct);
            while (!ct.IsCancellationRequested)
            {
                var msg = await wire.ReceiveAsync(ct).ConfigureAwait(false);
                if (msg.Kind == "closing")
                {
                    closing = true;
                    lock (_gate) if (_events == events) _closing = true;
                    break;
                }
                object? reply;
                try { reply = await runtime.HandleDesktopAsync(msg, ct).ConfigureAwait(false); }
                catch (Exception ex) when (!ct.IsCancellationRequested)
                {
                    Log.Warning("Desktop request failed ({Type})", ex.GetType().Name);
                    await wire.SendAsync("reply", msg.Id, null, ct, "操作未完成，请检查设置或重新打开吉连。").ConfigureAwait(false);
                    continue;
                }
                if (reply is null)
                {
                    // Deliver updated preferences and credential flags before acknowledging a save.
                    await wire.SendAsync("state", 0, runtime.Capture(), ct).ConfigureAwait(false);
                }
                await wire.SendAsync("reply", msg.Id, reply, ct).ConfigureAwait(false);
            }
        }
        catch (Exception ex) when (ex is IOException or OperationCanceledException or ObjectDisposedException)
        {
            if (!ready && !stopping.IsCancellationRequested) LaunchFailed?.Invoke();
        }
        catch (Exception ex)
        {
            Log.Warning("Window channel closed ({Type})", ex.GetType().Name);
            if (!stopping.IsCancellationRequested) LaunchFailed?.Invoke();
        }
        finally
        {
            lock (_gate) if (_events == events) _closing = true;
            runtime.Coordinator.SnapshotChanged -= Update;
            runtime.Monitor.SampleCollected -= Update;
            runtime.Monitor.InternetProbeUpdated -= Update;
            runtime.Monitor.TrafficSaved -= Changed;
            runtime.Monitor.SetWindowVisible(false);
            events.Writer.TryComplete();
            lifetime.Cancel();
            if (push is not null) try { await push.ConfigureAwait(false); } catch (Exception) when (ct.IsCancellationRequested) { }
        }
        var code = -1;
        if (child is not null)
        {
            using (child)
            {
                try
                {
                    await child.WaitForExitAsync().WaitAsync(TimeSpan.FromSeconds(4)).ConfigureAwait(false);
                    code = child.ExitCode;
                }
                catch (TimeoutException) { Log.Warning("UI process still closing"); }
            }
        }
        if (!closing && !stopping.IsCancellationRequested && ready && code != 0) LaunchFailed?.Invoke();
        return code;
    }

    public async ValueTask DisposeAsync()
    {
        _stop.Cancel();
        await WaitForExitAsync().ConfigureAwait(false);
        _stop.Dispose();
    }
}
