// Capture browser input queue time on the same monotonic clock as the
// response. A host wall clock is not comparable with performance.now().
export const HOLD_EXPIRY_MS = 300;
const RENEW_MS = 140;
export function inputStart(stamp: number | undefined, now: number, origin = performance.timeOrigin) {
  if (!stamp || !Number.isFinite(stamp)) return now;
  // Some WebViews still report event timestamps in Unix milliseconds.
  const start = stamp >= 1e12 ? stamp - origin : stamp;
  return Math.min(start, now);
}

// Keep the existing cadence when acknowledgements are fast. A reply
// arriving just after a tick no longer costs another full interval.
export function renewalDelay(elapsed: number, remaining = Infinity) {
  if (elapsed < 0 || elapsed >= HOLD_EXPIRY_MS || remaining <= 0) return null;
  return Math.max(0, Math.ceil(Math.min(RENEW_MS - elapsed, remaining)));
}

const phases = ["Press", "Renew", "Release", "Joint"] as const;
type Phase = typeof phases[number];
export type ControlReply = {
  robotId?: string;
  controlReceipt?: { receivedMs: number; hostDispatchMs: number; wireRoundTripMs: number };
};
const CAPACITY = 64;
const validMs = (value: number) => Number.isFinite(value) && value >= 0;

// Instance per selected robot and link epoch. No targets, joint values,
// direction, controller IDs or raw packets are retained in these counters.
export function controlLatency(robotId: string | null, epoch?: string) {
  const rows = phases.map(phase => ({phase, samples: [] as number[], total: 0}));
  let unconfirmed = 0, errors = 0;
  let last: {phase: Phase; queue: number; wire: number; host: number} | undefined;
  const listeners = new Set<() => void>();
  function publish() {
    for (const notify of listeners) notify();
  }
  return {
    sessionKey: JSON.stringify([robotId, epoch]),
    subscribe(notify: () => void) {
      listeners.add(notify);
      return () => { listeners.delete(notify); };
    },
    failed() {
      errors++;
      publish();
    },
    record(phase: Phase, input: number, sent: number, reply?: ControlReply, done = performance.now()) {
      const receipt = reply?.controlReceipt;
      if (!robotId || reply?.robotId !== robotId || !receipt ||
          !Number.isSafeInteger(receipt.receivedMs) || receipt.receivedMs <= 0 ||
          !validMs(receipt.wireRoundTripMs) || !validMs(receipt.hostDispatchMs) ||
          !validMs(sent - input) || !validMs(done - sent)) {
        unconfirmed++;
      } else {
        const row = rows[phases.indexOf(phase)]!;
        row.samples[row.total++ % CAPACITY] = done - input;
        last = {phase, queue: sent - input, wire: receipt.wireRoundTripMs, host: receipt.hostDispatchMs};
      }
      publish();
    },
    snapshot() {
      return {
        last, unconfirmed, errors,
        rows: rows.map(({phase, samples}) => {
          const ordered = [...samples].sort((a,b) => a-b);
          const quantile = (q: number) => ordered[Math.ceil(q * ordered.length) - 1];
          return {phase, count: ordered.length, p50: quantile(.5), p95: quantile(.95)};
        }),
      };
    },
  };
}

export type ControlLatency = ReturnType<typeof controlLatency>;
