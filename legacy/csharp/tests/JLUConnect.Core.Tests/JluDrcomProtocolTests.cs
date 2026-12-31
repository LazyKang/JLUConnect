using System.Net;
using System.Net.Sockets;
using JLUConnect.Core.Auth;
using JLUConnect.Core.Interfaces;
using JLUConnect.Core.Models;
using JLUConnect.Infrastructure.Auth;
using JLUConnect.Infrastructure.Network;
using Microsoft.Extensions.Logging.Abstractions;
using Xunit;

namespace JLUConnect.Core.Tests;

public sealed class JluDrcomProtocolTests
{
    private static readonly byte[] TestSalt = [0x12, 0x34, 0x56, 0x78];
    private static readonly byte[] TestIp = [49, 140, 106, 110];
    private static readonly byte[] TestMac = [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF];

    [Fact]
    public void ChallengePacket_ExactLayout()
    {
        var pkt = JluDrcomPacketCodec.BuildChallengePacket(0x02, 0xAB, 0xCD);
        Assert.Equal(20, pkt.Length);
        Assert.Equal(0x01, pkt[0]);
        Assert.Equal(0x02, pkt[1]);
        Assert.Equal(0xAB, pkt[2]);
        Assert.Equal(0xCD, pkt[3]);
        Assert.Equal(0x6A, pkt[4]);
        Assert.All(pkt.Skip(5), b => Assert.Equal(0x00, b));
    }

    [Theory]
    [InlineData(1, 334)]
    [InlineData(4, 334)]
    [InlineData(5, 338)]
    [InlineData(8, 338)]
    [InlineData(9, 342)]
    [InlineData(12, 342)]
    [InlineData(13, 346)]
    [InlineData(16, 346)]
    [InlineData(20, 346)]
    public void LoginPacket_MatchesExpectedLengthAndOffsets(int pwdLen, int expectedLen)
    {
        var pwd = new string('a', pwdLen);
        var pkt = JluDrcomPacketCodec.BuildLoginPacket("demo24", pwd, TestSalt, TestIp, TestMac, "HOSTPC", 0x11, 0x22, out var md5a);

        Assert.Equal(expectedLen, pkt.Length);
        Assert.Equal(16, md5a.Length);
        Assert.Equal(0x03, pkt[0]);
        Assert.Equal(0x01, pkt[1]);
        Assert.Equal(0x00, pkt[2]);
        Assert.Equal(20 + 6, pkt[3]);
        Assert.Equal(0x20, pkt[56]);
        Assert.Equal(0x05, pkt[57]);
        Assert.Equal(0x01, pkt[80]);
        Assert.Equal(TestIp, pkt.AsSpan(81, 4).ToArray());
        Assert.Equal(0x01, pkt[105]);
        Assert.Equal(new byte[] { 0x44, 0x72, 0x43, 0x4F, 0x4D, 0x00, 0xCF, 0x07, 0x6A }, pkt.AsSpan(182, 9).ToArray());
        Assert.Equal(0x6A, pkt[310]);
        var effectivePassLen = Math.Min(pwdLen, 16);
        Assert.Equal(effectivePassLen, pkt[313]);
        Assert.Equal(0x02, pkt[314 + effectivePassLen]);
        Assert.Equal(0x0C, pkt[315 + effectivePassLen]);
        Assert.Equal(TestMac, pkt.AsSpan(322 + effectivePassLen, 6).ToArray());
        Assert.Equal(0x11, pkt[^2]);
        Assert.Equal(0x22, pkt[^1]);
    }

    [Theory]
    [InlineData(0x01, AuthFailureReason.KickedByOtherDevice)]
    [InlineData(0x02, AuthFailureReason.ServerBusy)]
    [InlineData(0x03, AuthFailureReason.WrongPassword)]
    [InlineData(0x04, AuthFailureReason.Arrears)]
    [InlineData(0x05, AuthFailureReason.Arrears)]
    [InlineData(0x07, AuthFailureReason.ServerRejected)]
    [InlineData(0x0B, AuthFailureReason.MacMismatch)]
    [InlineData(0x14, AuthFailureReason.KickedByOtherDevice)]
    [InlineData(0x15, AuthFailureReason.ServerRejected)]
    [InlineData(0x16, AuthFailureReason.MacMismatch)]
    [InlineData(0x17, AuthFailureReason.ServerRejected)]
    [InlineData(0xFE, AuthFailureReason.ServerRejected)]
    public void TryParseLoginResponse_MapsAllErrorCodes(byte code, AuthFailureReason expected)
    {
        var resp = new byte[] { 0x05, 0x00, 0x00, 0x05, code };
        var ok = JluDrcomPacketCodec.TryParseLoginResponse(resp, out var tail1, out var failure);
        Assert.False(ok);
        Assert.Null(tail1);
        Assert.NotNull(failure);
        Assert.Equal(expected, failure!.Reason);
    }

