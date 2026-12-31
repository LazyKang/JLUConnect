using JLUConnect.Core.Auth;
using JLUConnect.Core.Models;
using Microsoft.Extensions.Logging;

namespace JLUConnect.Infrastructure.Storage;

public sealed partial class SqliteHistoryRepository : IHeartbeatRecorder, IConnectionQuality
{
    private readonly object _qualityLock = new();
    private readonly Dictionary<(long Minute, bool Mock), QualitySlot> _pendingQuality = new();
    private HeartbeatMeasured? _lastGood;
    private bool _lastMode;

    public void RecordHeartbeat(HeartbeatMeasured sample, bool simulated)
    {
        if (sample.RoundTrip is null && sample.ConsecutiveMisses == 0) return;
        lock (_qualityLock)
        {
            var minute = sample.At.ToUnixTimeSeconds() / 60;
            var key = (minute, simulated);
            var slot = _pendingQuality.GetValueOrDefault(key) ??
                new QualitySlot(DateTimeOffset.FromUnixTimeSeconds(minute * 60), 0, 0, 0, 0, 0);
            if (sample.RoundTrip is { } rtt && sample.ConsecutiveMisses == 0)
            {
                bool paired = _lastGood?.SessionId == sample.SessionId && _lastMode == simulated &&
                              sample.At >= _lastGood.At && sample.At - _lastGood.At < TimeSpan.FromMinutes(3);
                var delta = paired ? Math.Abs((rtt - _lastGood!.RoundTrip!.Value).TotalMilliseconds) : 0;
                _pendingQuality[key] = slot with { Received = slot.Received + 1, TotalMs = slot.TotalMs + rtt.TotalMilliseconds,
                    Pairs = slot.Pairs + (paired ? 1 : 0), DifferenceMs = slot.DifferenceMs + delta };
                _lastGood = sample;
                _lastMode = simulated;
            }
            else
            {
                // ConsecutiveMisses is a streak, not the number of new packets in one observation.
                _pendingQuality[key] = slot with { Missed = slot.Missed + 1 };
                _lastGood = null;
            }
            if (_pendingQuality.Count > 2880) _pendingQuality.Remove(_pendingQuality.Keys.MinBy(k => k.Minute));
        }
    }

    private static QualitySlot Merge(QualitySlot left, QualitySlot right) => new(left.Start,
        left.Received + right.Received, left.Missed + right.Missed, left.TotalMs + right.TotalMs,
        left.Pairs + right.Pairs, left.DifferenceMs + right.DifferenceMs);

    // Called under the repository gate. The session writer only touches the in-memory minute buckets.
    private async Task SaveQualityAsync()
    {
        if (_connection is null) return;
        KeyValuePair<(long Minute, bool Mock), QualitySlot>[] batch;
        lock (_qualityLock)
        {
            if (_pendingQuality.Count == 0) return;
            batch = _pendingQuality.ToArray();
            _pendingQuality.Clear();
        }
        try
        {
            using var tx = _connection.BeginTransaction();
            using var cmd = _connection.CreateCommand();
            cmd.Transaction = tx;
            cmd.CommandText = """
                INSERT INTO QualityMinutes (Minute, Mock, Received, Missed, TotalMs, Pairs, DifferenceMs)
                VALUES ($minute,$mock,$r,$m,$ms,$p,$diff)
                ON CONFLICT(Minute,Mock) DO UPDATE SET
                  Received=Received+excluded.Received, Missed=Missed+excluded.Missed, TotalMs=TotalMs+excluded.TotalMs,
                  Pairs=Pairs+excluded.Pairs, DifferenceMs=DifferenceMs+excluded.DifferenceMs;
                """;
            foreach (var (key, v) in batch)
            {
                cmd.Parameters.Clear();
                cmd.Parameters.AddWithValue("$minute", key.Minute);
                cmd.Parameters.AddWithValue("$mock", key.Mock);
                cmd.Parameters.AddWithValue("$r", v.Received);
                cmd.Parameters.AddWithValue("$m", v.Missed);
                cmd.Parameters.AddWithValue("$ms", v.TotalMs);
                cmd.Parameters.AddWithValue("$p", v.Pairs);
                cmd.Parameters.AddWithValue("$diff", v.DifferenceMs);
                await cmd.ExecuteNonQueryAsync().ConfigureAwait(false);
            }
            cmd.Parameters.Clear();
            cmd.CommandText = "DELETE FROM QualityMinutes WHERE Minute < $old;";
            cmd.Parameters.AddWithValue("$old", DateTimeOffset.UtcNow.ToUnixTimeSeconds() / 60 - 1440);
            await cmd.ExecuteNonQueryAsync().ConfigureAwait(false);
            tx.Commit();
        }
        catch (Exception ex)
        {
            lock (_qualityLock)
                foreach (var (key, v) in batch)
                    _pendingQuality[key] = _pendingQuality.TryGetValue(key, out var next) ? Merge(v, next) : v;
            _logger.LogWarning(ex, "Quality history flush deferred");
        }
    }

    public async Task<IReadOnlyList<QualitySlot>> GetQualityAsync(bool simulated, DateTimeOffset end, CancellationToken ct = default)
    {
        var first = end.ToUnixTimeSeconds() / 60 - 1439;
        var slots = Enumerable.Range(0, 24).Select(i =>
            new QualitySlot(DateTimeOffset.FromUnixTimeSeconds((first + i * 60) * 60), 0, 0, 0, 0, 0)).ToArray();
        await _gate.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            if (_connection is not null)
            {
                using var cmd = _connection.CreateCommand();
                cmd.CommandText = """
                    SELECT (Minute-$first)/60 AS idx, SUM(Received),SUM(Missed),SUM(TotalMs),SUM(Pairs),SUM(DifferenceMs)
                    FROM QualityMinutes WHERE Mock=$mode AND Minute >= $first AND Minute < $first+1440 GROUP BY idx;
                    """;
                cmd.Parameters.AddWithValue("$first", first);
                cmd.Parameters.AddWithValue("$mode", simulated);
                using var reader = await cmd.ExecuteReaderAsync(ct).ConfigureAwait(false);
                while (await reader.ReadAsync(ct).ConfigureAwait(false))
                {
                    int i = reader.GetInt32(0);
                    slots[i] = new QualitySlot(slots[i].Start, reader.GetInt32(1), reader.GetInt32(2),
                        reader.GetDouble(3), reader.GetInt32(4), reader.GetDouble(5));
                }
            }
            lock (_qualityLock)
            {
                foreach (var (key, sample) in _pendingQuality)
                {
                    var offset = key.Minute - first;
                    if (key.Mock != simulated || offset < 0 || offset >= 1440) continue;
                    int i = (int)(offset / 60);
                    slots[i] = Merge(slots[i], sample);
                }
            }
            return slots;
        }
        finally { _gate.Release(); }
    }
}
