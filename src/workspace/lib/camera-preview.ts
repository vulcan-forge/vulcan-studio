import { invoke, isTauri } from "@tauri-apps/api/core";
import { robotTool } from "./robot-runtime";
import { desktopInfo } from "./transport";

export type PreviewCursor = { afterSample: string; minIntervalMs: number };

type Preview = {
  // Only a native binary response can opt into the next-sample wait.
  event?: { sampleId: string; waitMs: number; clockErrorMs?: number; networkFps?: number; quiet?: boolean; stagesMs?: [number, number, number] };
  observedAt: number;
  frameId?: string;
  unchanged?: boolean;
  jpeg?: Uint8Array<ArrayBuffer>;
  video?: { bytes: Uint8Array<ArrayBuffer>; sampleId: string; previousMs: string };
  jpegBase64?: string;
};

const decoder = new TextDecoder();
// Cursor values are canonical u64 decimal strings. Avoid precision loss
// beyond 2^53 without allocating two BigInts on every frame.
function validId(value: unknown): value is string {
  return typeof value === "string" && /^(0|[1-9][0-9]{0,19})$/.test(value) &&
    (value.length < 20 || value <= "18446744073709551615");
}
function newer(id: string, after: string) {
  return id.length === after.length ? id > after : id.length > after.length;
}
export function parsePreview(packet: ArrayBuffer, camera: string, known?: string, afterSample?: string): Preview {
  const bytes = new Uint8Array(packet);
  // Current desktop replies place metadata after the JPEG to let the
  // decoder take ownership at offset zero. Older workers put JSON first.
  const annexB = bytes[0] === 0 && bytes[1] === 0 &&
    (bytes[2] === 1 || (bytes[2] === 0 && bytes[3] === 1));
  const payloadFirst = annexB || (bytes[0] === 255 && bytes[1] === 216);
  const offset = payloadFirst ? Math.max(0, bytes.length - 2049) : 0;
  const separator = payloadFirst ? bytes.subarray(offset).lastIndexOf(10) :
    bytes.subarray(0, 2048).indexOf(10);
  if (separator < 0) throw new Error("Missing preview metadata.");
  const end = offset + separator;
  const info = JSON.parse(decoder.decode(payloadFirst ? bytes.subarray(end+1) : bytes.subarray(0, end)));
  if (info?.camera !== camera || !Number.isFinite(info.observedAt) ||
      typeof info.frameId !== "string" || !/^[a-f0-9]{32}$/.test(info.frameId))
    throw new Error("Invalid camera metadata.");
  const frame = payloadFirst ? bytes.subarray(0, end) : bytes.subarray(end + 1);
  const metadata: Preview = {observedAt: info.observedAt, frameId: info.frameId};
  if (info.eventDriven === true) {
    // An identical JPEG may represent a new capture. Advance by capture
    // sequence, independently of whether another decode is needed.
    if (!validId(info.sampleId) || (afterSample !== undefined && !newer(info.sampleId, afterSample)) ||
        !Number.isFinite(info.waitMs) || info.waitMs < 0)
      throw new Error("Invalid camera sample.");
    metadata.event = {sampleId: info.sampleId, waitMs: info.waitMs};
    if (Array.isArray(info.stagesMs) && info.stagesMs.length === 3 &&
        info.stagesMs.every((v: unknown) => typeof v === "number" && v >= 0 && v < 500))
      metadata.event.stagesMs = info.stagesMs;
    if (typeof info.quiet === "boolean") metadata.event.quiet = info.quiet;
    if (Number.isFinite(info.clockErrorMs) && info.clockErrorMs >= 0)
      metadata.event.clockErrorMs = info.clockErrorMs;
    if (Number.isInteger(info.networkFps) && info.networkFps >= 1 && info.networkFps <= 15)
      metadata.event.networkFps = info.networkFps;
  }
  if (annexB || info.previousMs !== undefined) {
    if (!annexB || !metadata.event || info.unchanged || frame.length < 5 || frame.length > 262144 ||
        !validId(info.previousMs) || !newer(metadata.event.sampleId, info.previousMs))
      throw new Error("Invalid H.264 preview.");
    return {...metadata, video: {bytes:frame, sampleId:metadata.event.sampleId, previousMs:info.previousMs}};
  }
  if (info.unchanged === true) {
    if (frame.length || info.frameId !== known) throw new Error("Unmatched camera frame.");
    return {...metadata, unchanged: true};
  }
  if (frame.length < 4 || frame.length > 1024 * 1024 ||
      frame[0] !== 255 || frame[1] !== 216 || frame.at(-2) !== 255 || frame.at(-1) !== 217)
    throw new Error("Invalid preview JPEG.");
  // Keep the bounded IPC subview. Only the image fallback needs a Blob.
  return {...metadata, jpeg: frame};
}

