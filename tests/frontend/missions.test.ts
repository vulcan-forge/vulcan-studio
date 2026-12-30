import { expect, test } from "bun:test";
import { createMissionStore, type MissionContext } from "../../src/workspace/lib/missions";

const context: MissionContext = {
  robots: [
    { id: "a", connected: true, capabilities: ["cameras", "navigation"] },
    { id: "b", connected: true, capabilities: ["cameras"] },
  ],
  fleets: [{ name: "Alpha", members: [{ id: "a" }, { id: "b" }] }],
};

test("one immutable snapshot per successful assignment and no partial fleet assignments", () => {
  const store = createMissionStore();
  const { id } = store.create("Inspect");
  const before = store.list();
  let changes = 0;
  const unsubscribe = store.subscribe(() => { changes++; });
  const args = { mission_id: id, fleet_name: "alpha", task: "Inspect aisle" };
  expect(() => store.dispatch("fleet.assign_task", { ...args, capability: "navigation" }, context)).toThrow();
  expect(() => store.dispatch("fleet.assign_task", args, { ...context, robots: context.robots.slice(0, 1) })).toThrow();
  expect(store.list()).toBe(before);
  store.dispatch("fleet.assign_task", { ...args, capability: "cameras" }, context);
  expect(changes).toBe(1);
  expect(store.get(id).tasks.map(t => t.robotId)).toEqual(["a", "b"]);
  expect(store.dispatch("fleet.get_status", {}, context)).toEqual([store.fleetStatus("Alpha", context)]);
  expect(store.fleetStatus("Alpha", context).members.map(m => m.assigned)).toEqual([1, 1]);
  expect(Object.isFrozen(store.get(id).tasks[0])).toBe(true);
  unsubscribe();
  store.pause(id);
  expect(changes).toBe(1);
  expect(() => store.delegate(id, "a", "Another", context)).toThrow();
  const [first, second] = store.resume(id).tasks;
  expect(store.completeTask(id, first!.id, "Clear").status).toBe("active");
  expect(store.cancel(id).tasks.map(t => t.status)).toEqual(["completed", "cancelled"]);
  expect(() => store.completeTask(id, second!.id)).toThrow();
});

test("tools reject malformed arguments, duplicate tasks, stale IDs and invalid state changes", () => {
  const store = createMissionStore();
  const call = (name: string, args: Record<string, unknown>) => store.dispatch(name, args, context);
  expect(() => call("missions.create", { title: " " })).toThrow();
  expect(() => call("missions.create", { title: "a".repeat(121) })).toThrow();
  expect(() => call("missions.list", { robots: [] })).toThrow();
  expect(() => call("constructor", {})).toThrow();
  call("missions.create", { title: "Inspect" });
  const mission_id = store.list()[0]!.id;
  const args = { mission_id, robot_id: "a", task: "Check doorway" };
  call("missions.delegate", args);
  expect(() => call("missions.delegate", args)).toThrow();
  const task_id = store.get(mission_id).tasks[0]!.id;
  expect(() => call("missions.complete_task", { mission_id, task_id: "other" })).toThrow();
  call("missions.complete_task", { mission_id, task_id, result: "Clear" });
  expect(call("missions.get", { mission_id })).toMatchObject({ status: "completed" });
  expect(() => store.resume(mission_id)).toThrow();
  expect(() => store.cancel(mission_id)).toThrow();
});

test("only finished missions are eligible for eviction", () => {
  const store = createMissionStore();
  const first = store.create("First");
  for (let i = 1; i < 32; i++) store.create(String(i));
  expect(() => store.create("Overflow")).toThrow();
  store.cancel(first.id);
  store.create("Next");
  expect(store.list()).toHaveLength(32);
  expect(() => store.get(first.id)).toThrow();
});
