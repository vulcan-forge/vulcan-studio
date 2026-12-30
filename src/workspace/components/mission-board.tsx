"use client";

import { Check, ClipboardList, Pause, Play, Plus, X } from "lucide-react";
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { createPortal } from "react-dom";
import type { Mission, MissionContext, missionStore } from "../lib/missions";
import styles from "./mission-board.module.css";

type Props = { context: MissionContext; store: typeof missionStore };

function robotLabel(robot: MissionContext["robots"][number]) {
  return robot.name && robot.name !== robot.id ? robot.name + " · " + robot.id : robot.id;
}

export function MissionBoard({ context, store }: Props) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button type="button" className={styles.trigger} aria-haspopup="dialog" onClick={() => setOpen(true)}>
        <ClipboardList size={15} /> Missions
      </button>
      {open && createPortal(
        <BoardDialog store={store} context={context} close={() => setOpen(false)} />,
        document.body,
      )}
    </>
  );
}

function BoardDialog({ store, context, close }: Props & { close: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const missions = useSyncExternalStore(store.subscribe, store.list);
  const [selected, select] = useState(() => missions[0]?.id ?? "");
  const [error, setError] = useState("");
  const current = missions.find(m => m.id === selected);
  useEffect(() => { dialog.current?.showModal(); }, []);

  function run(action: () => Mission) {
    try {
      select(action().id);
      setError("");
      return true;
    } catch (e) {
      setError(e instanceof Error ? e.message : "Could not update this mission.");
      return false;
    }
  }

  return (
    <dialog ref={dialog} aria-label="Missions" className={styles.dialog} onClose={close}>
      <header className={styles.bar}>
        <ClipboardList size={18} />
        <h2>Missions</h2>
        <button aria-label="Close missions" onClick={() => dialog.current?.close()}><X size={18}/></button>
      </header>
      <div className={styles.body}>
        <p>Plan and report work for this session. Board actions never start, pause or stop robot motion.</p>
        {missions.length > 0 && (
          <div className={styles.row}>
            <select aria-label="Mission" value={current?.id ?? ""} onChange={e => {
              select(e.target.value);
              setError("");
            }}>
              <option value="">New mission</option>
              {missions.map(m => <option value={m.id} key={m.id}>{m.title} · {m.status}</option>)}
            </select>
            {current && <button onClick={() => {select(""); setError("");}}><Plus size={15}/>New</button>}
          </div>
        )}
        {error && <p className={styles.error} role="alert">{error}</p>}
        {current ? (
          <MissionDetails key={current.id} mission={current} context={context} store={store} run={run}/>
        ) : (
          <form className={styles.row} onSubmit={e => {
            e.preventDefault();
            const data = new FormData(e.currentTarget);
            run(() => store.create(String(data.get("title"))));
          }}>
            <input aria-label="Mission title" name="title" required maxLength={120} placeholder="Inspect the warehouse"/>
            <button className={styles.primary}>Create mission</button>
          </form>
        )}
        <details className={styles.inventory}>
          <summary>Robot capabilities · {context.robots.filter(r => r.connected).length} connected</summary>
          {!context.robots.length && <p>Connect a robot to see its capabilities.</p>}
          {context.robots.map(r => (
            <div key={r.id}>
              <strong>{robotLabel(r)}{!r.connected && " · Offline"}</strong>
              <p>{r.capabilities.join(" · ") || "No capabilities declared"}</p>
            </div>
          ))}
        </details>
      </div>
    </dialog>
  );
}

function MissionDetails({ mission, context, store, run }: Props & {
  mission: Mission;
  run: (action: () => Mission) => boolean;
}) {
  const [confirm, setConfirm] = useState(false);
  const [report, setReport] = useState("");
  const [target, setTarget] = useState("");
  const { id, tasks, status } = mission;
  const active = status === "active";
  const connected = context.robots.filter(r => r.connected);
  const fleet = context.fleets.find(f => "fleet/" + f.name === target);
  const members = connected.filter(r => fleet
    ? fleet.members.some(m => m.id === r.id)
    : "robot/" + r.id === target);
  const ready = members.length > 0 && (!fleet || members.length === fleet.members.length);
  const capabilities = members[0]?.capabilities.filter(c => members.every(m => m.capabilities.includes(c))) ?? [];
  return (
    <>
      <div className={styles.row}>
        <span role="status">{tasks.filter(t => t.status === "completed").length} of {tasks.length} completed</span>
        {(active || status === "paused") && (confirm ? (
          <>
            <button onClick={() => setConfirm(false)}>Keep</button>
            <button className={styles.danger} onClick={() => run(() => store.cancel(id))}>Confirm cancellation</button>
          </>
        ) : (
          <>
            {active
              ? <button onClick={() => run(() => store.pause(id))}><Pause size={14}/>Pause</button>
              : <button onClick={() => run(() => store.resume(id))}><Play size={14}/>Resume</button>}
            <button className={styles.danger} onClick={() => setConfirm(true)}>Cancel mission</button>
          </>
        ))}
      </div>
      {active && !confirm && (connected.length ? (
        <form className={styles.section} onSubmit={e => {
          e.preventDefault();
          const form = e.currentTarget;
          const data = new FormData(form);
          const task = String(data.get("task"));
          const cap = String(data.get("capability") ?? "") || undefined;
          if (!ready) return;
          if (run(() => fleet
            ? store.assignTask(id, fleet.name, task, context, cap)
            : store.delegate(id, members[0]!.id, task, context, cap))) {
            form.reset();
            setTarget("");
          }
        }}>
          <div className={styles.row}>
            <select required aria-label="Assign to" value={target} onChange={e => setTarget(e.target.value)}>
              <option value="">Choose robot or fleet</option>
              {connected.map(r => <option key={r.id} value={"robot/" + r.id}>{robotLabel(r)}</option>)}
              {context.fleets.map(f => (
                <option key={"fleet/" + f.name} value={"fleet/" + f.name}>Fleet {f.name} · {f.members.length}</option>
              ))}
            </select>
            <select key={target} name="capability" aria-label="Required capability" disabled={!ready}>
              <option value="">Any capability</option>
              {capabilities.map(c => <option key={c}>{c}</option>)}
            </select>
          </div>
          {target && !ready && <p>Choose a connected robot or a fleet with all members online.</p>}
          <div className={styles.row}>
            <input name="task" aria-label="Task" required maxLength={512} placeholder="Describe the task"/>
            <button className={styles.primary} disabled={!ready}>Assign{fleet ? " to fleet" : ""}</button>
          </div>
        </form>
      ) : <p>Connect a robot to assign tasks.</p>)}
      {tasks.map(t => (
        <article className={styles.section} key={t.id}>
          <div className={styles.row}>
            <strong>{t.robotId}{t.fleet && " · " + t.fleet}{t.capability && " · " + t.capability}</strong>
            <small data-state={t.status}>{t.status}</small>
          </div>
          <div>{t.task}</div>
          {t.result && <p>Reported result · {t.result}</p>}
          {active && !confirm && t.status === "assigned" && (
            report === t.id ? (
              <form className={styles.row} onSubmit={e => {
                e.preventDefault();
                const note = String(new FormData(e.currentTarget).get("result")).trim();
                if (run(() => store.completeTask(id, t.id, note || undefined))) setReport("");
              }}>
                <input name="result" maxLength={1024} aria-label="Task result" placeholder="Optional result"/>
                <button className={styles.primary}><Check size={14}/>Complete</button>
              </form>
            ) : <button onClick={() => setReport(t.id)}>Report completion</button>
          )}
        </article>
      ))}
    </>
  );
}
