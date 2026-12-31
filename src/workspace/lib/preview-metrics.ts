type Outcome = "shown" | "unchanged" | "skipped" | "error";
const counters = () => ({ shown: 0, unchanged: 0, skipped: 0, error: 0, bytes: 0, elapsedMs: 0 });
type Counts = ReturnType<typeof counters>;
type Feed = {
  name: string;
  observedAt?: number;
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
    record(outcome: Outcome, elapsedMs: number, bytes = 0, observedAt?: number) {
      if (!observers.size || closed) return;
      for (const observer of observers) {
        if (observer.robot !== robot) continue;
        let feed = observer.feeds.get(id);
        if (!feed) {
          feed = { name, current: counters(), history: [] };
          observer.feeds.set(id, feed);
        }
        feed.current[outcome]++;
        feed.current.bytes += bytes;
        if (outcome === "shown") feed.current.elapsedMs += elapsedMs;
        if ((outcome === "shown" || outcome === "unchanged") && observedAt !== undefined)
          feed.observedAt = observedAt;
      }
    },
    close() {
      closed = true;
      for (const observer of observers) observer.feeds.delete(id);
    },
  };
}

// The panel samples once per second. Keep five intervals of scalar totals
// per feed regardless of frame rate, without retaining JPEGs or robot state.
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
        }
        const age = wallClock - (feed.observedAt ?? NaN) * 1000;
        return {
          name: feed.name,
          fps: total.shown * 1000 / ms,
          kibPerSecond: total.bytes * 1000 / (1024 * ms),
          meanMs: total.shown ? total.elapsedMs / total.shown : null,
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
