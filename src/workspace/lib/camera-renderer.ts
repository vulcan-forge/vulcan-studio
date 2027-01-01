// The compatibility path shares one WebGL context across all visible tiles.
// Native WebCodecs surfaces present directly without allocating this context.
// No renderer, GPU query or codec is initialized during Studio startup.
function createSurface() {
  if (typeof OffscreenCanvas === "undefined") return;
  const surface = new OffscreenCanvas(1, 1);
  const gl = surface.getContext("webgl2", {
    antialias: false, alpha: false, depth: false, stencil: false,
    failIfMajorPerformanceCaveat: true,
  });
  if (!gl) return;
  const lose = () => gl.getExtension("WEBGL_lose_context")?.loseContext();
  // Some WebViews still expose software GL even with the caveat flag.
  const info = gl.getExtension("WEBGL_debug_renderer_info");
  if (info && /swiftshader|llvmpipe|software rasterizer|basic render driver/i.test(
    gl.getParameter(info.UNMASKED_RENDERER_WEBGL))) {
    lose();
    return;
  }
  const texture = gl.createTexture();
  const source = gl.createFramebuffer();
  if (!texture || !source) {
    lose();
    return;
  }
  gl.bindTexture(gl.TEXTURE_2D, texture);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
  gl.bindFramebuffer(gl.READ_FRAMEBUFFER, source);
  gl.framebufferTexture2D(gl.READ_FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, texture, 0);
  let width = 0, height = 0;
  return {
    users: 0,
    render(frame: VideoFrame | ImageBitmap) {
      const w = "displayWidth" in frame ? frame.displayWidth : frame.width;
      const h = "displayHeight" in frame ? frame.displayHeight : frame.height;
      if (!w || !h || w * h > 4096 * 2160 || gl.isContextLost()) throw Error("Unavailable preview surface");
      const resize = w !== width || h !== height;
      if (resize) {
        surface.width = w;
        surface.height = h;
        gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, gl.RGBA, gl.UNSIGNED_BYTE, frame);
      } else {
        gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, gl.RGBA, gl.UNSIGNED_BYTE, frame);
      }
      // Match top-left camera coordinates without a CPU-side readback or flip.
      gl.blitFramebuffer(0, 0, w, h, 0, h, w, 0, gl.COLOR_BUFFER_BIT, gl.NEAREST);
      if ((resize && gl.getError() !== gl.NO_ERROR) || gl.isContextLost()) throw Error("Preview upload failed");
      width = w;
      height = h;
      return surface.transferToImageBitmap();
    },
    release() {
      gl.deleteTexture(texture);
      gl.deleteFramebuffer(source);
      lose();
    },
  };
}

let shared: ReturnType<typeof createSurface>;
let unavailable = false;

// Video is negotiated only after a working JPEG surface and an affirmative
// platform capability check. Annex B keeps the SPS and PPS with each IDR.
const avcConfig: VideoDecoderConfig = {
  codec: "avc1.42E01F", codedWidth:320, codedHeight:240,
  hardwareAcceleration:"prefer-hardware", optimizeForLatency:true,
};
let avcCheck: Promise<boolean> | undefined;
type VideoSample = {sampleId: string; previousMs: string};

// Keep one decoder for successive inter-predicted frames and no queue.
// If a sample was superseded, wait for an IDR instead of decoding a broken
// reference chain. Original JPEGs continue independently in between.
function videoStream() {
  let codec: VideoDecoder | undefined;
  let previous: string | undefined;
  let pending: ((frame?: VideoFrame) => void) | undefined;
  let supported = false;
  let probing = false;
  let unsupported = false;
  let retryAfter = 0;
  let retryDelay = 1000;
  // Temporary driver or decoder failures release the stream for JPEG.
  // A later high-rate read can renegotiate without a new tile or timer.
  function retry() {
    retryAfter = performance.now() + retryDelay;
    retryDelay = Math.min(16000, retryDelay * 2);
    close();
  }
  function close() {
    supported = false;
    previous = undefined;
    if (codec && codec.state !== "closed") codec.close();
    codec = undefined;
    pending?.();
  }
  return {
    close,
    available() {
      if (unsupported || performance.now() < retryAfter || typeof VideoDecoder === "undefined" || typeof EncodedVideoChunk === "undefined")
        return false;
      if (!supported && !probing) {
        probing = true;
        avcCheck ??= VideoDecoder.isConfigSupported(avcConfig)
          .then(r => r.supported === true).catch(() => false);
        void avcCheck.then(ok => {supported = ok; unsupported = !ok; probing = false;});
      }
      return supported;
    },
    async decode(bytes: Uint8Array<ArrayBuffer>, sample: VideoSample, owned: boolean) {
      const key = sample.previousMs === "0";
      if (!key && sample.previousMs !== previous) return;
      try {
        if (!codec || codec.state === "closed") {
          if (!key) return;
          const active = new VideoDecoder({
            output(frame) {
              if (codec === active && pending) pending(frame);
              else frame.close();
            },
            error() { if (codec === active) retry(); },
          });
          codec = active;
          active.configure(avcConfig);
        }
        // IPC buffers are disposable and begin at offset zero. Browsers
        // without chunk transfer support ignore the optional transfer list.
        const input: EncodedVideoChunkInit & {transfer?: ArrayBuffer[]} = {
          type:key ? "key" : "delta", timestamp:Math.round(performance.now()*1000), data:bytes,
        };
        if (owned && bytes.byteOffset === 0) input.transfer = [bytes.buffer];
        const chunk = new EncodedVideoChunk(input);
        const active = codec;
        const frame = await new Promise<VideoFrame | undefined>((resolve, reject) => {
          const timer = setTimeout(() => pending?.(), 180);
          pending = image => { clearTimeout(timer); pending = undefined; resolve(image); };
          try { active.decode(chunk); }
          catch (error) { clearTimeout(timer); pending = undefined; reject(error); }
        });
        // Each negotiated profile starts with a self-contained IDR. Keep
        // the decoder warm across resolution changes, accepting only 4:3 profiles.
        if (!frame || !((frame.displayWidth === 320 && frame.displayHeight === 240) ||
            (frame.displayWidth === 240 && frame.displayHeight === 180) ||
            (frame.displayWidth === 160 && frame.displayHeight === 120))) {
          frame?.close();
          if (codec === active) retry();
          return;
        }
        retryDelay = 1000;
        previous = sample.sampleId;
        return frame;
      } catch {
        retry();
      }
    },
  };
}