    [Fact]
    public void KeepAndLogoutPackets_ExactLengthsAndHeaders()
    {
        var md5a = Enumerable.Range(0, 16).Select(i => (byte)i).ToArray();
        var tail1 = Enumerable.Range(16, 16).Select(i => (byte)i).ToArray();
        var tail2 = new byte[] { 1, 2, 3, 4 };

        var k38 = JluDrcomPacketCodec.BuildKeep38Packet(md5a, tail1, 0x33, 0x44);
        Assert.Equal(38, k38.Length);
        Assert.Equal(0xFF, k38[0]);
        Assert.Equal(md5a, k38.AsSpan(1, 16).ToArray());
        Assert.Equal(tail1, k38.AsSpan(20, 16).ToArray());

        var kExtra = JluDrcomPacketCodec.BuildKeep40ExtraPacket(0, 0x11, 0x22);
        Assert.Equal(40, kExtra.Length);
        Assert.Equal(new byte[] { 0x07, 0x00, 0x28, 0x00, 0x0B, 0x01, 0x0F, 0x27 }, kExtra.AsSpan(0, 8).ToArray());

        var k40_1 = JluDrcomPacketCodec.BuildKeep40Packet1(1, [0xDC, 0x02], tail2, 0x11, 0x22);
        Assert.Equal(40, k40_1.Length);
        Assert.Equal(0x01, k40_1[5]);
        Assert.Equal(tail2, k40_1.AsSpan(16, 4).ToArray());

        var k40_2 = JluDrcomPacketCodec.BuildKeep40Packet2(2, [0xDC, 0x02], tail2, TestIp, 0x11, 0x22);
        Assert.Equal(40, k40_2.Length);
        Assert.Equal(0x03, k40_2[5]);
        Assert.Equal(TestIp, k40_2.AsSpan(28, 4).ToArray());

        var logout = JluDrcomPacketCodec.BuildLogoutPacket("demo24", "secret123", TestSalt, TestMac, tail1);
        Assert.Equal(80, logout.Length);
        Assert.Equal(0x06, logout[0]);
        Assert.Equal(0x01, logout[1]);
        Assert.Equal(0x20, logout[56]);
        Assert.Equal(0x05, logout[57]);
        Assert.Equal(tail1, logout.AsSpan(64, 16).ToArray());
    }

    [Fact]
    public async Task LoopbackUdpServer_FullHandshake_Keepalive_AndCleanLogout()
    {
        await using var server = new FakeDrcomUdpServer(loginMode: FakeLoginMode.Success);
        var clientPort = GetFreeUdpPort();
        var provider = new JluDrcomAuthProvider(
            new FakeSettingsStore(),
            new FakeCredentialStore("demo24", "secret123"),
            new WindowsPortDiagnosticsService(),
            NullLogger<JluDrcomAuthProvider>.Instance,
            new JluDrcomOptions(
                ServerAddressOverride: "127.0.0.1",
                ServerPortOverride: server.Port,
                LocalBindPortOverride: clientPort,
                KeepAliveIntervalOverride: TimeSpan.FromMilliseconds(120),
                PacketTimeoutOverride: TimeSpan.FromMilliseconds(800)));

        var result = await provider.LoginAsync(new LoginRequest("k", "guid", "127.0.0.1", "AA:BB:CC:DD:EE:FF", 1), CancellationToken.None);
        var success = Assert.IsType<LoginResult.Success>(result);
        await using var session = success.Session;

        var gotConnected = false;
        var gotHeartbeat = false;
        using var readCts = new CancellationTokenSource(TimeSpan.FromSeconds(3));
        await foreach (var evt in session.ReadEventsAsync(readCts.Token))
        {
            if (evt is SessionChanged { State: SessionState.Connected }) gotConnected = true;
            if (evt is HeartbeatMeasured { RoundTrip: not null })
            {
                gotHeartbeat = true;
                break;
            }
        }

        Assert.True(gotConnected);
        Assert.True(gotHeartbeat);

        await session.LogoutAsync(CancellationToken.None);
        Assert.True(server.SawChallenge);
        Assert.True(server.SawLogin);
        Assert.True(server.SawKeep38);
        Assert.True(server.SawKeep40Extra);
        Assert.True(server.SawKeep40_1);
        Assert.True(server.SawKeep40_2);
        Assert.True(server.SawLogout);
    }

