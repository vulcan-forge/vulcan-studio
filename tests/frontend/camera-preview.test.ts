import {expect, test} from "bun:test";
import {currentPreview, parsePreview, previewLoadMs, previewPacer, readPreview, sceneActivity} from "../../src/workspace/lib/camera-preview";

const frameId = "b".repeat(32);
const jpeg = [255,216,0,10,13,255,217];
function packet(bytes: number[], unchanged=false, extra={}) {
  const header = new TextEncoder().encode(JSON.stringify({
    observedAt: 123, camera: "front", frameId, unchanged, ...extra,
  }) + "\n");
  return new Uint8Array([...header, ...bytes]).buffer;
}

test("binary frames preserve all bytes and conditional replies require the displayed frame", async () => {
  const response = packet(jpeg);
  const data = parsePreview(response, "front");
  expect(data.jpeg?.buffer).toBe(response);
  expect(data.jpeg).toEqual(new Uint8Array(jpeg));
  expect(data.observedAt).toBe(123);
  expect(parsePreview(packet([],true),"front",frameId).unchanged).toBe(true);
  expect(()=>parsePreview(packet([],true),"front","unknown")).toThrow();
  expect(()=>parsePreview(packet(jpeg,true),"front",frameId)).toThrow();
  expect(()=>parsePreview(packet(jpeg),"wrist")).toThrow();
  expect(()=>parsePreview(packet(jpeg.slice(0,-1)),"front")).toThrow();
  expect(()=>parsePreview(new ArrayBuffer(3000),"front")).toThrow();
});

test("JPEG-first desktop packets preserve an offset-zero transferable subview", () => {
  const metadata = new TextEncoder().encode("\n"+JSON.stringify({camera:"front",frameId,observedAt:12}));
  const image = new Uint8Array([...jpeg, ...metadata]);
  const parsed = parsePreview(image.buffer,"front");
  expect(parsed.jpeg?.byteOffset).toBe(0);
  expect(parsed.jpeg?.buffer).toBe(image.buffer);
  expect(parsed.jpeg).toEqual(new Uint8Array(jpeg));
  expect(()=>parsePreview(image.buffer,"wrist")).toThrow();
  expect(()=>parsePreview(new Uint8Array([...jpeg, ...metadata, ...Array(2100).fill(32)]).buffer,"front")).toThrow();
  image[3] = 99;
  image[jpeg.length-1] = 1;
  expect(()=>parsePreview(image.buffer,"front")).toThrow();
});

test("scene sampling ignores small noise and responds to cumulative movement", () => {
  const scene = sceneActivity();
  const pixels = (intensity:number)=>new Uint8ClampedArray(16*12*4).fill(intensity);
  expect(scene.quiet(pixels(5),0)).toBe(false);
  expect(scene.quiet(pixels(11),1000)).toBe(false);
  const noise = pixels(15);
  noise.fill(250,0,16);
  expect(scene.quiet(noise,2000)).toBe(true);
  expect(scene.quiet(pixels(30),2500)).toBe(false);
  expect(scene.quiet(undefined,4500)).toBe(true);
  scene.reset();
  expect(scene.quiet(undefined,4600)).toBe(false);
});

test("quiet tiles release their share to active cameras while preserving priority", () => {
  const feeds=Array.from({length:5}, previewPacer);
  const targets=()=>feeds.map(f=>f.targetFps());
  const saved=Object.getOwnPropertyDescriptor(globalThis,"document");
  let now=0, intensity=0;
  const clock=Object.getOwnPropertyDescriptor(performance,"now");
  const context={drawImage(){},getImageData:()=>({data:new Uint8ClampedArray(16*12*4).fill(intensity)})};
  try {
    Object.defineProperty(globalThis,"document",{value:{createElement:()=>({getContext:()=>context})},configurable:true});
    Object.defineProperty(performance,"now",{value:()=>now,configurable:true});
    for (const f of feeds) f.visible(true);
    const source={} as CanvasImageSource;
    for (const f of feeds.slice(1)) f.sample(source);
    now=2100;
    for (const f of feeds.slice(1)) f.sample(source);
    expect(targets()).toEqual([15,2,2,2,2]);
    feeds[1]!.prioritize(true);
    expect(targets()).toEqual([6,12,2,2,2]);
    intensity=90;
    now+=500;
    feeds[2]!.sample(source);
    expect(targets()).toEqual([4,12,4,2,2]);
    feeds[3]!.visible(false);
    feeds[3]!.visible(true);
    expect(feeds[3]!.activity()).toBe("Normal");
  } finally {
    for(const f of feeds) f.visible(false);
    if(saved) Object.defineProperty(globalThis,"document",saved);
    else Reflect.deleteProperty(globalThis,"document");
    if(clock) Object.defineProperty(performance,"now",clock);
    else Reflect.deleteProperty(performance,"now");
  }
});

