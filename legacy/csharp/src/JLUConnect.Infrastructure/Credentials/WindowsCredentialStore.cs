using System.Collections.Concurrent;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Text;
using JLUConnect.Core.Interfaces;
using JLUConnect.Core.Models;

namespace JLUConnect.Infrastructure.Credentials;

/// <summary>
/// Stores campus credentials in Windows Credential Manager (advapi32 CredWriteW / CredReadW),
/// isolated per user and per ProfileId so installed and portable copies never collide and copying
/// a portable folder does not leak saved passwords.
/// Also supports genuine in-memory session-only credentials when "Remember Password" is unchecked.
/// </summary>
public sealed class WindowsCredentialStore : ICredentialStore
{
    private const uint CRED_TYPE_GENERIC = 1;
    private const uint CRED_PERSIST_LOCAL_MACHINE = 2;
    private const int ERROR_NOT_FOUND = 1168;

    private readonly IAppPaths _paths;
    private readonly ConcurrentDictionary<string, SavedCredentialInfo> _sessionOnly = new(StringComparer.OrdinalIgnoreCase);

    public WindowsCredentialStore(IAppPaths paths)
    {
        _paths = paths;
    }

    public string GetTargetName(string credentialKey) =>
        $"JLUConnect:{_paths.ProfileId}:{credentialKey}";

    public bool HasCredential(string credentialKey)
    {
        var target = GetTargetName(credentialKey);
        return _sessionOnly.ContainsKey(target) || HasPersistentCredential(credentialKey);
    }

    public bool HasPersistentCredential(string credentialKey) =>
        ReadPersistent(GetTargetName(credentialKey)) is not null;

    public SavedCredentialInfo? Read(string credentialKey)
    {
        var target = GetTargetName(credentialKey);
        if (_sessionOnly.TryGetValue(target, out var transient))
        {
            return transient;
        }
        return ReadPersistent(target);
    }

    public void SaveSessionOnly(string credentialKey, string username, string password)
    {
        var target = GetTargetName(credentialKey);
        _sessionOnly[target] = new SavedCredentialInfo(username, password ?? string.Empty);
    }

    public bool HasSessionOnly(string credentialKey) =>
        _sessionOnly.ContainsKey(GetTargetName(credentialKey));

    public void ClearSessionOnly(string credentialKey)
    {
        var target = GetTargetName(credentialKey);
        _sessionOnly.TryRemove(target, out _);
    }

    public void Save(string credentialKey, string username, string password)
    {
        var target = GetTargetName(credentialKey);
        _sessionOnly.TryRemove(target, out _);

        var secretBytes = Encoding.Unicode.GetBytes(password ?? string.Empty);
        var blobPtr = IntPtr.Zero;
        try
        {
            blobPtr = Marshal.AllocHGlobal(secretBytes.Length);
            Marshal.Copy(secretBytes, 0, blobPtr, secretBytes.Length);

            var cred = new CREDENTIAL
            {
                Type = CRED_TYPE_GENERIC,
                TargetName = target,
                UserName = username,
                CredentialBlob = blobPtr,
                CredentialBlobSize = (uint)secretBytes.Length,
                Persist = CRED_PERSIST_LOCAL_MACHINE,
                Comment = "JLU Connect (吉连) campus credential"
            };

            if (!CredWriteW(ref cred, 0))
            {
                throw new Win32Exception(Marshal.GetLastWin32Error(), "写入 Windows 凭据管理器失败。");
            }
        }
        finally
        {
            Array.Clear(secretBytes, 0, secretBytes.Length);
            if (blobPtr != IntPtr.Zero)
            {
                for (var i = 0; i < secretBytes.Length; i++)
                {
                    Marshal.WriteByte(blobPtr, i, 0);
                }
                Marshal.FreeHGlobal(blobPtr);
            }
        }
    }

    public void Delete(string credentialKey)
    {
        var target = GetTargetName(credentialKey);
        _sessionOnly.TryRemove(target, out _);

        if (!CredDeleteW(target, CRED_TYPE_GENERIC, 0))
        {
            var err = Marshal.GetLastWin32Error();
            if (err != ERROR_NOT_FOUND)
            {
                throw new Win32Exception(err, "删除 Windows 凭据管理器记录失败。");
            }
        }
    }

    private static SavedCredentialInfo? ReadPersistent(string target)
    {
        if (!CredReadW(target, CRED_TYPE_GENERIC, 0, out var credPtr))
        {
            var err = Marshal.GetLastWin32Error();
            if (err == ERROR_NOT_FOUND)
            {
                return null;
            }
            throw new Win32Exception(err, "读取 Windows 凭据管理器失败。");
        }

        try
        {
            var cred = Marshal.PtrToStructure<CREDENTIAL>(credPtr);
            var username = cred.UserName ?? string.Empty;
            var password = string.Empty;
            if (cred.CredentialBlob != IntPtr.Zero && cred.CredentialBlobSize > 0)
            {
                var bytes = new byte[cred.CredentialBlobSize];
                Marshal.Copy(cred.CredentialBlob, bytes, 0, bytes.Length);
                password = Encoding.Unicode.GetString(bytes);
                Array.Clear(bytes, 0, bytes.Length);
            }
            return new SavedCredentialInfo(username, password);
        }
        finally
        {
            CredFree(credPtr);
        }
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct CREDENTIAL
    {
        public uint Flags;
        public uint Type;
        public string? TargetName;
        public string? Comment;
        public System.Runtime.InteropServices.ComTypes.FILETIME LastWritten;
        public uint CredentialBlobSize;
        public IntPtr CredentialBlob;
        public uint Persist;
        public uint AttributeCount;
        public IntPtr Attributes;
        public string? TargetAlias;
        public string? UserName;
    }

    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool CredWriteW(ref CREDENTIAL credential, uint flags);

    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool CredReadW(string target, uint type, uint flags, out IntPtr credentialPtr);

    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool CredDeleteW(string target, uint type, uint flags);

    [DllImport("advapi32.dll", SetLastError = true)]
    private static extern void CredFree(IntPtr credentialPtr);
}