    [Theory]
    [InlineData(FakeLoginMode.WrongPassword, AuthFailureReason.WrongPassword)]
    [InlineData(FakeLoginMode.MacMismatch, AuthFailureReason.MacMismatch)]
    [InlineData(FakeLoginMode.Arrears, AuthFailureReason.Arrears)]
    public async Task LoopbackUdpServer_MapsFailureResponses(FakeLoginMode mode, AuthFailureReason expected)
    {
        await using var server = new FakeDrcomUdpServer(mode);
        var provider = new JluDrcomAuthProvider(
            new FakeSettingsStore(),
            new FakeCredentialStore("demo24", "bad"),
            new WindowsPortDiagnosticsService(),
            NullLogger<JluDrcomAuthProvider>.Instance,
            new JluDrcomOptions(
                ServerAddressOverride: "127.0.0.1",
                ServerPortOverride: server.Port,
                LocalBindPortOverride: GetFreeUdpPort(),
                PacketTimeoutOverride: TimeSpan.FromMilliseconds(800)));

        var result = await provider.LoginAsync(new LoginRequest("k", "guid", "127.0.0.1", "AA:BB:CC:DD:EE:FF", 1), CancellationToken.None);
        var fail = Assert.IsType<LoginResult.Failure>(result);
        Assert.Equal(expected, fail.Error.Reason);
    }

    [Fact]
    public async Task PortOccupied_ReturnsPortOccupiedFailureWithHint()
    {
        using var blocker = new Socket(AddressFamily.InterNetwork, SocketType.Dgram, ProtocolType.Udp);
        blocker.Bind(new IPEndPoint(IPAddress.Loopback, 0));
        var occupiedPort = ((IPEndPoint)blocker.LocalEndPoint!).Port;

        var provider = new JluDrcomAuthProvider(
            new FakeSettingsStore(),
            new FakeCredentialStore("demo24", "secret"),
            new WindowsPortDiagnosticsService(),
            NullLogger<JluDrcomAuthProvider>.Instance,
            new JluDrcomOptions(
                ServerAddressOverride: "127.0.0.1",
                ServerPortOverride: occupiedPort,
                LocalBindPortOverride: occupiedPort));

        var result = await provider.LoginAsync(new LoginRequest("k", "guid", "127.0.0.1", "AA:BB:CC:DD:EE:FF", 1), CancellationToken.None);
        var fail = Assert.IsType<LoginResult.Failure>(result);
        Assert.Equal(AuthFailureReason.PortOccupied, fail.Error.Reason);
        Assert.False(string.IsNullOrWhiteSpace(fail.Error.Hint));
    }

    private static int GetFreeUdpPort()
    {
        using var s = new Socket(AddressFamily.InterNetwork, SocketType.Dgram, ProtocolType.Udp);
        s.Bind(new IPEndPoint(IPAddress.Loopback, 0));
        return ((IPEndPoint)s.LocalEndPoint!).Port;
    }

    public enum FakeLoginMode { Success, WrongPassword, MacMismatch, Arrears }

    private sealed class FakeDrcomUdpServer : IAsyncDisposable
    {
        private readonly Socket _socket;
        private readonly CancellationTokenSource _cts = new();
        private readonly Task _loopTask;
        private readonly FakeLoginMode _loginMode;

        public FakeDrcomUdpServer(FakeLoginMode loginMode)
        {
            _loginMode = loginMode;
            _socket = new Socket(AddressFamily.InterNetwork, SocketType.Dgram, ProtocolType.Udp);
            _socket.Bind(new IPEndPoint(IPAddress.Loopback, 0));
            Port = ((IPEndPoint)_socket.LocalEndPoint!).Port;
            _loopTask = Task.Run(RunAsync);
        }

        public int Port { get; }
        public bool SawChallenge { get; private set; }
        public bool SawLogin { get; private set; }
        public bool SawKeep38 { get; private set; }
        public bool SawKeep40Extra { get; private set; }
        public bool SawKeep40_1 { get; private set; }
        public bool SawKeep40_2 { get; private set; }
        public bool SawLogout { get; private set; }

