"use client";
import {useId,useState,type ReactNode} from "react";
import {Bot,BrainCircuit,ChevronDown,Network,Plus,Settings2,SquarePen,Workflow} from "lucide-react";
import {Hardware} from "./hardware";
import {SidebarSection} from "./sidebar-section";
import type {Fleet} from "../lib/fleets";
import "./simple-navigation.css";

type RobotLink={id:string;name:string;ip?:string};
type NavigationProps={
  agent:string;
  robots:RobotLink[];
  selected:string|null;
  fleets:Fleet[];
  onSelect:(id:string)=>void;
  onNewChat:()=>void;
  history:ReactNode;
  missions?:ReactNode;
  onLLMs:()=>void;
  onFleet:(fleet:Fleet)=>void;
  onNewFleet:()=>void;
  onRobots:()=>void;
  onSettings:()=>void;
};

function ActiveRobot({robots,selected,onSelect}:Pick<NavigationProps,"robots"|"selected"|"onSelect">){
  const active=robots.find(robot=>robot.id===selected);
  if(!robots.length)return null;
  return <div className="side-target" data-active={!!active}>
    {active&&<button type="button" className="connected-row" aria-current="true"
      title={[active.name,active.ip].filter(Boolean).join(" · ")} onClick={()=>onSelect(active.id)}>
      <i aria-hidden="true"/><span>{active.name}{active.ip&&<small className="robot-ip">{active.ip}</small>}</span>
    </button>}
    {(!active||robots.length>1)&&<label className="robot-switch" title="Switch robot">
      {!active&&<span>Choose a robot</span>}
      <ChevronDown size={14} aria-hidden="true"/>
      <select aria-label="Switch robot" value={active?.id??""} onChange={event=>onSelect(event.target.value)}>
        {!active&&<option disabled value="">Choose a robot</option>}
        {robots.map(robot=><option key={robot.id} value={robot.id}>
          {[robot.name,robot.ip].filter(Boolean).join(" · ")}
        </option>)}
      </select>
    </label>}
  </div>;
}

function FleetRow({fleet,robots,onFleet}:{fleet:Fleet;robots:RobotLink[];onFleet:NavigationProps["onFleet"]}){
  const [expanded,setExpanded]=useState(false);
  const id=useId();
  const members=fleet.members.map(m=>({...m,robot:robots.find(robot=>robot.id===m.id)}));
  return <div className="side-fleet">
    <div className="side-target">
      <button title={"Manage Fleet "+fleet.name} aria-label={"Open fleet "+fleet.name}
        onClick={()=>onFleet(fleet)}>
        <Workflow size={15}/><span>{fleet.name}</span>
      </button>
      <button className="side-toggle" title="Show or hide fleet members" aria-label={"Members of "+fleet.name}
        aria-controls={id} aria-expanded={expanded} onClick={()=>setExpanded(v=>!v)}>
        <ChevronDown className="side-chevron" size={14}/>
      </button>
    </div>
    <ul className="side-children" id={id} hidden={!expanded}>
      {members.map(({id,label,robot})=>{
        const text=robot?[robot.name,robot.ip].filter(Boolean).join(" · "):label;
        const status=robot?"Connected":"Offline";
        return <li key={id} title={text+" · "+status}>
          <i role="img" aria-label={status} data-connected={!!robot}/><span>{text}</span>
        </li>;
      })}
    </ul>
  </div>;
}

export function SimpleNavigation({agent,robots,selected,fleets,onSelect,onNewChat,history,missions,
  onLLMs,onFleet,onNewFleet,onRobots,onSettings}:NavigationProps){
  return <div className="simple-navigation">
    {robots.length>0&&<button className="side-new-chat" onClick={onNewChat}>
      <SquarePen size={16}/>New chat
    </button>}
    <nav aria-label="Workspace sections">
      <SidebarSection title="Robots" icon={Bot}>
        <ActiveRobot robots={robots} selected={selected} onSelect={onSelect}/>
        <button className="side-add" onClick={onRobots}><Plus size={15}/>Connect a robot</button>
      </SidebarSection>
      <SidebarSection title="Fleets" icon={Network}>
        {fleets.map(fleet=><FleetRow key={fleet.name} fleet={fleet} robots={robots} onFleet={onFleet}/>)}
        <button className="side-add" onClick={onNewFleet}><Plus size={15}/>New fleet</button>
      </SidebarSection>
      {missions}
      {history}
    </nav>
    <div className="simple-navigation-bottom">
      <Hardware agent={agent}/>
      <button onClick={onLLMs}><BrainCircuit size={18}/><span>Agents</span></button>
      <button onClick={onSettings}><Settings2 size={18}/><span>Settings</span></button>
    </div>
  </div>;
}
