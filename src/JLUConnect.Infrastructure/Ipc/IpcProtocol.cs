using System.Diagnostics;
using System.Security.Cryptography;
using System.Security.Principal;
using System.Text;

namespace JLUConnect.Infrastructure.Ipc;

public sealed class SingleInstanceGuard : IDisposable
{
    private Mutex? _mutex;
    private bool _ownsMutex;

    private SingleInstanceGuard(Mutex mutex, bool ownsMutex, string mutexName)
    {
        _mutex = mutex;
        _ownsMutex = ownsMutex;
        MutexName = mutexName;
    }

    public bool IsPrimaryInstance => _ownsMutex;
    public string MutexName { get; }

    public static string ComputeUserSidHash()
    {
        using var id = WindowsIdentity.GetCurrent();
        var sid = id.User?.Value ?? Environment.UserName;
        var hash = SHA256.HashData(Encoding.UTF8.GetBytes(sid));
        return Convert.ToHexString(hash)[..12].ToLowerInvariant();
    }

    public static string BuildMutexName(string? customSuffix = null)
    {
        var sidHash = ComputeUserSidHash();
        // Always Local\ scoped to match per-user-session instance semantics.
        return string.IsNullOrWhiteSpace(customSuffix)
            ? $@"Local\JLUConnect.SingleInstance.{sidHash}"
            : $@"Local\JLUConnect.SingleInstance.{sidHash}.{customSuffix}";
    }

    public static SingleInstanceGuard TryAcquire(string? customSuffix = null)
    {
        var name = BuildMutexName(customSuffix);
        var mutex = new Mutex(initiallyOwned: true, name, out var createdNew);
        return new SingleInstanceGuard(mutex, createdNew, name);
    }

    // A pipe timeout alone cannot distinguish an absent app from one that is still starting.
    public static bool IsPresent(string? customSuffix = null)
    {
        try
        {
            if (!Mutex.TryOpenExisting(BuildMutexName(customSuffix), out var existing)) return false;
            existing.Dispose();
            return true;
        }
        catch (UnauthorizedAccessException)
        {
            // The guard exists but the caller does not have permission to open it.
            return true;
        }
    }

    public void Dispose()
    {
        var mutex = Interlocked.Exchange(ref _mutex, null);
        if (mutex is null) return;
        if (_ownsMutex)
        {
            try
            {
                mutex.ReleaseMutex();
            }
            catch (ApplicationException)
            {
                // May occur if disposed from a different thread than creator.
            }
            _ownsMutex = false;
        }
        mutex.Dispose();
    }
}

public static class IpcProtocol
{
    public const int CurrentVersion = 1;
    public const int MaxMessageBytes = 64 * 1024;
    public const string ErrorProfileMismatch = "ProfileMismatch";
    public const string ErrorUnsupportedCommand = "UnsupportedCommand";
    public const string ErrorInvalidProtocol = "InvalidProtocol";
    public const string ErrorBadRequest = "BadRequest";
    public const string ErrorMissingCredential = "MissingCredential";
    public const string ErrorNoResponse = "NoResponse";
    public const string NoResponseMessage = "吉连已在后台运行，但暂时没有响应。请稍后重试，或双击托盘里的吉连图标打开主窗口。";

    public static string BuildPipeName(string? customSuffix = null)
    {
        var sidHash = SingleInstanceGuard.ComputeUserSidHash();
        var sessionId = Process.GetCurrentProcess().SessionId;
        return string.IsNullOrWhiteSpace(customSuffix)
            ? $"JLUConnect.IPC.{sidHash}.S{sessionId}"
            : $"JLUConnect.IPC.{sidHash}.S{sessionId}.{customSuffix}";
    }
}

public sealed record IpcRequest(
    int ProtocolVersion,
    string RequestId,
    string ProfileId,
    string Command,
    string? EditionLabel = null);

public sealed record IpcResponse(
    int ProtocolVersion,
    string RequestId,
    bool Ok,
    string? ErrorCode = null,
    string? Message = null,
    string? PayloadJson = null);
