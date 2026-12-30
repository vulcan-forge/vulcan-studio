import { test, expect } from "bun:test";
import { Simulation } from "../../src/app/simulator/fleet";
import { clear, rooms, parked } from "../../src/app/simulator/motion";

test("a simulated robot reaches every room through doors, returning to the pad", () => {
  const fleet = new Simulation();
  for (const target of [...rooms, ...rooms]) {
    fleet.command("simulation_navigate", { robot_id: "sim-1", room: target.name });
    for (let t = 0; t < 500; t++) {
      fleet.tick(new Set(), 0.05);
      const bot = fleet.snapshot().robots[0]!;
      expect(clear(bot.x, bot.y)).toBe(true);
      if (!bot.destination) break;
    }
    expect(fleet.snapshot().robots[0]).toMatchObject({ state: "idle", room: target.name });
  }
  expect(parked(fleet.snapshot().robots[0]!)).toBe(true);
});

test("spawn, switch, stop and reset are isolated from hardware", () => {
  const fleet = new Simulation();
  const notifications: string[] = [];
  const unsubscribe = fleet.subscribe((name) => notifications.push(name));
  expect(() => fleet.command("simulation_spawn_robot", { room: "Living room" })).toThrow();
  for (let i = 2; i <= 4; i++) expect(fleet.command("simulation_spawn_robot").selected).toBe("sim-" + i);
  expect(() => fleet.command("simulation_spawn_robot")).toThrow();
  expect(() => fleet.command("simulation_select_robot", { robot_id: "real-device" })).toThrow();
  expect(() => fleet.command("simulation_load_environment", { environment: "other" })).toThrow();
  expect(fleet.command("simulation_get_status", { robot_id: "sim-2" }).robots).toHaveLength(1);
  expect(notifications).toHaveLength(3);
  unsubscribe();
  fleet.command("simulation_select_robot", { robot_id: "sim-1" });
  const others = fleet.snapshot().robots.slice(1);
  for (let t = 0; t < 250; t++) fleet.tick(new Set(["w"]), 0.05);
  const bot = fleet.snapshot().robots[0]!;
  expect(bot.state).toBe("blocked");
  expect(bot.x).toBeLessThanOrEqual(5.1 - 0.53);
  expect(fleet.snapshot().robots.slice(1)).toEqual(others);
  fleet.command("simulation_reset");
  expect(fleet.snapshot()).toEqual(new Simulation().snapshot());
  expect(notifications).toHaveLength(3);
});

test("simultaneous routes support individual stop, stop all and manual override", () => {
  const fleet = new Simulation();
  fleet.command("simulation_spawn_robot", { room: "Kitchen" });
  fleet.command("simulation_navigate", { robot_id: "sim-1", room: "Office" });
  fleet.command("simulation_navigate", { robot_id: "sim-2", room: "Bedroom" });
  for (let t = 0; t < 30; t++) fleet.tick(new Set(), 0.05);
  expect(fleet.snapshot().robots.every((b) => b.state === "navigating")).toBe(true);
  fleet.tick(new Set(["w"]), 0.05);
  expect(fleet.snapshot().robots.map((b) => b.state)).toEqual(["navigating", "idle"]);
  fleet.command("simulation_stop", { robot_id: "sim-1" });
  const frozen = fleet.snapshot();
  fleet.tick(new Set(), 0.05);
  expect(fleet.snapshot()).toEqual(frozen);
  fleet.command("simulation_navigate", { robot_id: "sim-1", room: "Office" });
  fleet.command("simulation_stop");
  expect(fleet.snapshot()).toEqual(frozen);
  expect(fleet.command("simulation_load_environment", { environment: "home" })).toEqual(
    new Simulation().snapshot(),
  );
});
