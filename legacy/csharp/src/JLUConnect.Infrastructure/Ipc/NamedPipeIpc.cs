using System.IO.Pipes;
using System.Text;
using System.Text.Json;
using Microsoft.Extensions.Logging;

namespace JLUConnect.Infrastructure.Ipc;

public sealed class NamedPipeIpcServer : IAsyncDisposable
{
    private static readonly JsonSerializerOptions JsonOptions = new()
    {
        PropertyNamingPolicy = JsonNamingPolicy.CamelCase
    };

    private readonly string _pipeName;
    private readonly string _expectedProfileId;
    private readonly string _editionLabel;
    private readonly Func<IpcRequest, CancellationToken, Task<IpcResponse>> _handler;
    private readonly ILogger<NamedPipeIpcServer> _logger;
    private readonly CancellationTokenSource _cts = new();
    private Task? _listenTask;

    public NamedPipeIpcServer(
        string pipeName,
        string expectedProfileId,
        string editionLabel,
        Func<IpcRequest, CancellationToken, Task<IpcResponse>> handler,
        ILogger<NamedPipeIpcServer> logger)
    {
        _pipeName = pipeName;
        _expectedProfileId = expectedProfileId;
        _editionLabel = editionLabel;
        _handler = handler;
        _logger = logger;
    }

    public void Start()
    {
        _listenTask ??= Task.Run(() => ListenLoopAsync(_cts.Token));
    }

    private async Task ListenLoopAsync(CancellationToken ct)
    {
        while (!ct.IsCancellationRequested)
        {
            NamedPipeServerStream? server = null;
            try
            {
                server = new NamedPipeServerStream(
                    _pipeName,
                    PipeDirection.InOut,
                    maxNumberOfServerInstances: 4,
                    PipeTransmissionMode.Byte,
                    PipeOptions.Asynchronous | PipeOptions.CurrentUserOnly);

                await server.WaitForConnectionAsync(ct).ConfigureAwait(false);
                var connectedServer = server;
                server = null;
                _ = Task.Run(() => HandleClientAsync(connectedServer, ct), ct);
            }
            catch (OperationCanceledException)
            {
                server?.Dispose();
                break;
            }
            catch (Exception ex)
            {
                server?.Dispose();
                _logger.LogWarning(ex, "NamedPipeIpcServer accept loop error on {PipeName}", _pipeName);
                try { await Task.Delay(250, ct).ConfigureAwait(false); } catch { break; }
            }
        }
    }

    private async Task HandleClientAsync(NamedPipeServerStream stream, CancellationToken ct)
    {
        using var _ = stream;
        using var timeoutCts = CancellationTokenSource.CreateLinkedTokenSource(ct);
        timeoutCts.CancelAfter(TimeSpan.FromSeconds(10));

        try
        {
            var reqBytes = await ReadLengthPrefixedAsync(stream, timeoutCts.Token).ConfigureAwait(false);
            if (reqBytes is null)
            {
                return;
            }

            IpcRequest? request;
            try
            {
                request = JsonSerializer.Deserialize<IpcRequest>(reqBytes, JsonOptions);
            }
            catch
            {
                await WriteResponseAsync(stream, new IpcResponse(
                    IpcProtocol.CurrentVersion, string.Empty, false,
                    IpcProtocol.ErrorBadRequest, "IPC 请求格式无效。"), timeoutCts.Token).ConfigureAwait(false);
                return;
            }

            if (request is null || request.ProtocolVersion != IpcProtocol.CurrentVersion)
            {
                await WriteResponseAsync(stream, new IpcResponse(
                    IpcProtocol.CurrentVersion, request?.RequestId ?? string.Empty, false,
                    IpcProtocol.ErrorInvalidProtocol, "IPC 协议版本不兼容。"), timeoutCts.Token).ConfigureAwait(false);
                return;
            }

            if (!string.Equals(request.ProfileId, _expectedProfileId, StringComparison.OrdinalIgnoreCase))
            {
                await WriteResponseAsync(stream, new IpcResponse(
                    IpcProtocol.CurrentVersion, request.RequestId, false,
                    IpcProtocol.ErrorProfileMismatch,
                    $"当前运行的是【{_editionLabel}】，与请求的配置目录不匹配，已拒绝交叉操作。"), timeoutCts.Token).ConfigureAwait(false);
                return;
            }

            var response = await _handler(request, timeoutCts.Token).ConfigureAwait(false);
            await WriteResponseAsync(stream, response, timeoutCts.Token).ConfigureAwait(false);
        }
        catch (Exception ex) when (ex is IOException or OperationCanceledException)
        {
            // Client disconnected or timed out.
        }
        catch (Exception ex)
        {
            _logger.LogWarning(ex, "Unhandled error handling IPC request");
        }
    }

    internal static async Task<byte[]?> ReadLengthPrefixedAsync(Stream stream, CancellationToken ct)
    {
        var lenBuf = new byte[4];
        var read = await ReadExactAsync(stream, lenBuf, ct).ConfigureAwait(false);
        if (read == 0) return null;

        var length = BitConverter.ToInt32(lenBuf, 0);
        if (length <= 0 || length > IpcProtocol.MaxMessageBytes)
        {
            throw new InvalidDataException($"IPC frame length out of bounds: {length}");
        }

        var payload = new byte[length];
        await ReadExactAsync(stream, payload, ct).ConfigureAwait(false);
        return payload;
    }

