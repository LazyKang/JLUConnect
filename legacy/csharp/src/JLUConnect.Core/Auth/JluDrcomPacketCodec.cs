using System.Buffers.Binary;
using System.Security.Cryptography;
using System.Text;

namespace JLUConnect.Core.Auth;

/// <summary>
/// Pure, zero-I/O byte-level codec for Jilin University Dr.COM D-version (UDP 61440) authentication.
/// All packet layouts match the JLU community protocol specification (Challenge / Login / Keep38 / Keep40 / Logout).
/// </summary>
public static class JluDrcomPacketCodec
{
    public const string DefaultServerAddress = "10.100.61.3";
    public const int DefaultPort = 61440;
    public const byte ControlCheckStatus = 0x20;
    public const byte AdapterNum = 0x05;
    public const byte IpDog = 0x01;

    private static readonly byte[] PrimaryDns = [0x0A, 0x0A, 0x0A, 0x0A]; // 10.10.10.10
    private static readonly byte[] DrcomMagic = [0x44, 0x72, 0x43, 0x4F, 0x4D, 0x00, 0xCF, 0x07, 0x6A];
    private static readonly byte[] ClientVersionHash = Encoding.ASCII.GetBytes("1c210c99585fd22ad03d35c956911aeec1eb449b");
    private static readonly byte[] Md5cTrailer = [0x14, 0x00, 0x07, 0x0B];
    private static readonly byte[] ChecksumMagic = [0x01, 0x26, 0x07, 0x11, 0x00, 0x00];
    public static readonly byte[] DefaultKeepAliveVersion = [0xDC, 0x02];

    public static byte[] ParseMacAddress(string macText)
    {
        if (string.IsNullOrWhiteSpace(macText))
        {
            throw new FormatException("MAC 地址为空。");
        }

        var hex = new string(macText.Where(Uri.IsHexDigit).ToArray());
        if (hex.Length != 12)
        {
            throw new FormatException($"MAC 地址格式无效：{macText}");
        }

        return Convert.FromHexString(hex);
    }

    public static byte[] BuildChallengePacket(byte times, byte rand1, byte rand2)
    {
        var pkt = new byte[20];
        pkt[0] = 0x01;
        pkt[1] = times;
        pkt[2] = rand1;
        pkt[3] = rand2;
        pkt[4] = 0x6A;
        return pkt;
    }

    public static bool TryParseChallengeResponse(ReadOnlySpan<byte> data, out byte[] salt, out byte[]? clientIp)
    {
        salt = [];
        clientIp = null;
        if (data.Length < 8 || data[0] != 0x02)
        {
            return false;
        }

        salt = data.Slice(4, 4).ToArray();
        if (data.Length >= 24)
        {
            var ipSpan = data.Slice(20, 4);
            if (ipSpan[0] != 0 || ipSpan[1] != 0 || ipSpan[2] != 0 || ipSpan[3] != 0)
            {
                clientIp = ipSpan.ToArray();
            }
        }
        return true;
    }

    public static int CalculateLoginPacketLength(int passwordByteLength)
    {
        var passLen = Math.Clamp(passwordByteLength, 1, 16);
        return 334 + ((passLen - 1) / 4) * 4;
    }

