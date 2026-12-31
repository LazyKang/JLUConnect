using System.Buffers.Binary;
using System.Diagnostics;
using System.Net;
using System.Runtime.InteropServices;
using JLUConnect.Core.Interfaces;
using JLUConnect.Core.Models;

namespace JLUConnect.Infrastructure.Network;

/// <summary>
/// Queries Windows IPv4 and IPv6 UDP listener tables via GetExtendedUdpTable to report potential port conflicts.
/// Never terminates any process.
/// </summary>
public sealed class WindowsPortDiagnosticsService : IPortDiagnosticsService
{
    private const int AF_INET = 2;
    private const int AF_INET6 = 23;
    private const int UDP_TABLE_OWNER_PID = 1;
    private const int ERROR_INSUFFICIENT_BUFFER = 122;

    public IReadOnlyList<PortConflictInfo> FindUdpListeners(int port, int currentProcessId)
    {
        var results = new List<PortConflictInfo>();
        QueryUdpV4(port, currentProcessId, results);
        QueryUdpV6(port, currentProcessId, results);
        return results;
    }

    private static void QueryUdpV4(int targetPort, int currentPid, List<PortConflictInfo> results)
    {
        int size = 0;
        var ret = GetExtendedUdpTable(IntPtr.Zero, ref size, true, AF_INET, UDP_TABLE_OWNER_PID, 0);
        if (ret != ERROR_INSUFFICIENT_BUFFER || size <= 0) return;

        var buf = Marshal.AllocHGlobal(size);
        try
        {
            ret = GetExtendedUdpTable(buf, ref size, true, AF_INET, UDP_TABLE_OWNER_PID, 0);
            if (ret != 0) return;

            var numEntries = Marshal.ReadInt32(buf);
            var rowSize = Marshal.SizeOf<MIB_UDPROW_OWNER_PID>();
            var rowPtr = IntPtr.Add(buf, 4);

            for (int i = 0; i < numEntries; i++)
            {
                var row = Marshal.PtrToStructure<MIB_UDPROW_OWNER_PID>(rowPtr);
                var localPort = DecodeNetworkPort(row.dwLocalPort);
                if (localPort == targetPort)
                {
                    var ip = new IPAddress(row.dwLocalAddr);
                    var pid = unchecked((int)row.dwOwningPid);
                    results.Add(new PortConflictInfo(
                        Port: localPort,
                        Protocol: "UDP4",
                        LocalAddress: ip.ToString(),
                        ProcessId: pid,
                        ProcessName: TryGetProcessName(pid),
                        IsSelfProcess: pid == currentPid,
                        IsWildcard: ip.Equals(IPAddress.Any)));
                }
                rowPtr = IntPtr.Add(rowPtr, rowSize);
            }
        }
        finally
        {
            Marshal.FreeHGlobal(buf);
        }
    }

    private static void QueryUdpV6(int targetPort, int currentPid, List<PortConflictInfo> results)
    {
        int size = 0;
        var ret = GetExtendedUdpTable(IntPtr.Zero, ref size, true, AF_INET6, UDP_TABLE_OWNER_PID, 0);
        if (ret != ERROR_INSUFFICIENT_BUFFER || size <= 0) return;

        var buf = Marshal.AllocHGlobal(size);
        try
        {
            ret = GetExtendedUdpTable(buf, ref size, true, AF_INET6, UDP_TABLE_OWNER_PID, 0);
            if (ret != 0) return;

            var numEntries = Marshal.ReadInt32(buf);
            var rowSize = Marshal.SizeOf<MIB_UDP6ROW_OWNER_PID>();
            var rowPtr = IntPtr.Add(buf, 4);

            for (int i = 0; i < numEntries; i++)
            {
                var row = Marshal.PtrToStructure<MIB_UDP6ROW_OWNER_PID>(rowPtr);
                var localPort = DecodeNetworkPort(row.dwLocalPort);
                if (localPort == targetPort)
                {
                    var ip = new IPAddress(row.ucLocalAddr);
                    var pid = unchecked((int)row.dwOwningPid);
                    results.Add(new PortConflictInfo(
                        Port: localPort,
                        Protocol: "UDP6",
                        LocalAddress: ip.ToString(),
                        ProcessId: pid,
                        ProcessName: TryGetProcessName(pid),
                        IsSelfProcess: pid == currentPid,
                        IsWildcard: ip.Equals(IPAddress.IPv6Any)));
                }
                rowPtr = IntPtr.Add(rowPtr, rowSize);
            }
        }
        finally
        {
            Marshal.FreeHGlobal(buf);
        }
    }

    private static int DecodeNetworkPort(uint networkOrderPort)
    {
        var low = (ushort)(networkOrderPort & 0xFFFF);
        return BinaryPrimitives.ReverseEndianness(low);
    }

    private static string TryGetProcessName(int pid)
    {
        if (pid <= 0) return "System";
        try
        {
            using var proc = Process.GetProcessById(pid);
            return proc.ProcessName;
        }
        catch
        {
            return "未知/已退出";
        }
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct MIB_UDPROW_OWNER_PID
    {
        public uint dwLocalAddr;
        public uint dwLocalPort;
        public uint dwOwningPid;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct MIB_UDP6ROW_OWNER_PID
    {
        [MarshalAs(UnmanagedType.ByValArray, SizeConst = 16)]
        public byte[] ucLocalAddr;
        public uint dwLocalScopeId;
        public uint dwLocalPort;
        public uint dwOwningPid;
    }

    [DllImport("iphlpapi.dll", SetLastError = true)]
    private static extern int GetExtendedUdpTable(
        IntPtr pUdpTable,
        ref int dwOutBufLen,
        bool sort,
        int ipVersion,
        int tblClass,
        uint reserved);
}
