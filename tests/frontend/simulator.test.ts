import { expect, test } from "bun:test";
import {
  bounds,
  distance,
  doorways,
  opening,
  parked,
  roomAt,
  startPose,
  step,
  type Pose,
  type Key,
} from "../../src/app/simulator/motion";

function move(p: Pose, key: Key, ticks: number) {
  for (let i = 0; i < ticks; i++) step(p, new Set([key]), 0.01);
}

test("reach the bedroom through the kitchen, then return through the office", () => {
  const p = startPose();
  expect(parked(p)).toBe(false);
  move(p, "w", 771);
  expect(roomAt(p).name).toBe("Kitchen");
  move(p, "d", 402);
  expect(roomAt(p).name).toBe("Bedroom");
  expect(distance(p)).toBeLessThan(0.01);
  expect(parked(p)).toBe(true);
  move(p, "s", 518);
  expect(roomAt(p).name).toBe("Office");
  move(p, "a", 402);
  expect(roomAt(p).name).toBe("Living room");
  expect(p.y).toBeCloseTo(startPose().y, 2);
});

test("each doorway allows centered travel both ways and blocks the jambs and walls", () => {
  for (const door of doorways) {
    for (const side of [-1, 1]) {
      for (const offset of [0, 0.2, -0.2, opening / 2, -opening / 2, 0.74, -0.74]) {
        const p = {
          ...startPose(),
          x: door.x + (door.vertical ? side * 0.48 : offset),
          y: door.y + (door.vertical ? offset : side * 0.48),
        };
        const from = roomAt(p);
        move(p, door.vertical ? (side === 1 ? "s" : "w") : side === 1 ? "d" : "a", 112);
        const passes = Math.abs(offset) < 0.25;
        expect(roomAt(p) !== from).toBe(passes);
        expect(p.blocked).toBe(!passes);
      }
    }
  }
});

test("body clearance stops the robot at the table and room boundary", () => {
  const p = startPose();
  move(p, "w", 106);
  move(p, "a", 500);
  expect(p.blocked).toBe(true);
  expect(p.y).toBeLessThan(0);
  move(p, "s", 1000);
  expect(p.blocked).toBe(true);
  expect(p.y).toBeGreaterThanOrEqual(bounds.south + 0.27);
});

test("rotation changes the heading, lift remains bounded, long frames are capped", () => {
  const p = startPose();
  const startX = p.x;
  move(p, "z", 95);
  step(p, new Set(["w"]), 10);
  expect(p.x).toBeCloseTo(startX, 2);
  expect(p.y - startPose().y).toBeCloseTo(0.0425, 3);
  move(p, "q", 500);
  expect(p.lift).toBe(0.1);
  move(p, "e", 500);
  expect(p.lift).toBe(0);
  const stopped = { ...p };
  step(p, new Set(), 1);
  expect(p).toEqual(stopped);
});