    internal static async Task WriteLengthPrefixedAsync(Stream stream, byte[] payload, CancellationToken ct)
    {
        if (payload.Length > IpcProtocol.MaxMessageBytes)
        {
            throw new InvalidDataException("IPC response exceeds size limit.");
        }

        var lenBuf = BitConverter.GetBytes(payload.Length);
        await stream.WriteAsync(lenBuf, ct).ConfigureAwait(false);
        await stream.WriteAsync(payload, ct).ConfigureAwait(false);
        await stream.FlushAsync(ct).ConfigureAwait(false);
    }

    private static Task WriteResponseAsync(Stream stream, IpcResponse response, CancellationToken ct)
    {
        var bytes = JsonSerializer.SerializeToUtf8Bytes(response, JsonOptions);
        return WriteLengthPrefixedAsync(stream, bytes, ct);
    }

    private static async Task<int> ReadExactAsync(Stream stream, byte[] buffer, CancellationToken ct)
    {
        int offset = 0;
        while (offset < buffer.Length)
        {
            var n = await stream.ReadAsync(buffer.AsMemory(offset, buffer.Length - offset), ct).ConfigureAwait(false);
            if (n == 0)
            {
                if (offset == 0) return 0;
                throw new EndOfStreamException("IPC stream closed unexpectedly.");
            }
            offset += n;
        }
        return offset;
    }

    public async ValueTask DisposeAsync()
    {
        _cts.Cancel();
        if (_listenTask is not null)
        {
            try
            {
                await _listenTask.ConfigureAwait(false);
            }
            catch
            {
                // Ignore shutdown errors.
            }
        }
        _cts.Dispose();
    }
}

public sealed class NamedPipeIpcClient
{
    private static readonly JsonSerializerOptions JsonOptions = new()
    {
        PropertyNamingPolicy = JsonNamingPolicy.CamelCase
    };

    private readonly string _pipeName;

    public NamedPipeIpcClient(string pipeName)
    {
        _pipeName = pipeName;
    }

    public async Task<IpcResponse?> SendAsync(
        string profileId,
        string command,
        TimeSpan? connectTimeout = null,
        TimeSpan? responseTimeout = null,
        CancellationToken ct = default)
    {
        var cTimeout = connectTimeout ?? TimeSpan.FromSeconds(2);
        var rTimeout = responseTimeout ?? TimeSpan.FromSeconds(8);

        using var client = new NamedPipeClientStream(
            ".",
            _pipeName,
            PipeDirection.InOut,
            PipeOptions.Asynchronous | PipeOptions.CurrentUserOnly);

        var req = new IpcRequest(
            ProtocolVersion: IpcProtocol.CurrentVersion,
            RequestId: Guid.NewGuid().ToString("N"),
            ProfileId: profileId,
            Command: command);

        IpcResponse Failure(string code, string message) =>
            new(IpcProtocol.CurrentVersion, req.RequestId, false, code, message);

        // Only a failure before connecting may mean the app isn't running. Once a
        // request could have been delivered the CLI must not resend it automatically.
        bool connected = false;
        try
        {
            await client.ConnectAsync((int)cTimeout.TotalMilliseconds, ct).ConfigureAwait(false);
            connected = true;
            using var cts = CancellationTokenSource.CreateLinkedTokenSource(ct);
            cts.CancelAfter(rTimeout);

            var bytes = JsonSerializer.SerializeToUtf8Bytes(req, JsonOptions);
            await NamedPipeIpcServer.WriteLengthPrefixedAsync(client, bytes, cts.Token).ConfigureAwait(false);
            var result = await NamedPipeIpcServer.ReadLengthPrefixedAsync(client, cts.Token).ConfigureAwait(false);
            if (result is null) return Failure(IpcProtocol.ErrorNoResponse, IpcProtocol.NoResponseMessage);
            var reply = JsonSerializer.Deserialize<IpcResponse>(result, JsonOptions);
            return reply is not null && reply.RequestId == req.RequestId && reply.ProtocolVersion == req.ProtocolVersion
                ? reply
                : Failure(IpcProtocol.ErrorInvalidProtocol, "收到不匹配的回复，请核对正在运行的吉连版本。");
        }
        catch (Exception ex) when (!connected && ex is TimeoutException or IOException)
        {
            ct.ThrowIfCancellationRequested();
            return null;
        }
        catch (OperationCanceledException) when (!ct.IsCancellationRequested)
        {
            return Failure(IpcProtocol.ErrorNoResponse, IpcProtocol.NoResponseMessage);
        }
        catch (Exception ex) when (ex is IOException or TimeoutException or UnauthorizedAccessException)
        {
            ct.ThrowIfCancellationRequested();
            return Failure(IpcProtocol.ErrorNoResponse, IpcProtocol.NoResponseMessage);
        }
        catch (Exception ex) when (ex is JsonException or InvalidDataException)
        {
            return Failure(IpcProtocol.ErrorInvalidProtocol, "无法读取后台回复，请核对正在运行的吉连版本。");
        }
    }
}
