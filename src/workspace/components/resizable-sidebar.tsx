"use client";
import {useSyncExternalStore,useRef,useState,type CSSProperties,type ReactNode} from "react";

const clamp=(value:number,min:number,max:number)=>Math.max(min,Math.min(max,Math.round(value)));
function subscribe(resize:()=>void) {
  window.addEventListener("resize",resize);
  return ()=>window.removeEventListener("resize",resize);
}
function watchNavigation(change:()=>void) {
  const nav=document.getElementById("workspace-navigation");
  if(!nav)return ()=>{};
  const observer=new ResizeObserver(change);
  observer.observe(nav);
  return ()=>observer.disconnect();
}
function navWidth() {
  const nav=document.getElementById("workspace-navigation");
  return nav && getComputedStyle(nav).position!=="fixed" ? nav.offsetWidth : 0;
}
function readWidth(key:string) {
  try {
    const value=Number(localStorage.getItem(key));
    if(Number.isFinite(value) && value>0)return value;
  } catch { /* Storage is optional. */ }
  return null;
}

function usePaneWidth(key:string,initial:number,min:number,max:number) {
  const saved=useSyncExternalStore(subscribe,()=>readWidth(key),()=>null);
  const [preferred,setPreferred]=useState<number|null|undefined>();
  const width=clamp((preferred===undefined?saved:preferred)??initial,min,max);
  const save=(value:number|null)=>{
    setPreferred(value);
    try {
      if(value===null)localStorage.removeItem(key);
      else localStorage.setItem(key,String(value));
    } catch { /* Keep the session preference. */ }
  };
  return {width,min,max,save,setPreferred};
}

function Divider({pane,side}:{pane:ReturnType<typeof usePaneWidth>;side:"left"|"right"}) {
  const drag=useRef<{x:number;width:number;id:number}|null>(null);
  const {width,min,max,save,setPreferred}=pane;
  const direction=side==="right"?-1:1;
  return <div role="separator" aria-orientation="vertical" aria-label={side==="right"?"Chat width":"Sidebar width"}
    aria-controls={side==="right"?"workspace-chat":"workspace-navigation"} aria-valuenow={width}
    aria-valuemin={min} aria-valuemax={max} aria-valuetext={width+" pixels"}
    className="pane-resizer" data-side={side} tabIndex={0} title="Drag to resize · Double-click to reset"
    onPointerDown={event=>{
      if(event.button!==0 || !event.isPrimary)return;
      event.currentTarget.setPointerCapture(event.pointerId);
      drag.current={x:event.clientX,width,id:event.pointerId};
    }}
    onPointerMove={event=>{
      if(!drag.current || drag.current.id!==event.pointerId)return;
      setPreferred(clamp(drag.current.width+direction*(event.clientX-drag.current.x),min,max));
    }}
    onLostPointerCapture={event=>{
      if(drag.current?.id!==event.pointerId)return;
      if(drag.current.width!==width)save(width);
      drag.current=null;
    }}
    onDoubleClick={()=>save(null)}
    onKeyDown={event=>{
      const step=direction*(event.shiftKey?32:8);
      const next=({ArrowLeft:width-step,ArrowRight:width+step,Home:min,End:max} as Record<string,number>)[event.key];
      if(typeof next==="number"){
        event.preventDefault();
        event.stopPropagation();
        save(clamp(next,min,max));
      }
    }}/>;
}

export function ResizableSidebar({open,children}:{open:boolean;children:ReactNode}) {
  const upper=useSyncExternalStore(subscribe,()=>clamp(window.innerWidth-720,180,420),()=>420);
  const pane=usePaneWidth("studio.sidebar.width",236,180,upper);
  return <aside id="workspace-navigation" inert={!open} aria-hidden={!open}
    className={open?"chat-sidebar is-open":"chat-sidebar"} aria-label="Workspace navigation"
    style={{"--sidebar-width":pane.width+"px"} as CSSProperties}>
    {children}
    <Divider pane={pane} side="left"/>
  </aside>;
}

export function ResizableChat({docked,hidden,children}:{docked:boolean;hidden:boolean;children:ReactNode}) {
  const screen=useSyncExternalStore(subscribe,()=>window.innerWidth,()=>1280);
  const nav=useSyncExternalStore(watchNavigation,navWidth,()=>0);
  // Leave room for the drive pad even with the left sidebar expanded.
  const upper=clamp(screen-nav-420,300,760);
  const pane=usePaneWidth("studio.chat.width",clamp(screen*.3,335,480),300,upper);
  return <main id="workspace-chat" className="chat-main" inert={hidden} aria-hidden={hidden}
    style={{"--chat-width":pane.width+"px"} as CSSProperties}>
    {docked && <Divider pane={pane} side="right"/>}
    {children}
  </main>;
}