    public static byte[] BuildLoginPacket(
        string username,
        string password,
        ReadOnlySpan<byte> salt,
        ReadOnlySpan<byte> clientIp,
        ReadOnlySpan<byte> mac,
        string hostName,
        byte rand1,
        byte rand2,
        out byte[] md5a)
    {
        if (salt.Length != 4) throw new ArgumentException("Salt must be 4 bytes.", nameof(salt));
        if (clientIp.Length != 4) throw new ArgumentException("Client IP must be 4 bytes.", nameof(clientIp));
        if (mac.Length != 6) throw new ArgumentException("MAC must be 6 bytes.", nameof(mac));

        var userBytes = Encoding.UTF8.GetBytes(username ?? string.Empty);
        var fullPwdBytes = Encoding.UTF8.GetBytes(password ?? string.Empty);
        if (fullPwdBytes.Length == 0)
        {
            throw new ArgumentException("Password must not be empty.", nameof(password));
        }

        var passLen = Math.Min(fullPwdBytes.Length, 16);
        var pwdTruncated = fullPwdBytes.AsSpan(0, passLen);
        var zeroCount = (4 - (passLen % 4)) % 4;
        var pktLen = CalculateLoginPacketLength(passLen);
        var pkt = new byte[pktLen];

        // [0..4] header
        pkt[0] = 0x03;
        pkt[1] = 0x01;
        pkt[2] = 0x00;
        pkt[3] = (byte)(userBytes.Length + 20);

        // [4..20] md5a = MD5(code, type, salt, password)
        var md5aInput = new byte[2 + 4 + fullPwdBytes.Length];
        md5aInput[0] = 0x03;
        md5aInput[1] = 0x01;
        salt.CopyTo(md5aInput.AsSpan(2, 4));
        fullPwdBytes.CopyTo(md5aInput.AsSpan(6));
        md5a = MD5.HashData(md5aInput);
        md5a.CopyTo(pkt.AsSpan(4, 16));

        // [20..56] username (36 bytes, zero padded)
        userBytes.AsSpan(0, Math.Min(userBytes.Length, 36)).CopyTo(pkt.AsSpan(20, 36));

        // [56..58] control check & adapter num
        pkt[56] = ControlCheckStatus;
        pkt[57] = AdapterNum;

        // [58..64] md5a[0..6] ^ mac[0..6]
        for (int i = 0; i < 6; i++)
        {
            pkt[58 + i] = (byte)(md5a[i] ^ mac[i]);
        }

        // [64..80] md5b = MD5(0x01, password, salt, 0x00*4)
        var md5bInput = new byte[1 + fullPwdBytes.Length + 4 + 4];
        md5bInput[0] = 0x01;
        fullPwdBytes.CopyTo(md5bInput.AsSpan(1));
        salt.CopyTo(md5bInput.AsSpan(1 + fullPwdBytes.Length, 4));
        var md5b = MD5.HashData(md5bInput);
        md5b.CopyTo(pkt.AsSpan(64, 16));

        // [80..97] numOfIP + IP1 (IP2..IP4 zero)
        pkt[80] = 0x01;
        clientIp.CopyTo(pkt.AsSpan(81, 4));

        // [97..105] md5c[0..8] = MD5(pkt[0..97] + 0x14 0x00 0x07 0x0B)
        var md5cInput = new byte[97 + Md5cTrailer.Length];
        pkt.AsSpan(0, 97).CopyTo(md5cInput.AsSpan(0, 97));
        Md5cTrailer.CopyTo(md5cInput.AsSpan(97));
        var md5c = MD5.HashData(md5cInput);
        md5c.AsSpan(0, 8).CopyTo(pkt.AsSpan(97, 8));

        // [105..110] ipDog + 4 zeros
        pkt[105] = IpDog;

        // [110..142] hostname (32 bytes, zero padded)
        var hostBytes = Encoding.ASCII.GetBytes(string.IsNullOrWhiteSpace(hostName) ? "JLU-PC" : hostName);
        hostBytes.AsSpan(0, Math.Min(hostBytes.Length, 32)).CopyTo(pkt.AsSpan(110, 32));

        // [142..146] primary DNS (dhcp & secondary DNS remain 0)
        PrimaryDns.CopyTo(pkt.AsSpan(142, 4));

        // [162..182] OS metadata (Windows NT 6.2 build 9200 signature)
        pkt[162] = 0x94;
        pkt[166] = 0x06;
        pkt[170] = 0x02;
        pkt[174] = 0xF0;
        pkt[175] = 0x23;
        pkt[178] = 0x02;

        // [182..191] DrCOM check magic
        DrcomMagic.CopyTo(pkt.AsSpan(182, DrcomMagic.Length));

        // [246..286] client version hash (40 bytes)
        ClientVersionHash.CopyTo(pkt.AsSpan(246, ClientVersionHash.Length));

        // [310..314] auth version & password length
        pkt[310] = 0x6A;
        pkt[311] = 0x00;
        pkt[312] = 0x00;
        pkt[313] = (byte)passLen;

        // [314..314+passLen] ror(md5a, pwd)
        var rorPwd = Ror(md5a, pwdTruncated);
        rorPwd.CopyTo(pkt.AsSpan(314, passLen));

        // [314+passLen..316+passLen] 0x02 0x0C
        var chkStart = 314 + passLen;
        pkt[chkStart] = 0x02;
        pkt[chkStart + 1] = 0x0C;

        // [316+passLen..320+passLen] checksum over pkt[0..316+passLen] + ChecksumMagic + mac
        var prefixLen = chkStart + 2;
        var chkInput = new byte[prefixLen + ChecksumMagic.Length + 6];
        pkt.AsSpan(0, prefixLen).CopyTo(chkInput.AsSpan(0, prefixLen));
        ChecksumMagic.CopyTo(chkInput.AsSpan(prefixLen, ChecksumMagic.Length));
        mac.CopyTo(chkInput.AsSpan(prefixLen + ChecksumMagic.Length, 6));
        var checksum = ComputeLoginChecksum(chkInput);
        BinaryPrimitives.WriteUInt32LittleEndian(pkt.AsSpan(chkStart + 2, 4), checksum);

        // [320+passLen..322+passLen] 2 zero bytes, then [322+passLen..328+passLen] mac
        mac.CopyTo(pkt.AsSpan(chkStart + 8, 6));

        // Trailing alignment zeros followed by rand1, rand2
        var tailIdx = chkStart + 14 + zeroCount;
        pkt[tailIdx] = rand1;
        pkt[tailIdx + 1] = rand2;

        return pkt;
    }