test("native capture sequences advance even for repeated JPEG bytes", () => {
  const event={eventDriven:true, sampleId:"18446744073709551615", waitMs:401, clockErrorMs:4};
  const same=packet([],true,event);
  expect(parsePreview(same,"front",frameId,"42").event).toEqual({
    sampleId:event.sampleId, waitMs:event.waitMs, clockErrorMs:event.clockErrorMs,
  });
  expect(()=>parsePreview(same,"front",frameId,event.sampleId)).toThrow();
  for (const override of [{sampleId:42}, {sampleId:""}, {sampleId:"../bad"}, {waitMs:-1}, {waitMs:null}]) {
    expect(()=>parsePreview(packet(jpeg,false,{...event,...override}),"front")).toThrow();
  }
  expect(parsePreview(packet(jpeg,false,{...event,stagesMs:[1,2,3]}),"front").event?.stagesMs).toEqual([1,2,3]);
  for (const stagesMs of [[0,1],[-1,2,3],[1,2,500],["1",2,3],null])
    expect(parsePreview(packet(jpeg,false,{...event,stagesMs}),"front").event?.stagesMs).toBeUndefined();
  expect(parsePreview(packet(jpeg,false,{...event,clockErrorMs:-1}),"front").event?.clockErrorMs).toBeUndefined();
  expect(parsePreview(packet(jpeg),"front").event).toBeUndefined();
  for(const sampleId of ["7","0009","18446744073709551616"]) {
    expect(()=>parsePreview(packet(jpeg,false,{...event,sampleId}),"front",undefined,"8")).toThrow();
  }
  const changed = (networkFps: unknown) => parsePreview(packet(jpeg,false,{...event,networkFps}),
    "front",undefined,"18446744073709551614").event?.networkFps;
  for (const rate of [1,4,15]) expect(changed(rate)).toBe(rate);
  for (const invalid of ["4",0,1.5,16,null]) expect(changed(invalid)).toBeUndefined();
});

