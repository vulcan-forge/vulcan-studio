"use client";

import { memo, useEffect, useRef, useState } from "react";
import { Activity, ChevronDown } from "lucide-react";
import { cameraBenchmark, fiveLiveFeeds, observePreviews, type BenchmarkResult, type PreviewRows, type Stages } from "../lib/preview-metrics";
import styles from "./camera-diagnostics.module.css";

export { monitorPreview } from "../lib/preview-metrics";

function milliseconds(value: number | null) {
  if (value === null) return "—";
  return value < 1000 ? Math.round(value) + " ms" : (value / 1000).toFixed(1) + " s";
}

const stages: [keyof Stages,string][] = [
  ["host","Kiosk"], ["delivery","Delivery"], ["queue","Queue"], ["ipc","IPC"],
  ["decodeDraw","Decode + draw"], ["paint","Paint wait"],
];

function PreviewStats({ robotId }: { robotId: string }) {
  const [live, setRows] = useState<PreviewRows>([]);
  const run = useRef<ReturnType<typeof cameraBenchmark> | undefined>(undefined);
  const [seconds, setSeconds] = useState(0);
  const [result, setResult] = useState<BenchmarkResult>();
  const rows = result?.rows ?? live;
  function toggleBenchmark() {
    if (run.current) {
      run.current.cancel();
      run.current = undefined;
      setSeconds(0);
    } else if (fiveLiveFeeds(live)) {
      setResult(undefined);
      run.current = cameraBenchmark(robotId);
      setSeconds(30);
    }
  }
  useEffect(() => {
    let stop: (() => void) | undefined;
    function start() {
      const observer = observePreviews(robotId);
      const timer = window.setInterval(() => {
        setRows(observer.sample());
        if (run.current) {
          const now = performance.now();
          const left = run.current.remaining(now);
          setSeconds(left);
          if (!left) {
            setResult(run.current.finish(now));
            run.current = undefined;
          }
        }
      }, 1000);
      stop = () => {
        window.clearInterval(timer);
        observer.close();
        run.current?.cancel();
        run.current = undefined;
      };
    }
    function visibilityChanged() {
      stop?.();
      setRows([]);
      setSeconds(0);
      if (!document.hidden) start();
    }
    if (!document.hidden) start();
    document.addEventListener("visibilitychange", visibilityChanged);
    return () => {
      stop?.();
      document.removeEventListener("visibilitychange", visibilityChanged);
    };
  }, [robotId]);

  if (!rows.length && !result && !seconds) return <p>Waiting for a visible camera feed…</p>;
  return <>
    <div className={styles.benchmark}>
      {result ? <>
        <strong>{result.complete ? "Five-camera results" : "Incomplete run"} · {(result.durationMs/1000).toFixed(1)} s</strong>
        <button type="button" onClick={()=>setResult(undefined)}>Return to live</button>
      </> : <>
        <button type="button" onClick={toggleBenchmark} disabled={!seconds && !fiveLiveFeeds(live)}>
          {seconds ? "Cancel benchmark" : "Run five-camera benchmark"}
        </button>
        <span>{seconds ? seconds+" s remaining · Keep all five feeds visible" :
          fiveLiveFeeds(live) ? "30 s · Uses the current camera priorities" : "Requires five visible native Kiosk feeds"}</span>
      </>}
    </div>
    {/* Keep both camera rows in view while the timed observer is active. */}
    {!seconds && <>
      {result && <details className={styles.report}>
        <summary>Benchmark report · JSON</summary>
        <textarea readOnly aria-label="Camera benchmark report" onFocus={e=>e.currentTarget.select()}
          value={JSON.stringify(result,null,2)} />
      </details>}
      <div className={styles.scroll}>
        <table aria-label="Camera performance by feed">
          <thead><tr>
            <th scope="col">Camera</th>
            <th scope="col">FPS</th>
            <th scope="col">KiB/s</th>
            <th scope="col" title="Estimated capture to display time at the 95th percentile">P95 latency</th>
            <th scope="col">Load</th>
            <th scope="col">Age</th>
            <th scope="col">Repeats</th>
            <th scope="col">Skips</th>
            <th scope="col">Errors</th>
            <th scope="col" title="Requested rate and any temporary network limit">Target FPS</th>
            <th scope="col">Renderer</th>
            <th scope="col">Recoveries</th>
            {result && <><th scope="col">Samples</th><th scope="col">Timed</th><th scope="col">Max gap</th><th scope="col">P50</th><th scope="col">P99</th></>}
            {stages.map(([key,title])=><th key={key} scope="col">{title} P95</th>)}
          </tr></thead>
          <tbody>{rows.map((row, index) => (
            <tr key={row.name + "-" + index}>
              <th scope="row" title={row.name}>{row.name.replaceAll("_", " ")}
                <span className={row.health === "Live" ? styles.live : styles.status}>{row.health}</span>
              </th>
              <td>{row.fps.toFixed(1)}</td>
              <td>{Math.round(row.kibPerSecond)}</td>
              <td>{milliseconds(row.p95Ms)}{row.clockErrorMs !== null && <span> ± {Math.ceil(row.clockErrorMs)} ms</span>}</td>
              <td>{milliseconds(row.meanMs)}</td>
              <td>{milliseconds(row.ageMs)}</td>
              <td>{row.repeats}</td>
              <td>{row.skipped}</td>
              <td className={row.errors ? styles.warning : undefined}>{row.errors}</td>
              <td>
                {row.targetFps === undefined ? "—" : row.targetFps + " · " + row.activity}
                {row.networkFps !== undefined && <span className={styles.status}>Network cap {row.networkFps} FPS</span>}
              </td>
              <td>{row.renderPath ?? "—"}</td>
              <td>{row.recoveries}</td>
              {result && <><td>{row.summary?.samples}</td><td>{row.summary?.timed}</td><td>{milliseconds(row.summary?.maxGapMs ?? null)}</td>
                <td>{milliseconds(row.summary?.p50Ms ?? null)}</td><td>{milliseconds(row.summary?.p99Ms ?? null)}</td></>}
              {stages.map(([key])=><td key={key}>{milliseconds(row.stages?.[key] ?? null)}</td>)}
            </tr>
          ))}</tbody>
        </table>
      </div>
      <p>{result ? "Full run" : "Last 5 seconds"} · P95 estimates capture to the next paint opportunity for new images.
        ± shows clock uncertainty. Each stage has its own percentile. Delivery and IPC are estimates.
        Age includes repeats. KiB/s measures preview data received by the viewer.
        {result && !result.complete && " A feed was interrupted or unavailable. Repeat with all five visible."}</p>
    </>}
  </>;
}

export const CameraDiagnostics = memo(function CameraDiagnostics({ robotId }: { robotId: string }) {
  const [open, setOpen] = useState(false);
  return <details className={styles.panel} onToggle={event => setOpen(event.currentTarget.open)}>
    <summary><Activity size={13} aria-hidden="true" />Camera performance<ChevronDown size={13} aria-hidden="true" /></summary>
    {open && <PreviewStats key={robotId} robotId={robotId} />}
  </details>;
});
