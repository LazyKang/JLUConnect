using System.Diagnostics;
using System.Net;
using System.Text;
using JLUConnect.Core.Auth;
using JLUConnect.Core.Interfaces;
using JLUConnect.Core.Models;
using Microsoft.Win32;

namespace JLUConnect.Infrastructure.Network;

public sealed class DiagnosticService : IDiagnosticService
{
    private readonly INetworkAdapterService _adapterService;
    private readonly IPortDiagnosticsService _portDiagnostics;
    private readonly IConnectivityProbeService _probeService;
    private readonly ISettingsStore _settingsStore;
    private readonly IAuthenticationProvider _provider;

    public DiagnosticService(
        INetworkAdapterService adapterService,
        IPortDiagnosticsService portDiagnostics,
        IConnectivityProbeService probeService,
        ISettingsStore settingsStore,
        IAuthenticationProvider provider)
    {
        _adapterService = adapterService;
        _portDiagnostics = portDiagnostics;
        _probeService = probeService;
        _settingsStore = settingsStore;
        _provider = provider;
    }

    public async Task<DiagnosticReport> RunAsync(SessionSnapshot? currentSnapshot, CancellationToken ct = default)
    {
        var items = new List<DiagnosticCheckItem>();
        var conflicts = new List<PortConflictInfo>();

        var adapter = _adapterService.ResolveSelectedAdapter(_settingsStore.Current.SelectedAdapterGuid, out var missingSaved);

        if (missingSaved)
        {
            items.Add(new DiagnosticCheckItem(
                "adapter", "网卡状态", DiagnosticStatus.Fail,
                "已保存的有线网卡不存在",
                "请前往「设置」重新选择当前物理有线网卡，避免向错误网络发送凭据。"));
        }
        else if (adapter is null)
        {
            items.Add(new DiagnosticCheckItem(
                "adapter", "网卡状态", DiagnosticStatus.Fail,
                _adapterService.GetWiredCandidates().Count > 1 ? "有多张候选网卡，请在设置中选择" : "未检测到物理有线网卡",
                "请确认网卡已启用且驱动正常，或在「设置」中检查候选列表。"));
        }
        else
        {
            items.Add(new DiagnosticCheckItem(
                "adapter", "网卡状态", DiagnosticStatus.Pass,
                $"已选中 {adapter.Name}",
                adapter.IsVirtualLikely ? "当前网卡疑似虚拟网卡，建议改选物理有线网卡。" : "物理有线网卡已识别。",
                $"GUID: {adapter.Guid} | MAC: {adapter.MacAddress ?? "未知"}"));

            items.Add(adapter.IsLinkUp
                ? new DiagnosticCheckItem("link", "物理连接", DiagnosticStatus.Pass,
                    $"网线已连接（协商速率 {FormatSpeed(adapter.LinkSpeedBps)}）", "物理链路正常。")
                : new DiagnosticCheckItem("link", "物理连接", DiagnosticStatus.Fail,
                    "网线未连接或链路断开", "请检查寝室网口与水晶头是否插紧。"));

            items.Add(!string.IsNullOrWhiteSpace(adapter.Ipv4Address)
                ? new DiagnosticCheckItem("ip", "IP 配置", DiagnosticStatus.Pass,
                    $"IPv4: {adapter.Ipv4Address}",
                    string.IsNullOrWhiteSpace(adapter.Ipv6Address) ? "未检测到公网 IPv6 地址（不影响常规 IPv4 登录）。" : $"IPv6: {adapter.Ipv6Address}")
                : new DiagnosticCheckItem("ip", "IP 配置", DiagnosticStatus.Fail,
                    "缺少有效 IPv4 地址", "请检查 DHCP 或有线网 IPv4 手动配置。"));

            items.Add(!string.IsNullOrWhiteSpace(adapter.DefaultGatewayIpv4)
                ? new DiagnosticCheckItem("gateway", "默认网关", DiagnosticStatus.Pass,
                    $"已配置默认网关 {adapter.DefaultGatewayIpv4}", "网关字段正常。")
                : new DiagnosticCheckItem("gateway", "默认网关", DiagnosticStatus.Warning,
                    "未检测到 IPv4 默认网关", "若使用静态 IP 请核对网关设置。"));
        }

        // DNS check
        try
        {
            using var dnsCts = CancellationTokenSource.CreateLinkedTokenSource(ct);
            dnsCts.CancelAfter(TimeSpan.FromSeconds(3));
            var addrs = await Dns.GetHostAddressesAsync("nic.jlu.edu.cn", dnsCts.Token).ConfigureAwait(false);
            items.Add(new DiagnosticCheckItem(
                "dns", "DNS 解析", DiagnosticStatus.Pass,
                $"nic.jlu.edu.cn 解析成功（{addrs.FirstOrDefault()}）",
                "域名解析正常。",
                adapter?.DnsServersText is null ? null : $"DNS: {adapter.DnsServersText}"));
        }
        catch (Exception ex)
        {
            items.Add(new DiagnosticCheckItem(
                "dns", "DNS 解析", DiagnosticStatus.Fail,
                "nic.jlu.edu.cn 解析失败",
                "请检查 DNS 服务器配置或系统网络状态。",
                ex.Message));
        }

        // System proxy check
        var (proxyEnabled, proxyServer) = ReadSystemProxy();
        items.Add(proxyEnabled
            ? new DiagnosticCheckItem("proxy", "系统代理", DiagnosticStatus.Warning,
                $"检测到系统代理已开启（{proxyServer ?? "已启用"}）",
                "部分代理配置可能影响校内页或连通性判断，排查异常时可先暂时关闭。")
            : new DiagnosticCheckItem("proxy", "系统代理", DiagnosticStatus.Pass,
                "未开启系统代理", "不会干扰直连探测。"));

        // UDP port conflict check (provider-declared port first; advisory 61440 otherwise)
        var portToCheck = _provider.Descriptor.RequiredLocalUdpPort ?? 61440;
        var isAdvisory = !_provider.Descriptor.RequiredLocalUdpPort.HasValue;
        var selfPid = Environment.ProcessId;
        var listeners = _portDiagnostics.FindUdpListeners(portToCheck, selfPid);
        conflicts.AddRange(listeners);
        var externalConflicts = listeners.Where(l => !l.IsSelfProcess).ToList();

        if (externalConflicts.Count > 0)
        {
            var desc = string.Join("; ", externalConflicts.Select(c => $"{c.Protocol} {c.LocalAddress}:{c.Port} ({c.ProcessName}, PID {c.ProcessId})"));
            items.Add(new DiagnosticCheckItem(
                "port", "认证端口占用", isAdvisory ? DiagnosticStatus.Warning : DiagnosticStatus.Fail,
                $"UDP {portToCheck} 端口存在占用记录{(isAdvisory ? "（参考检测）" : "")}",
                "若为原版 Dr.COM 客户端或残留认证进程，请在切换前正常退出，本工具不会自动结束其他进程。",
                desc));
        }
        else
        {
            items.Add(new DiagnosticCheckItem(
                "port", "认证端口占用", DiagnosticStatus.Pass,
                $"未发现外部进程占用 UDP {portToCheck}",
                isAdvisory ? "待接入真实认证适配器后将按已确认端口核查。" : "端口检查通过。"));
        }

        // Wired-bound campus & internet probes
        var campusProbe = await _probeService.ProbeCampusAsync(adapter?.Ipv4Address, ct).ConfigureAwait(false);
        items.Add(new DiagnosticCheckItem(
            "campus", "校内网络（有线绑定）",
            MapProbeStatus(campusProbe.State),
            campusProbe.Detail,
            campusProbe.State == ConnectivityState.Unverified
                ? "因无法绑定有线 IPv4，结果未验证，不会误用 Wi-Fi 默认路由。"
                : campusProbe.State == ConnectivityState.Online ? "经有线网卡访问校内站点正常。" : "请检查有线链路与校内路由。"));

        var internetProbe = await _probeService.ProbeInternetAsync(adapter?.Ipv4Address, ct).ConfigureAwait(false);
        items.Add(new DiagnosticCheckItem(
            "internet", "互联网（有线绑定）",
            MapProbeStatus(internetProbe.State),
            internetProbe.Detail,
            internetProbe.State == ConnectivityState.Online ? "经有线网卡访问公网正常。" :
            internetProbe.State == ConnectivityState.Unverified ? "请检查网卡绑定与认证状态，暂时无法确认公网可用。" : "可能尚未完成认证、账户欠费或外网路由异常。"));

        // Auth session summary
        if (currentSnapshot is null)
        {
            items.Add(new DiagnosticCheckItem(
                "auth", "认证会话", DiagnosticStatus.Unverified,
                "主程序未运行（CLI 只读诊断模式）",
                "未绑定任何认证端口，也不推断校方会话状态。"));
        }
        else
        {
            var status = currentSnapshot.State == SessionState.Connected
                ? (currentSnapshot.IsSimulatedProvider ? DiagnosticStatus.Warning : DiagnosticStatus.Pass)
                : currentSnapshot.State == SessionState.Paused ? DiagnosticStatus.Fail : DiagnosticStatus.Warning;
            var label = currentSnapshot.IsSimulatedProvider ? " [模拟模式]" : "";
            items.Add(new DiagnosticCheckItem(
                "auth", "认证会话", status,
                $"当前状态：{currentSnapshot.State}{label} — {currentSnapshot.StatusMessage ?? "无"}",
                currentSnapshot.Suggestion ?? "一切正常。"));
        }

        return new DiagnosticReport(
            DateTimeOffset.Now,
            _provider.Descriptor.IsSimulated,
            adapter?.Guid,
            adapter?.Name,
            items,
            conflicts);
    }

