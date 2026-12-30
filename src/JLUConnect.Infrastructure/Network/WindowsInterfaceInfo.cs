using System.Runtime.InteropServices;

namespace JLUConnect.Infrastructure.Network;

// MIB_IF_ROW2 from netioapi.h. Query by LUID rather than by display name.
// https://learn.microsoft.com/windows/win32/api/netioapi/ns-netioapi-mib_if_row2
internal readonly record struct WindowsInterfaceInfo(bool IsPhysicalEthernet, bool Enabled)
{
    [StructLayout(LayoutKind.Sequential)]
    private unsafe struct Row
    {
        public ulong Luid;
        public uint Index;
        public Guid Id;
        public fixed ushort Alias[257];
        public fixed ushort Description[257];
        public uint AddressLength;
        public fixed byte Address[32];
        public fixed byte PermanentAddress[32];
        public uint Mtu, Type, TunnelType, MediaType, PhysicalMediumType, AccessType, Direction;
        public byte Flags;
        public uint OperStatus, AdminStatus, MediaConnectState;
        public Guid NetworkGuid;
        public uint ConnectionType;
        public ulong TransmitLinkSpeed, ReceiveLinkSpeed;
        public ulong InOctets, InUcastPkts, InNUcastPkts, InDiscards, InErrors, InUnknownProtos;
        public ulong InUcastOctets, InMulticastOctets, InBroadcastOctets;
        public ulong OutOctets, OutUcastPkts, OutNUcastPkts, OutDiscards, OutErrors;
        public ulong OutUcastOctets, OutMulticastOctets, OutBroadcastOctets, OutQLen;
    }

    internal static int RowSize => Marshal.SizeOf<Row>();

    [DllImport("iphlpapi.dll")]
    private static extern uint ConvertInterfaceGuidToLuid(in Guid id, out ulong luid);

    [DllImport("iphlpapi.dll")]
    private static extern uint GetIfEntry2(ref Row row);

    internal static WindowsInterfaceInfo? Read(string id)
    {
        if (RowSize != 1352 || !Guid.TryParse(id, out var guid) || ConvertInterfaceGuidToLuid(in guid, out var luid) != 0)
            return null;
        var row = new Row { Luid = luid };
        if (GetIfEntry2(ref row) != 0 || row.Id != guid) return null;

        // HardwareInterface = 1, FilterInterface = 2. Some USB Ethernet drivers
        // report NdisPhysicalMediumUnspecified (0) instead of 802.3 (14).
        var physical = (row.Flags & 3) == 1 && row.PhysicalMediumType is 0 or 14;
        return new WindowsInterfaceInfo(physical, row.AdminStatus == 1);
    }
}
