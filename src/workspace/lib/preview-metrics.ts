type Outcome = "shown" | "unchanged" | "skipped" | "error";
const counters = () => ({
  shown: 0, unchanged: 0, skipped: 0, error: 0, bytes: 0, elapsedMs: 0,
  latency: [] as number[], clockErrorMs: 0,
});
type Counts = ReturnType<typeof counters>;
type Feed = {
  name: string;
  observedAt?: number;
  renderPath?: string;
  activity?: string;
  targetFps?: number;
  networkFps?: number;
  failures: number;
  recoveries: number;
  current: Counts;
  history: (Counts & { duration: number })[];
};
type Observer = { robot: string; feeds: Map<symbol, Feed> };
const observers = new Set<Observer>();

// A mounted preview owns its identity. Reconnecting even with the same camera
// name starts a fresh series, and a late callback cannot update its replacement.
export function monitorPreview(robot: string, name: string) {
  const id = Symbol();
  let closed = false;
  return {
    record(outcome: Outcome, elapsedMs: number, bytes = 0, observedAt?: number,
           renderPath?: string, activity?: string, targetFps?: number, networkFps?: number) {
      if (!observers.size || closed) return;
      for (const observer of observers) {
        if (observer.robot !== robot) continue;
        let feed = observer.feeds.get(id);
        if (!feed) {
          feed = { name, current: counters(), history: [], failures: 0, recoveries: 0 };
          observer.feeds.set(id, feed);
        }
        feed.current[outcome]++;
        feed.current.bytes += bytes;
        if (outcome === "shown") feed.current.elapsedMs += elapsedMs;
        if (outcome === "error" || outcome === "skipped") {
          feed.failures++;
        } else {
          if (feed.failures) feed.recoveries++;
          feed.failures = 0;
          feed.observedAt = observedAt;
          feed.renderPath = renderPath;
          feed.activity = activity;
          feed.targetFps = targetFps;
          // A normal sample clears the last restriction immediately, even
          // when the picture is unchanged. Other feeds have separate leases.
          feed.networkFps = targetFps !== undefined && networkFps !== undefined &&
            Number.isInteger(networkFps) && networkFps > 0 && networkFps < targetFps ? networkFps : undefined;
        }
      }
    },
    suspend() {
      for (const observer of observers) observer.feeds.delete(id);
    },
    measuring() {
      return !closed && observers.size > 0;
    },
    // Called at the first paint opportunity after a decoded image swap. No
    // sample for repeats, legacy receipt timestamps, or an unaligned clock.
    presented(capturedAt: number, clockErrorMs: number, now = Date.now()) {
      if (closed) return;
      const latency = now - capturedAt * 1000;
      if (!Number.isFinite(latency) || latency < 0 || !Number.isFinite(clockErrorMs) || clockErrorMs < 0) return;
      for (const observer of observers) {
        const counts = observer.feeds.get(id)?.current;
        if (!counts || counts.latency.length >= 64) continue;
        counts.latency.push(latency);
        counts.clockErrorMs = Math.max(counts.clockErrorMs, clockErrorMs);
      }
    },
    close() {
      closed = true;
      for (const observer of observers) observer.feeds.delete(id);
    },
  };
}

// Keep five intervals with at most 64 timings each. Compute percentiles once
// per panel tick, without retaining any JPEGs or robot state.
export function observePreviews(robot: string, started = performance.now()) {
  const observer: Observer = { robot, feeds: new Map() };
  observers.add(observer);
  let previous = started;
  return {
    sample(now = performance.now(), wallClock = Date.now()) {
      const duration = Math.max(1, now - previous);
      previous = now;
      return Array.from(observer.feeds.values(), feed => {
        feed.history.push({ ...feed.current, duration });
        if (feed.history.length > 5) feed.history.shift();
        feed.current = counters();
        const total = counters();
        let ms = 0;
        for (const interval of feed.history) {
          ms += interval.duration;
          total.shown += interval.shown;
          total.bytes += interval.bytes;
          total.elapsedMs += interval.elapsedMs;
          total.skipped += interval.skipped;
          total.unchanged += interval.unchanged;
          total.error += interval.error;
          total.latency.push(...interval.latency);
          total.clockErrorMs = Math.max(total.clockErrorMs, interval.clockErrorMs);
        }
        total.latency.sort((a, b) => a - b);
        const p95Ms = total.latency[Math.ceil(total.latency.length * .95) - 1] ?? null;
        const age = wallClock - (feed.observedAt ?? NaN) * 1000;
        return {
          name: feed.name,
          health: feed.failures ? "Retrying" : !Number.isFinite(age) || age >= 1200 ? "Stalled" : "Live",
          recoveries: feed.recoveries,
          renderPath: feed.renderPath,
          activity: feed.activity,
          targetFps: feed.targetFps,
          networkFps: feed.networkFps,
          fps: total.shown * 1000 / ms,
          kibPerSecond: total.bytes * 1000 / (1024 * ms),
          meanMs: total.shown ? total.elapsedMs / total.shown : null,
          p95Ms,
          clockErrorMs: p95Ms === null ? null : total.clockErrorMs,
          ageMs: Number.isFinite(age) && age >= 0 ? age : null,
          repeats: total.unchanged,
          skipped: total.skipped,
          errors: total.error,
        };
      });
    },
    close() {
      observers.delete(observer);
      observer.feeds.clear();
    },
  };
}

export type PreviewRows = ReturnType<ReturnType<typeof observePreviews>["sample"]>;
