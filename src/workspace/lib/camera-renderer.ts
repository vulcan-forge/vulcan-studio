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

// A failed capability check or context loss falls back to the normal image
// path. WebCodecs selects the platform JPEG decoder, which may run on CPU.
export function previewRenderer(canvas: HTMLCanvasElement) {
  let destination: ImageBitmapRenderingContext | null = null;
  let surface: typeof shared;
  let decoder: ImageDecoder | undefined;
  let disabled = false;

  function pause() {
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
    async draw(bytes: Uint8Array<ArrayBuffer>, obsolete: () => boolean): Promise<"shown" | "skipped" | "fallback"> {
      if (disabled || unavailable) return "fallback";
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
        if (typeof ImageDecoder !== "undefined") {
          decoder = new ImageDecoder({type:"image/jpeg", data:bytes, preferAnimation:false});
          frame = (await decoder.decode()).image;
        } else {
          frame = await createImageBitmap(new Blob([bytes], {type:"image/jpeg"}));
        }
        if (!surface || obsolete()) return "skipped";
        const bitmap = surface.render(frame);
        try {
          if (obsolete()) return "skipped";
          if (canvas.width !== bitmap.width) canvas.width = bitmap.width;
          if (canvas.height !== bitmap.height) canvas.height = bitmap.height;
          destination.transferFromImageBitmap(bitmap);
          return "shown";
        } finally {
          bitmap.close();
        }
      } catch {
        if (obsolete()) return "skipped";
        disabled = true;
        pause();
        return "fallback";
      } finally {
        frame?.close();
        decoder?.close();
        decoder = undefined;
      }
    },
  };
}
