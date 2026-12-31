"use client";

import { memo, useEffect, useState } from "react";
import { ChevronDown, Timer } from "lucide-react";
import type { ControlLatency } from "../lib/control-latency";
import styles from "./camera-diagnostics.module.css";

const ms = (value?: number) => value === undefined ? "—" : value.toFixed(1) + " ms";

function Timings({ metrics }: { metrics: ControlLatency }) {
  const [stats, update] = useState(metrics.snapshot);
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const unsubscribe = metrics.subscribe(() => {
      if (timer !== undefined) return;
      timer = setTimeout(() => {
        timer = undefined;
        update(metrics.snapshot());
      }, 250);
    });
    return () => { clearTimeout(timer); unsubscribe(); };
  }, [metrics]);
  const { last, rows, errors, unconfirmed } = stats;
  return <>
    {last ? <>
      <div className={styles.scroll}>
        <table aria-label="Control acknowledgment times">
          <thead><tr><th scope="col">Action</th><th scope="col">ACKs</th><th scope="col">Median</th><th scope="col">P95</th></tr></thead>
          <tbody>{rows.map(row => <tr key={row.phase}>
            <th scope="row">{row.phase}</th><td>{row.count}</td>
            <td>{ms(row.p50)}</td><td>{ms(row.p95)}</td>
          </tr>)}</tbody>
        </table>
      </div>
      <p>Last {last.phase.toLowerCase()} · UI wait {ms(last.queue)} · Wire round trip {ms(last.wire)} · Host dispatch {ms(last.host)}</p>
      <p>Most recent 64 acknowledgments per action. Presses include browser input delay.
        Renewals and joint commands start at dispatch. An acknowledgment confirms receipt only.</p>
    </> : <p>Waiting for a Kiosk acknowledgment. Older connections may only report a local send.</p>}
    {(errors > 0 || unconfirmed > 0) && <p>Without a receipt {unconfirmed} · Errors {errors}</p>}
  </>;
}

export const ControlDiagnostics = memo(function ControlDiagnostics({ metrics }: { metrics: ControlLatency }) {
  const [open, setOpen] = useState(false);
  return <details className={styles.panel} onToggle={e => setOpen(e.currentTarget.open)}>
    <summary><Timer size={13} aria-hidden="true" />Control latency<ChevronDown size={13} aria-hidden="true" /></summary>
    {open && <Timings key={metrics.sessionKey} metrics={metrics} />}
  </details>;
});
