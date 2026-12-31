"use client";
import { useEffect, useMemo, useRef, useState } from "react";
import { Maximize2, X } from "lucide-react";

// Compare the requested direction with later sensor feedback. Never
// resend a joint command when telemetry is missing or unchanged.
export function useJointFeedback(positions: Record<string,number> | undefined, fresh: boolean) {
  const [request,setRequest]=useState<{key:string;start:number;delta:number}>();
  const [expired,setExpired]=useState(false);
  const value = request && fresh ? positions?.[request.key] : undefined;
  const moved = request && value != null &&
    (value-request.start)*Math.sign(request.delta) >= Math.min(0.2,Math.abs(request.delta)/2);
  // Discard completed and disconnected requests before rendering the note.
  if (request && (moved || !fresh)) setRequest(undefined);
  useEffect(()=>{
    if (!request) return;
    const timer=setTimeout(()=>setExpired(true),1600);
    const clear=setTimeout(()=>setRequest(undefined),6500);
    return ()=>{clearTimeout(timer);clearTimeout(clear);};
  },[request]);
  function watch(side:string,joint:string,delta:number) {
    const key=side+"_"+joint+".pos";
    const start=positions?.[key];
    if (!fresh || start==null) return;
    setExpired(false);
    setRequest({key,start,delta});
  }
  const note = <small role="status" className="joint-feedback">
    {request && <>{request.key.replace(".pos","").replaceAll("_"," ")} · {expired ? "No movement confirmed" : "Checking position…"}</>}
  </small>;
  return {watch,note};
}

export function JointStep({value, change}:{value:string;change:(step:string)=>void}) {
  return <div className="joint-step" role="group" aria-label="Arm joint step">
    <label>Step <input type="number" inputMode="decimal" aria-label="Joint step" min={0.1} max={100} step="any"
      value={value} onChange={e=>change(e.currentTarget.value)} /></label>
    {[1,10,50,100].map(step=><button key={step} type="button" aria-pressed={Number(value)===step}
      onClick={()=>change(String(step))}>{step}</button>)}
    {!(Number(value)>=0.1 && Number(value)<=100) && <small role="alert">Choose 0.1–100</small>}
  </div>;
}

