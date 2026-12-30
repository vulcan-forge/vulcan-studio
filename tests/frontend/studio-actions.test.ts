import { expect, test } from "bun:test";
import { Simulation } from "../../src/app/simulator/fleet";
import { createMissionStore, missionParameters } from "../../src/workspace/lib/missions";
import { workspaceAction, workspaceContext, simulationAction } from "../../src/workspace/lib/studio-actions";
import manifest from "../../src/workspace/agent-tools.json";

test("mission and fleet schemas agree with the desktop manifest", () => {
  const tools = new Map(manifest.tools.map(t => [t.name, t]));
  expect(tools.size).toBe(manifest.tools.length);
  for (const [name, spec] of Object.entries(missionParameters)) {
    expect(tools.get(name.replace(".", "_"))).toMatchObject({ ...spec, view: "both" });
  }
  for (const tool of tools.values()) {
    expect(["workspace","simulator","both"]).toContain(tool.view);
    expect(["control","read"]).toContain(tool.access);
    for (const field of [...tool.required,...tool.optional]) {
      expect(Object.hasOwn(manifest.fields,field)).toBe(true);
    }
  }
});

test("all declared tools have executable handlers, with separate virtual and physical stops", async () => {
  const sim = new Simulation();
  const board = createMissionStore();
  const used = new Set<string>();
  const call = (name: string, args: Record<string,unknown> = {}) => {
    used.add(name);
    return simulationAction(sim, board, name, args);
  };
  call("simulation_load_environment",{environment:"home"});
  call("simulation_spawn_robot",{room:"Kitchen"});
  call("simulation_select_robot",{robot_id:"sim-1"});
  expect(call("robots_list")).toMatchObject({robots:[{id:"sim-1"},{id:"sim-2"}]});
  expect(call("studio_get_status")).toMatchObject({view:"simulator",selected:"sim-1"});
  call("missions_create",{title:"Survey"});
  const mission_id=board.list()[0]!.id;
  call("missions_delegate",{mission_id,robot_id:"sim-1",task:"Visit office",capability:"navigation"});
  call("fleet_assign_task",{mission_id,fleet_name:"Simulation",task:"Report"});
  expect(call("fleet_get_status",{fleet_name:"Simulation"})).toMatchObject({members:[{assigned:2},{assigned:1}]});
  expect(sim.snapshot().robots.every(r=>r.destination===null)).toBe(true);
  call("missions_pause",{mission_id});
  expect(call("missions_list")).toMatchObject({missions:[{status:"paused",tasks:3}]});
  call("missions_resume",{mission_id});
  call("simulation_navigate",{robot_id:"sim-1",room:"Office"});
  for(let i=0;i<600;i++) sim.tick(new Set(), 0.05);
  expect(call("simulation_get_status",{robot_id:"sim-1"})).toMatchObject({robots:[{room:"Office",state:"idle"}]});
  call("missions_complete_task",{mission_id,task_id:board.get(mission_id).tasks[0]!.id,result:"Arrived"});
  expect(call("missions_get",{mission_id})).toMatchObject({status:"active"});
  call("missions_cancel",{mission_id});
  call("simulation_stop");
  expect(()=>call("fleet_stop",{fleet_name:"Workshop"})).toThrow();
  call("fleet_stop",{fleet_name:"Simulation"});
  call("simulation_reset");

  const robots=[{id:"physical",name:"Test",model:"Sourccey",battery:null,latency:null,temperature:null,signal:null}];
  const context=workspaceContext(robots,["physical"],[{name:"Workshop",members:robots}]);
  expect(context.robots[0]?.capabilities).toContain("cameras");
  let opened=false;
  const stops:string[]=[];
  const actions={openSimulator:()=>{opened=true;},stop:async(name:string)=>{stops.push(name);return "sent";}};
  const local=(name:string,args:Record<string,unknown>)=>workspaceAction(board,context,"physical",actions,name,args);
  expect(()=>local("simulation_navigate",{robot_id:"physical",room:"Kitchen"})).toThrow();
  expect(()=>local("studio_open_simulator",{})).toThrow();
  expect(opened).toBe(false);
  expect(()=>local("fleet_stop",{fleet_name:"Simulation"})).toThrow();
  await local("fleet_stop",{fleet_name:"Workshop"});
  expect(stops).toEqual(["Workshop"]);
  workspaceAction(board,{robots:[],fleets:[]},null,actions,"studio_open_simulator",{});
  used.add("studio_open_simulator");
  expect(opened).toBe(true);
  expect([...used].sort()).toEqual(manifest.tools.map(t=>t.name).sort());
});
