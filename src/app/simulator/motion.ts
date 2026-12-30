// The preview uses metres and radians, +X forward and +Z up. No transport or robot IDs.
export const bounds = { west: -3, east: 7.2, north: 2.35, south: -6.35 };
export const center = { x: (bounds.west + bounds.east) / 2, y: (bounds.north + bounds.south) / 2 };
const divide = { x: 3, y: -2.35 };
export const pad = { x: 5.1, y: -4.4, radius: 0.5 };
export const rooms = [
  { name: "Living room", x: 0, y: 0 },
  { name: "Kitchen", x: 5.1, y: 0 },
  { name: "Office", x: 0, y: -4.35 },
  { name: "Bedroom", x: 5.1, y: -4.35 },
] as const;
export function roomAt(p: Pose) {
  return rooms[(p.x > divide.x ? 1 : 0) + (p.y < divide.y ? 2 : 0)]!;
}

// One floor plan drives the 3D cutaway, full-height camera view, map and collision checks.
const thickness = 0.14;
export const opening = 1.1;
const vertical = [pad.y, -0.98];
const horizontal = [0.7, pad.x];
export const doorways = [
  ...vertical.map((y) => ({ x: divide.x, y, vertical: true })),
  ...horizontal.map((x) => ({ x, y: divide.y, vertical: false })),
];
function solidSpans(from: number, to: number, doors: number[]) {
  const edges = [from, ...doors.flatMap((d) => [d - opening / 2, d + opening / 2]), to];
  return edges.flatMap((a, i) =>
    i % 2 ? [] : [{ mid: (a + edges[i + 1]!) / 2, length: edges[i + 1]! - a }],
  );
}
export const partitions = [
  ...solidSpans(bounds.south, bounds.north, vertical).map(({ mid, length }) => ({
    x: divide.x,
    y: mid,
    width: thickness,
    depth: length,
  })),
  ...solidSpans(bounds.west, bounds.east, horizontal).map(({ mid, length }) => ({
    x: mid,
    y: divide.y,
    width: length,
    depth: thickness,
  })),
];
export const furniture = {
  sofa: { x: -0.55, y: 1.78, width: 2.45, depth: 0.94 },
  table: { x: -0.55, y: 0.48, width: 1.18, depth: 0.58 },
  cabinet: { x: -2.7, y: -0.36, width: 0.46, depth: 1.82 },
  plant: { x: 2.48, y: 1.88, width: 0.46, depth: 0.46 },
  lamp: { x: -2.29, y: 1.8, width: 0.39, depth: 0.39 },
  counter: { x: 5.56, y: 1.98, width: 3.2, depth: 0.7 },
  fridge: { x: 6.78, y: 1.13, width: 0.76, depth: 0.88 },
  island: { x: 5.0, y: 0.36, width: 1.65, depth: 0.74 },
  desk: { x: -2.52, y: -4.45, width: 0.84, depth: 2.1 },
  chair: { x: -1.56, y: -4.45, width: 0.58, depth: 0.6 },
  shelf: { x: -1.4, y: -2.64, width: 2.05, depth: 0.43 },
  bed: { x: 6.38, y: -3.52, width: 1.48, depth: 2.12 },
  dresser: { x: 3.77, y: -2.79, width: 1.24, depth: 0.63 },
};
const obstacles = [...partitions, ...Object.values(furniture)];

export const keys = {
  w: "Forward",
  s: "Backward",
  a: "Left",
  d: "Right",
  z: "Turn left",
  x: "Turn right",
  q: "Lift up",
  e: "Lift down",
};
export type Key = keyof typeof keys;
export function startPose() {
  return { x: -1.45, y: -0.98, yaw: 0, lift: 0, spin: 0, blocked: false };
}
export type Pose = ReturnType<typeof startPose>;
export const distance = (p: Pose) => Math.hypot(p.x - pad.x, p.y - pad.y);
export const parked = (p: Pose) => distance(p) <= pad.radius - 0.24;

export const bodyRadius = 0.27;
export function clear(x: number, y: number, radius = bodyRadius) {
  if (
    x < bounds.west + radius ||
    x > bounds.east - radius ||
    y < bounds.south + radius ||
    y > bounds.north - radius
  )
    return false;
  for (const b of obstacles) {
    const dx = Math.max(0, Math.abs(x - b.x) - b.width / 2);
    const dy = Math.max(0, Math.abs(y - b.y) - b.depth / 2);
    if (dx * dx + dy * dy < radius * radius) return false;
  }
  return true;
}

// A capped timestep prevents sudden jumps on resume. Slide along walls when possible.
export function step(p: Pose, held: ReadonlySet<Key>, seconds: number, free = clear) {
  const dt = Math.min(seconds, 0.05);
  const axis = (a: Key, b: Key) => Number(held.has(a)) - Number(held.has(b));
  p.yaw += axis("z", "x") * dt * 1.65;
  p.lift = Math.min(0.1, Math.max(0, p.lift + axis("q", "e") * dt * 0.07));
  const forward = axis("w", "s"),
    left = axis("a", "d");
  const delta = (0.85 * dt) / Math.max(1, Math.hypot(forward, left));
  const cos = Math.cos(p.yaw),
    sin = Math.sin(p.yaw);
  const dx = delta * (forward * cos - left * sin);
  const dy = delta * (forward * sin + left * cos);
  const beforeX = p.x,
    beforeY = p.y;
  if (free(p.x + dx, p.y)) p.x += dx;
  if (free(p.x, p.y + dy)) p.y += dy;
  p.blocked = (Math.abs(dx) > 1e-9 && beforeX === p.x) || (Math.abs(dy) > 1e-9 && beforeY === p.y);
  p.spin += ((p.x - beforeX) * cos + (p.y - beforeY) * sin) / 0.0485;
}