// Display only, in raw LD19 bearings before mount correction. The short
// rear reflection identifies this alcove. Fit each side separately so a
// missing edge ray or moving shoulder cannot unmask the opposite side.
type Ray = {angle:number; d:number; intensity?:number};
export function alcoveReturns(rays:Ray[], leftPan?:number, rightPan?:number) {
  const matches = new Set<Ray>();
  function cluster(from:number,to:number,min:number,max:number,count:number,span:number,rear=false) {
    const near=rays.filter(p=>p.angle>=from && p.angle<=to && p.d>=min && p.d<=max);
    if (near.length<count) return false;
    const angles=near.map(p=>p.angle).sort((a,b)=>a-b);
    if (angles[angles.length-1]!-angles[0]!<span) return false;
    // A dense rear reference can lose three consecutive beams. Keep the
    // tighter continuity check for all arm surfaces and incomplete scans.
    const gaps=angles.slice(1).map((a,i)=>a-angles[i]!).filter(gap=>gap>2.3);
    if(gaps.length && !(rear && near.length>=26 && gaps.length===1 && gaps[0]!<=2.95))return false;
    // A surface continuing beyond the expected edge is not a body match.
    if (rays.some(p=>p.d>=min && p.d<=max &&
        ((p.angle>=from-2 && p.angle<from) || (p.angle>to && p.angle<=to+2)))) return false;
    for (const ray of near) matches.add(ray);
    return true;
  }
  if (!cluster(94,120,.022,.039,19,15,true)) return matches;
  // Only suppress a weak edge ray alongside a matched cluster. Test the
  // original surface, never extend a match by walking along noisy points.
  function weakEdge(from:number,to:number,min:number,max:number) {
    const surface=Array.from(matches);
    for (const p of rays) {
      if (p.angle>=from && p.angle<=to && p.d>=min && p.d<=max &&
          p.intensity!=null && p.intensity>0 && p.intensity<=38 &&
          surface.some(q=>q.angle<p.angle && p.angle-q.angle<=.9)) matches.add(p);
    }
  }
  // Near neutral, the two arm surfaces are curved and the right return
  // crosses 349°. Require a measured profile, not a wider blind sector.
  function neutralArm(pan:number|undefined, start:number, mm:number[]) {
    if (pan==null || !Number.isFinite(pan) || Math.abs(pan)>5) return false;
    // Anchor the curved profile to the measured edges. A small change
    // in bearing moves the entire return across fixed degree bins.
    const end=start+12;
    const left=start===190;
    // A low-intensity mixed return at the right lip is allowed only as
    // the terminal beam of a verified arm with a matching neighbor.
    const weakLip=(p:Ray)=>!left && p.angle>=351 && p.angle<=352.5 &&
      ((p.d>=.198 && p.d<.202) || (p.d>.275 && p.d<=.28)) && (p.intensity??0)>0 && (p.intensity??100)<=35;
    const surface=rays.filter(p=>p.angle>=start && p.angle<end && ((p.d>=.202 && p.d<=.275)||weakLip(p)))
      .sort((a,b)=>a.angle-b.angle);
    if(surface.length<11 || surface.length>18) return false;
    const first=surface[0]!, last=surface[surface.length-1]!;
    const width=last.angle-first.angle;
    if(first.angle>start+2.6 || width<7.5 || width>10.8)return false;
    // At some scan phases the right arc is nearly flat. Its bright
    // shoulder and dim trailing beams distinguish it from a plain wall.
    const brightRight=!left && surface.length>=12 && (first.intensity??100)<=70 &&
      (surface[1]!.intensity??0)>=105 && (surface[2]!.intensity??0)>=135 &&
      surface.slice(-5).every(p=>(p.intensity??0)>0 && (p.intensity??100)<=68);
    if(last.angle<end-(brightRight ? 3.6 : 3.3) || (weakLip(last) && !brightRight))return false;
    const gaps=surface.slice(1).map((p,i)=>p.angle-surface[i]!.angle).filter(gap=>gap>1.65);
    if(gaps.length && !(brightRight && gaps.length===1 && gaps[0]!<=2.2))return false;
    if(rays.some(p=>p.angle>=start-2 && p.angle<=end+2 &&
      ((p.angle<start || p.angle>=end) ? p.d>=.202 && p.d<=.275 : p.d<.202 && !(p===last && brightRight && weakLip(p)))))return false;
    const fraction=(p:Ray)=>(p.angle-first.angle)/width;
    const error=(p:Ray)=>Math.abs(p.d*1000-mm[Math.round(fraction(p)*10)]!);
    const core=surface.slice(1,-1);
    const trough=core.filter(p=>fraction(p)>=.4 && fraction(p)<=.78);
    const lip=core.slice(0,3).concat(core.slice(-2));
    const tolerance=(p:Ray)=>left && p===core[core.length-1] && (p.intensity??0)>150 ? 18 : 12;
    if(!core.some(p=>(p.intensity??0)>=110) || core.some(p=>error(p)>tolerance(p)) ||
       !trough.length || (!brightRight && Math.max(...lip.map(p=>p.d))-Math.min(...trough.map(p=>p.d))<.0019))return false;
    for(const p of core) matches.add(p);
    // Only accept a mixed-depth edge if weak and next to a verified beam.
    for(const edge of [first,last]){
      const neighbor=edge===first ? core[0]! : core[core.length-1]!;
      if(error(edge)<=(left && edge===last ? 22 : 15) || (edge.intensity && edge.intensity<=65 &&
          Math.abs(edge.angle-neighbor.angle)<.86 && error(neighbor)<=12))matches.add(edge);
    }
    return true;
  }
  const rightNeutral=neutralArm(rightPan,342,[245,244,242,239,236,234,234,234,235,238,243]);
  const leftNeutral=neutralArm(leftPan,190,[232,230,229,228,225,222,221,222,223,226,231]);
  if (!rightNeutral && cluster(336,349,.202,.245,7,5)) {
    // Weak mixed-depth samples at the last beam can extend to 262 mm.
    // Require a close neighbor on the original surface, never another fringe ray.
    weakEdge(346.8,348.1,.245,.265);
  }
  // Estimate the left reflection from three measured shoulder poses.
  // Interpolate both range and bearing, not a fixed sector across the sweep.
  // Outside the sampled pan range, leave unknown returns visible.
  if (!leftNeutral && leftPan!=null && Number.isFinite(leftPan) && leftPan>=-39 && leftPan<=64) {
    const low=leftPan<15.5;
    const t=Math.max(0,Math.min(1,low?(leftPan+35.13)/50.63:(leftPan-15.5)/45.07));
    const mix=(a:number,b:number,c:number)=>low?a+(b-a)*t:b+(c-b)*t;
    const left=cluster(mix(198.2,187.5,177.5),mix(209.5,198.5,185.5),
            mix(.185,.228,.239),mix(.221,.269,.268),low?8:4,low?5:2.5);
    if (left && Math.abs(leftPan+35.13)<2) weakEdge(208,209,.176,.185);
  }
  return matches;
}

