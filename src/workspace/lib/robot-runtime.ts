import { robotToolRequest } from "./transport";
export type RobotEvent = { id: string; at: number; operation: string; status: string; detail: unknown };
export type RobotConnection = {
  ipAddress: string; status: string; commandsEnabled: boolean; commandPort: number; observationPort: number;
  jointStreaming?: boolean; jointTargets?: boolean; jointWaypoints?: boolean; linkEpoch?: string; transportEpoch?: string; commandReady?: boolean; observationsFresh?: boolean; observationReady?: boolean;
  connectedAt?: number;
  lastInterruption?: {channel:string; reason:string; at:number; number:number; gapMs?:number};
  protocolVersion: number | null; observationsReceived: number; observationAgeSeconds: number | null; lastObservationAt?: number;
  hostControl?: {studio_enabled?:boolean; studio_parts?:string[]; log?: {at:number;event:string}[]; actions_enabled?: boolean; owner?: string | null; drivers?: Record<string,string>; error?: string};
  control?: { active: boolean; operation: string | null };
  observation?: { state: Record<string, number>; cameras: { name: string; imageAvailable: boolean; jpegBytes: number }[]; telemetry: Record<string, unknown>; packetBytes: number };
};
export type RobotSnapshot = { robotId: string; connection: RobotConnection | null; executionTransport: boolean; activeOperation: string | null; actions: RobotEvent[]; events: RobotEvent[] };
export async function robotTool<T = unknown>(robotId: string, name: string, args: Record<string, unknown> = {}, signal?: AbortSignal): Promise<T> {
  const { ok, data } = await robotToolRequest({ name, arguments: { ...args, robot_id: robotId } }, signal);
  const error = (data as { error?: string } | null)?.error;
  if (!ok || error) throw new Error(error || "Robot operation failed.");
  return data as T;
}
