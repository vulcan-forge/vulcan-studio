"use client";
import {useLanReview} from "../hooks/use-host-status";
import { Pin } from "lucide-react";
import { CameraDiagnostics, monitorPreview } from "./camera-diagnostics";
import styles from "./camera-priority.module.css";
import { stageTimes } from "../lib/preview-metrics";
import { previewRenderer } from "../lib/camera-renderer";
import { currentPreview, previewLoadMs, previewPacer, readPreview, type PreviewCursor } from "../lib/camera-preview";
import {robotAccess} from "../../../packages/sdk/connector";
import {FollowButton,FollowPanel} from "./follow-panel";
import { RobotAudio } from "./robot-audio";
import { ArmPanel } from "./arm-panel";
import { LidarView } from "./manual-instruments";
import { useLinkGrace, DriveToolbar, useDriveKeyboard, useDriveDefault, driveLevels } from "./drive-toolbar";
import { StudioTab, StudioTabButtons } from "./studio-tabs";
import { ActivityList } from "./robot-activity";
import { SshSettings } from "./ssh-settings";
import { StartActions } from "./start-actions";
import { HardwareStatus, Identity, robotIdentity, cameraKeys } from "./station-overview";
import { Diagnostics, SectionTabs } from "./robot-sections";
import { HarnessPanel } from "../harness/panel";
import { Teleoperator } from "./teleoperator";
import { RobotRequired } from "./robot-required";
import { BackButton } from "./back-button";
import { useManualDrive } from "../hooks/use-manual-drive";
import { ControlDiagnostics } from "./control-diagnostics";
import type { ControlReply } from "../lib/control-latency";
import { memo, useCallback, useEffect, useRef, useState } from "react";
import { Activity, ArrowDown, ArrowLeft, ArrowRight, ArrowUp, Bot, Box, Camera, ChevronDown, Eye, Gauge, Pause, Play, Radio, RotateCcw, RotateCw, Settings2, Unplug } from "./icons";
import type { useRobotWorkspace } from "../hooks/use-robot-workspace";
import { robotTool } from "../lib/robot-runtime";