    public static bool TryParseLoginResponse(ReadOnlySpan<byte> data, out byte[]? tail1, out AuthFailure? failure)
    {
        tail1 = null;
        failure = null;
        if (data.Length == 0)
        {
            failure = new AuthFailure(AuthFailureReason.Unknown, "EMPTY_RESP");
            return false;
        }

        if (data[0] == 0x04)
        {
            if (data.Length < 39)
            {
                failure = new AuthFailure(AuthFailureReason.Unknown, "SHORT_LOGIN_OK");
                return false;
            }
            tail1 = data.Slice(23, 16).ToArray();
            return true;
        }

        if (data[0] == 0x05)
        {
            var errCode = data.Length > 4 ? data[4] : (byte)0xFF;
            failure = MapErrorCode(errCode);
            return false;
        }

        failure = new AuthFailure(AuthFailureReason.ServerRejected, $"UNEXPECTED_0x{data[0]:X2}");
        return false;
    }

    public static AuthFailure MapErrorCode(byte code) => code switch
    {
        0x01 => new AuthFailure(AuthFailureReason.KickedByOtherDevice, "DRCOM_0x01", "该账号已在其他设备登录，或上次会话尚未释放。"),
        0x02 => new AuthFailure(AuthFailureReason.ServerBusy, "DRCOM_0x02", "认证服务器繁忙，将按退避策略重试。"),
        0x03 => new AuthFailure(AuthFailureReason.WrongPassword, "DRCOM_0x03", "请核对校园网账号（邮箱前缀）和密码。"),
        0x04 => new AuthFailure(AuthFailureReason.Arrears, "DRCOM_0x04", "账户余额不足，请前往 ip.jlu.edu.cn 缴费。"),
        0x05 => new AuthFailure(AuthFailureReason.Arrears, "DRCOM_0x05", "账号已冻结或停机，请前往自助营业厅确认状态。"),
        0x07 => new AuthFailure(AuthFailureReason.ServerRejected, "DRCOM_0x07", "当前 IP 地址与账号登记不符。"),
        0x0B => new AuthFailure(AuthFailureReason.MacMismatch, "DRCOM_0x0B", "本机 MAC 地址与网络中心登记不一致，请前往 ip.jlu.edu.cn 核对。"),
        0x14 => new AuthFailure(AuthFailureReason.KickedByOtherDevice, "DRCOM_0x14", "同时在线设备数已达上限。"),
        0x15 => new AuthFailure(AuthFailureReason.ServerRejected, "DRCOM_0x15", "服务端返回客户端版本提示（0x15）。"),
        0x16 => new AuthFailure(AuthFailureReason.MacMismatch, "DRCOM_0x16", "IP 与 MAC 绑定组合校验未通过。"),
        0x17 => new AuthFailure(AuthFailureReason.ServerRejected, "DRCOM_0x17", "该网段要求使用 DHCP 获取地址。"),
        _ => new AuthFailure(AuthFailureReason.ServerRejected, $"DRCOM_0x{code:X2}", "服务端拒绝了登录请求。")
    };

