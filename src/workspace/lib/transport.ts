import { invoke, isTauri } from "@tauri-apps/api/core";

type WorkspaceInfo = { binaryPreview?: boolean; staging?: boolean; origin: string; endpoint: string; socketEndpoint: string };
// Concurrent startup consumers share one IPC request. Re-read on later
// connections so a socket token is never cached across reconnects.
let pendingInfo: Promise<WorkspaceInfo> | undefined;
export const desktopInfo = () => pendingInfo ??= invoke<WorkspaceInfo>("workspace_info")
  .finally(() => { pendingInfo = undefined; });

type WorkspaceResult = { ok: boolean; data: unknown };

function nativeRequest(area: string, action: string, body: unknown, signal?: AbortSignal | null) {
  signal?.throwIfAborted();
  const operation = invoke<WorkspaceResult>("workspace_request", { area, action, body });
  if (!signal) return operation;
  // Cancellation still reaches the Rust adapter through the explicit cancel action.
  return new Promise<WorkspaceResult>((resolve, reject) => {
    const abort = () => reject(signal.reason ?? new DOMException("Response stopped", "AbortError"));
    signal.addEventListener("abort", abort, { once: true });
    operation.then(resolve, reject).finally(() => signal.removeEventListener("abort", abort));
  });
}

/** Camera and telemetry IPC results are already decoded. Avoid copying them through an HTTP body. */
export async function robotToolRequest(body: { name: string; arguments: Record<string, unknown> }, signal?: AbortSignal): Promise<WorkspaceResult> {
  if (isTauri()) return nativeRequest("robots", "tool", body, signal);
  const response = await fetch("/api/robots/tool", {
    method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body), signal,
  });
  return { ok: response.ok, data: await response.json() };
}

/** The static Tauri bundle has no Next API server. All credentials go through native IPC. */
type JsonReply = Pick<Response, "ok" | "status" | "json">;
export async function workspaceFetch(input: string, init?: RequestInit): Promise<JsonReply> {
  if (!isTauri()) return fetch(input, init);
  const match = /^\/api\/(ai|robots|camera)\/([a-z]+)$/.exec(input);
  if (!match) throw new Error("Unknown workspace request.");
  init?.signal?.throwIfAborted();
  const result = await nativeRequest(match[1]!, match[2]!,
    typeof init?.body === "string" ? JSON.parse(init.body) : null, init?.signal);
  // IPC already delivered a decoded value. Keep the JSON interface used by
  // browser clients without allocating a second copy of images and chat data.
  return { ok: result.ok, status: result.ok ? 200 : 400, json: async () => result.data };
}

export async function socketEndpoint(endpoint: string): Promise<string> {
  if (!isTauri()) return endpoint;
  const info = await desktopInfo();
  return endpoint === info.endpoint || endpoint === "ws://127.0.0.1:8787/ws" ? info.socketEndpoint : endpoint;
}
