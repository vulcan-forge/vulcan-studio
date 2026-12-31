// Run with node tests/workspace/camera-renderer.test.mjs. All requests are
// intercepted locally. No robot, system camera, built export or server needed.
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
  const result = await page.evaluate(async () => {
    const check = (ok, msg) => { if (!ok) throw Error(msg); };
    const canvas = () => document.createElement("canvas");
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
    check(await unsupported.previewRenderer(canvas()).draw(full,always)==="fallback","Missing image fallback");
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
    const left=canvas(), right=canvas();
    const a=previewRenderer(left), b=previewRenderer(right);
    const draw=async (target, bytes) => check(await target.draw(bytes,always)==="shown","GPU upload failed");
    await draw(a,full); checkPixels(left,320,240);
    const renderer=ext.call(context,"WEBGL_debug_renderer_info");
    const driver=renderer?context.getParameter(renderer.UNMASKED_RENDERER_WEBGL):"unreported";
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
        a.requestVideo(12);
        for(let i=0;i<50 && !a.requestVideo(12);i++)await new Promise(r=>setTimeout(r,10));
        check(a.requestVideo(12),"Hardware capability ignored");
        const coded=async(i,previousMs)=>a.draw(packets[i].bytes,always,undefined,true,
          {sampleId:String(i+1),previousMs});
        check(await coded(0,"0")==="shown" && a.path()==="WebGL · H.264","IDR failed");
        checkPixels(left,320,240);
        check(await coded(1,packets[1].key?"0":"1")==="shown","Second sample failed");
        check(await coded(1,"9")==="retry","Missing reference was decoded");
        check(await coded(2,"0")==="shown","Resync failed");
        checkPixels(left,320,240);
        check(!a.requestVideo(4),"Quiet tile retained coded demand");
        await draw(a,full);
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
      const bad=previewRenderer(canvas());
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
    return {driver, decoder:!!decode,avc};
  });
  assert.deepEqual(errors,[]);
  console.log("PASS camera upload, orientation, downscaling, skips, pause, resume and fallback",result);
} finally {
  await browser.close();
}
