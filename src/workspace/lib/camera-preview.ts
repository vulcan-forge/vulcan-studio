import { invoke, isTauri } from "@tauri-apps/api/core";
import { robotTool } from "./robot-runtime";
import { desktopInfo } from "./transport";

export type PreviewCursor = { afterSample: string; minIntervalMs: number };

type Preview = {
  // Only a native binary response can opt into the next-sample wait.
  event?: { sampleId: string; waitMs: number; clockErrorMs?: number };
  observedAt: number;
  frameId?: string;
  unchanged?: boolean;
  jpeg?: Uint8Array<ArrayBuffer>;
  jpegBase64?: string;
};

const decoder = new TextDecoder();
export function parsePreview(packet: ArrayBuffer, camera: string, known?: string, afterSample?: string): Preview {
  const bytes = new Uint8Array(packet);
  const end = bytes.subarray(0, 2048).indexOf(10);
  if (end <= 0) throw new Error("Missing preview metadata.");
  const info = JSON.parse(decoder.decode(bytes.subarray(0, end)));
  if (info?.camera !== camera || !Number.isFinite(info.observedAt) ||
      typeof info.frameId !== "string" || !/^[a-f0-9]{32}$/.test(info.frameId))
    throw new Error("Invalid camera metadata.");
  const frame = bytes.subarray(end + 1);
  const metadata: Preview = {observedAt: info.observedAt, frameId: info.frameId};
  if (info.eventDriven === true) {
    // An identical JPEG may represent a new capture. Advance by capture
    // sequence, independently of whether another decode is needed.
    if (typeof info.sampleId !== "string" || !/^[0-9]{1,20}$/.test(info.sampleId) ||
        info.sampleId === afterSample || !Number.isFinite(info.waitMs) || info.waitMs < 0)
      throw new Error("Invalid camera sample.");
    metadata.event = {sampleId: info.sampleId, waitMs: info.waitMs};
    if (Number.isFinite(info.clockErrorMs) && info.clockErrorMs >= 0)
      metadata.event.clockErrorMs = info.clockErrorMs;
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
                                  cursor?: PreviewCursor): Promise<Preview> {
  signal.throwIfAborted();
  const desktop = !still && isTauri();
  if (desktop && await (binaryAvailable ??= desktopInfo().then(info => info.binaryPreview === true).catch(() => false))) {
    signal.throwIfAborted();
    try {
      const packet = await invoke<ArrayBuffer>("workspace_camera_frame", {
        robotId, camera, ifFrameId: known ?? "initial", targetFps,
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
export function currentPreview(observedAt: number, lastShown: number, nowMs: number) {
  const age = nowMs - observedAt * 1000;
  return Number.isFinite(age) && age >= -50 && age < 500 && observedAt >= lastShown;
}

// Divide the existing frame and byte budgets only among visible live feeds.
// A pinned feed gets four shares, with a 15 FPS cap and the remainder
// distributed evenly. Hiding the pinned tile releases its whole share.
let visibleFeeds = 0;
let pinnedFeeds = 0;
export function previewPacer() {
  let visible = false;
  let pinned = false;
  let fps = 4;
  let frameBytes = 0;
  let loadLimit = 15;
  function ceiling() {
    const feeds = Math.max(1, visibleFeeds);
    const main = Math.min(15 / 24, 4 / (feeds + 3 * pinnedFeeds));
    const share = pinned && visible ? main :
      (1 - pinnedFeeds * main) / Math.max(1, feeds - pinnedFeeds);
    return Math.min(15, 24 * share, 6 * 1024 * 1024 * share / Math.max(1, frameBytes), loadLimit);
  }
  return {
    visible(next: boolean) {
      if (visible === next) return;
      visible = next;
      visibleFeeds += next ? 1 : -1;
      if (pinned) pinnedFeeds += next ? 1 : -1;
      fps = 4;
    },
    prioritize(next: boolean) {
      if (pinned === next) return;
      pinned = next;
      if (visible) pinnedFeeds += next ? 1 : -1;
    },
    targetFps() {
      return Math.max(1, Math.round(ceiling()));
    },
    delay(elapsedMs: number, bytes: number, unchanged: boolean) {
      if (bytes > 0) frameBytes = bytes;
      // Leave at least 40% of the period free for controls and UI work.
      loadLimit = 600 / Math.max(1, elapsedMs);
      fps = Math.min(ceiling(), unchanged ? Math.max(2, fps * .7) : fps + 1);
      return Math.max(1, Math.ceil(1000 / fps - elapsedMs));
    },
  };
}
