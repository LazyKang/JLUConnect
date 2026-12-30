using System.Runtime.CompilerServices;

namespace JLUConnect.Core.Auth;

/// <summary>
/// Thread-safe event queue with backpressure isolation:
/// - <see cref="SessionChanged"/> events are stored in an unbounded FIFO queue and are NEVER dropped.
/// - <see cref="HeartbeatMeasured"/> events overwrite a single pending slot so bursts coalesce cleanly.
/// </summary>
public sealed class CoalescingSessionEventQueue
{
    private readonly object _gate = new();
    private readonly Queue<SessionChanged> _stateEvents = new();
    private HeartbeatMeasured? _pendingHeartbeat;
    private bool _completed;
    private Exception? _completionError;
    private TaskCompletionSource<bool>? _waiter;

    public int Enqueue(SessionEvent evt)
    {
        ArgumentNullException.ThrowIfNull(evt);
        TaskCompletionSource<bool>? toSignal = null;
        int stateCount;

        lock (_gate)
        {
            if (_completed)
            {
                return _stateEvents.Count;
            }

            switch (evt)
            {
                case SessionChanged sc:
                    _stateEvents.Enqueue(sc);
                    break;
                case HeartbeatMeasured hb:
                    _pendingHeartbeat = hb;
                    break;
                default:
                    throw new NotSupportedException($"Unsupported session event type: {evt.GetType().Name}");
            }

            stateCount = _stateEvents.Count;
            toSignal = _waiter;
            _waiter = null;
        }

        toSignal?.TrySetResult(true);
        return stateCount;
    }

    public void Complete(Exception? error = null)
    {
        TaskCompletionSource<bool>? toSignal;
        lock (_gate)
        {
            if (_completed)
            {
                return;
            }

            _completed = true;
            _completionError = error;
            toSignal = _waiter;
            _waiter = null;
        }

        toSignal?.TrySetResult(false);
    }

    public async IAsyncEnumerable<SessionEvent> ReadAllAsync([EnumeratorCancellation] CancellationToken ct)
    {
        while (true)
        {
            ct.ThrowIfCancellationRequested();

            SessionEvent? next = null;
            Task<bool>? waitTask = null;
            Exception? errorToThrow = null;
            bool done = false;

            lock (_gate)
            {
                // Always prioritize state transitions over coalesced heartbeats.
                if (_stateEvents.Count > 0)
                {
                    next = _stateEvents.Dequeue();
                }
                else if (_pendingHeartbeat is not null)
                {
                    next = _pendingHeartbeat;
                    _pendingHeartbeat = null;
                }
                else if (_completed)
                {
                    done = true;
                    errorToThrow = _completionError;
                }
                else
                {
                    _waiter ??= new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
                    waitTask = _waiter.Task;
                }
            }

            if (next is not null)
            {
                yield return next;
                continue;
            }

            if (done)
            {
                if (errorToThrow is not null)
                {
                    throw errorToThrow;
                }
                yield break;
            }

            if (waitTask is not null)
            {
                await waitTask.WaitAsync(ct).ConfigureAwait(false);
            }
        }
    }
}
