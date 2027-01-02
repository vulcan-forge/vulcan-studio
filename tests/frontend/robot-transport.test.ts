import { expect, test } from "bun:test";
import { robotTool } from "../../src/workspace/lib/robot-runtime";
import { workspaceFetch } from "../../src/workspace/lib/transport";

async function environment(globals: Record<string, unknown>, run: () => Promise<void>) {
  const saved = Object.keys(globals).map(key => [key, Object.getOwnPropertyDescriptor(globalThis, key)] as const);
  try {
    for (const [key, value] of Object.entries(globals))
      Object.defineProperty(globalThis, key, { configurable: true, value });
    await run();
  } finally {
    for (const [key, descriptor] of saved) {
      if (descriptor) Object.defineProperty(globalThis, key, descriptor);
      else Reflect.deleteProperty(globalThis, key);
    }
  }
}

function desktop(invoke: (name: string, request: unknown) => unknown, run: () => Promise<void>) {
  return environment({ isTauri: true, window: { __TAURI_INTERNALS__: { invoke } } }, run);
}

const frame = { jpegBase64: "A".repeat(256 * 1024), observedAt: 100 };
const camera = { camera: "front_left" };

test("native robot calls reuse the decoded frame and enforce the selected target", async () => {
  let count = 0;
  await desktop((name, request) => {
    count++;
    expect(name).toBe("workspace_request");
    expect(request).toEqual({
      area: "robots", action: "tool",
      body: { name: "get_robot_camera", arguments: { ...camera, robot_id: "paired" } },
    });
    return { ok: true, data: frame };
  }, async () => {
    expect(await robotTool<typeof frame>("paired", "get_robot_camera", { ...camera, robot_id: "other" })).toBe(frame);
    expect(count).toBe(1);
  });
});

test("native IPC preserves application and transport errors", async () => {
  for (const ok of [true, false]) {
    await desktop(() => ({ ok, data: { error: "Denied" } }), async () => {
      await expect(robotTool("paired", "get_robot_status")).rejects.toThrow("Denied");
    });
  }
  await desktop(() => ({ ok: false, data: null }), async () => {
    await expect(robotTool("paired", "get_robot_status")).rejects.toThrow("Robot operation failed");
  });
});

test("aborted native calls are skipped and in-flight cancellation rejects without retry", async () => {
  const controller = new AbortController();
  let calls = 0;
  let finish: () => void = () => {};
  await desktop(() => {
    calls++;
    return new Promise(resolve => { finish = () => resolve({ ok: true, data: frame }); });
  }, async () => {
    const read = () => robotTool("paired", "get_robot_camera", camera, controller.signal);
    const pending = read();
    controller.abort(new Error("Expired"));
    await expect(pending).rejects.toThrow("Expired");
    finish();
    await expect(read()).rejects.toThrow("Expired");
    expect(calls).toBe(1);
  });
});

test("web tool requests still use the same JSON endpoint and propagate cancellation", async () => {
  const { signal } = new AbortController();
  const fetch = async (url: string, init: RequestInit) => {
    expect(url).toBe("/api/robots/tool");
    expect(init.method).toBe("POST");
    expect(init.signal).toBe(signal);
    expect(JSON.parse(String(init.body))).toEqual({ name: "get_robot_status", arguments: { robot_id: "paired" } });
    return Response.json({ battery: 50 });
  };
  await environment({ isTauri: false, fetch }, async () => {
    expect(await robotTool<{battery:number}>("paired", "get_robot_status", {}, signal)).toEqual({ battery: 50 });
  });
});

test("desktop JSON requests reuse decoded camera and error replies", async () => {
  for (const ok of [true, false]) {
    const data = ok ? frame : { error: "offline" };
    await desktop(() => ({ ok, data }), async () => {
      const reply = await workspaceFetch("/api/camera/frame", { method:"POST", body:'{}' });
      expect(reply.status).toBe(ok ? 200 : 400);
      expect(reply.ok).toBe(ok);
      expect(await reply.json()).toBe(data);
    });
  }
});

// Optional local microbenchmark. Excludes native IPC, image decoding and robot latency.
if (process.env.VULCAN_BENCH_TRANSPORT === "1") {
  test("compare wrapping and decoding an IPC reply against direct delivery", async () => {
    await desktop(() => ({ ok: true, data: frame }), async () => {
      const wrapped = async () => (await new Response(JSON.stringify(frame))).json();
      const workspace = async () => (await workspaceFetch("/api/robots/tool", {
        method: "POST",
        body: JSON.stringify({ name: "get_robot_camera", arguments: { ...camera, robot_id: "paired" } }),
      })).json();
      const direct = () => robotTool("paired", "get_robot_camera", camera);
      for (const read of [wrapped, workspace, direct]) {
        for (let i=0; i<20; i++) await read();
        const start = performance.now();
        for (let i=0; i<500; i++) await read();
        console.log(read.name, "500 × 256 KiB fixture in ms", (performance.now()-start).toFixed(2));
      }
    });
  });
}