type Workspace = ReturnType<typeof useRobotWorkspace>;
const label = (value: string) => value.replaceAll("_", " ").replace(/^./, c => c.toUpperCase());
const CameraFeed = memo(function CameraFeed({ id, name, active, still=false, priority=false, select }: {
  id: string; name: string; active: boolean; still?:boolean; priority?:boolean; select?:(name:string)=>void;
}) {
  const [pace] = useState(previewPacer);
  useEffect(() => { pace.prioritize(priority); }, [pace, priority]);
  const tile = useRef<HTMLElement>(null);
  const image = useRef<HTMLImageElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const previous = useRef<string | undefined>(undefined);
  const url = useRef<string | undefined>(undefined);
  useEffect(() => () => {
    if (url.current) URL.revokeObjectURL(url.current);
    url.current = undefined;
  }, []);
  const clock = useRef<HTMLTimeElement>(null);
  const [hasFrame, setHasFrame] = useState(false);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    const screen = canvas.current;
    const picture = image.current;
    if (!active || !tile.current || !picture || !screen) return;
    const renderer = previewRenderer(screen);
    const displayed = () => !screen.hidden || (!picture.hidden && picture.complete && picture.naturalWidth > 0);
    const controller = new AbortController();
    const observerSupported = typeof IntersectionObserver !== "undefined";
    let visible = still || !observerSupported;
    let inFlight = false;
    let finished = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let retry = 250;
    let watchdog: ReturnType<typeof setTimeout> | undefined;
    let freshUntil = 0;
    let renderPath = "Image";
    let lastSecond = -1;
    const stats = still ? undefined : monitorPreview(id, name);
    let lastShown = -Infinity;
    let generation = 0;
    let frameId: string | undefined;
    let cursor: PreviewCursor | undefined;
    let paint: number | undefined;
    const ready = () => !controller.signal.aborted && !document.hidden && visible && !finished;
    // At most one timer per visible live tile, even during a blocked IPC read.
    const checkFreshness = () => {
      watchdog = undefined;
      if (!ready()) return;
      const remaining = freshUntil - performance.now();
      if (remaining > 0) watchdog = setTimeout(checkFreshness, Math.ceil(remaining));
      else setFailed(true);
    };
    const cancelPaint = () => {
      if (paint !== undefined) cancelAnimationFrame(paint);
      paint = undefined;
    };
    const markPaint = (capturedAt: number, clockErrorMs: number | undefined,
      native: [number,number,number] | undefined, arrivedWall: number, arrived: number) => {
      // Store only scalar timestamps. A second swap before paint supersedes
      // the previous image. No callback runs while diagnostics are closed.
      cancelPaint();
      if (clockErrorMs === undefined || !stats?.measuring()) return;
      const drawn = performance.now();
      paint = requestAnimationFrame(() => {
        paint = undefined;
        if (ready() && displayed()) stats.presented(capturedAt, clockErrorMs, Date.now(),
          native && stageTimes(native,capturedAt,arrivedWall,arrived,drawn,performance.now()));
      });
    };
    const backoff = () => {
      // Stagger retries after shared link failures.
      const delay = retry + Math.floor(Math.random() * 100);
      retry = Math.min(4000, retry * 2);
      return delay;
    };
    const next = async () => {
      if (!ready() || inFlight) return;
      inFlight = true;
      const start = performance.now();
      const issued = generation;
      let bytes = 0;
      let delay = retry;
      try {
        const signal = AbortSignal.any([controller.signal, AbortSignal.timeout(1800)]);
        const known = displayed() ? frameId : undefined;
        const rate = pace.targetFps();
        const data = await readPreview(id, name, known, still, signal, rate, cursor,
          !still && !!cursor && renderer.requestVideo(rate));
        const arrived = performance.now();
        const arrivedWall = stats?.measuring() ? Date.now() : 0;
        cursor = undefined;
        const binary = data.video?.bytes ?? data.jpeg;
        bytes = binary?.byteLength ?? data.jpegBase64?.length ?? 0;
        // A native scene result avoids synchronous pixel readback in the webview.
        const sample = data.event?.quiet === undefined ? pace.sample : undefined;
        const advance = (loadMs: number, unchanged: boolean) => {
          delay = pace.delay(loadMs, bytes, unchanged, data.event?.quiet, !!data.event?.stagesMs);
          if (data.event) {
            cursor = {afterSample: data.event.sampleId, minIntervalMs: Math.min(delay, 500)};
          }
        };
        const obsolete = () => {
          signal.throwIfAborted();
          const hidden = issued !== generation || !ready();
          // Browser fallback timestamps can be on a different machine.
          if (!hidden && (still || (!data.frameId && performance.now()-start < 500) ||
              (data.frameId && currentPreview(data.observedAt, lastShown, Date.now(), data.event?.clockErrorMs)))) return false;
          const elapsed = previewLoadMs(performance.now()-start, data.event?.waitMs);
          if (!hidden) {
            stats?.record("skipped", elapsed, bytes);
            setFailed(true);
            frameId = undefined;
            pace.resetScene();
            // An expired capture can be superseded immediately. Keep the
            // cursor so Rust waits for a different sample instead of polling.
            if (data.event && retry === 250) {
              cursor = {afterSample:data.event.sampleId, minIntervalMs:0};
              retry = 500;
            } else {
              delay = backoff();
            }
          }
          return true;
        };
        if (obsolete()) return;
        let unchanged = !!data.unchanged;
        if (unchanged) {
          if (!known || data.frameId !== known) throw new Error("Camera preview is out of sync.");
        } else {
          if (!binary && !data.jpegBase64) throw new Error("Missing camera image.");
          unchanged = displayed() && !binary && previous.current === data.jpegBase64;
          if (!unchanged) {
            // A binary preview owns one disposable IPC buffer. Old and new
            // Kiosks can use the same renderer without changing transport.
            const result = binary && !still
              ? await renderer.draw(binary, obsolete, sample, true, data.video) : "fallback";
            if (result === "retry" || (data.video && result === "fallback")) {
              if (data.video) cursor = {afterSample:data.video.sampleId, minIntervalMs:0};
              frameId = undefined;
              delay = 50;
              stats?.record("skipped", performance.now()-start, bytes);
              return;
            }
            if (result === "skipped") return;
            if (result === "shown") {
              renderPath = renderer.path();
              if (!picture.hidden) {
                picture.hidden = true;
                picture.removeAttribute("src");
                if (url.current) URL.revokeObjectURL(url.current);
                url.current = undefined;
              }
              if (screen.hidden) screen.hidden = false;
            } else {
              renderer.pause();
              renderPath = "Image";
              const nextUrl = data.jpeg ? URL.createObjectURL(new Blob([data.jpeg], {type:"image/jpeg"})) : undefined;
              const candidate = new window.Image();
              try {
                candidate.src = nextUrl ?? "data:image/jpeg;base64," + data.jpegBase64;
                await candidate.decode();
                if (obsolete()) return;
                if (!still) sample?.(candidate);
                picture.src = candidate.src;
                if (picture.hidden) picture.hidden = false;
                if (!screen.hidden) {
                  screen.hidden = true;
                  screen.width = 0;
                }
                if (url.current) URL.revokeObjectURL(url.current);
                url.current = nextUrl;
              } finally {
                if (nextUrl && url.current !== nextUrl) URL.revokeObjectURL(nextUrl);
              }
            }
          }
          frameId = data.frameId;
          previous.current = data.frameId ? undefined : data.jpegBase64;
        }
        const elapsed = previewLoadMs(performance.now() - start, data.event?.waitMs);
        if (stats?.measuring()) {
          stats.record(unchanged ? "unchanged" : "shown", elapsed, bytes, data.observedAt,
            renderPath, pace.activity(), pace.targetFps(), data.event?.networkFps, !!data.event?.stagesMs);
        }
        if (!unchanged) markPaint(data.observedAt, data.event?.clockErrorMs, data.event?.stagesMs, arrivedWall, arrived);
        lastShown = data.observedAt;
        advance(elapsed, unchanged);
        const second = Math.floor(data.observedAt);
        if (clock.current && second !== lastSecond) {
          clock.current.textContent = new Date(second * 1000).toLocaleTimeString();
          lastSecond = second;
        }
        setHasFrame(true);
        setFailed(false);
        if (!still) {
          freshUntil = performance.now() + 1200;
          if (watchdog === undefined) checkFreshness();
        }
        retry = 250;
        finished = still;
      } catch {
        cursor = undefined;
        frameId = undefined;
        if (ready() && issued === generation) {
          stats?.record("error", performance.now()-start, bytes);
          pace.resetScene();
          setFailed(true);
          finished = still;
          delay = backoff();
        }
      } finally {
        inFlight = false;
        // A native read waits for a new sample and the remaining frame
        // budget. Rearm once after decode. Timers are for fallback or errors.
        if (ready()) {
          if (cursor || issued !== generation) void next();
          else timer = setTimeout(next, delay);
        }
      }
    };
    const resume = () => {
      clearTimeout(timer);
      clearTimeout(watchdog);
      watchdog = undefined;
      cancelPaint();
      cursor = undefined;
      if (finished || controller.signal.aborted) return;
      generation++;
      pace.visible(!still && ready());
      if (ready()) {
        retry = 250;
        if (!still) {
          freshUntil = performance.now() + 1200;
          checkFreshness();
        }
        void next();
      }
      else {
        stats?.suspend();
        renderer.pause();
        setFailed(true);
      }
    };
    const observer = !still && observerSupported ? new IntersectionObserver(entries => {
      const entry = entries[entries.length - 1];
      if (!entry || visible === entry.isIntersecting) return;
      visible = entry.isIntersecting;
      resume();
    }) : null;
    observer?.observe(tile.current);
    // A restored 2D surface has no pixels. Invalidate the conditional
    // read, including a repeat that was already in flight during loss.
    const invalidate = () => {
      if (screen.hidden) return;
      frameId = undefined;
      resume();
    };
    screen.addEventListener("contextlost", invalidate);
    screen.addEventListener("contextrestored", invalidate);
    document.addEventListener("visibilitychange", resume);
    if (!observer) resume();
    return () => {
      controller.abort();
      clearTimeout(timer);
      clearTimeout(watchdog);
      cancelPaint();
      renderer.pause();
      stats?.close();
      pace.visible(false);
      observer?.disconnect();
      screen.removeEventListener("contextlost", invalidate);
      screen.removeEventListener("contextrestored", invalidate);
      document.removeEventListener("visibilitychange", resume);
    };
  }, [id, name, active, still, pace]);
  const showTime = hasFrame && active && !failed;
  return <article ref={tile} className={priority ? "robot-camera-tile "+styles.selected : "robot-camera-tile"} aria-label={`${label(name)} camera`}>
    {/* Native image updates avoid routing each JPEG through Next's image component. */}
    {/* eslint-disable-next-line @next/next/no-img-element */}
    <img ref={image} hidden decoding="async" alt={label(name)+" robot camera"} />
    <canvas ref={canvas} hidden className={styles.surface} role="img" aria-label={label(name)+" robot camera"} />
    {!hasFrame && <div className="robot-camera-placeholder"><Camera size={26} /><span>{active ? "Waiting for a frame" : "Camera paused"}</span></div>}
    <span className="robot-camera-name"><Camera size={12} />{label(name)}</span>
    {select && (active || priority) && <button type="button" className={styles.toggle}
      aria-pressed={priority} aria-label={"Prioritize "+label(name)+" camera"}
      title={priority ? "Restore equal camera rates" : "Give this camera more frames"}
      onClick={()=>select(priority ? "all" : name)}><Pin size={14} aria-hidden="true"/></button>}
    <span className="robot-camera-freshness">
      <time ref={clock} hidden={!showTime} />
      {!showTime && <span>{hasFrame ? "Last frame · stale" : !active ? "Paused" : failed ? still ? "Feed unavailable" : "Reconnecting" : "Connecting"}</span>}
    </span>
  </article>;
});
export function RobotDetails({w,onLLMs,onMCP}:{w:Workspace;onLLMs:()=>void;onMCP:()=>void}) {
  if (!w.selected || !w.connected.includes(w.selected)) return w.rightOpen ? <RobotRequired onClose={()=>w.setRightOpen(false)} onDiscover={()=>{w.setFromRobots(true);w.setRightOpen(false);w.setDiscover(true);}} onLLMs={()=>{w.setRightOpen(false);onLLMs();}} onMCP={()=>{w.setRightOpen(false);onMCP();}}/> : null;
  return <ConnectedRobotDetails w={w}/>;
}
function usePanelKeyboard(panel: React.RefObject<HTMLElement | null>, manual: boolean,
  hold: ReturnType<typeof useManualDrive>["hold"], releaseManual: ReturnType<typeof useManualDrive>["releaseManual"],
  liftReady: boolean, baseReady: boolean) {
  const keyboardDrive = useCallback((key: string, pressed: boolean, event?: Event) => {
    if (!pressed) { releaseManual(event); return; }
    const directions: Record<string,string> = {
      w:"forward", s:"backward", a:"left", d:"right", z:"turn_left", x:"turn_right", q:"up", e:"down"
    };
    const direction = directions[key];
    if (direction && (key==="q" || key==="e" ? liftReady : baseReady)) hold(direction, event);
  }, [hold, releaseManual, liftReady, baseReady]);
  useDriveKeyboard(panel, manual, keyboardDrive);
}
function ConnectedRobotDetails({ w }: { w: Workspace }) {
  const panel = useRef<HTMLElement>(null);
  const {robotView:section,setRobotView:setSection,camera:feed,setCamera:setFeed}=w; const [photo,setPhoto]=useState(0);

  const [preview, setPreview] = useState(true);
  const { runtime, rightOpen, setRightOpen } = w;

  useEffect(()=>{
    if(!rightOpen)return;
    const previous=document.activeElement as HTMLElement | null; panel.current?.querySelector<HTMLButtonElement>("[data-robot-close]")?.focus();
    const keyboard=(e:KeyboardEvent)=>{
      if(e.key==="Escape" && !e.defaultPrevented && !document.querySelector("dialog[open],.tools-menu")) setRightOpen(false);
    };
    document.addEventListener("keydown",keyboard);
    return()=>{document.removeEventListener("keydown",keyboard);previous?.focus();};
  },[rightOpen,setRightOpen]);
  const info = robotIdentity(w.active);
  const connection=runtime.connection;
  const cameras=connection?.observation?.cameras||[];
  const lidar=connection?.observation?.telemetry.lidar;
  const capabilities=connection?.observation?.telemetry.capabilities as {base_ready?:boolean;lift_ready?:boolean;joint_units?:string;calibration_pose?:Record<string,number>|null;arms?:Record<string,{ready?:boolean}>} | undefined;
  const drivers=connection?.hostControl?.drivers;
  const busy=(part:string)=>!!drivers?.[part] && drivers[part]!=="lan";
  const access=robotAccess(capabilities,connection?.hostControl,runtime.fresh);
  // The native SDK omits unhealthy cameras. Keep each physical slot mounted
  // across missing frames, reordered reports and transport resets.
  const slots = [
    ...cameraKeys.map(name => cameras.find(c=>c.name===name) ?? {name,imageAvailable:false}),
    ...cameras.filter(c=>!cameraKeys.includes(c.name)).sort((a,b)=>a.name.localeCompare(b.name)),
  ];
  const baseReady=access.available("base") && !busy("base");
  const liftReady=access.available("lift") && !busy("lift");
  const [armed, setArmed] = useState(false);
  const [gesturesMode, chooseGestures] = useState(false);
  const localOperator = section==="teleoperator" && !gesturesMode;
  const showPad = section==="drive" || localOperator;
  if (gesturesMode && (section !== "teleoperator" || !rightOpen)) chooseGestures(false);
  const [level, setLevel] = useState(1);
  const speed = driveLevels[level] ?? driveLevels[0];
  const fresh = runtime.fresh && runtime.snapshot?.robotId === w.selected;
  const refresh=runtime.refresh;
  const readFeedback=useCallback((signal:AbortSignal)=>refresh(w.selected,signal,true),[refresh,w.selected]);
  const linkReady = fresh && connection?.commandsEnabled === true;
  const ready = linkReady && !runtime.snapshot?.activeOperation;
  const cameraReady = linkReady && !runtime.pending &&
    (!runtime.snapshot?.activeOperation || runtime.snapshot.activeOperation === "camera_teleop");
  const available = ready && !runtime.pending;
  const profiled=!!access.profile;
  // Fresh session grants unlock only the controls advertised by the SDK.
  // A lost link still drops input. Never replay a held key or a motion command.
  const armSession = profiled ? JSON.stringify([w.selected, connection?.linkEpoch]) : null;
  const [previousSession, setPreviousSession] = useState(armSession);
  if (previousSession !== armSession) setPreviousSession(armSession);
  if (armed && profiled && (!ready || previousSession !== armSession)) setArmed(false);
  const granted=profiled && Array.isArray(connection?.hostControl?.studio_parts) && connection.hostControl.studio_enabled!==false &&
    access.parts.some(part=>connection?.hostControl?.studio_parts?.includes(part) && access.available(part));
  useDriveDefault(armSession??w.selected, rightOpen && showPad && (!profiled || granted),
    fresh ? connection?.hostControl?.actions_enabled : undefined, ready, setArmed);
  const manual = available && !access.invalid && armed && rightOpen && showPad;
  const drive = useManualDrive(w.selected, manual, speed, error => {
    // The failed hold is already released. A rejected packet must not
    // toggle the local lock. Link loss and Stop still disarm independently.
    runtime.setError(error);
  }, connection?.linkEpoch);

  const control = connection?.hostControl;
  const reviewNeeded=!!access.profile?.parts.length && control?.actions_enabled===false &&
    control.studio_enabled!==false && Array.isArray(control.studio_parts) && control.studio_parts.length===0;
  const review=useLanReview(reviewNeeded && fresh && rightOpen && section!=="ssh" ? w.selected : null,connection);
  const restriction = access.invalid ? "Invalid connector profile. Reconnect the robot."
    : control?.studio_enabled === false ? "LAN control is disabled on the kiosk."
    : reviewNeeded ? review?.review ? "" : review?.error || (section==="ssh" ? "Return to Controls to start." : "Checking LAN access…")
    : control?.studio_parts !== undefined && (!Array.isArray(control.studio_parts) ||
        !access.parts.some(part=>control.studio_parts?.includes(part)))
      ? "Observation only. Grant parts under Studio access on the kiosk, then start there."
      : "";
  const quietGap=useLinkGrace(w.selected && JSON.stringify([w.selected,connection?.connectedAt]),
    fresh && connection?.commandReady!==false);
  const interruption=connection?.lastInterruption;
  const reason=interruption && ({
    sample_gap:"Observation delay",
    disconnected:interruption.channel==="command"?"Command socket closed":"Observation socket closed",
    silent_reset:"Observation socket restarted",
    detached:"Workspace detached",
  } as Record<string,string>)[interruption.reason];
  const shortcuts="WASD / arrows drive · Z/X rotate · Q/E lift · Release to stop";
  const hint = quietGap ? shortcuts : !fresh ? "Motion paused · Waiting for live observations"
    : connection?.commandReady === false ? "Control link offline"
    : restriction ? "Check robot access below."
    : control?.actions_enabled === false ? "Start the robot to drive"
    : control?.owner && control.owner !== "lan" ? "Another controller is driving"
    : runtime.snapshot?.activeOperation ? "Another operation is running"
    : access.profile && !access.parts.some(p=>access.available(p)) ? "Observation only · Check part access and readiness on the robot"
    : !ready ? "Waiting for the command link"
    : !armed ? access.profile ? "Select Enable to control this robot" : "Select Enable to drive"
    : busy("base") ? "Wheels in use by web"
    : busy("lift") ? "Lift in use by web"
    : !access.parts.includes("base") ? "Use the available controls below"
    : !baseReady ? "Wheel controls unavailable"
    : shortcuts;
  const {hold, release, releaseManual} = drive;
  usePanelKeyboard(panel, manual, hold, releaseManual, liftReady, baseReady);
  const press = (direction: string) => ({
    onPointerDown: (e: React.PointerEvent<HTMLButtonElement>) => { e.preventDefault(); e.currentTarget.focus({preventScroll:true}); e.currentTarget.setPointerCapture(e.pointerId); drive.hold(direction, e); },
    onPointerUp: drive.release, onPointerCancel: drive.release, onLostPointerCapture: drive.release, onBlur: drive.releaseManual,
    onKeyDown: (e: React.KeyboardEvent<HTMLButtonElement>) => { if (!e.repeat && [" ", "Enter"].includes(e.key)) { e.preventDefault(); drive.hold(direction, e); } },
    onKeyUp: (e: React.KeyboardEvent<HTMLButtonElement>) => { if ([" ", "Enter"].includes(e.key)) { e.preventDefault(); drive.release(e); } },
  });
  if(!w.rightOpen)return null;

  return <>
    <aside ref={panel} tabIndex={-1} id="robot-panel" data-link-gap={quietGap} className="robot-panel station-panel" data-connected={!!w.selected}
      role="dialog" aria-label={info.name} onBlur={event=>{
        if (!event.currentTarget.contains(event.relatedTarget as Node | null) && manual) {
          releaseManual();
        }
      }}>
      <header className="robot-panel-header panel-heading"><BackButton data-robot-close label="Close robotics" onClick={()=>w.setRightOpen(false)}/><Identity info={info}/></header>
      <div className="robot-panel-body">
        <div className="robot-link-status"><span><i className={runtime.fresh?"is-live":""}/>{!w.selected?"No robot connected":quietGap || (fresh && connection?.commandReady!==false)?"Connected":"Offline"}</span>{w.selected?<button onClick={w.disconnect}><Unplug size={14}/>Disconnect</button>:<button onClick={()=>{w.setDiscover(true);w.setRightOpen(false);}}>Discover robots<ArrowRight size={14}/></button>}</div>
        {runtime.error&&<p className="robot-error" role="alert">{runtime.error}</p>}

        <SectionTabs desktop value={section} onChange={next=>{if(showPad)release();setSection(next);setFeed("all");if(next!=="drive" && next!=="teleoperator")setArmed(false);if(next==="drive")setPreview(true)}}><StudioTabButtons tabs={w.studio}/></SectionTabs>
        {w.studio.active && <StudioTab key={w.studio.active.key} tabs={w.studio} telemetry={connection?.observation?.telemetry}
          fresh={fresh} lidar={<LidarView leftPan={connection?.observation?.state?.["left_shoulder_pan.pos"]} rightPan={connection?.observation?.state?.["right_shoulder_pan.pos"]} zoom={w.studio.zoom} value={lidar} fresh={fresh}/>} activity={<ActivityList activity={w.activity}/>}
          camera={name=><CameraFeed key={JSON.stringify([w.selected,name])} id={w.selected!} name={name} active={fresh && !!cameras.find(c=>c.name===name)?.imageAvailable}/>}/>}
        {section==="ssh" && <SshSettings open key={String(w.selected)+info.ip} robot={w.selected||""} ip={info.ip}/>}
        {(section==="cameras"||section==="images")&&<section>
          <div className="robot-driving-heading">
            <select value={feed} aria-label="Camera feed" onChange={e=>setFeed(e.target.value)}><option value="all">All cameras</option>
              {slots.map(item=><option key={item.name} value={item.name}>{label(item.name)}</option>)}
            </select>
            {section==="images"&&<button className="robot-subtle" disabled={!runtime.fresh} onClick={()=>setPhoto(v=>v+1)}>Refresh snapshots</button>}
          </div>
          {!slots.some(c=>feed==="all"||feed===c.name)&&<p className="robot-note">No matching camera reported.</p>}
          {section==="cameras" && <CameraDiagnostics robotId={w.selected!}/>}
          <div className="robot-camera-grid">{slots.filter(c=>feed==="all"||feed===c.name).map(c=>
            <CameraFeed key={JSON.stringify([w.selected,section,c.name,photo])} id={w.selected!} name={c.name} active={runtime.fresh&&c.imageAvailable} still={section==="images"}/>
          )}
            {section==="cameras" && feed==="all" && <LidarView leftPan={connection?.observation?.state?.["left_shoulder_pan.pos"]} rightPan={connection?.observation?.state?.["right_shoulder_pan.pos"]} zoom={w.studio.zoom} value={lidar} fresh={runtime.fresh}/>}
          </div>
        </section>}
        {section==="lidar"&&(lidar?<LidarView leftPan={connection?.observation?.state?.["left_shoulder_pan.pos"]} rightPan={connection?.observation?.state?.["right_shoulder_pan.pos"]} zoom={w.studio.zoom} value={lidar} fresh={runtime.fresh}/>:<p className="robot-note">Waiting for a LiDAR scan.</p>)}
        {(section==="qa"||section==="calibration")&&<Diagnostics key={section} calibration={section==="calibration"} fresh={runtime.fresh} caps={capabilities} cameras={cameras.map(c=>({name:c.name,ok:c.imageAvailable}))} lidar={(lidar as {healthy?:boolean}|undefined)?.healthy}/>}
        {(section==="drive" || section==="teleoperator")&&<section id="robot-drive-panel" aria-label="Full controls">
          <div className="drive-console">
          {section==="teleoperator" ? <Teleoperator key={w.selected} id={w.selected!} available={cameraReady}
            connection={connection}
            gesturesMode={gesturesMode} chooseGestures={mode=>{release();chooseGestures(mode)}}/> : <>
          <div className="drive-head">
          <div className="robot-driving-heading"><strong>Live view</strong>
            <button className="robot-subtle" onClick={()=>{release();setArmed(false);setFeed("all");setSection("images")}}>Images</button>
            <FollowButton w={w}/>
            {!w.studio.follow && <button className="robot-subtle" aria-pressed={preview} onClick={()=>setPreview(v=>!v)}>{preview?<Pause size={14}/>:<Play size={14}/>} {preview?"Pause":"Start view"}</button>}
          </div>
          </div>
          {w.studio.follow && rightOpen && <FollowPanel key={w.studio.follow.id+connection?.linkEpoch} w={w}/>}
          {preview && !w.studio.follow && <CameraDiagnostics robotId={w.selected!}/>}
          {preview && !w.studio.follow && <div className="robot-camera-grid">
            {slots.map(c=>
              <CameraFeed key={JSON.stringify([w.selected,c.name])} id={w.selected!} name={c.name} priority={feed===c.name} select={setFeed} active={runtime.fresh&&c.imageAvailable}/>)}
            <LidarView leftPan={connection?.observation?.state?.["left_shoulder_pan.pos"]} rightPan={connection?.observation?.state?.["right_shoulder_pan.pos"]} zoom={w.studio.zoom} value={lidar} fresh={runtime.fresh}/>
          </div>}
          </>}
          {showPad && <section className="robot-manual-controls" data-armed={armed}>
            <DriveToolbar startMove={(direction,speed,deadline,background)=>
              manual && (["up","down"].includes(direction)?liftReady:baseReady)
                ? drive.startMove(direction,speed,deadline,background):undefined} agent={w.studio.speedControl} level={level} select={setLevel} ready={available}
              locked={!armed || (!ready && !quietGap)} toggle={()=>{release();setArmed(v=>!v)}}/>
            {(access.parts.includes("base") || access.parts.includes("lift")) && <div className="robot-drive-layout">{access.parts.includes("base") && <div className="robot-direction-pad">{[["turn_left","Rotate left",RotateCcw],["forward","Forward",ArrowUp],["turn_right","Rotate right",RotateCw],["left","Left",ArrowLeft],["backward","Backward",ArrowDown],["right","Right",ArrowRight]].map(([direction,name,Icon])=>{const DirectionIcon=Icon as typeof ArrowUp;return <button key={direction as string} aria-label={`Move ${String(name).toLowerCase()}`} disabled={!manual || !baseReady} {...press(direction as string)}><DirectionIcon size={20}/><span>{name as string}</span></button>;})}</div>}{access.parts.includes("lift") && <div className="robot-lift-pad"><button disabled={!manual || !liftReady} aria-label="Lift up" {...press("up")}><ArrowUp size={18}/>Lift</button><button disabled={!manual || !liftReady} aria-label="Lift down" {...press("down")}><ArrowDown size={18}/>Lower</button></div>}</div>}
            <div className="drive-hint" role="status">{hint}
            </div>
            <ControlDiagnostics metrics={drive.metrics}/>
            {(access.parts.includes("left") || access.parts.includes("right")) && <ArmPanel installed={access.parts} key={w.selected} streaming={connection?.jointStreaming===true} absolute={connection?.jointTargets===true} readFeedback={readFeedback} fault={connection?.linkEpoch} desktop hostFault={connection?.hostControl?.actions_enabled===false?connection.hostControl.error||"Start accepting actions":undefined} voiceArm={w.studio.voiceArm} driveBusy={drive.active} agent={w.studio.armAgent} expand={w.studio.expand} control={w.studio.armControl} plan={w.studio.armPlan}
              pose={capabilities?.calibration_pose} sequence={connection?.observationsReceived}
              enabled={manual} positions={connection?.observation?.state} busy={busy}
              available={side=>!busy(side) && capabilities?.arms?.[side]?.ready===true && capabilities.joint_units==="normalized"}
              send={async(side,joint,target,direction,signal)=>{
                if (!w.selected) return false;
                const sent = performance.now();
                try {
                  const reply = await robotTool<ControlReply>(w.selected,"step_robot_joint",{side,joint,target,jog_direction:direction,link_epoch:connection?.linkEpoch},signal);
                  drive.metrics.record("Joint", sent, sent, reply);
                  return true;
                } catch(error) {
                  if(signal?.aborted) return false;
                  drive.metrics.failed();
                  runtime.setError(error instanceof Error ? error.message : String(error));
                  throw error;
                }
              }}/>}
          </section>}
          </div>
          {section==="drive" && rightOpen && w.selected && <RobotAudio
            key={JSON.stringify([w.selected,connection?.linkEpoch])} robot={w.selected}
            epoch={connection?.linkEpoch} ready={fresh && !!connection?.linkEpoch}/>}
        </section>}
        {section==="status"&&<section id="robot-status-panel" aria-label="Robot status">
          <HardwareStatus audioHint={runtime.audioHint} telemetry={connection?.observation?.telemetry} fresh={fresh || quietGap}/>
          {quietGap && !fresh && <small>Last hardware reading</small>}
          <details className="robot-connection-details"><summary>Connection details</summary><dl><div><dt>Protocol</dt><dd>{connection?.protocolVersion??"—"}</dd></div><div><dt>Address</dt><dd>{w.active?.ipAddress||"—"}</dd></div><div><dt>Commands / observations</dt><dd>{connection?.commandPort??w.active?.commandPort??"—"} / {connection?.observationPort??w.active?.observationPort??"—"}</dd></div><div><dt>Latest observation</dt><dd>{connection?.lastObservationAt?new Date(connection.lastObservationAt*1000).toLocaleTimeString():"—"}</dd></div>
            <div><dt>Last interruption</dt><dd>{runtime.unavailable?"Desktop read delayed":reason && interruption?
              reason+(interruption.gapMs?" ("+interruption.gapMs+" ms)":"")+" · "+new Date(interruption.at*1000).toLocaleTimeString():"None reported"}</dd></div>
            <div><dt>Active operation</dt><dd>{runtime.snapshot?.activeOperation||"None"}</dd></div></dl></details>
        </section>}
        {section==="images" && w.selected && <HarnessPanel key={`harness-${w.selected}`} robotId={w.selected} cameras={cameras} />}

        {section==="logs" && <ActivityList panel="robot-settings-logs" activity={w.activity}
          fault={fresh&&w.selected&&info.ip&&control?.actions_enabled===false&&control.error?.startsWith("Robot rejected command")?
          {robot:w.selected,ip:info.ip}:undefined}/>}
      </div>
      <StartActions epoch={connection?.linkEpoch} review={reviewNeeded?review?.review:undefined} restriction={restriction} quietGap={quietGap} stopStatus={w.activity.stopStatus} key={String(w.selected)+info.ip} robot={w.selected || ""} ip={info.ip}
        fresh={runtime.fresh && runtime.snapshot?.robotId===w.selected} commandsReady={connection?.commandReady!==false} enabled={connection?.hostControl?.actions_enabled}
        owner={connection?.hostControl?.owner} busy={!!runtime.snapshot?.activeOperation || !!runtime.pending}
        refresh={runtime.refresh}
        stop={()=>{void runtime.run("stop_robot");setArmed(false);drive.release();w.activity.requestStop()}}/>
    </aside>
  </>;
}
