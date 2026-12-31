export type Stages = {
  host: number; delivery: number; queue: number; ipc: number; decodeDraw: number; paint: number;
};

export function stageTimes(native: [number, number, number], capturedAt: number,
  arrivedWall: number, arrived: number, drawn: number, painted: number): Stages {
  const [host, delivery, queue] = native;
  // Cross-process estimate includes IPC serialization and webview scheduling.
  const ipc = Math.max(0, arrivedWall - capturedAt * 1000 - host - delivery - queue);
  return {host, delivery, queue, ipc, decodeDraw:drawn-arrived, paint:painted-drawn};
}

function percentile(samples: number[], fraction: number) {
  samples.sort((a,b)=>a-b);
  return samples[Math.ceil(samples.length*fraction)-1] ?? null;
}

function stageP95(samples: Stages[]) {
  if (!samples.length) return undefined;
  const result = {} as Stages;
  for (const name of Object.keys(samples[0]!) as (keyof Stages)[])
    result[name] = percentile(samples.map(s=>s[name]), .95)!;
  return result;
}

type Outcome = "shown" | "unchanged" | "skipped" | "error";
const counters = () => ({
  shown: 0, unchanged: 0, skipped: 0, error: 0, bytes: 0, elapsedMs: 0,
  latency: [] as number[], stages: [] as Stages[], clockErrorMs: 0,
});
type Counts = ReturnType<typeof counters>;
type Feed = {
  name: string;
  native?: boolean;
  firstAt?: number;
  maxGapMs?: number;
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
type Observer = { robot: string; feeds: Map<symbol, Feed>; benchmark: boolean; limit: number; interrupted: boolean };
const observers = new Set<Observer>();

// A mounted preview owns its identity. Reconnecting even with the same camera
// name starts a fresh series, and a late callback cannot update its replacement.
export function monitorPreview(robot: string, name: string) {
  const id = Symbol();
  let closed = false;
  return {
    record(outcome: Outcome, elapsedMs: number, bytes = 0, observedAt?: number,
           renderPath?: string, activity?: string, targetFps?: number, networkFps?: number, native = false) {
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
          if (observer.benchmark) {
            if (!native || observedAt === undefined) observer.interrupted = true;
            else {
              feed.firstAt ??= observedAt;
              const gap = (observedAt - (feed.observedAt ?? observedAt)) * 1000;
              if (gap < 0) observer.interrupted = true;
              feed.maxGapMs = Math.max(feed.maxGapMs ?? 0, gap);
            }
          }
          feed.native = native;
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
      for (const observer of observers) if (observer.feeds.delete(id)) observer.interrupted = true;
    },
    measuring() {
      return !closed && observers.size > 0;
    },
    // Called at the first paint opportunity after a decoded image swap. No
    // sample for repeats, legacy receipt timestamps, or an unaligned clock.
    presented(capturedAt: number, clockErrorMs: number, now = Date.now(), stages?: Stages) {
      if (closed) return;
      const latency = now - capturedAt * 1000;
      if (!Number.isFinite(latency) || latency < 0 || !Number.isFinite(clockErrorMs) || clockErrorMs < 0) return;
      for (const observer of observers) {
        const counts = observer.feeds.get(id)?.current;
        if (!counts || counts.latency.length >= observer.limit) continue;
        counts.latency.push(latency);
        if (stages && Object.values(stages).every(v=>Number.isFinite(v) && v>=0))
          counts.stages.push(stages);
        counts.clockErrorMs = Math.max(counts.clockErrorMs, clockErrorMs);
      }
    },
    close() {
      closed = true;
      for (const observer of observers) if (observer.feeds.delete(id)) observer.interrupted = true;
    },
  };
}

// Keep five intervals with at most 64 timings each. Compute percentiles once
// per panel tick, without retaining any JPEGs or robot state.
export function observePreviews(robot: string, started = performance.now(), benchmark = false) {
  const observer: Observer = { robot, feeds: new Map(), benchmark, limit: benchmark ? 512 : 64, interrupted:false };
  observers.add(observer);
  let previous = started;
  return {
    interrupted() { return observer.interrupted; },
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
          total.stages.push(...interval.stages);
          total.clockErrorMs = Math.max(total.clockErrorMs, interval.clockErrorMs);
        }
        const p95Ms = percentile(total.latency,.95);
        const age = wallClock - (feed.observedAt ?? NaN) * 1000;
        return {
          name: feed.name,
          ...(feed.native ? {native:true, stages:stageP95(total.stages)} : {}),
          ...(benchmark ? {summary:{
            samples: total.shown + total.unchanged, timed: total.latency.length,
            spanMs: Math.round(((feed.observedAt ?? 0) - (feed.firstAt ?? 0)) * 1000),
            maxGapMs: Math.round(feed.maxGapMs ?? 0),
            p50Ms:percentile(total.latency,.5), p99Ms:percentile(total.latency,.99),
          }} : {}),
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

const cameras = ["front_left", "front_right", "front_bottom", "wrist_left", "wrist_right"];
export function fiveLiveFeeds(rows: PreviewRows) {
  return rows.length === cameras.length && cameras.every(name =>
    rows.some(row => row.name === name && row.native && row.health === "Live"));
}

// A separate observer accumulates one interval independent of the live
// panel. No extra camera, control or telemetry calls.
export function cameraBenchmark(robot: string, start = performance.now()) {
  const observer = observePreviews(robot, start, true);
  let stopped = false;
  return {
    remaining(now = performance.now()) {
      return Math.max(0, Math.ceil((start + 30000 - now) / 1000));
    },
    cancel() {
      stopped = true;
      observer.close();
    },
    finish(now = performance.now(), wall = Date.now()) {
      if (stopped || now - start < 30000) return;
      stopped = true;
      const rows = observer.sample(now, wall);
      observer.close();
      const durationMs = Math.round(now - start);
      // Allow one stall threshold at each boundary for the first and last capture.
      const complete = !observer.interrupted() && durationMs < 32000 && fiveLiveFeeds(rows) &&
        rows.every(({summary}) => summary && summary.spanMs >= durationMs - 2400 && summary.maxGapMs < 1200);
      return { complete, durationMs, rows };
    },
  };
}

export type BenchmarkResult = ReturnType<ReturnType<typeof cameraBenchmark>["finish"]>;
