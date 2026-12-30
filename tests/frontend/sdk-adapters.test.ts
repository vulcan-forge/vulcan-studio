import { expect, test } from "bun:test";
import {
  AdapterRegistry, defineAdapter, sourccey, studioAdapters,
  type CameraReader, type Robot, type RobotSample,
} from "../../packages/sdk";
import type { RobotSnapshot, robotTool } from "../../src/workspace/lib/robot-runtime";

// The live bridge must remain usable without an intermediate SDK data copy.
const compatible = (status: RobotSnapshot, read: typeof robotTool): [RobotSample, CameraReader] => [status, read];
const robot: Robot = {
  id: "kiosk-1", model: "sourccey", name: "Scout",
  latency: null, battery: null, temperature: null, signal: null,
};

test("Sourccey uses the native model identifier and no inferred support for unknown hardware", () => {
  expect(studioAdapters.resolve(robot)).toBe(sourccey);
  expect(studioAdapters.resolve({ model: "Sourccey" })).toBe(sourccey);
  expect(studioAdapters.resolve({ model: "Sourccey-like" })).toBeUndefined();
  expect(sourccey.capabilities).toContain("movement");
  expect(sourccey.capabilities).not.toContain("navigation");
  expect(sourccey.cameras).toHaveLength(5);
  expect(typeof compatible).toBe("function");
});

test("registration validates aliases atomically and unregisters only its own mapping", () => {
  const registry = new AdapterRegistry();
  const vendor = defineAdapter({
    id: "acme", models: ["ACME 1", "ACME 2"], capabilities: ["navigation", "acme:ranging"],
  });
  expect(vendor.getCamera).toBeUndefined();
  const remove = registry.register(vendor);
  expect(registry.resolve({model: " acme 2 "})).toBe(vendor);
  expect(() => registry.register({ ...vendor, id: "other", models: ["fresh", "acme 1"] })).toThrow();
  expect(registry.resolve({model: "fresh"})).toBeUndefined();
  remove();
  registry.register(vendor);
  remove();
  expect(registry.resolve({model: "acme 1"})).toBe(vendor);
  const another = { ...vendor, id: "other", models: ["ACME 3"] };
  expect(() => registry.register({ ...another, capabilities: ["cameras"] })).toThrow();
  expect(() => registry.register({ ...another, capabilities: ["vendor:"] })).toThrow();
});

test("status drops stale and wrong-robot samples and never exports raw session fields", () => {
  const connection = {
    status: "connected", observationAgeSeconds: 0.1, lastObservationAt: Date.now() / 1000,
    observation: {
      telemetry: { battery: { healthy: true, state_of_charge: 67 }, token: "private" },
      cameras: [{name:"front_left", imageAvailable:true}, {name:"wrist_right", imageAvailable:false},
        {name:"unknown", imageAvailable:true}],
    },
  };
  const sample = {robotId:robot.id, connection};
  expect(sourccey.getStatus(robot, sample)).toEqual({
    robotId:robot.id, connected:true, fresh:true, battery:67, availableCameras:["front_left"],
  });
  expect(sourccey.getStatus(robot, { ...sample, robotId:"other" }).connected).toBe(false);
  for (const stale of [{observationsFresh:false}, {observationAgeSeconds:1}, {lastObservationAt:Date.now()-3000}]) {
    expect(sourccey.getStatus(robot, {...sample, connection:{...connection,...stale}})).toMatchObject({
      fresh:false, availableCameras:[], battery:null,
    });
  }
  connection.observation.telemetry.battery.healthy=false;
  expect(sourccey.getStatus(robot,sample).battery).toBeNull();
});

test("camera reads bind the selected device and reject unexpected, stale and canceled replies", async () => {
  const get = sourccey.getCamera!;
  const frame = { camera:"front_left", observedAt:Date.now()/1000, jpegBase64:"/9j/2Q==" };
  let calls=0;
  const read: CameraReader = async (id, tool, args) => {
    calls++;
    expect([id, tool, args]).toEqual([robot.id, "get_robot_camera", {camera:frame.camera}]);
    return frame;
  };
  await expect(get(robot,"bad",read)).rejects.toThrow();
  await expect(get(robot,frame.camera,read,AbortSignal.abort())).rejects.toThrow();
  expect(calls).toBe(0);
  expect(await get(robot,frame.camera,read)).toEqual({...frame,robotId:robot.id, observedAt:frame.observedAt*1000});
  expect(calls).toBe(1);
  for (const invalid of [{robotId:"other"}, {camera:"front_right"}, {observedAt:Date.now()-3000}, {jpegBase64:""}]) {
    await expect(get(robot,frame.camera,async()=>({...frame,...invalid}))).rejects.toThrow();
  }
  const controller = new AbortController();
  await expect(get(robot,frame.camera,async()=>{controller.abort();return frame;},controller.signal)).rejects.toThrow();
});