function scanGeometry(raw:unknown, leftPan?:number, rightPan?:number) {
  const rays: (Ray & {x:number;y:number})[]=[];
  let ahead=Infinity;
  const forwardCos=Math.cos(Math.PI/12);
  const points=Array.isArray(raw)?raw:[];
  const limit=Math.min(points.length,1440);
  for (let i=0;i<limit;i++) {
    const p=points[i];
    if (!Array.isArray(p) || !Number.isFinite(p[0]) || !Number.isFinite(p[1]) || p[1]<=0) continue;
    // The scanner is mounted 90° clockwise from robot forward.
    const a=(p[0]+90)*Math.PI/180;
    const d=p[1], y=-Math.cos(a)*d;
    if (-y>=d*forwardCos && d<ahead) ahead=d;
    rays.push({angle:p[0],intensity:Number.isFinite(p[2])?p[2]:undefined,x:Math.sin(a)*d,y,d});
  }
  const echoes=alcoveReturns(rays,leftPan,rightPan);
  return {rays,echoes,ahead};
}

export function lidarSummary(value:unknown, state?:Record<string,number>) {
  const lidar=value as {healthy?:boolean;scan?:{points?:unknown[]}}|undefined;
  if (!lidar?.healthy) return null;
  const {rays,echoes,ahead}=scanGeometry(lidar.scan?.points,state?.["left_shoulder_pan.pos"],state?.["right_shoulder_pan.pos"]);
  if (!rays.length) return null;
  let displayedNearPoints=0, nearest=Infinity;
  for (const p of rays) {
    if (echoes.has(p)) continue;
    if (p.d<.5) displayedNearPoints++;
    if (p.d<nearest) nearest=p.d;
  }
  return {rawPoints:rays.length, forwardMeters:Number.isFinite(ahead)?ahead:null,
    displayedNearPoints, displayedNearestMeters:Number.isFinite(nearest)?nearest:null};
}