        private async Task RunAsync()
        {
            var buf = new byte[2048];
            while (!_cts.IsCancellationRequested)
            {
                try
                {
                    var res = await _socket.ReceiveFromAsync(buf, SocketFlags.None, new IPEndPoint(IPAddress.Any, 0), _cts.Token);
                    var data = buf.AsSpan(0, res.ReceivedBytes);
                    if (data.Length == 0) continue;

                    byte[]? reply = null;
                    switch (data[0])
                    {
                        case 0x01: // Challenge
                            SawChallenge = true;
                            reply = new byte[76];
                            reply[0] = 0x02;
                            reply[2] = data[2];
                            reply[3] = data[3];
                            TestSalt.CopyTo(reply.AsSpan(4, 4));
                            new byte[] { 127, 0, 0, 1 }.CopyTo(reply.AsSpan(20, 4));
                            break;

                        case 0x03: // Login
                            SawLogin = true;
                            if (_loginMode == FakeLoginMode.Success)
                            {
                                reply = new byte[48];
                                reply[0] = 0x04;
                                Enumerable.Range(1, 16).Select(i => (byte)i).ToArray().CopyTo(reply.AsSpan(23, 16));
                            }
                            else
                            {
                                byte code = _loginMode switch
                                {
                                    FakeLoginMode.WrongPassword => 0x03,
                                    FakeLoginMode.MacMismatch => 0x0B,
                                    _ => 0x04
                                };
                                reply = [0x05, 0x00, 0x00, 0x05, code];
                            }
                            break;

                        case 0xFF: // Keep38
                            SawKeep38 = true;
                            reply = new byte[36];
                            reply[0] = 0x07;
                            reply[28] = 0xDC;
                            reply[29] = 0x02;
                            break;

                        case 0x07: // Keep40
                            if (data.Length >= 8 && data[6] == 0x0F && data[7] == 0x27)
                            {
                                SawKeep40Extra = true;
                                reply = new byte[40];
                                reply[0] = 0x07;
                                reply[1] = data[1];
                                reply[6] = 0xDC;
                                reply[7] = 0x02;
                            }
                            else if (data.Length >= 6 && data[5] == 0x01)
                            {
                                SawKeep40_1 = true;
                                reply = new byte[40];
                                reply[0] = 0x07;
                                reply[1] = data[1];
                                reply[5] = 0x02;
                                new byte[] { 0xAA, 0xBB, 0xCC, 0xDD }.CopyTo(reply.AsSpan(16, 4));
                            }
                            else if (data.Length >= 6 && data[5] == 0x03)
                            {
                                SawKeep40_2 = true;
                                reply = new byte[40];
                                reply[0] = 0x07;
                                reply[1] = data[1];
                                reply[5] = 0x04;
                                new byte[] { 0x11, 0x22, 0x33, 0x44 }.CopyTo(reply.AsSpan(16, 4));
                            }
                            break;

                        case 0x06: // Logout
                            SawLogout = true;
                            reply = new byte[25];
                            reply[0] = 0x04;
                            break;
                    }

                    if (reply is not null)
                    {
                        await _socket.SendToAsync(reply, SocketFlags.None, res.RemoteEndPoint, _cts.Token);
                    }
                }
                catch
                {
                    break;
                }
            }
        }

        public async ValueTask DisposeAsync()
        {
            _cts.Cancel();
            _socket.Dispose();
            try { await _loopTask; } catch { }
            _cts.Dispose();
        }
    }

    private sealed class FakeSettingsStore : ISettingsStore
    {
        public AppSettings Current { get; private set; } = new();
        public bool WasRecoveredFromBackup => false;
        public string? LastLoadWarning => null;
        public Task<AppSettings> LoadAsync(CancellationToken ct = default) => Task.FromResult(Current);
        public Task SaveAsync(AppSettings settings, CancellationToken ct = default) { Current = settings; return Task.CompletedTask; }
        public Task UpdateAsync(Func<AppSettings, AppSettings> updater, CancellationToken ct = default) { Current = updater(Current); return Task.CompletedTask; }
    }

    private sealed class FakeCredentialStore(string user, string pwd) : ICredentialStore
    {
        public bool HasCredential(string credentialKey) => true;
        public bool HasPersistentCredential(string credentialKey) => true;
        public SavedCredentialInfo? Read(string credentialKey) => new(user, pwd);
        public void Save(string credentialKey, string username, string password) { }
        public void SaveSessionOnly(string credentialKey, string username, string password) { }
        public void ClearSessionOnly(string credentialKey) { }
        public void Delete(string credentialKey) { }
    }
}
