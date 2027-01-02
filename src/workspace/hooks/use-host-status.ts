import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import type { RobotConnection } from "../lib/robot-runtime";

type Presence = {speaker_connected?:boolean; microphone_connected?:boolean};
type Reply = Presence & {error?:string; review?:string};

// A panel-scoped, read-only fallback for native firmware. Never poll at frame rate
// or reuse a successful response after a robot or connection change.
function useHostStatus(op:"audio_status"|"lan_status", robot:string|null, link:RobotConnection|null|undefined, enabled=true) {
  const ip=link?.ipAddress, epoch=link?.linkEpoch;
  const key=robot && ip && epoch ? JSON.stringify([op,robot,ip,epoch]) : null;
  const [result,setResult]=useState<{key:string;data:Reply}>();
  if(result && result.key!==key)setResult(undefined);
  useEffect(()=>{
    if(!key || !enabled)return;
    let active=true;
    let retries=0;
    let timer:ReturnType<typeof setTimeout>;
    const read=async()=>{
      try {
        const {ok,data}=await invoke<{ok:boolean;data:Reply}>("workspace_request",{
          area:"robots",action:"ssh",body:{robot,ip,epoch,op}
        });
        if(!active)return;
        // LAN telemetry can report Stop before local kiosk IPC has caught up.
        // Retry the passive readiness check only, never a login failure or Start.
        if(!ok && op==="lan_status" && data.error==="Check kiosk readiness before starting." && retries++<2){
          timer=setTimeout(read,120);
          return;
        }
        setResult({key,data:ok?data:{error:data.error||"Check Robot SSH."}});
        if(ok)timer=setTimeout(read,30000);
      } catch {
        if(active)setResult({key,data:{error:"Check Robot SSH."}});
      }
    };
    void read();
    return ()=>{active=false;clearTimeout(timer)};
  },[key,op,robot,ip,epoch,enabled]);
  return key && result?.key===key ? result.data : undefined;
}

export function useLanReview(robot:string|null, link:RobotConnection|null|undefined) {
  return useHostStatus("lan_status",robot,link);
}

export function useAudioPresence(robot:string|null, link:RobotConnection|null|undefined, fresh:boolean) {
  const observation=link?.observation;
  const events=observation?.telemetry.events as {audio_state?:Presence}|undefined;
  const audio=events?.audio_state;
  const missing=typeof audio?.speaker_connected!=="boolean" || typeof audio?.microphone_connected!=="boolean";
  const fallback=useHostStatus("audio_status",missing?robot:null,link,fresh);
  if(!robot || !missing || !observation || !fallback || fallback.error) {
    return {connection:link, audioHint:!robot || !missing ? undefined :
      fallback?.error || !link?.linkEpoch || !link.ipAddress ? "Check Robot SSH" : "Checking…"};
  }
  const audio_state={
    ...audio,
    speaker_connected:audio?.speaker_connected??fallback.speaker_connected,
    microphone_connected:audio?.microphone_connected??fallback.microphone_connected,
  };
  const telemetry:Record<string,unknown>={...observation.telemetry,events:{...events,audio_state}};
  return {connection:{...link,observation:{...observation,telemetry}},audioHint:undefined};
}
