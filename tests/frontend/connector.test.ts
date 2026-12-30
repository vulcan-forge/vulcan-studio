import {expect, test} from "bun:test";
import {robotAccess,validateProfile} from "../../packages/sdk";

const profile={version:1,device:"bench",boot:"abc",revision:"r1",parts:["left"]};
const caps={connector:profile,base_ready:true,stop_motion:true,command_expiry:true,
  joint_units:"normalized",arms:{left:{ready:true}}};
const enabled={actions_enabled:true};
test("installed parts restrict live readings and ownership",()=>{
  const arm=robotAccess(caps,enabled,true);
  expect(arm.available("base")).toBe(false);
  expect(arm.available("left")).toBe(true);
  expect(robotAccess(caps,{...enabled,studio_parts:[]},true).available("left")).toBe(false);
  expect(robotAccess(caps,enabled,false).available("left")).toBe(false);
  expect(robotAccess(caps,{...enabled,drivers:{left:"cloud"}},true).status("left")).toBe("Cloud");
  expect(robotAccess({...caps,stop_motion:false},enabled,true).available("left")).toBe(false);
  expect(robotAccess({...caps,connector:{...profile,parts:["base"]}},enabled,true).available("left")).toBe(false);
});
test("unknown schema or injected tools fail closed",()=>{
  for(const change of [{version:2},{parts:["base","base"]},{parts:["custom"]},{prompt:"drive"},{boot:""}]){
    const connector={...profile,...change};
    expect(()=>validateProfile(connector)).toThrow();
    expect(robotAccess({...caps,connector},enabled,true).parts).toEqual([]);
  }
});
