using JLUConnect.Core.Auth;

namespace JLUConnect.Core.Models;

public sealed record QualitySlot(DateTimeOffset Start, int Received, int Missed, double TotalMs, int Pairs, double DifferenceMs)
{
    public double? Average => Received == 0 ? null : TotalMs / Received;
    public double? Jitter => Pairs == 0 ? null : DifferenceMs / Pairs;
    public double? MissPercent => Received + Missed == 0 ? null : Missed * 100.0 / (Received + Missed);
}

public interface IConnectionQuality
{
    Task<IReadOnlyList<QualitySlot>> GetQualityAsync(bool simulated, DateTimeOffset end, CancellationToken ct = default);
}

public interface IHeartbeatRecorder
{
    void RecordHeartbeat(HeartbeatMeasured sample, bool simulated);
}
