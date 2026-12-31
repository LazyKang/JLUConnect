using JLUConnect.Core.Interfaces;
using JLUConnect.Core.Models;
using Microsoft.Data.Sqlite;
using Microsoft.Extensions.Logging;

namespace JLUConnect.Infrastructure.Storage;

public sealed partial class SqliteHistoryRepository : IHistoryRepository
{
    private readonly IAppPaths _paths;
    private readonly ILogger<SqliteHistoryRepository> _logger;
    private readonly SemaphoreSlim _gate = new(1, 1);
    private SqliteConnection? _connection;
    private bool _initialized;
    private int _disposed;

    public SqliteHistoryRepository(IAppPaths paths, ILogger<SqliteHistoryRepository> logger)
    {
        _paths = paths;
        _logger = logger;
    }

    public async Task InitializeAsync(CancellationToken ct = default)
    {
        await _gate.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            if (_initialized)
            {
                return;
            }

            if (!_paths.IsDataDirectoryWritable)
            {
                _logger.LogWarning("Data directory is not writable; history DB disabled: {Dir}", _paths.DataDirectory);
                return;
            }

            Directory.CreateDirectory(_paths.DataDirectory);
            var connStr = new SqliteConnectionStringBuilder
            {
                DataSource = _paths.HistoryDatabasePath,
                Mode = SqliteOpenMode.ReadWriteCreate,
                Cache = SqliteCacheMode.Shared
            }.ToString();

            var conn = new SqliteConnection(connStr);
            await conn.OpenAsync(ct).ConfigureAwait(false);

            await using (var pragma = conn.CreateCommand())
            {
                pragma.CommandText = """
                    PRAGMA journal_mode = WAL;
                    PRAGMA synchronous = NORMAL;
                    PRAGMA busy_timeout = 3000;
                    CREATE TABLE IF NOT EXISTS ConnectionEvents (
                        Id INTEGER PRIMARY KEY AUTOINCREMENT,
                        TimestampUtc TEXT NOT NULL,
                        EventType TEXT NOT NULL,
                        State TEXT NOT NULL,
                        SafeCode TEXT NULL,
                        AdapterGuid TEXT NULL,
                        Detail TEXT NULL
                    );
                    CREATE INDEX IF NOT EXISTS IX_ConnectionEvents_TimestampUtc ON ConnectionEvents(TimestampUtc);

                    CREATE TABLE IF NOT EXISTS QualityMinutes (
                        Minute INTEGER NOT NULL, Mock INTEGER NOT NULL,
                        Received INTEGER NOT NULL, Missed INTEGER NOT NULL,
                        TotalMs REAL NOT NULL, Pairs INTEGER NOT NULL, DifferenceMs REAL NOT NULL,
                        PRIMARY KEY (Minute, Mock)
                    );
                    CREATE TABLE IF NOT EXISTS TrafficRollups (
                        Id INTEGER PRIMARY KEY AUTOINCREMENT,
                        BucketStartUtc TEXT NOT NULL,
                        AdapterGuid TEXT NOT NULL,
                        RxBytesDelta INTEGER NOT NULL,
                        TxBytesDelta INTEGER NOT NULL,
                        SampleCount INTEGER NOT NULL
                    );
                    CREATE INDEX IF NOT EXISTS IX_TrafficRollups_BucketStartUtc ON TrafficRollups(BucketStartUtc);
                    """;
                await pragma.ExecuteNonQueryAsync(ct).ConfigureAwait(false);
            }

            _connection = conn;
            _initialized = true;
        }
        finally
        {
            _gate.Release();
        }
    }

    public async Task AddConnectionEventAsync(ConnectionEventRecord record, CancellationToken ct = default)
    {
        await _gate.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            if (_connection is null) return;
            await using var cmd = _connection.CreateCommand();
            cmd.CommandText = """
                INSERT INTO ConnectionEvents (TimestampUtc, EventType, State, SafeCode, AdapterGuid, Detail)
                VALUES ($ts, $type, $state, $code, $guid, $detail);
                """;
            cmd.Parameters.AddWithValue("$ts", record.Timestamp.UtcDateTime.ToString("O"));
            cmd.Parameters.AddWithValue("$type", record.EventType);
            cmd.Parameters.AddWithValue("$state", record.State);
            cmd.Parameters.AddWithValue("$code", (object?)record.SafeCode ?? DBNull.Value);
            cmd.Parameters.AddWithValue("$guid", (object?)record.AdapterGuid ?? DBNull.Value);
            cmd.Parameters.AddWithValue("$detail", (object?)record.Detail ?? DBNull.Value);
            await cmd.ExecuteNonQueryAsync(ct).ConfigureAwait(false);
        }
        finally
        {
            _gate.Release();
        }
    }

    public async Task AddTrafficRollupsAsync(IReadOnlyList<TrafficRollupRecord> rollups, CancellationToken ct = default)
    {
        if (rollups.Count == 0) return;

        await _gate.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            if (_connection is null) return;
            await SaveQualityAsync().ConfigureAwait(false);
            await using var tx = (SqliteTransaction)await _connection.BeginTransactionAsync(ct).ConfigureAwait(false);
            await using var cmd = _connection.CreateCommand();
            cmd.Transaction = tx;
            cmd.CommandText = """
                INSERT INTO TrafficRollups (BucketStartUtc, AdapterGuid, RxBytesDelta, TxBytesDelta, SampleCount)
                VALUES ($ts, $guid, $rx, $tx, $cnt);
                """;
            var pTs = cmd.Parameters.Add("$ts", SqliteType.Text);
            var pGuid = cmd.Parameters.Add("$guid", SqliteType.Text);
            var pRx = cmd.Parameters.Add("$rx", SqliteType.Integer);
            var pTx = cmd.Parameters.Add("$tx", SqliteType.Integer);
            var pCnt = cmd.Parameters.Add("$cnt", SqliteType.Integer);

            foreach (var r in rollups)
            {
                pTs.Value = r.BucketStartUtc.UtcDateTime.ToString("O");
                pGuid.Value = r.AdapterGuid;
                pRx.Value = r.RxBytesDelta;
                pTx.Value = r.TxBytesDelta;
                pCnt.Value = r.SampleCount;
                await cmd.ExecuteNonQueryAsync(ct).ConfigureAwait(false);
            }

            await tx.CommitAsync(ct).ConfigureAwait(false);
        }
        finally
        {
            _gate.Release();
        }
    }

    public async Task FlushAsync(CancellationToken ct = default)
    {
        await _gate.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            if (_connection is null) return;
            await using var cmd = _connection.CreateCommand();
            await SaveQualityAsync().ConfigureAwait(false);
            cmd.CommandText = "PRAGMA wal_checkpoint(PASSIVE);";
            await cmd.ExecuteNonQueryAsync(ct).ConfigureAwait(false);
        }
        catch (Exception ex)
        {
            _logger.LogDebug(ex, "WAL checkpoint failed");
        }
        finally
        {
            _gate.Release();
        }
    }

    public async Task<IReadOnlyList<ConnectionEventRecord>> GetRecentEventsAsync(int limit = 100, CancellationToken ct = default)
    {
        var list = new List<ConnectionEventRecord>();
        await _gate.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            if (_connection is null) return list;
            await using var cmd = _connection.CreateCommand();
            cmd.CommandText = """
                SELECT TimestampUtc, EventType, State, SafeCode, AdapterGuid, Detail
                FROM ConnectionEvents
                ORDER BY Id DESC
                LIMIT $limit;
                """;
            cmd.Parameters.AddWithValue("$limit", Math.Clamp(limit, 1, 1000));
            await using var reader = await cmd.ExecuteReaderAsync(ct).ConfigureAwait(false);
            while (await reader.ReadAsync(ct).ConfigureAwait(false))
            {
                var ts = DateTimeOffset.Parse(reader.GetString(0));
                list.Add(new ConnectionEventRecord(
                    ts,
                    reader.GetString(1),
                    reader.GetString(2),
                    reader.IsDBNull(3) ? null : reader.GetString(3),
                    reader.IsDBNull(4) ? null : reader.GetString(4),
                    reader.IsDBNull(5) ? null : reader.GetString(5)));
            }
        }
        finally
        {
            _gate.Release();
        }
        return list;
    }

    public async Task<IReadOnlyList<DailyTrafficSummary>> GetDailyTrafficAsync(int days = 7, CancellationToken ct = default)
    {
        var count = Math.Clamp(days, 1, 90);
        var todayLocal = DateOnly.FromDateTime(DateTime.Now);
        var startLocal = todayLocal.AddDays(-(count - 1));
        var startUtc = new DateTimeOffset(startLocal.ToDateTime(TimeOnly.MinValue), DateTimeOffset.Now.Offset).ToUniversalTime();

        var totalsByDate = new Dictionary<DateOnly, (long Rx, long Tx)>();
        for (int i = 0; i < count; i++)
        {
            totalsByDate[startLocal.AddDays(i)] = (0, 0);
        }

        await _gate.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            if (_connection is not null)
            {
                await using var cmd = _connection.CreateCommand();
                cmd.CommandText = """
                    SELECT BucketStartUtc, RxBytesDelta, TxBytesDelta
                    FROM TrafficRollups
                    WHERE BucketStartUtc >= $start;
                    """;
                cmd.Parameters.AddWithValue("$start", startUtc.UtcDateTime.ToString("O"));
                await using var reader = await cmd.ExecuteReaderAsync(ct).ConfigureAwait(false);
                while (await reader.ReadAsync(ct).ConfigureAwait(false))
                {
                    var utc = DateTimeOffset.Parse(reader.GetString(0));
                    var localDate = DateOnly.FromDateTime(utc.ToLocalTime().DateTime);
                    if (totalsByDate.TryGetValue(localDate, out var acc))
                    {
                        totalsByDate[localDate] = (acc.Rx + reader.GetInt64(1), acc.Tx + reader.GetInt64(2));
                    }
                }
            }
        }
        finally
        {
            _gate.Release();
        }

        return totalsByDate
            .OrderBy(kv => kv.Key)
            .Select(kv => new DailyTrafficSummary(kv.Key, kv.Value.Rx, kv.Value.Tx))
            .ToList();
    }

    public async Task<TrafficTotals> GetTotalTrafficSinceAsync(DateTimeOffset sinceUtc, CancellationToken ct = default)
    {
        await _gate.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            if (_connection is null) return new TrafficTotals(0, 0);
            await using var cmd = _connection.CreateCommand();
            cmd.CommandText = """
                SELECT COALESCE(SUM(RxBytesDelta), 0), COALESCE(SUM(TxBytesDelta), 0)
                FROM TrafficRollups
                WHERE BucketStartUtc >= $since;
                """;
            cmd.Parameters.AddWithValue("$since", sinceUtc.UtcDateTime.ToString("O"));
            await using var reader = await cmd.ExecuteReaderAsync(ct).ConfigureAwait(false);
            if (await reader.ReadAsync(ct).ConfigureAwait(false))
            {
                return new TrafficTotals(reader.GetInt64(0), reader.GetInt64(1));
            }
            return new TrafficTotals(0, 0);
        }
        finally
        {
            _gate.Release();
        }
    }

    public async Task ClearAllAsync(CancellationToken ct = default)
    {
        await _gate.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            if (_connection is null) return;
            await using var tx = (SqliteTransaction)await _connection.BeginTransactionAsync(ct).ConfigureAwait(false);
            await using (var cmd = _connection.CreateCommand())
            {
                cmd.Transaction = tx;
                cmd.CommandText = """
                    DELETE FROM ConnectionEvents;
                    DELETE FROM TrafficRollups;
                    DELETE FROM QualityMinutes;
                    """;
                await cmd.ExecuteNonQueryAsync(ct).ConfigureAwait(false);
            }
            await tx.CommitAsync(ct).ConfigureAwait(false);

            lock (_qualityLock)
            {
                _pendingQuality.Clear();
                _lastGood = null;
            }
            await using var ckpt = _connection.CreateCommand();
            ckpt.CommandText = "PRAGMA wal_checkpoint(TRUNCATE);";
            await ckpt.ExecuteNonQueryAsync(ct).ConfigureAwait(false);
        }
        finally
        {
            _gate.Release();
        }
    }

    public async Task PruneOlderThanAsync(int days, CancellationToken ct = default)
    {
        if (days <= 0) return;
        var cutoff = DateTimeOffset.UtcNow.AddDays(-days).UtcDateTime.ToString("O");
        await _gate.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            if (_connection is null) return;
            await using var cmd = _connection.CreateCommand();
            cmd.CommandText = """
                DELETE FROM ConnectionEvents WHERE TimestampUtc < $cutoff;
                DELETE FROM TrafficRollups WHERE BucketStartUtc < $cutoff;
                """;
            cmd.Parameters.AddWithValue("$cutoff", cutoff);
            await cmd.ExecuteNonQueryAsync(ct).ConfigureAwait(false);
        }
        finally
        {
            _gate.Release();
        }
    }

    public async Task BackupToAsync(string destinationPath, CancellationToken ct = default)
    {
        await _gate.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            if (_connection is null)
            {
                throw new InvalidOperationException("数据库尚未初始化。");
            }

            var fullDest = Path.GetFullPath(destinationPath);
            Directory.CreateDirectory(Path.GetDirectoryName(fullDest)!);
            var destStr = new SqliteConnectionStringBuilder { DataSource = fullDest }.ToString();
            await using var destConn = new SqliteConnection(destStr);
            await destConn.OpenAsync(ct).ConfigureAwait(false);
            await SaveQualityAsync().ConfigureAwait(false);
            _connection.BackupDatabase(destConn);
        }
        finally
        {
            _gate.Release();
        }
    }

    public async ValueTask DisposeAsync()
    {
        if (Interlocked.Exchange(ref _disposed, 1) != 0) return;
        await _gate.WaitAsync().ConfigureAwait(false);
        try
        {
            if (_connection is not null)
            {
                await SaveQualityAsync().ConfigureAwait(false);
                await _connection.CloseAsync().ConfigureAwait(false);
                await _connection.DisposeAsync().ConfigureAwait(false);
                _connection = null;
            }
            _initialized = false;
        }
        finally
        {
            _gate.Release();
            _gate.Dispose();
        }
    }
}
