"use client";

import { memo, useEffect, useState } from "react";
import { Activity, ChevronDown } from "lucide-react";
import { observePreviews, type PreviewRows } from "../lib/preview-metrics";
import styles from "./camera-diagnostics.module.css";

export { monitorPreview } from "../lib/preview-metrics";

function milliseconds(value: number | null) {
  if (value === null) return "—";
  return value < 1000 ? Math.round(value) + " ms" : (value / 1000).toFixed(1) + " s";
}

function PreviewStats({ robotId }: { robotId: string }) {
  const [rows, setRows] = useState<PreviewRows>([]);
  useEffect(() => {
    let stop: (() => void) | undefined;
    function start() {
      const observer = observePreviews(robotId);
      const timer = window.setInterval(() => setRows(observer.sample()), 1000);
      stop = () => {
        window.clearInterval(timer);
        observer.close();
      };
    }
    function visibilityChanged() {
      stop?.();
      setRows([]);
      if (!document.hidden) start();
    }
    if (!document.hidden) start();
    document.addEventListener("visibilitychange", visibilityChanged);
    return () => {
      stop?.();
      document.removeEventListener("visibilitychange", visibilityChanged);
    };
  }, [robotId]);

  if (!rows.length) return <p>Waiting for a visible camera feed…</p>;
  return <>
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
          </tr>
        ))}</tbody>
      </table>
    </div>
    <p>Last 5 seconds · P95 estimates camera capture to the next paint for new images.
      ± shows clock uncertainty. Load excludes time waiting for a capture.
      Age includes repeats. Recoveries count successful retries since opening this panel.</p>
  </>;
}

export const CameraDiagnostics = memo(function CameraDiagnostics({ robotId }: { robotId: string }) {
  const [open, setOpen] = useState(false);
  return <details className={styles.panel} onToggle={event => setOpen(event.currentTarget.open)}>
    <summary><Activity size={13} aria-hidden="true" />Camera performance<ChevronDown size={13} aria-hidden="true" /></summary>
    {open && <PreviewStats key={robotId} robotId={robotId} />}
  </details>;
});