    public static byte[] BuildKeep38Packet(ReadOnlySpan<byte> md5a, ReadOnlySpan<byte> tail1, byte rand1, byte rand2)
    {
        if (md5a.Length != 16) throw new ArgumentException("md5a must be 16 bytes.", nameof(md5a));
        if (tail1.Length != 16) throw new ArgumentException("tail1 must be 16 bytes.", nameof(tail1));

        var pkt = new byte[38];
        pkt[0] = 0xFF;
        md5a.CopyTo(pkt.AsSpan(1, 16));
        // pkt[17..20] = 0x00, 0x00, 0x00
        tail1.CopyTo(pkt.AsSpan(20, 16));
        pkt[36] = rand1;
        pkt[37] = rand2;
        return pkt;
    }

    public static byte[] BuildKeep40ExtraPacket(byte count, byte rand1, byte rand2)
    {
        var pkt = new byte[40];
        pkt[0] = 0x07;
        pkt[1] = count;
        pkt[2] = 0x28;
        pkt[3] = 0x00;
        pkt[4] = 0x0B;
        pkt[5] = 0x01;
        pkt[6] = 0x0F;
        pkt[7] = 0x27;
        pkt[8] = rand1;
        pkt[9] = rand2;
        return pkt;
    }

    public static byte[] BuildKeep40Packet1(
        byte count,
        ReadOnlySpan<byte> keepAliveVer,
        ReadOnlySpan<byte> tail2,
        byte rand1,
        byte rand2)
    {
        var pkt = new byte[40];
        pkt[0] = 0x07;
        pkt[1] = count;
        pkt[2] = 0x28;
        pkt[3] = 0x00;
        pkt[4] = 0x0B;
        pkt[5] = 0x01;
        pkt[6] = keepAliveVer.Length >= 2 ? keepAliveVer[0] : DefaultKeepAliveVersion[0];
        pkt[7] = keepAliveVer.Length >= 2 ? keepAliveVer[1] : DefaultKeepAliveVersion[1];
        pkt[8] = rand1;
        pkt[9] = rand2;
        if (tail2.Length >= 4)
        {
            tail2.Slice(0, 4).CopyTo(pkt.AsSpan(16, 4));
        }
        return pkt;
    }

    public static byte[] BuildKeep40Packet2(
        byte count,
        ReadOnlySpan<byte> keepAliveVer,
        ReadOnlySpan<byte> tail2,
        ReadOnlySpan<byte> clientIp,
        byte rand1,
        byte rand2)
    {
        if (clientIp.Length != 4) throw new ArgumentException("Client IP must be 4 bytes.", nameof(clientIp));

        var pkt = new byte[40];
        pkt[0] = 0x07;
        pkt[1] = count;
        pkt[2] = 0x28;
        pkt[3] = 0x00;
        pkt[4] = 0x0B;
        pkt[5] = 0x03;
        pkt[6] = keepAliveVer.Length >= 2 ? keepAliveVer[0] : DefaultKeepAliveVersion[0];
        pkt[7] = keepAliveVer.Length >= 2 ? keepAliveVer[1] : DefaultKeepAliveVersion[1];
        pkt[8] = rand1;
        pkt[9] = rand2;
        if (tail2.Length >= 4)
        {
            tail2.Slice(0, 4).CopyTo(pkt.AsSpan(16, 4));
        }

        // Per JLU DrcomTask.java: place clientIp at [24..28], compute CRC into [24..28], then copy clientIp to [28..32].
        clientIp.CopyTo(pkt.AsSpan(24, 4));
        var crc = ComputeKeep40Crc(pkt);
        BinaryPrimitives.WriteUInt32LittleEndian(pkt.AsSpan(24, 4), crc);
        clientIp.CopyTo(pkt.AsSpan(28, 4));
        return pkt;
    }

