import type { Timestamp } from 'spacetimedb';
import type { WorkPresence, WorkRequest } from '../module_bindings/types';

/**
 * How a request reads to the reader waiting on it (M19.4), for the composer (M20.7)
 * and anywhere else a request waits.
 *
 * - `waitingForWorker`: queued, and no worker of the work is online, so nothing will
 *   pick it up until one comes back. This is the "why" a waiting request owes its reader.
 * - `queued`: queued, with a worker online to claim it.
 * - `claimed`: a worker is answering it. A worker that stops mid-answer loses the
 *   claim when it runs out (M19.3), and the request reads as queued again.
 * - `done`: answered.
 */
export type RequestWait = 'waitingForWorker' | 'queued' | 'claimed' | 'done';

/**
 * Pure: a request's wait, given its work's presence row (absent if no worker of the
 * work has ever reported in) and the time now. Online is time-based, because a worker
 * calls over HTTP and holds no connection: it is online until `onlineUntil`.
 */
export function requestWait(
  request: Pick<WorkRequest, 'status'>,
  presence: Pick<WorkPresence, 'onlineUntil'> | undefined,
  now: Timestamp,
): RequestWait {
  switch (request.status.tag) {
    case 'Done':
      return 'done';
    case 'Claimed':
      return 'claimed';
    case 'Queued':
      return presence !== undefined &&
        presence.onlineUntil.microsSinceUnixEpoch > now.microsSinceUnixEpoch
        ? 'queued'
        : 'waitingForWorker';
  }
}
