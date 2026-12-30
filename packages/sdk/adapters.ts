import type { Robot } from "./index";

export const capabilities = Object.freeze([
  "movement", "manipulation", "cameras", "navigation", "audio",
  "sensors", "battery", "diagnostics",
] as const);
export type Capability = (typeof capabilities)[number] | `${string}:${string}`;

/** Structural subset of the Studio runtime snapshot. No history or credentials required. */
export interface RobotSample {
  robotId: string;
  connection: {
    status: string;
    observationsFresh?: boolean;
    observationAgeSeconds: number | null;
    lastObservationAt?: number;
    observation?: {
      cameras: readonly { name: string; imageAvailable: boolean }[];
      telemetry: Record<string, unknown>;
    };
  } | null;
}

export interface RobotStatus {
  robotId: string;
  connected: boolean;
  fresh: boolean;
  battery: number | null;
  availableCameras: readonly string[];
}
export interface CameraFrame {
  robotId: string;
  camera: string;
  observedAt: number; // Unix milliseconds
  jpegBase64: string;
}

/** Supply a reader only after checking the current session's grant for this camera. */
export type CameraReader = (
  robotId: string,
  tool: "get_robot_camera",
  args: { camera: string },
  signal?: AbortSignal,
) => Promise<unknown>;

export interface RobotAdapter {
  readonly id: string;
  readonly models: readonly string[];
  readonly capabilities: readonly Capability[];
  readonly cameras: readonly string[];
  getStatus(robot: Robot, sample?: RobotSample | null): RobotStatus;
  getCamera?(robot: Robot, camera: string, read: CameraReader, signal?: AbortSignal): Promise<CameraFrame>;
}

const modelKey = (model: string) => model.trim().toLowerCase();
const validName = /^[a-z][a-z0-9._-]{0,79}$/;
const extension = /^[a-z][a-z0-9._-]{0,63}:[a-z][a-z0-9._-]{0,63}$/;

function distinct(values: readonly string[]) {
  return values.every(v => v.length > 0 && v.length <= 128) && new Set(values).size === values.length;
}

/** A registry belongs to one application. Unknown model names never select a fallback driver. */
export class AdapterRegistry {
  private readonly byModel = new Map<string, RobotAdapter>();
  private readonly ids = new Set<string>();

  register(adapter: RobotAdapter): () => void {
    const models = adapter.models.map(modelKey);
    if (!validName.test(adapter.id) || this.ids.has(adapter.id))
      throw new Error("Invalid or duplicate adapter ID");
    if (!models.length || !distinct(models) || models.some(m => this.byModel.has(m)))
      throw new Error("Invalid or duplicate robot model");
    if (!adapter.capabilities.length || !distinct(adapter.capabilities) ||
        adapter.capabilities.some(c => !(capabilities as readonly string[]).includes(c) && !extension.test(c)))
      throw new Error("Use standard or vendor-prefixed capabilities");
    if (!distinct(adapter.cameras) || adapter.cameras.some(c => !validName.test(c)) ||
        adapter.capabilities.includes("cameras") !== (adapter.cameras.length > 0) ||
        (adapter.cameras.length > 0) !== (typeof adapter.getCamera === "function"))
      throw new Error("Camera names and reader must match declared capabilities");
    const id = adapter.id;
    this.ids.add(id);
    for (const model of models) this.byModel.set(model, adapter);
    let registered = true;
    return () => {
      if (!registered) return;
      registered = false;
      this.ids.delete(id);
      for (const model of models) this.byModel.delete(model);
    };
  }

  resolve(robot: Pick<Robot, "model">): RobotAdapter | undefined {
    return this.byModel.get(modelKey(robot.model));
  }
}

function milliseconds(value: number) {
  return value < 1e11 ? value * 1000 : value;
}

function batteryPercent(value: unknown) {
  if (!value || typeof value !== "object") return null;
  const b = value as Record<string, unknown>;
  const percent = b.state_of_charge;
  return b.healthy !== false && b.enabled !== false && !b.error &&
    (b.age_s === undefined || (typeof b.age_s === "number" && b.age_s >= 0 && b.age_s < 15)) &&
    typeof percent === "number" && percent >= 0 && percent <= 100 ? percent : null;
}

/** Adapters using Studio's observation and camera wire format need only a definition. */
export function defineAdapter(definition: {
  id: string;
  models: readonly string[];
  capabilities: readonly Capability[];
  cameras?: readonly string[];
}): RobotAdapter {
  const cameras = Object.freeze([...(definition.cameras ?? [])]);
  const models = Object.freeze([...definition.models]);
  const reportsBattery = definition.capabilities.includes("battery");
  const keys = new Set(models.map(modelKey));
  function check(robot: Robot) {
    if (!robot.id || !keys.has(modelKey(robot.model))) throw new Error("Robot adapter mismatch");
  }
  const adapter: RobotAdapter = {
    id: definition.id,
    models,
    capabilities: Object.freeze([...definition.capabilities]),
    cameras,
    getStatus(robot, sample) {
      check(robot);
      const link = sample?.robotId === robot.id ? sample.connection : null;
      const connected = link?.status === "connected";
      const age = link?.observationAgeSeconds;
      const at = link?.lastObservationAt;
      const fresh = connected && link.observationsFresh !== false &&
        typeof age === "number" && age >= 0 && age < 1 &&
        (at == null || Math.abs(Date.now() - milliseconds(at)) < 1000);
      const observation = fresh ? link.observation : undefined;
      const availableCameras: string[] = [];
      if (observation) for (const entry of observation.cameras) {
        if (entry.imageAvailable === true && cameras.includes(entry.name)) availableCameras.push(entry.name);
      }
      return {
        robotId: robot.id, connected, fresh,
        battery: reportsBattery ? batteryPercent(observation?.telemetry.battery) : null,
        availableCameras,
      };
    },
  };
  if (cameras.length) {
    adapter.getCamera = async (robot, camera, read, signal) => {
      check(robot);
      if (!cameras.includes(camera)) throw new Error("Unknown camera");
      const id = robot.id;
      signal?.throwIfAborted();
      const frame = await read(id, "get_robot_camera", { camera }, signal) as Partial<CameraFrame> | null;
      signal?.throwIfAborted();
      if (frame?.camera !== camera || (frame.robotId !== undefined && frame.robotId !== id) ||
          typeof frame.observedAt !== "number" || !Number.isFinite(frame.observedAt) ||
          typeof frame.jpegBase64 !== "string" || !frame.jpegBase64 || frame.jpegBase64.length > 1_400_000)
        throw new Error("Invalid camera frame");
      const observedAt = milliseconds(frame.observedAt);
      if (Math.abs(Date.now() - observedAt) > 2000) throw new Error("Stale camera frame");
      return { robotId: id, camera, observedAt, jpegBase64: frame.jpegBase64 };
    };
  }
  return Object.freeze(adapter);
}

export const sourccey = defineAdapter({
  id: "sourccey",
  models: ["Sourccey"],
  capabilities: ["movement", "manipulation", "cameras", "audio", "sensors", "battery", "diagnostics"],
  cameras: ["front_left", "front_bottom", "front_right", "wrist_left", "wrist_right"],
});

export const studioAdapters = new AdapterRegistry();
studioAdapters.register(sourccey);
