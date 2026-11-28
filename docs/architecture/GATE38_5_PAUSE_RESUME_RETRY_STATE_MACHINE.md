# GATE 38.5: PAUSE, RESUME, AND RETRY STATE MACHINE

**Document Version:** 1.0.0  
**Status:** Approved & Verified  
**Scope:** Concurrency-Safe Attempt Fencing, Worker Draining, and 14-Stage Integration  

---

## 1. Concurrency-Safe Attempt Fencing via RunId

A core reliability vulnerability in desktop download engines is asynchronous race conditions between pause, resume, and cancellation events. For example, if a user rapidly clicks "Pause" and "Resume", residual worker threads from the first execution attempt may write out-of-order bytes after the resumed session has begun.

TORI Gate 38.5 solves this via **Monotonic Generation Fencing**:
1. Every task execution is governed by a `TransferSession` with a strictly increasing `RunId` (monotonic 64-bit counter).
2. Each asynchronous chunk worker holds a copy of the `RunId` assigned at its launch.
3. Before writing bytes to disk or committing progress to the database, the worker validates its `RunId` against the active session's `RunId`.
4. If a session is paused or cancelled, the session increments the `RunId`, instantly rendering all in-flight worker writes obsolete and rejected (`V2Error::StaleRunId`).

---

## 2. Worker Draining and Pause Coordination

When a user requests a Pause:
1. The session transitions state to `is_draining = true`.
2. The active session's `CancellationToken` is tripped, interrupting network socket reads and retry backoff timers.
3. Active worker count (`active_workers: Arc<AtomicUsize>`) is tracked atomically.
4. The coordinator awaits `drain_notify` until all workers complete their current bounded buffer flush and exit gracefully.
5. The SQLite checkpoint is updated with the exact `written_bytes` of all chunks, guaranteeing no partial or duplicate chunk states.

---

## 3. Retry Classification State Machine

Network errors and HTTP responses are classified into distinct failure categories:

```
                      +-------------------+
                      |   Network Error   |
                      +-------------------+
                                |
             +------------------+------------------+
             |                                     |
    [Transient Error]                     [Permanent Error]
    - Connection reset                    - HTTP 401 / 403 Forbidden
    - DNS resolution timeout              - HTTP 404 Not Found
    - HTTP 408 / 429 / 503                - HTTP 410 Gone
    - Socket closed mid-stream            - Reparse point escape attempt
             |                                     |
             v                                     v
     Apply Exponential Backoff             Abort Task Immediately
   (or parsed Retry-After header)          (State -> Failed, Fatal)
             |
     Retry Limit Exceeded?
             |
     +-------+-------+
     |               |
   [Yes]           [No]
     |               |
     v               v
 State->Error   Retry Worker
 (Can resume)
```

All retry backoff loops are cancellable in under 100 microseconds via tokio `select!` on the session cancellation token.
