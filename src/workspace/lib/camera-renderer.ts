// One WebGL context per window. Each tile owns just its last presented
// bitmap, and holds at most one decoded frame during an asynchronous read.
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

// Video is negotiated only after a working WebGL JPEG and an affirmative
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
  let failed = false;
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
      if (failed || typeof VideoDecoder === "undefined" || typeof EncodedVideoChunk === "undefined")
        return false;
      if (!supported && !probing) {
        probing = true;
        avcCheck ??= VideoDecoder.isConfigSupported(avcConfig)
          .then(r => r.supported === true).catch(() => false);
        void avcCheck.then(ok => {supported = ok; failed = !ok; probing = false;});
      }
      return supported;
    },
    async decode(bytes: Uint8Array<ArrayBuffer>, sample: VideoSample) {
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
            error() { if (codec === active) { failed = true; close(); } },
          });
          codec = active;
          active.configure(avcConfig);
        }
        const chunk = new EncodedVideoChunk({type:key ? "key" : "delta",
          timestamp:Number(sample.sampleId)*1000, data:bytes});
        const active = codec;
        const frame = await new Promise<VideoFrame | undefined>((resolve, reject) => {
          const timer = setTimeout(() => pending?.(), 180);
          pending = image => { clearTimeout(timer); pending = undefined; resolve(image); };
          try { active.decode(chunk); }
          catch (error) { clearTimeout(timer); pending = undefined; reject(error); }
        });
        if (!frame || frame.displayWidth !== 320 || frame.displayHeight !== 240) {
          frame?.close();
          if (codec === active) failed = true;
          close();
          return;
        }
        previous = sample.sampleId;
        return frame;
      } catch {
        failed = true;
        close();
      }
    },
  };
}

// A failed capability check or context loss falls back to the normal image
// path. WebCodecs selects the platform JPEG decoder, which may run on CPU.
export function previewRenderer(canvas: HTMLCanvasElement) {
  let destination: ImageBitmapRenderingContext | null = null;
  let surface: typeof shared;
  let decoder: ImageDecoder | undefined;
  let retryAt = 0;
  let bitmapOnly = false;
  let path = "Image";
  const video = videoStream();

  function pause() {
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
      if (rate < 8 || !surface) {
        video.close();
        return false;
      }
      return video.available();
    },
    async draw(bytes: Uint8Array<ArrayBuffer>, obsolete: () => boolean,
               sample?: (frame: CanvasImageSource) => void, owned = false, coded?: VideoSample):
               Promise<"shown" | "skipped" | "fallback" | "retry"> {
      path = "Image";
      if (performance.now() < retryAt || unavailable) return coded ? "retry" : "fallback";
      let frame: VideoFrame | ImageBitmap | undefined;
      try {
        destination ??= canvas.getContext("bitmaprenderer", {alpha:false});
        if (!destination) throw Error("Bitmap presentation unavailable");
        if (!surface) {
          shared ??= createSurface();
          if (!shared) {
            unavailable = true;
            return "fallback";
          }
          surface = shared;
          surface.users++;
        }
        if (coded) {
          frame = await video.decode(bytes, coded);
          if (!frame) return !surface || obsolete() ? "skipped" : "retry";
        } else if (!bitmapOnly && typeof ImageDecoder !== "undefined") {
          try {
            // Only the live IPC packet is disposable. Preserve the JPEG
            // subview's offset and never detach a caller's borrowed buffer.
            decoder = new ImageDecoder({type:"image/jpeg", data:bytes, preferAnimation:false,
              transfer: owned && bytes.byteOffset === 0 ? [bytes.buffer] : undefined});
            frame = (await decoder.decode()).image;
          } catch {
            if (!surface || obsolete()) return "skipped";
            decoder?.close();
            decoder = undefined;
            bitmapOnly = true;
            if (!bytes.byteLength) return "retry";
          }
        }
        if (!frame) {
          frame = await createImageBitmap(new Blob([bytes], {type:"image/jpeg"}));
        }
        if (!surface || obsolete()) return "skipped";
        sample?.(frame);
        const bitmap = surface.render(frame);
        try {
          if (obsolete()) return "skipped";
          if (canvas.width !== bitmap.width) canvas.width = bitmap.width;
          if (canvas.height !== bitmap.height) canvas.height = bitmap.height;
          destination.transferFromImageBitmap(bitmap);
          path = coded ? "WebGL · H.264" : decoder ? "WebGL · WebCodecs" : "WebGL · Bitmap";
          return "shown";
        } finally {
          bitmap.close();
        }
      } catch {
        if (obsolete()) return "skipped";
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