export function LidarView({value,fresh,zoom,leftPan,rightPan}:{value:unknown;fresh:boolean;zoom?:{range:number};leftPan?:number;rightPan?:number}) {
  const lidar=value as {healthy?:boolean;scan?:{points?:unknown[]}}|undefined;
  const [range,setRange]=useState(zoom?.range ?? 2);
  const [lastZoom,rememberZoom]=useState(zoom);
  if (zoom!==lastZoom) {
    rememberZoom(zoom);
    if (zoom) setRange(zoom.range);
  }
  const dialog=useRef<HTMLDialogElement>(null);
  const [expanded,setExpanded]=useState(false);
  const raw=lidar?.scan?.points;
  const [showRaw,setRaw]=useState(false);
  const {rays,echoes,ahead}=useMemo(()=>scanGeometry(raw,leftPan,rightPan),[raw,leftPan,rightPan]);
  const {farPath,nearPath,nearCount,nearest}=useMemo(()=>{
    // Two round-capped paths replace up to 1,440 SVG elements per plot.
    // Draw nearby returns last and keep distances at full precision for labels.
    let farPath="", nearPath="", nearCount=0;
    let nearest: (typeof rays)[number] | undefined;
    for (const p of rays) {
      if ((!showRaw && echoes.has(p)) || p.d>range) continue;
      const dot="M"+(p.x*100/range).toFixed(2)+" "+(p.y*100/range).toFixed(2)+"h.01";
      if (p.d<.5) {
        nearPath+=dot;
        nearCount++;
        if (!nearest || p.d<nearest.d) nearest=p;
      } else farPath+=dot;
    }
    return {farPath,nearPath,nearCount,nearest};
  },[rays,echoes,range,showRaw]);
  const status=!rays.length?"No scan":fresh && lidar?.healthy?"Live":"Last scan";
  // Forward readout always uses the original scan.
  const distance=Number.isFinite(ahead)?(ahead<1?Math.round(ahead*100)+" cm":ahead.toFixed(2)+" m"):"—";
  const summary=nearest ? ", "+nearCount+(nearCount===1?" near return, closest ":" near returns, closest ")+Math.round(nearest.d*1000)+
    " mm at "+Math.round(((nearest.angle+630)%360-180)*10)/10+"° from forward"+
    (nearest.intensity!=null?", intensity "+nearest.intensity:"") : "";
  const plot=<svg viewBox="-110 -110 220 220" role="img" aria-label={`LiDAR, ${range} metre radius, robot forward at top${summary}`}>
    <path d="M0 0L-25.88 -96.59A100 100 0 0 1 25.88 -96.59Z" fill="#67d5cc10"/>
    <g className="robot-lidar-grid">{[25,50,75,100].map(r=><circle key={r} r={r}/>)}<path d="M-100 0H100M0-100V100"/></g>
    <text x="4" y="-92">0°</text><text x="4" y="48">{range/2} m</text>
    <path d={farPath} fill="none" stroke="#7de1db" strokeWidth={2.9} strokeLinecap="round"/>
    <path d={nearPath} fill="none" stroke="#ffac65" strokeWidth={4.3} strokeLinecap="round"/>
    <path d="M0-4L3 3H-3Z" fill="#fff"/>
  </svg>;
  return <article className="robot-lidar-view scan-tile" aria-label="LiDAR observation">
    <button type="button" className="scan-open" aria-label="Expand LiDAR" onClick={()=>{setExpanded(true);dialog.current?.showModal();}}>
      {plot}<span>{status==="Live"?"LiDAR":status} · {distance}</span><Maximize2 size={15}/>
    </button>
    <button className="scan-range" type="button" aria-label="Change LiDAR range"
      onClick={()=>setRange(range===2?1:range===1?6:2)}>{range} m</button>
    <dialog className="scan-dialog" aria-label="LiDAR detail" ref={dialog} onClose={()=>setExpanded(false)}>
      <div><strong>LiDAR · {status}</strong>
        <button type="button" aria-label="Close LiDAR" onClick={()=>dialog.current?.close()}><X size={18}/></button></div>
      {expanded && plot}
      <div><span>Forward ±15° · {distance}</span>
        <button type="button" aria-pressed={showRaw} onClick={()=>setRaw(!showRaw)}>Raw scan</button>
        {[1,2,6].map(m=><button type="button" key={m} aria-pressed={range===m} onClick={()=>setRange(m)}>{m} m</button>)}
      </div>
      <p>Orange · under 50 cm. {showRaw?"All returns shown.":echoes.size?echoes.size+" likely body returns hidden.":"No body pattern detected."} Unseen areas may contain obstacles.</p>
    </dialog>
  </article>;
}
