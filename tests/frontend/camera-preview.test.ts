import {expect, test} from "bun:test";
import {currentPreview, parsePreview, previewPacer, readPreview} from "../../src/workspace/lib/camera-preview";

const frameId = "b".repeat(32);
const jpeg = [255,216,0,10,13,255,217];
function packet(bytes: number[], unchanged=false) {
  const header = new TextEncoder().encode(JSON.stringify({
    observedAt: 123, camera: "front", frameId, unchanged,
  }) + "\n");
  return new Uint8Array([...header, ...bytes]).buffer;
}

test("binary frames preserve all bytes and conditional replies require the displayed frame", async () => {
  const data = parsePreview(packet(jpeg), "front");
  expect(data.jpeg?.type).toBe("image/jpeg");
  expect(new Uint8Array(await data.jpeg!.arrayBuffer())).toEqual(new Uint8Array(jpeg));
  expect(data.observedAt).toBe(123);
  expect(parsePreview(packet([],true),"front",frameId).unchanged).toBe(true);
  expect(()=>parsePreview(packet([],true),"front","unknown")).toThrow();
  expect(()=>parsePreview(packet(jpeg,true),"front",frameId)).toThrow();
  expect(()=>parsePreview(packet(jpeg),"wrist")).toThrow();
  expect(()=>parsePreview(packet(jpeg.slice(0,-1)),"front")).toThrow();
  expect(()=>parsePreview(new ArrayBuffer(3000),"front")).toThrow();
});

test("preview rate ramps up, reduces repeat traffic and recovers after slow reads", () => {
  const feed=previewPacer();
  feed.visible(true);
  try {
    const period=(elapsed=5,unchanged=false)=>elapsed+feed.delay(elapsed,65536,unchanged);
    expect(period()).toBe(200);
    for(let i=0;i<20;i++)period();
    expect(period()).toBe(67);
    expect(period(240)).toBeGreaterThanOrEqual(400);
    expect(period()).toBeLessThan(400);
    for(let i=0;i<10;i++)period(5,true);
    expect(period(5,true)).toBe(500);
    expect(period()).toBeLessThan(500);
  } finally {feed.visible(false);}
});

test("visible tiles share frame and byte budgets and release their share when hidden", () => {
  const feeds=Array.from({length:5},previewPacer);
  for(const f of feeds){f.visible(true);f.visible(true);}
  try {
    const period=(bytes:number)=>feeds[0]!.delay(5,bytes,false)+5;
    expect(period(65536)).toBeGreaterThanOrEqual(209);
    expect(period(512*1024)).toBeGreaterThanOrEqual(417);
    for(const f of feeds.slice(1))f.visible(false);
    for(let i=0;i<20;i++)period(65536);
    expect(period(65536)).toBe(67);
  } finally {for(const f of feeds)f.visible(false);}
});

test("desktop preview never retries a denied frame and snapshots stay on the tool path", async () => {
  const calls:string[]=[];
  let failure="";
  const signal=new AbortController().signal;
  const previous=Object.getOwnPropertyDescriptors(globalThis);
  const invoke=async (command:string,args?:{robotId?:string;camera?:string})=>{
    calls.push(command);
    if(command==="workspace_info")return {binaryPreview:true};
    if(command==="workspace_camera_frame"){
      expect(args?.robotId).toBe("selected");
      expect(args?.camera).toBe("front");
      if(failure)throw failure;
      return packet(jpeg);
    }
    if(command==="workspace_request")return {ok:true,data:{jpegBase64:"full",observedAt:10}};
    throw Error(command);
  };
  try {
    Object.defineProperty(globalThis,"isTauri",{value:true,configurable:true});
    Object.defineProperty(globalThis,"window",{value:{__TAURI_INTERNALS__:{invoke}},configurable:true});
    const read=(still=false)=>readPreview("selected","front",undefined,still,signal);
    expect((await read()).jpeg?.size).toBe(jpeg.length);
    failure="Permission denied";
    expect(await read().catch(String)).toBe(failure);
    expect(calls).toEqual(["workspace_info","workspace_camera_frame","workspace_camera_frame"]);
    expect((await read(true)).jpegBase64).toBe("full");
    failure="Binary preview unavailable";
    expect((await read()).jpegBase64).toBe("full");
    expect(calls.slice(-3)).toEqual(["workspace_request","workspace_camera_frame","workspace_request"]);
  } finally {
    for(const key of ["window","isTauri"]){
      const saved=previous[key as keyof typeof previous];
      if(saved)Object.defineProperty(globalThis,key,saved);
      else Reflect.deleteProperty(globalThis,key);
    }
  }
});

test("priority follows visibility without starving secondary cameras", () => {
  const feeds=Array.from({length:5},previewPacer);
  const targets=()=>feeds.map(f=>f.targetFps());
  for (const feed of feeds) feed.visible(true);
  try {
    feeds[2]!.prioritize(true);
    expect(targets()).toEqual([3,3,12,3,3]);
    feeds[2]!.visible(false);
    expect(feeds[0]!.targetFps()).toBe(6);
    feeds[2]!.visible(true);
    feeds[2]!.prioritize(false);
    expect(targets()).toEqual([5,5,5,5,5]);
  } finally {for (const feed of feeds) feed.visible(false);}
});

test("presentation skips expired and regressing frames even after successful decode", () => {
  expect(currentPreview(1,0,1499)).toBe(true);
  expect(currentPreview(1,0,1500)).toBe(false);
  expect(currentPreview(1,1.1,1200)).toBe(false);
  expect(currentPreview(NaN,0,1000)).toBe(false);
});
