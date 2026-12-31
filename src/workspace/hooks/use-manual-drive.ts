"use client";
import { useCallback, useEffect, useMemo, useRef } from "react";
import { controlLatency, HOLD_EXPIRY_MS, inputStart, renewalDelay, type ControlReply } from "../lib/control-latency";
import { robotTool } from "../lib/robot-runtime";

type Input = Pick<Event,"timeStamp">;

/** Pointer/keyboard renewals share one fenced controller; release never disarms the host. */
export function useManualDrive(robotId: string | null, enabled: boolean, speed: number, onError: (error: string) => void, epoch?: string) {
  const current = useRef({ robotId, epoch, enabled, speed, onError }); current.current = { robotId, epoch, enabled, speed, onError };
  const metrics = useMemo(() => controlLatency(robotId, epoch), [robotId, epoch]);
  const control = useRef({ id: "", sequence: 0, direction: "", epoch: undefined as string | undefined, robotId: "", inFlight: false, lastSend: 0, trip: null as {speed:number;deadline:number;background:boolean}|null });
  const renewal = useRef<ReturnType<typeof setTimeout> | null>(null);
  const release = useCallback((event?: Input) => {
    const c = control.current;
    if (!c.direction) return;
    const sent = performance.now();
    const input = inputStart(event?.timeStamp, sent);
    const manual = !c.trip;
    if (renewal.current !== null) clearTimeout(renewal.current);
    renewal.current = null;
    c.direction = "";
    c.trip = null;
    c.lastSend = 0;
    // The next press starts its own request even if the previous reply is pending.
    c.inFlight = false;
    void robotTool<ControlReply>(c.robotId, "release_robot", { controller_id: c.id, sequence: ++c.sequence })
      .then(reply => { if (manual) metrics.record("Release", input, sent, reply); },
        () => { if (manual) metrics.failed(); });
  }, [metrics]);
  const releaseManual=useCallback((event?: Input)=>{
    if(!control.current.trip?.background)release(event);
  },[release]);
  const renew = useCallback(function send(pressedAt?: number) {
    const c = control.current, state = current.current;
    if (!c.direction) return;
    if (!state.enabled || state.robotId !== c.robotId || state.epoch !== c.epoch ||
        (document.hidden && !c.trip?.background)) {
      release();
      return;
    }
    // An IPC stall or suspended window must not renew an expired hold.
    const now = performance.now();
    if ((c.lastSend && now - c.lastSend >= HOLD_EXPIRY_MS) || (c.trip && now >= c.trip.deadline)) {
      release();
      return;
    }
    if (c.inFlight) return;
    c.lastSend = now;
    c.inFlight = true;
    const sequence = ++c.sequence;
    const manual = !c.trip;
    const remaining = c.trip ? c.trip.deadline - now : Infinity;
    // A stalled response cannot revive an expired press. Background trips
    // keep their native Windows lock checks and explicit pulse mechanism.
    if (renewal.current !== null) clearTimeout(renewal.current);
    if (!c.trip?.background) {
      renewal.current = setTimeout(() => {
        if (sequence === c.sequence) release();
      }, Math.min(remaining, HOLD_EXPIRY_MS));
    }
    void robotTool<ControlReply>(c.robotId, "drive_robot", { direction: c.direction, speed: c.direction === "up" || c.direction === "down" ? 1 : c.trip?.speed ?? state.speed,
      duration_ms: c.trip ? Math.min(350,Math.max(100,Math.ceil(c.trip.deadline-now))) : 350, link_epoch: c.epoch, controller_id: c.id, sequence })
      .then(reply => {
        if (manual) metrics.record(pressedAt === undefined ? "Renew" : "Press", pressedAt ?? now, now, reply);
        if (sequence !== c.sequence) return;
        c.inFlight = false;
        if (c.trip?.background) return;
        if (renewal.current !== null) clearTimeout(renewal.current);
        const elapsed = performance.now() - now;
        const delay = renewalDelay(elapsed, remaining - elapsed);
        if (delay === null) release();
        else renewal.current = setTimeout(() => {
          if (sequence === c.sequence) send();
        }, delay);
      }, error => {
        if (manual) metrics.failed();
        // Release advances the sequence. An older reply cannot cancel a new hold.
        if (sequence !== c.sequence || !c.direction || current.current.robotId !== c.robotId) return;
        release();
        current.current.onError(String(error));
      });
  }, [release, metrics]);
  const hold = useCallback((direction: string, event?: Input) => {
    const state = current.current, c = control.current;
    if (!state.enabled || !state.robotId) return;
    const now = performance.now();
    const input = inputStart(event?.timeStamp, now);
    if (now - input >= HOLD_EXPIRY_MS) {
      releaseManual();
      state.onError("Drive input expired. Press again to move.");
      return;
    }
    if (c.direction && (c.trip || c.direction !== direction)) release();
    if (!c.id) c.id = crypto.randomUUID();
    if (!c.direction) c.epoch = epoch;
    c.robotId = state.robotId; c.direction = direction;
    renew(input);
  }, [release, releaseManual, renew, epoch]);
  useEffect(() => {
    const hidden = () => { if (document.hidden) releaseManual(); };
    window.addEventListener("blur", releaseManual); document.addEventListener("visibilitychange", hidden);
    return () => { release(); window.removeEventListener("blur", releaseManual); document.removeEventListener("visibilitychange", hidden); };
  }, [release, releaseManual]);
  useEffect(() => { if (!enabled) release(); }, [enabled, release]);
  useEffect(() => () => release(), [robotId, epoch, release]);
  function startMove(direction:string,speed:number,deadline:number,background=false){
    const c=control.current;
    if(c.direction || !current.current.enabled || !current.current.robotId)return;
    const trip={speed,deadline,background};
    c.trip=trip;
    hold(direction);
    return {active:()=>c.trip===trip,release:()=>{if(c.trip===trip)release();},
      pulse:()=>{if(c.trip===trip && background && performance.now()-c.lastSend>=120)renew();}};
  }
  return { hold, release, releaseManual, startMove, metrics, active:()=>!!control.current.direction };
}