    public string ExportRedactedReport(DiagnosticReport report) => FormatForSharing(report);

    // Only static labels and status codes can enter a shared report. Raw fields can
    // contain local addresses, process names, proxy credentials or arbitrary exception text.
    public static string FormatForSharing(DiagnosticReport report)
    {
        var sb = new StringBuilder();
        sb.AppendLine("# 吉连 · 网络诊断分享版");
        sb.AppendLine($"{report.GeneratedAt:yyyy-MM-dd HH:mm} · {(report.IsSimulatedProvider ? "本地模拟" : "实网认证")}");
        sb.AppendLine();
        sb.AppendLine("| 检查项 | 结果 | 排查建议 |");
        sb.AppendLine("|---|---|---|");
        foreach (var item in report.Items)
        {
            var (label, tip) = item.Key switch
            {
                "adapter" => ("有线网卡", "确认物理网卡与绑定设置"),
                "link" => ("网线状态", "检查网线与墙面接口"),
                "ip" => ("地址分配", "检查有线地址配置"),
                "gateway" => ("默认网关", "核对默认路由"),
                "dns" => ("域名解析", "检查 DNS 配置"),
                "proxy" => ("系统代理", "检查代理对校内访问的影响"),
                "port" => ("认证端口", "在本机查看占用程序，避免同时运行两个客户端"),
                "campus" => ("校内连通性", "检查有线链路与校内路由"),
                "internet" => ("公网连通性", "核对认证与公网连通状态"),
                "auth" => ("认证会话", "查看客户端的连接事件"),
                _ => ("其他检查", "在本机查看详细结果")
            };
            var status = item.Status switch
            {
                DiagnosticStatus.Pass => "正常",
                DiagnosticStatus.Warning => "警告",
                DiagnosticStatus.Fail => "异常",
                _ => "未验证"
            };
            sb.AppendLine($"| {label} | {status} | {(item.Status == DiagnosticStatus.Pass ? "—" : tip)} |");
        }
        sb.AppendLine();
        sb.AppendLine("分享版已省略账号、网卡标识、地址、代理配置与进程详情。");
        return sb.ToString();
    }

    private static DiagnosticStatus MapProbeStatus(ConnectivityState state) => state switch
    {
        ConnectivityState.Online => DiagnosticStatus.Pass,
        ConnectivityState.Offline => DiagnosticStatus.Fail,
        _ => DiagnosticStatus.Unverified
    };

    private static (bool Enabled, string? Server) ReadSystemProxy()
    {
        try
        {
            using var key = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Internet Settings");
            if (key is null) return (false, null);
            var enabled = key.GetValue("ProxyEnable") is int v && v != 0;
            var server = key.GetValue("ProxyServer") as string;
            return (enabled, server);
        }
        catch
        {
            return (false, null);
        }
    }

    private static string FormatSpeed(long bps)
    {
        if (bps <= 0) return "未知";
        if (bps >= 1_000_000_000) return $"{bps / 1_000_000_000.0:0.#} Gbps";
        if (bps >= 1_000_000) return $"{bps / 1_000_000.0:0.#} Mbps";
        return $"{bps / 1_000.0:0.#} Kbps";
    }

    private static string Escape(string s) => s.Replace("|", "\\|").Replace("\r", " ").Replace("\n", " ");
}