test("the pacer accounts for transfer and decode without charging idle native waits", () => {
  const feed=previewPacer();
  feed.visible(true);
  try {
    expect(previewLoadMs(412,400)).toBe(12);
    expect(previewLoadMs(10,11)).toBe(0);
    for (let i=0; i<20; i++) feed.delay(previewLoadMs(412,400),64000,false);
    expect(feed.targetFps()).toBe(15);
    feed.delay(previewLoadMs(412),64000,false);
    expect(feed.targetFps()).toBe(1);
  } finally { feed.visible(false); }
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

test("paced native feeds wait for a new sample early but retain local work limits", () => {
  const feeds = Array.from({length:5}, previewPacer);
  const main = feeds[0]!;
  for (const feed of feeds) feed.visible(true);
  try {
    main.prioritize(true);
    for (let i=0; i<15; i++) main.delay(5, 8192, false, false, true);
    expect(main.targetFps()).toBe(12);
    expect(main.delay(5, 8192, false, false, true) + 5).toBe(17);
    expect(main.delay(5, 0, true, false, true) + 5).toBe(17);
    expect(main.delay(5, 8192, false, false) + 5).toBe(84);
    expect(main.delay(5, 512*1024, false, false, true) + 5).toBeGreaterThanOrEqual(167);
    expect(main.delay(150, 8192, false, false, true) + 150).toBeGreaterThanOrEqual(250);
    expect(feeds[1]!.delay(5, 8192, false, true, true) + 5).toBe(200);
    expect(feeds[1]!.delay(5, 0, true, true, true) + 5).toBe(500);
  } finally { for (const feed of feeds) feed.visible(false); }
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
  const invoke=async (command:string,args?:{robotId?:string;camera?:string;afterSample?:string;minIntervalMs?:number})=>{
    calls.push(command);
    if(command==="workspace_info")return {binaryPreview:true};
    if(command==="workspace_camera_frame"){
      expect(args?.robotId).toBe("selected");
      expect(args?.camera).toBe("front");
      if(failure)throw failure;
      if (args?.afterSample) {
        expect(args.afterSample).toBe("15");
        expect(args.minIntervalMs).toBe(175);
        return packet([],true,{eventDriven:true,sampleId:"16",waitMs:175});
      }
      expect(args?.minIntervalMs).toBe(0);
      return packet(jpeg);
    }
    if(command==="workspace_request")return {ok:true,data:{jpegBase64:"full",observedAt:10}};
    throw Error(command);
  };
  try {
    Object.defineProperty(globalThis,"isTauri",{value:true,configurable:true});
    Object.defineProperty(globalThis,"window",{value:{__TAURI_INTERNALS__:{invoke}},configurable:true});
    const read=(still=false)=>readPreview("selected","front",undefined,still,signal);
    expect((await read()).jpeg?.byteLength).toBe(jpeg.length);
    const waited=await readPreview("selected","front",frameId,false,signal,5,{afterSample:"15",minIntervalMs:175});
    expect(waited.event?.sampleId).toBe("16");
    failure="Permission denied";
    expect(await read().catch(String)).toBe(failure);
    expect(calls).toEqual(["workspace_info","workspace_camera_frame","workspace_camera_frame","workspace_camera_frame"]);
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
  expect(currentPreview(1,0,1497,3)).toBe(false);
  expect(currentPreview(1,0,1496,3)).toBe(true);
  expect(currentPreview(1,1.1,1200)).toBe(false);
  expect(currentPreview(NaN,0,1000)).toBe(false);
});

test("coded previews require a native sample and a strictly earlier reference", () => {
  const avc = [0,0,0,1,0x65,10,255];
  const coded = (extra={}) => new Uint8Array([...avc,...new TextEncoder().encode("\n"+JSON.stringify({
    camera:"front", frameId, observedAt:45, eventDriven:true, sampleId:"80", waitMs:10,
    previousMs:"0", ...extra,
  }))]).buffer;
  const key = parsePreview(coded(),"front");
  expect(key.video?.bytes).toEqual(new Uint8Array(avc));
  expect(key.jpeg).toBeUndefined();
  expect(parsePreview(coded({previousMs:"79"}),"front").video?.previousMs).toBe("79");
  for (const extra of [{previousMs:"80"},{previousMs:"82"},{previousMs:null},{previousMs:""},
      {eventDriven:false},{unchanged:true}])
    expect(()=>parsePreview(coded(extra),"front")).toThrow();
  expect(()=>parsePreview(coded(),"wrist")).toThrow();
  expect(()=>parsePreview(packet(jpeg,false,{previousMs:"0"}),"front")).toThrow();
});

test("native activity controls quiet budgets without canvas readback or overriding a pin", () => {
  const a = previewPacer(), b = previewPacer();
  const event = {eventDriven:true, sampleId:"24", waitMs:5, quiet:true};
  const hint = parsePreview(packet(jpeg,false,event),"front").event?.quiet;
  expect(hint).toBe(true);
  expect(parsePreview(packet(jpeg,false,{...event,quiet:"true"}),"front").event?.quiet).toBeUndefined();
  a.visible(true); b.visible(true);
  try {
    a.delay(3, 100, false, hint);
    expect(a.activity()).toBe("Quiet");
    expect(a.targetFps()).toBe(2);
    a.delay(3, 0, true, false);
    expect(a.activity()).toBe("Normal");
    a.prioritize(true);
    a.delay(3, 100, false, hint);
    expect(a.activity()).toBe("Pinned");
    expect(a.targetFps()).toBe(15);
  } finally {
    a.visible(false); b.visible(false);
  }
});