// Cache only the desktop capability. No socket token or image is shared.
let binaryAvailable: Promise<boolean> | undefined;
export async function readPreview(robotId: string, camera: string, known: string | undefined,
                                  still: boolean, signal: AbortSignal, targetFps?: number,
                                  cursor?: PreviewCursor, h264 = false): Promise<Preview> {
  signal.throwIfAborted();
  const desktop = !still && isTauri();
  if (desktop && await (binaryAvailable ??= desktopInfo().then(info => info.binaryPreview === true).catch(() => false))) {
    signal.throwIfAborted();
    try {
      const packet = await invoke<ArrayBuffer>("workspace_camera_frame", {
        robotId, camera, ifFrameId: known ?? "initial", targetFps, h264,
        afterSample: cursor?.afterSample, minIntervalMs: cursor?.minIntervalMs ?? 0,
      });
      signal.throwIfAborted();
      return parsePreview(packet, camera, known, cursor?.afterSample);
    } catch (error) {
      // Only a legacy worker may fall back. Never retry a denied or stale read.
      if (error !== "Binary preview unavailable") throw error;
      binaryAvailable = Promise.resolve(false);
    }
  }
  const {observedAt, frameId, unchanged, jpegBase64} = await robotTool<Preview>(robotId, "get_robot_camera", {
    camera, ...(desktop ? {if_frame_id: known ?? "initial"} : {}),
  }, signal);
  return {observedAt, frameId, unchanged, jpegBase64};
}

// Waiting for a capture is idle time, not transfer or decode work. Charging
// that interval to the pacer would make slow sources progressively slower.
export function previewLoadMs(elapsedMs: number, waitMs = 0) {
  return Math.max(0, elapsedMs - waitMs);
}

// Native observation times use the desktop clock. Re-check at
// presentation, since a frame can expire while in IPC or being decoded.
export function currentPreview(observedAt: number, lastShown: number, nowMs: number, clockErrorMs = 0) {
  const age = nowMs - observedAt * 1000;
  return Number.isFinite(age) && age >= -50 && clockErrorMs >= 0 && age + clockErrorMs < 500 && observedAt >= lastShown;
}

// Divide the existing frame and byte budgets only among visible live feeds.
// A pinned feed gets four shares, with a 15 FPS cap and the remainder
// distributed evenly. Hiding the pinned tile releases its whole share.
let visibleFeeds = 0;
let pinnedFeeds = 0;
let quietFeeds = 0;

// Compare a small, local sample with the last change, so gradual movement
// accumulates. Ignore isolated noisy pixels and small exposure fluctuations.
export function sceneActivity() {
  let reference: Uint8ClampedArray | undefined;
  let since: number | undefined;
  return {
    reset() { reference = since = undefined; },
    quiet(pixels: Uint8ClampedArray | undefined, now: number) {
      if (pixels) {
        let changed = 0;
        if (reference) {
          for (let i = 0; i < pixels.length; i += 4) {
            const delta = Math.abs(pixels[i]! - reference[i]!) +
              Math.abs(pixels[i+1]! - reference[i+1]!) +
              Math.abs(pixels[i+2]! - reference[i+2]!);
            if (delta > 60 && ++changed >= 6) break;
          }
        }
        if (!reference || changed >= 6) {
          reference = pixels;
          since = now;
        }
      }
      since ??= now;
      return now - since >= 2000;
    },
  };
}

