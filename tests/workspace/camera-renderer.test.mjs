// Run with node tests/workspace/camera-renderer.test.mjs. All requests are
// intercepted locally. Set CAMERA_RENDER_BENCH=1 for paired JPEG timings.
// No robot, system camera, built export or server needed.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { chromium } from "playwright-core";
import ts from "typescript";

const source = await readFile(new URL("../../src/workspace/lib/camera-renderer.ts", import.meta.url), "utf8");
const moduleJs = ts.transpileModule(source, {
  compilerOptions: {target:ts.ScriptTarget.ES2022, module:ts.ModuleKind.ESNext},
}).outputText;
const browser = await chromium.launch({executablePath: process.env.CHROME_PATH, headless:true});
try {
  const page = await browser.newPage();
  const errors = [];
  page.on("pageerror", e => errors.push(e.message));
  await page.route("http://localhost/**", route => route.fulfill(
    route.request().url().includes("renderer.js")
      ? {contentType:"text/javascript", body:moduleJs}
      : {contentType:"text/html", body:"<html></html>"}));
  await page.goto("http://localhost/");
  const result = await page.evaluate(async benchmark => {
    const check = (ok, msg) => { if (!ok) throw Error(msg); };
    const canvas = () => document.createElement("canvas");
    // A canvas already bound to a bitmap destination must retain the
    // shared GL path (for example, across a renderer remount).
    const bitmapCanvas = () => {
      const target = canvas();
      target.getContext("bitmaprenderer", {alpha:false});
      return target;
    };
    const fixture = async (width, height) => {
      const sample = canvas();
      sample.width = width; sample.height = height;
      const ctx = sample.getContext("2d");
      ctx.fillStyle = "red"; ctx.fillRect(0, 0, width, height / 2);
      ctx.fillStyle = "blue"; ctx.fillRect(0, height / 2, width, height / 2);
      return new Uint8Array(await (await new Promise(finish => sample.toBlob(finish, "image/jpeg"))).arrayBuffer());
    };
    const checkPixels = (screen,w,h) => {
      check(screen.width===w && screen.height===h, "Incorrect bitmap dimensions");
      const copy=canvas(); copy.width=w; copy.height=h;
      const ctx=copy.getContext("2d",{willReadFrequently:true});
      ctx.drawImage(screen,0,0);
      check(ctx.getImageData(20,20,1,1).data[0]>230 && ctx.getImageData(20,h-20,1,1).data[2]>230,
        "Uploaded camera image is blank, flipped or color channels swapped");
    };
    const full=await fixture(320,240), small=await fixture(160,120);
    const always=()=>false;
    const unsupported=await import("/renderer.js?unsupported");
    const available=globalThis.OffscreenCanvas;
    globalThis.OffscreenCanvas=undefined;
    check(await unsupported.previewRenderer(bitmapCanvas()).draw(full,always)==="fallback","Missing image fallback");
    globalThis.OffscreenCanvas=available;

    // Exercise real WebGL2, WebCodecs and bitmap transfers under headless
    // software GL by hiding only the optional renderer-name query.
    const ext=WebGL2RenderingContext.prototype.getExtension;
    let context;
    WebGL2RenderingContext.prototype.getExtension=function(name) {
      context=this;
      return name==="WEBGL_debug_renderer_info" ? null : ext.call(this,name);
    };
    const {previewRenderer}=await import("/renderer.js");
    const left=bitmapCanvas(), right=bitmapCanvas();
    const a=previewRenderer(left), b=previewRenderer(right);
    const draw=async (target, bytes) => check(await target.draw(bytes,always)==="shown","GPU upload failed");
    const front=canvas(), direct=previewRenderer(front);
    const canDirect=!!globalThis.ImageDecoder && !!globalThis.VideoFrame &&
      typeof CanvasRenderingContext2D.prototype.isContextLost==="function";
    if (canDirect) {
      await draw(direct,full); checkPixels(front,320,240);
      check(direct.path()==="Direct · WebCodecs" && !context,"Direct JPEG allocated GL resources");
      let checked=0;
      check(await direct.draw(small,()=>++checked===2)==="skipped","Expired during decode");
      checkPixels(front,320,240);
      const pending=direct.draw(small,always);
      direct.pause();
      check(await pending==="skipped" && !direct.requestVideo(12),"Paused frame escaped");
      checkPixels(front,320,240);
      const ctx=front.getContext("2d");
      ctx.isContextLost=()=>true;
      check(await direct.draw(small,always)==="fallback","Lost direct canvas ignored");
      delete ctx.isContextLost;
      await draw(direct,small); checkPixels(front,160,120);
      await draw(direct,full);
    }
    await draw(a,full); checkPixels(left,320,240);
    const renderer=ext.call(context,"WEBGL_debug_renderer_info");
    const driver=renderer?context.getParameter(renderer.UNMASKED_RENDERER_WEBGL):"unreported";
    // Measure decode through browser submission. This excludes actual
    // display time. Alternate order so both paths see comparable load.
    let submissionMs;
    if (benchmark && canDirect) {
      const source=canvas(); source.width=320; source.height=240;
      const ctx=source.getContext("2d"), noise=ctx.createImageData(320,240);
      let seed=80278;
      for (let i=0; i<noise.data.length; i++) {
        seed=(Math.imul(seed,1664525)+1013904223)>>>0;
        noise.data[i]=i%4===3 ? 255 : seed>>>24;
      }
      ctx.putImageData(noise,0,0);
      const jpeg = await (await new Promise(done=>source.toBlob(done,"image/jpeg",0.7))).arrayBuffer();
      const timings = {webgl:[],direct:[]};
      const paths = {webgl:a,direct};
      for (let i=0; i<240; i++) {
        for (const kind of i%2 ? ["webgl","direct"] : ["direct","webgl"]) {
          const packet=new Uint8Array(jpeg.slice(0));
          const start=performance.now();
          const status=await paths[kind].draw(packet,always,undefined,true);
          const elapsed=performance.now()-start;
          check(status==="shown","Benchmark lost a frame");
          if (i>=40) timings[kind].push(elapsed);
        }
        if (i%2===0) await new Promise(requestAnimationFrame);
      }
      submissionMs = {};
      for (const [key,values] of Object.entries(timings)) {
        values.sort((a,b)=>a-b);
        submissionMs[key]={samples:values.length,median:values[99],p95:values[189],
          mean:values.reduce((a,b)=>a+b)/values.length};
      }
      await draw(a,full);
      await draw(direct,full);
    }
    let avc="unsupported";
    if (typeof VideoDecoder !== "undefined" && typeof VideoEncoder !== "undefined") {
      const config={codec:"avc1.42E01F",width:320,height:240,latencyMode:"realtime",
        hardwareAcceleration:"prefer-software",avc:{format:"annexb"}};
      const [decodeOK, encodeOK] = await Promise.all([
        VideoDecoder.isConfigSupported({codec:config.codec,codedWidth:320,codedHeight:240,
          hardwareAcceleration:"prefer-hardware",optimizeForLatency:true}),
        VideoEncoder.isConfigSupported(config),
      ]);
      if (decodeOK.supported && encodeOK.supported) {
        const packets=[];
        const enc=new VideoEncoder({output:chunk=>{
          const bytes=new Uint8Array(chunk.byteLength); chunk.copyTo(bytes);
          packets.push({bytes,key:chunk.type==="key"});
        },error:e=>{throw e;}});
        enc.configure(config);
        const frameSource=canvas();
        frameSource.width=320;frameSource.height=240;
        frameSource.getContext("2d").drawImage(left,0,0);
        for(let i=0;i<3;i++) {
          const frame=new VideoFrame(frameSource,{timestamp:i*66000});
          enc.encode(frame,{keyFrame:i!==1});frame.close();
        }
        await enc.flush(); enc.close();
        check(packets.length===3 && packets[0].key && packets[2].key,"Missing test IDR");
        for (const [width,height] of [[240,180],[160,120]]) {
          const encoder = new VideoEncoder({output:chunk=>{
            const bytes = new Uint8Array(chunk.byteLength); chunk.copyTo(bytes);
            packets.push({bytes,key:chunk.type==="key"});
          },error:e=>{throw e;}});
          encoder.configure({...config,width,height});
          frameSource.width=width; frameSource.height=height;
          frameSource.getContext("2d").drawImage(left,0,0,width,height);
          const frame=new VideoFrame(frameSource,{timestamp:0});
          encoder.encode(frame,{keyFrame:true});frame.close();
          await encoder.flush();encoder.close();
        }
        const targets = [[a,left,"WebGL"]];
        if (canDirect) targets.push([direct,front,"Direct"]);
        for (const [target,output,kind] of targets) {
          target.requestVideo(12);
          for(let i=0;i<50 && !target.requestVideo(12);i++)await new Promise(r=>setTimeout(r,10));
          check(target.requestVideo(12),"Hardware capability ignored");
          const coded=async(i,previousMs)=>{
            const bytes=packets[i].bytes;
            // Match the IPC subview. Trailing metadata must stay outside the access unit.
            const packet=new Uint8Array(bytes.length+64);
            packet.set(bytes);
            packet.fill(0xff,bytes.length);
            return target.draw(packet.subarray(0,bytes.length),always,undefined,true,
              {sampleId:String(i+1),previousMs});
          };
          check(await coded(0,"0")==="shown" && target.path()===kind+" · H.264","IDR failed");
          checkPixels(output,320,240);
          check(await coded(1,packets[1].key?"0":"1")==="shown","Second sample failed");
          check(await coded(1,"9")==="retry","Missing reference was decoded");
          check(await coded(2,"0")==="shown","Resync failed");
          checkPixels(output,320,240);
          for (const [index,width,height] of [[3,240,180],[4,160,120],[0,320,240]]) {
            check(await coded(index,"0")==="shown","Adaptive IDR failed");
            checkPixels(output,width,height);
          }
          // A transient device loss temporarily releases video demand.
          const decode = VideoDecoder.prototype.decode;
          try {
            VideoDecoder.prototype.decode = () => { throw Error("Device lost"); };
            check(await coded(0,"0")==="retry","Failed decoder did not release video");
          } finally {
            VideoDecoder.prototype.decode = decode;
          }
          check(!target.requestVideo(12),"Decoder retried without backoff");
          await draw(target,full);
          await new Promise(resolve=>setTimeout(resolve,1050));
          target.requestVideo(12);
          await Promise.resolve();
          check(target.requestVideo(12) && await coded(0,"0")==="shown","Video did not recover");
          check(!target.requestVideo(4),"Quiet tile retained coded demand");
          await draw(target,full);
        }
        avc="decoded";
      }
    }
    const initial=context;
    // Old packets at odd offsets must stay borrowed. Current packets with
    // trailing metadata can transfer their backing store directly.
    const packet=new Uint8Array(37+small.length);
    const legacy=packet.slice();
    legacy.set(small,37);
    check(await a.draw(legacy.subarray(37),always,undefined,true)==="shown" && legacy.byteLength,
      "Legacy metadata prefix was transferred");
    packet.set(small);
    let sampled=0;
    check(await a.draw(packet.subarray(0,small.length),always,()=>sampled++,true)==="shown",
      "Owned packet failed");
    checkPixels(left,160,120);
    check(sampled===1 && full.length>0,"Sample or borrowed packet ownership failed");
    if(globalThis.ImageDecoder) {
      check(a.path()==="WebGL · WebCodecs","Decoder silently fell back");
      check(packet.byteLength===0,"Disposable JPEG was copied instead of transferred");
    }
    await draw(a,full);
    await draw(b,small); checkPixels(right,160,120);
    check(initial===context,"Tiles should share GPU resources");
    check(await a.draw(small,()=>true)==="skipped","Stale bitmap accepted");
    checkPixels(left,320,240);
    a.pause(); check(!initial.isContextLost(),"Premature release");
    const decode=globalThis.ImageDecoder;
    globalThis.ImageDecoder=undefined;
    await draw(b,small); checkPixels(right,160,120);
    globalThis.ImageDecoder=decode;
    if(decode){
      const bad=previewRenderer(bitmapCanvas());
      const broken=Uint8Array.of(255,216,0,255,217);
      check(await bad.draw(broken,always,undefined,true)==="retry","Detached corrupt frame was reused");
      await draw(bad,small);
      check(bad.path()==="WebGL · Bitmap","Bitmap decoder recovery failed");
      bad.pause();
    }
    ext.call(initial,"WEBGL_lose_context").loseContext();
    check(await b.draw(full,always)==="fallback","Context loss did not select image fallback");
    b.pause();
    const pending=a.draw(full,()=>true);
    a.pause();
    check(await pending==="skipped","Paused decoder published an image");
    await draw(a,small); checkPixels(left,160,120);
    a.pause();
    check(context.isContextLost(),"Last tile did not release GPU context");
    direct.pause();
    return {driver, decoder:!!decode, direct:canDirect, avc, submissionMs};
  }, process.env.CAMERA_RENDER_BENCH==="1");
  assert.deepEqual(errors,[]);
  console.log("PASS camera upload, orientation, downscaling, skips, pause, resume and fallback",result);
} finally {
  await browser.close();
}
