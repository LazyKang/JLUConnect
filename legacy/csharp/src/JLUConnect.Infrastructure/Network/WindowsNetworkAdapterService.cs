using System.Net.NetworkInformation;
using System.Net.Sockets;
using JLUConnect.Core.Interfaces;
using JLUConnect.Core.Models;

namespace JLUConnect.Infrastructure.Network;

public sealed class WindowsNetworkAdapterService : INetworkAdapterService
{
    private static readonly string[] VirtualKeywords =
    [
        "hyper-v", "vethernet", "wsl", "vmware", "virtualbox", "vbox",
        "tap-", "tap ", "wintun", "tailscale", "wireguard", "zerotier",
        "clash", "mihomo", "sing-box", "bluetooth", "npcap", "virtual",
        "loopback", "teredo", "isatap", "kernel debug", "wan miniport",
        "radmin", "vpn", "hamachi", "openvpn", "easyconnect", "sangfor",
        "gameviewer", "uu-", "nordlynx"
    ];

    public static bool IsLikelyVirtualAdapter(string name, string description)
    {
        var combined = $"{name} {description}".ToLowerInvariant();
        foreach (var kw in VirtualKeywords)
        {
            if (combined.Contains(kw, StringComparison.Ordinal))
            {
                return true;
            }
        }
        return false;
    }

    public IReadOnlyList<WiredAdapterInfo> GetWiredCandidates(bool includeVirtual = false)
    {
        var list = new List<WiredAdapterInfo>();
        foreach (var ni in NetworkInterface.GetAllNetworkInterfaces())
        {
            if (ni.NetworkInterfaceType is NetworkInterfaceType.Loopback
                or NetworkInterfaceType.Tunnel
                or NetworkInterfaceType.Wireless80211
                or NetworkInterfaceType.Ppp)
            {
                continue;
            }

            if (ni.NetworkInterfaceType is not (NetworkInterfaceType.Ethernet
                or NetworkInterfaceType.GigabitEthernet
                or NetworkInterfaceType.FastEthernetT
                or NetworkInterfaceType.FastEthernetFx
                or NetworkInterfaceType.Ethernet3Megabit))
            {
                continue;
            }

            var hardware = WindowsInterfaceInfo.Read(ni.Id);
            var isVirtual = hardware?.IsPhysicalEthernet == false || IsLikelyVirtualAdapter(ni.Name, ni.Description);
            if (isVirtual && !includeVirtual)
            {
                continue;
            }

            IPInterfaceProperties? ipProps = null;
            try
            {
                ipProps = ni.GetIPProperties();
            }
            catch
            {
                // Keep basic metadata if IP properties fail.
            }

            var ipv4 = ipProps?.UnicastAddresses
                .FirstOrDefault(a => a.Address.AddressFamily == AddressFamily.InterNetwork && !IsApipa(a.Address))
                ?.Address.ToString();

            var ipv6 = ipProps?.UnicastAddresses
                .FirstOrDefault(a => a.Address.AddressFamily == AddressFamily.InterNetworkV6 && !a.Address.IsIPv6LinkLocal)
                ?.Address.ToString();

            var gw4 = ipProps?.GatewayAddresses
                .FirstOrDefault(g => g.Address.AddressFamily == AddressFamily.InterNetwork && !g.Address.Equals(System.Net.IPAddress.Any))
                ?.Address.ToString();

            var dns = ipProps?.DnsAddresses is { Count: > 0 }
                ? string.Join(", ", ipProps.DnsAddresses.Take(3).Select(d => d.ToString()))
                : null;

            var macBytes = ni.GetPhysicalAddress().GetAddressBytes();
            var mac = macBytes.Length == 6 ? string.Join(":", macBytes.Select(b => b.ToString("X2"))) : null;

            list.Add(new WiredAdapterInfo(
                Guid: ni.Id,
                Name: ni.Name,
                Description: ni.Description,
                MacAddress: mac,
                IsEnabled: hardware?.Enabled ?? (ni.OperationalStatus is not (OperationalStatus.NotPresent or OperationalStatus.Unknown)),
                IsLinkUp: ni.OperationalStatus == OperationalStatus.Up,
                IsVirtualLikely: isVirtual,
                LinkSpeedBps: ni.Speed > 0 ? ni.Speed : 0,
                Ipv4Address: ipv4,
                Ipv6Address: ipv6,
                DefaultGatewayIpv4: gw4,
                DnsServersText: dns));
        }

        return list
            .OrderByDescending(a => a.IsLinkUp)
            .ThenByDescending(a => !string.IsNullOrWhiteSpace(a.Ipv4Address))
            .ThenBy(a => a.IsVirtualLikely)
            .ThenBy(a => a.Name, StringComparer.OrdinalIgnoreCase)
            .ToList();
    }

    public WiredAdapterInfo? ResolveSelectedAdapter(string? savedGuid, out bool isSavedGuidMissing)
    {
        return ChooseAdapter(GetWiredCandidates(), savedGuid, out isSavedGuidMissing);
    }

    internal static WiredAdapterInfo? ChooseAdapter(
        IReadOnlyList<WiredAdapterInfo> all, string? savedGuid, out bool isSavedGuidMissing)
    {
        var physical = all.Where(a => !a.IsVirtualLikely).ToArray();
        if (string.IsNullOrWhiteSpace(savedGuid))
        {
            isSavedGuidMissing = false;
            return physical.Length == 1 ? physical[0] : null;
        }

        var match = physical.FirstOrDefault(a => string.Equals(a.Guid, savedGuid, StringComparison.OrdinalIgnoreCase));
        isSavedGuidMissing = match is null;
        return match;
    }

    public static NetworkInterface? FindNativeInterfaceByGuid(string adapterGuid) =>
        NetworkInterface.GetAllNetworkInterfaces()
            .FirstOrDefault(ni => string.Equals(ni.Id, adapterGuid, StringComparison.OrdinalIgnoreCase));

    private static bool IsApipa(System.Net.IPAddress address)
    {
        var b = address.GetAddressBytes();
        return b.Length == 4 && b[0] == 169 && b[1] == 254;
    }
}
