using System.Diagnostics;
using System.Net;
using System.Net.Sockets;
using JLUConnect.Core.Interfaces;
using JLUConnect.Core.Models;

namespace JLUConnect.Infrastructure.Network;

/// <summary>
/// Probes campus and internet reachability by explicitly binding the outgoing Socket
/// to the target wired adapter's local IPv4 address. Never falls back to Wi-Fi default route.
/// </summary>
public sealed class BoundConnectivityProbeService : IConnectivityProbeService
{
    private static readonly Uri CampusProbeUri = new("http://nic.jlu.edu.cn/");
    private static readonly Uri InternetProbeUri = new("http://connect.rom.miui.com/generate_204");
    private static readonly TimeSpan ProbeTimeout = TimeSpan.FromSeconds(3);

    public Task<ConnectivityProbeResult> ProbeCampusAsync(string? localIpv4, CancellationToken ct = default) =>
        ProbeAsync(CampusProbeUri, "校内网 (nic.jlu.edu.cn)", localIpv4, ct);

    public Task<ConnectivityProbeResult> ProbeInternetAsync(string? localIpv4, CancellationToken ct = default) =>
        ProbeAsync(InternetProbeUri, "互联网探针 (204)", localIpv4, ct);

    internal static ConnectivityState ClassifyResponse(bool internet, int code)
    {
        // A captive portal can answer the public probe with a sign-in page or redirect.
        if (!internet) return code is >= 200 and < 400 ? ConnectivityState.Online : ConnectivityState.Offline;
        if (code == 204) return ConnectivityState.Online;
        return code is >= 200 and < 400 ? ConnectivityState.Unverified : ConnectivityState.Offline;
    }

    private static async Task<ConnectivityProbeResult> ProbeAsync(
        Uri target,
        string label,
        string? localIpv4,
        CancellationToken ct)
    {
        if (string.IsNullOrWhiteSpace(localIpv4) || !IPAddress.TryParse(localIpv4, out var bindIp) || bindIp.AddressFamily != AddressFamily.InterNetwork)
        {
            return new ConnectivityProbeResult(
                ConnectivityState.Unverified,
                null,
                label,
                localIpv4,
                "未找到可绑定的有线 IPv4 地址，无法排除经 Wi-Fi 出站，已标注为未验证。");
        }

        using var cts = CancellationTokenSource.CreateLinkedTokenSource(ct);
        cts.CancelAfter(ProbeTimeout);

        bool boundSuccessfully = false;
        using var handler = new SocketsHttpHandler
        {
            AllowAutoRedirect = false,
            UseProxy = false,
            ConnectTimeout = ProbeTimeout,
            ConnectCallback = async (context, token) =>
            {
                var addresses = await Dns.GetHostAddressesAsync(context.DnsEndPoint.Host, AddressFamily.InterNetwork, token).ConfigureAwait(false);
                if (addresses.Length == 0)
                {
                    throw new SocketException((int)SocketError.HostNotFound);
                }

                var socket = new Socket(AddressFamily.InterNetwork, SocketType.Stream, ProtocolType.Tcp);
                try
                {
                    // Force egress through the wired adapter's local IPv4.
                    socket.Bind(new IPEndPoint(bindIp, 0));
                    boundSuccessfully = true;
                    await socket.ConnectAsync(addresses[0], context.DnsEndPoint.Port, token).ConfigureAwait(false);
                    return new NetworkStream(socket, ownsSocket: true);
                }
                catch
                {
                    socket.Dispose();
                    throw;
                }
            }
        };

        using var client = new HttpClient(handler) { Timeout = ProbeTimeout };
        var sw = Stopwatch.StartNew();
        try
        {
            using var req = new HttpRequestMessage(HttpMethod.Head, target);
            using var resp = await client.SendAsync(req, HttpCompletionOption.ResponseHeadersRead, cts.Token).ConfigureAwait(false);
            sw.Stop();
            var code = (int)resp.StatusCode;
            var state = ClassifyResponse(target == InternetProbeUri, code);
            return new ConnectivityProbeResult(
                state,
                sw.Elapsed,
                label,
                bindIp.ToString(),
                state == ConnectivityState.Unverified
                    ? $"公网探测预期 HTTP 204，收到 {code}，可能需要登录。"
                    : state == ConnectivityState.Online ? $"经 {bindIp} 响应 HTTP {code}（{sw.ElapsedMilliseconds} ms）" : $"经 {bindIp} 返回 HTTP {code}");
        }
        catch (OperationCanceledException) when (!ct.IsCancellationRequested)
        {
            return new ConnectivityProbeResult(
                boundSuccessfully ? ConnectivityState.Offline : ConnectivityState.Unverified,
                null,
                label,
                bindIp.ToString(),
                boundSuccessfully ? $"经 {bindIp} 访问超时（> {ProbeTimeout.TotalSeconds:0}s）" : $"无法绑定 {bindIp} 发起探测");
        }
        catch (SocketException ex)
        {
            return new ConnectivityProbeResult(
                boundSuccessfully ? ConnectivityState.Offline : ConnectivityState.Unverified,
                null,
                label,
                bindIp.ToString(),
                $"经 {bindIp} 探测失败：{ex.SocketErrorCode}");
        }
        catch (Exception ex)
        {
            return new ConnectivityProbeResult(
                boundSuccessfully ? ConnectivityState.Offline : ConnectivityState.Unverified,
                null,
                label,
                bindIp.ToString(),
                $"探测异常：{ex.Message}");
        }
    }
}