// A failed capability check or context loss falls back to the normal image
// path. WebCodecs selects the platform JPEG decoder, which may run on CPU.
export function previewRenderer(canvas: HTMLCanvasElement) {
  let direct: CanvasRenderingContext2D | null = null;
  let destination: ImageBitmapRenderingContext | null = null;
  let active = false;
  let generation = 0;
  let surface: typeof shared;
  let decoder: ImageDecoder | undefined;
  let retryAt = 0;
  let bitmapOnly = false;
  let path = "Image";
  const video = videoStream();

  function pause() {
    active = false;
    generation++;
    video.close();
    decoder?.close();
    decoder = undefined;
    if (surface && --surface.users === 0) {
      surface.release();
      shared = undefined;
    }
    surface = undefined;
  }

  return {
    pause,
    path: () => path,
    requestVideo(rate: number) {
      if (rate < 8 || !active) {
        video.close();
        return false;
      }
      return video.available();
    },
    async draw(bytes: Uint8Array<ArrayBuffer>, obsolete: () => boolean,
               sample?: (frame: CanvasImageSource) => void, owned = false, coded?: VideoSample):
               Promise<"shown" | "skipped" | "fallback" | "retry"> {
      if (obsolete()) return "skipped";
      path = "Image";
      if (performance.now() < retryAt) return coded ? "retry" : "fallback";
      const issued = generation;
      const cancelled = () => issued !== generation || obsolete();
      let frame: VideoFrame | ImageBitmap | undefined;
      try {
        // Keep synchronization and opaque native resolution. A write-only
        // canvas lets the browser composite a VideoFrame directly without
        // our own RGBA texture upload, framebuffer blit or bitmap transfer.
        if (!direct && !destination && typeof ImageDecoder !== "undefined" &&
            typeof VideoFrame !== "undefined" && typeof CanvasRenderingContext2D !== "undefined" &&
            typeof CanvasRenderingContext2D.prototype.isContextLost === "function") {
          direct = canvas.getContext("2d", {alpha:false, willReadFrequently:false, desynchronized:true});
        }
        if (direct) {
          if (direct.isContextLost()) return coded ? "retry" : "fallback";
        } else if (!surface) {
          if (unavailable) return coded ? "retry" : "fallback";
          destination ??= canvas.getContext("bitmaprenderer", {alpha:false});
          if (!destination) throw Error("Bitmap presentation unavailable");
          shared ??= createSurface();
          if (!shared) {
            unavailable = true;
            return coded ? "retry" : "fallback";
          }
          surface = shared;
          surface.users++;
        }
        if (coded) {
          frame = await video.decode(bytes, coded, owned);
          if (!frame) return cancelled() ? "skipped" : "retry";
        } else if (!bitmapOnly && typeof ImageDecoder !== "undefined") {
          try {
            // Only the live IPC packet is disposable. Preserve the JPEG
            // subview's offset and never detach a caller's borrowed buffer.
            decoder = new ImageDecoder({type:"image/jpeg", data:bytes, preferAnimation:false,
              transfer: owned && bytes.byteOffset === 0 ? [bytes.buffer] : undefined});
            frame = (await decoder.decode()).image;
          } catch {
            if (cancelled()) return "skipped";
            decoder?.close();
            decoder = undefined;
            bitmapOnly = true;
            if (!bytes.byteLength) return "retry";
          }
        }
        if (!frame) {
          frame = await createImageBitmap(new Blob([bytes], {type:"image/jpeg"}));
        }
        if (cancelled()) return "skipped";
        const kind = coded ? "H.264" : decoder ? "WebCodecs" : "Bitmap";
        if (direct) {
          const w = "displayWidth" in frame ? frame.displayWidth : frame.width;
          const h = "displayHeight" in frame ? frame.displayHeight : frame.height;
          if (!w || !h || w * h > 4096 * 2160 || direct.isContextLost())
            throw Error("Unavailable camera canvas");
          if (canvas.width !== w) canvas.width = w;
          if (canvas.height !== h) canvas.height = h;
          direct.drawImage(frame, 0, 0);
          path = "Direct · " + kind;
        } else if (surface && destination) {
          const bitmap = surface.render(frame);
          try {
            if (cancelled()) return "skipped";
            if (canvas.width !== bitmap.width) canvas.width = bitmap.width;
            if (canvas.height !== bitmap.height) canvas.height = bitmap.height;
            destination.transferFromImageBitmap(bitmap);
            path = "WebGL · " + kind;
          } finally {
            bitmap.close();
          }
        } else return "skipped";
        active = true;
        // Scene analysis never reads back the presentation canvas.
        sample?.(frame);
        return "shown";
      } catch {
        if (cancelled()) return "skipped";
        retryAt = performance.now() + 10000;
        pause();
        // A context loss after transfer cannot reuse the detached JPEG.
        return bytes.byteLength && !coded ? "fallback" : "retry";
      } finally {
        frame?.close();
        decoder?.close();
        decoder = undefined;
      }
    },
  };
}