    public static byte[] BuildLogoutPacket(
        string username,
        string password,
        ReadOnlySpan<byte> salt,
        ReadOnlySpan<byte> mac,
        ReadOnlySpan<byte> tail1)
    {
        if (salt.Length != 4) throw new ArgumentException("Salt must be 4 bytes.", nameof(salt));
        if (mac.Length != 6) throw new ArgumentException("MAC must be 6 bytes.", nameof(mac));
        if (tail1.Length != 16) throw new ArgumentException("tail1 must be 16 bytes.", nameof(tail1));

        var userBytes = Encoding.UTF8.GetBytes(username ?? string.Empty);
        var pwdBytes = Encoding.UTF8.GetBytes(password ?? string.Empty);
        var pkt = new byte[80];
        pkt[0] = 0x06;
        pkt[1] = 0x01;
        pkt[2] = 0x00;
        pkt[3] = (byte)(userBytes.Length + 20);

        var md5Input = new byte[2 + 4 + pwdBytes.Length];
        md5Input[0] = 0x06;
        md5Input[1] = 0x01;
        salt.CopyTo(md5Input.AsSpan(2, 4));
        pwdBytes.CopyTo(md5Input.AsSpan(6));
        var md5Logout = MD5.HashData(md5Input);
        md5Logout.CopyTo(pkt.AsSpan(4, 16));

        userBytes.AsSpan(0, Math.Min(userBytes.Length, 36)).CopyTo(pkt.AsSpan(20, 36));
        pkt[56] = ControlCheckStatus;
        pkt[57] = AdapterNum;

        for (int i = 0; i < 6; i++)
        {
            pkt[58 + i] = (byte)(md5Logout[i] ^ mac[i]);
        }

        tail1.CopyTo(pkt.AsSpan(64, 16));
        return pkt;
    }

    public static byte[] Ror(ReadOnlySpan<byte> md5a, ReadOnlySpan<byte> pwd)
    {
        var ret = new byte[pwd.Length];
        for (int i = 0; i < pwd.Length; i++)
        {
            var x = (md5a[i] ^ pwd[i]) & 0xFF;
            ret[i] = (byte)(((x << 3) | (x >> 5)) & 0xFF);
        }
        return ret;
    }

    public static uint ComputeLoginChecksum(ReadOnlySpan<byte> data)
    {
        uint sum = 1234;
        int i = 0;
        for (; i + 3 < data.Length; i += 4)
        {
            uint chunk = (uint)(data[i]
                | (data[i + 1] << 8)
                | (data[i + 2] << 16)
                | (data[i + 3] << 24));
            sum ^= chunk;
        }

        if (i < data.Length)
        {
            uint rem = 0;
            int shift = 0;
            while (i < data.Length)
            {
                rem |= (uint)data[i++] << shift;
                shift += 8;
            }
            sum ^= rem;
        }

        return unchecked(sum * 1968u);
    }

    public static uint ComputeKeep40Crc(ReadOnlySpan<byte> data)
    {
        uint sum = 0;
        for (int i = 0; i + 1 < data.Length; i += 2)
        {
            uint word = (uint)(data[i] | (data[i + 1] << 8));
            sum ^= word;
        }
        return unchecked(sum * 711u);
    }
}
