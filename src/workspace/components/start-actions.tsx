import { useEffect, useRef, useState } from "react";
import { LoaderCircle, Power, Square } from "lucide-react";
import { workspaceFetch } from "../lib/transport";

type Props = {
  stopStatus: string;
  robot: string;
  ip?: string;
  fresh: boolean;
  quietGap?: boolean;
  restriction?: string;
  review?: string;
  epoch?: string;
  commandsReady?: boolean;
  enabled?: boolean;
  owner?: string | null;
  busy: boolean;
  refresh: (id:string, signal:AbortSignal, compact:boolean) => Promise<void>;
  stop: () => void;
};

export function StartActions({review, epoch, restriction, quietGap, stopStatus, robot, ip, fresh, commandsReady=true, enabled, owner, busy, refresh, stop}: Props) {
  const [pending, setPending] = useState(false);
  const [uncertain, setUncertain] = useState(false);
  const [message, setMessage] = useState("");
  const [seconds,setSeconds] = useState(0);
  const [checking,setChecking] = useState(false);
  useEffect(() => {
    if (!pending) return;
    const since = Date.now();
    const timer = window.setInterval(() => setSeconds(Math.floor((Date.now()-since)/1000)), 1000);
    return () => window.clearInterval(timer);
  }, [pending]);
  const request = useRef({ generation: 0 });
  const startButton = useRef<HTMLButtonElement>(null);
  const running = fresh && enabled === true;
  const idle = fresh && enabled === false && !owner && !busy;
  const available = !restriction && !uncertain && idle && commandsReady && !!robot && !!ip && !stopStatus;
  // Keep Stop within reach during startup and whenever the robot state is uncertain.
  const showStop = !!robot && (!idle || pending || uncertain || !!stopStatus);

  if (running && (pending || message || uncertain)) {
    setUncertain(false);
    setPending(false);
    setMessage("");
  }

  // Watch cached SDK telemetry during transitions, including while SSH is
  // still pending. Only reads are repeated. Never infer state from an ACK.
  const transitioning=pending || !!stopStatus;
  useEffect(()=>{
    if(!transitioning || !robot)return;
    const controller=new AbortController();
    const since=performance.now();
    let timer:ReturnType<typeof setTimeout>;
    const poll=async()=>{
      if(controller.signal.aborted)return;
      await refresh(robot,controller.signal,true).catch(()=>{});
      const elapsed=performance.now()-since;
      if(!controller.signal.aborted && elapsed<10000){
        timer=setTimeout(poll,elapsed<800?35:elapsed<2500?100:350);
      }
    };
    timer=setTimeout(poll,25);
    return ()=>{controller.abort();clearTimeout(timer)};
  },[transitioning,robot,refresh]);

  // Navigation from chat and browser can reveal the control, never activate it.
  useEffect(() => {
    const session = request.current;
    const reveal = (event: Event) => {
      const detail = (event as CustomEvent).detail;
      if (detail?.robot === robot && detail.panel === "start") startButton.current?.scrollIntoView({block:"nearest"});
    };
    window.addEventListener("studio-setup", reveal);
    return () => {
      session.generation++;
      window.removeEventListener("studio-setup", reveal);
    };
  }, [robot, request]);

  useEffect(() => {
    if (running) request.current.generation++;
  }, [running, request]);

  const submit = async () => {
    if (!available || pending) return;
    // Start disables itself immediately. Keep the keyboard target in Controls.
    startButton.current?.closest<HTMLElement>("#robot-panel")?.focus({preventScroll:true});
    const id = ++request.current.generation;
    setSeconds(0);
    setChecking(false);
    setPending(true);
    setMessage("");
    let failure = "";
    try {
      const response = await workspaceFetch("/api/robots/start", {
        method:"POST", body: JSON.stringify({robot, ip, confirmed:true, review, epoch})
      });
      const result = await response.json();
      if (!response.ok || !result.accepted) failure = result.error || "Start unconfirmed";
    } catch {
      failure = "Start unconfirmed";
    }
    if (id !== request.current.generation) return;
    setChecking(true);
    // Bound the diagnostic wait independently from the fast telemetry path.
    // A fresh running sample or a Stop invalidates this request immediately.
    const deadline = performance.now() + (failure ? 1_500 : 10_000);
    while (id === request.current.generation && performance.now() < deadline) {
      await new Promise(resolve => setTimeout(resolve, 250));
    }
    if (id !== request.current.generation) return;
    if (failure) {
      setPending(false);
      setMessage(failure);
      return;
    }
    // Only a fresh LAN observation can unlock controls. A read-only SSH
    // check distinguishes a host that stopped from a restricted LAN channel.
    let hostEnabled: boolean | undefined;
    try {
      const response = await workspaceFetch("/api/robots/ssh", {
        method: "POST", body: JSON.stringify({robot, ip, op: "start_status"}),
      });
      if (response.ok) hostEnabled = (await response.json()).actionsEnabled;
    } catch { /* The acknowledged start is still unresolved. */ }
    if (id !== request.current.generation) return;
    setPending(false);
    setUncertain(hostEnabled !== false);
    setMessage(hostEnabled === true
      ? "Robot started, but Studio has no control. Check LAN and part access on the kiosk."
      : hostEnabled === false
        ? "Robot stopped after Start. Check the kiosk for a fault."
        : "Start accepted but unconfirmed. Check the kiosk before retrying.");
  };

  const progress = checking ? "Checking robot status" : seconds >= 5 ? "Waiting for robot" : "Sending start request";
  const status = stopStatus || (pending && !running ? progress + (seconds ? " · " + seconds + "s" : "")
    : quietGap ? "Robot observations"
    : !fresh || !commandsReady ? "Link offline"
    : restriction ? restriction
    : running ? "Actions on"
    : message || (owner ? "Another controller is active" : busy ? "Robot busy" : idle ? review ? "Start grants LAN control of all parts" : "Actions off" : "Waiting for robot status"));
  return <footer className="robot-panel-footer studio-power">
    <span id="studio-start-status" role="status" aria-live="polite">
      <i className={pending || message || !fresh || !commandsReady ? "is-starting" : "is-live"}/>
      {pending ? <span aria-label={progress}>{status}</span> : status}
    </span>
    <button type="button" ref={startButton} data-waiting={!restriction && quietGap && enabled===false && !owner && !busy && !pending && !!ip} className="studio-start" aria-label="Start robot"
      aria-describedby="studio-start-status" data-restricted={!!restriction} title={restriction || undefined}
      aria-busy={pending} disabled={!available || pending} onClick={submit}>
      {pending ? <LoaderCircle className="studio-spin" size={15}/> : <Power size={15}/>}{!fresh && !quietGap && !pending ? "Paused" : running || (quietGap && enabled) ? "Started" : pending ? "Starting…" : "Start"}
    </button>
    {showStop && <button type="button" className="robot-stop" aria-label="Stop robot"
      onClick={() => {request.current.generation++; setPending(false); setUncertain(false); setMessage(""); stop();}}>
      <Square size={12} fill="currentColor"/>Stop
    </button>}
  </footer>;
}