export function previewPacer() {
  let visible = false;
  let pinned = false;
  let quiet = false;
  const scene = sceneActivity();
  let sampler: CanvasRenderingContext2D | null | undefined;
  let nextCheck = 0;
  let fps = 4;
  let frameBytes = 0;
  let loadLimit = 15;
  function setQuiet(next: boolean) {
    if (quiet === next) return;
    if (visible && !pinned) quietFeeds += next ? 1 : -1;
    quiet = next;
  }
  function resetScene() {
    setQuiet(false);
    scene.reset();
    nextCheck = 0;
  }
  function shareOfBudget() {
    const feeds = Math.max(1, visibleFeeds);
    const main = Math.min(15 / 24, 4 / (feeds + 3 * pinnedFeeds));
    const ordinary = Math.max(1, feeds - pinnedFeeds);
    const remaining = 1 - pinnedFeeds * main;
    const low = Math.min(2 / 24, remaining / ordinary);
    return pinned && visible ? main : quiet && feeds > 1 ? low :
      (remaining - quietFeeds * low) / Math.max(1, ordinary - quietFeeds);
  }
  function workLimit(share: number) {
    return Math.min(6 * 1024 * 1024 * share / Math.max(1, frameBytes), loadLimit);
  }
  function ceiling(share = shareOfBudget()) {
    return Math.min(15, 24 * share, workLimit(share));
  }
  return {
    visible(next: boolean) {
      if (visible === next) return;
      resetScene();
      visible = next;
      visibleFeeds += next ? 1 : -1;
      if (pinned) pinnedFeeds += next ? 1 : -1;
      fps = 4;
      loadLimit = 15;
      if (!visible) sampler = undefined;
    },
    prioritize(next: boolean) {
      if (pinned === next) return;
      resetScene();
      pinned = next;
      if (visible) pinnedFeeds += next ? 1 : -1;
    },
    resetScene,
    activity() { return pinned ? "Pinned" : quiet ? "Quiet" : "Normal"; },
    // Sample the already decoded source, never the WebGL framebuffer.
    // A failed or forbidden readback leaves normal rate allocation intact.
    sample(source: CanvasImageSource) {
      if (!visible || pinned || sampler === null) return;
      if (visibleFeeds < 2) { resetScene(); return; }
      const now = performance.now();
      if (now < nextCheck) return;
      nextCheck = now + 450;
      try {
        if (!sampler) {
          const canvas = document.createElement("canvas");
          canvas.width = 16;
          canvas.height = 12;
          sampler = canvas.getContext("2d", {willReadFrequently:true});
        }
        if (!sampler) { resetScene(); return; }
        sampler.drawImage(source, 0, 0, 16, 12);
        setQuiet(scene.quiet(sampler.getImageData(0, 0, 16, 12).data, now));
      } catch {
        sampler = null;
        resetScene();
      }
    },
    targetFps() {
      return Math.max(1, Math.round(ceiling()));
    },
    delay(elapsedMs: number, bytes: number, unchanged: boolean, nativeQuiet?: boolean, sourcePaced = false) {
      if (nativeQuiet !== undefined) {
        setQuiet(nativeQuiet && visible && !pinned && visibleFeeds > 1);
      } else if (unchanged && visible && !pinned && visibleFeeds > 1)
        setQuiet(scene.quiet(undefined, performance.now()));
      if (bytes > 0) frameBytes = bytes;
      // Leave at least 40% of the period free for controls and UI work.
      loadLimit = 600 / Math.max(1, elapsedMs);
      const share = shareOfBudget();
      const backoff = unchanged && !(sourcePaced && pinned);
      fps = Math.min(ceiling(share), backoff ? Math.max(2, fps * .7) : fps + 1);
      // Kiosk already meters native samples. Arm the next-sample wait
      // early to absorb capture jitter without polling or letting bursts
      // bypass the local byte and decode limits.
      const period = sourcePaced && !backoff
        ? Math.max((pinned ? 200 : 400) / fps, 1000 / workLimit(share))
        : 1000 / fps;
      return Math.max(1, Math.ceil(period - elapsedMs));
    },
  };
}
