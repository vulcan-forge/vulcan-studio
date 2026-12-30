import { bodyRadius, bounds, clear, roomAt, rooms, startPose, step, type Key, type Pose } from "./motion";

type Point = Pick<Pose, "x" | "y">;
type Room = (typeof rooms)[number]["name"];
type Robot = {
  id: string;
  name: string;
  pose: Pose;
  destination: Room | null;
  path: Point[];
};

const docks: Record<Room, Point> = {
  "Living room": { x: -1.45, y: -0.98 },
  Kitchen: { x: 5.1, y: -1 },
  Office: { x: 0.7, y: -4.4 },
  Bedroom: { x: 5.1, y: -4.4 },
};

function room(value: unknown) {
  const selected = rooms.find(
    (r) => typeof value === "string" && r.name.toLowerCase() === value.toLowerCase(),
  );
  if (!selected) throw Error("Choose a room in the home.");
  return selected.name;
}

function free(robots: Robot[], self?: Robot) {
  return (x: number, y: number, margin = 0) => {
    const minimum = 2 * bodyRadius + margin;
    for (const robot of robots) {
      if (robot === self) continue;
      const dx = robot.pose.x - x;
      const dy = robot.pose.y - y;
      if (dx * dx + dy * dy < minimum * minimum) return false;
    }
    return clear(x, y, bodyRadius + margin);
  };
}

// One lazy 10 cm occupancy grid for the home. Search only when a route is
// requested. Each movement step still checks the exact geometry and other bots.
const width = Math.round((bounds.east - bounds.west) * 10) + 1;
const count = width * (Math.round((bounds.north - bounds.south) * 10) + 1);
const point = (i: number) => ({
  x: bounds.west + (i % width) / 10,
  y: Math.floor(i / width) / 10 + Math.ceil(bounds.south * 10) / 10,
});
let grid: Uint8Array | undefined;

function route(robot: Robot, robots: Robot[], goal: Point) {
  const cells = (grid ??= Uint8Array.from({ length: count }, (_, i) => {
    const p = point(i);
    return Number(clear(p.x, p.y, bodyRadius + 0.025));
  }));
  const open = cells.slice();
  for (const other of robots) {
    if (other === robot) continue;
    const col = Math.round((other.pose.x - bounds.west) * 10);
    const row = Math.round((other.pose.y - point(0).y) * 10);
    for (let y = row - 6; y <= row + 6; y++) {
      for (let x = col - 6; x <= col + 6; x++) {
        const i = y * width + x;
        if (!open[i]) continue;
        const p = point(i);
        if (Math.hypot(p.x - other.pose.x, p.y - other.pose.y) < 2 * bodyRadius + 0.04) open[i] = 0;
      }
    }
  }
  const queue = new Int16Array(count);
  const prev = new Int16Array(count);
  const start =
    Math.round((robot.pose.y - point(0).y) * 10) * width + Math.round((robot.pose.x - bounds.west) * 10);
  let tail = 0;
  function visit(i: number, from: number) {
    if (!open[i]) return;
    open[i] = 0;
    prev[i] = from;
    queue[tail++] = i;
  }
  visit(start, -1);
  const neighbors = [-width, width, -1, 1];
  if (!tail) for (const delta of neighbors) visit(start + delta, -1);
  let best = -1,
    distance = Infinity;
  for (let n = 0; n < tail; n++) {
    const i = queue[n]!;
    const p = point(i);
    const d = (p.x - goal.x) ** 2 + (p.y - goal.y) ** 2;
    if (d < distance) {
      best = i;
      distance = d;
      if (d < 0.0026) break;
    }
    for (const delta of neighbors) visit(i + delta, i);
  }
  if (distance > 1) throw Error("No open route to that room.");
  const path: Point[] = [];
  for (let i = best; i !== -1; i = prev[i]!) {
    const next = prev[i]!;
    if (i === best || next === -1 || i - next !== next - prev[next]!) path.push(point(i));
  }
  return path;
}

export const maxRobots = 4;
function createRobot(n: number, start: Point): Robot {
  return {
    id: "sim-" + n,
    name: "Sourccey " + n,
    pose: { ...startPose(), ...start },
    path: [],
    destination: null,
  };
}

type Listener = (name: string, args: Record<string, unknown>) => void;
export class Simulation {
  private listeners = new Set<Listener>();
  subscribe(fn: Listener) {
    this.listeners.add(fn);
    return () => {
      this.listeners.delete(fn);
    };
  }

  private robots = [createRobot(1, startPose())];
  private selected = this.robots[0]!;
  private get(id: unknown) {
    const bot = this.robots.find((b) => b.id === id);
    if (!bot) throw Error("Unknown simulated robot.");
    return bot;
  }

  snapshot(id?: unknown) {
    const targets = id === undefined ? this.robots : [this.get(id)];
    return {
      environment: "home",
      selected: this.selected.id,
      robots: targets.map(({ id, name, pose, destination }) => ({
        id,
        name,
        ...pose,
        room: roomAt(pose).name,
        destination,
        state: destination ? "navigating" : pose.blocked ? "blocked" : "idle",
      })),
    };
  }

  private cancel(robot: Robot) {
    robot.path = [];
    robot.destination = null;
    robot.pose.blocked = false;
  }

  command(name: string, args: Record<string, unknown> = {}) {
    switch (name.replaceAll(".", "_")) {
      case "simulation_get_status":
      case "simulation_list_robots":
        return this.snapshot(args.robot_id);
      case "simulation_reset":
      case "simulation_load_environment":
        if (name.endsWith("load_environment") && args.environment !== "home")
          throw Error("Only the home environment is available.");
        this.selected = createRobot(1, startPose());
        this.robots = [this.selected];
        break;
      case "simulation_spawn_robot": {
        if (this.robots.length >= maxRobots) throw Error("The home supports four robots.");
        const starts = args.room === undefined ? Object.values(docks) : [docks[room(args.room)]];
        const available = free(this.robots);
        const start = starts.find((p) => available(p.x, p.y));
        if (!start) throw Error("Spawn point occupied. Try another room.");
        this.selected = createRobot(this.robots.length + 1, start);
        this.robots.push(this.selected);
        break;
      }
      case "simulation_select_robot":
        this.selected = this.get(args.robot_id);
        break;
      case "simulation_navigate": {
        const bot = this.get(args.robot_id);
        const destination = room(args.room);
        bot.path = route(bot, this.robots, docks[destination]);
        bot.destination = destination;
        bot.pose.blocked = false;
        break;
      }
      case "simulation_stop":
      case "fleet_stop":
        if (args.robot_id === undefined) this.robots.forEach((r) => this.cancel(r));
        else this.cancel(this.get(args.robot_id));
        break;
      default:
        throw Error("Unknown simulation command.");
    }
    for (const fn of this.listeners) fn(name.replaceAll(".", "_"), args);
    return this.snapshot();
  }

  tick(keys: ReadonlySet<Key>, seconds: number) {
    const dt = Math.min(0.05, Math.max(0, seconds));
    if (keys.size) {
      if (this.selected.destination) this.cancel(this.selected);
      step(this.selected.pose, keys, dt, free(this.robots, this.selected));
    }
    for (const bot of this.robots) {
      const target = bot.path.at(-1);
      if (!target) continue;
      const p = bot.pose;
      const dx = target.x - p.x;
      const dy = target.y - p.y;
      const scale = Math.min(1, (0.85 * dt) / (Math.hypot(dx, dy) || 1));
      const x = p.x + dx * scale;
      const y = p.y + dy * scale;
      if (!free(this.robots, bot)(x, y)) {
        this.cancel(bot);
        p.blocked = true;
        continue;
      }
      p.spin += ((x - p.x) * Math.cos(p.yaw) + (y - p.y) * Math.sin(p.yaw)) / 0.0485;
      p.x = x;
      p.y = y;
      if (scale === 1 || (dx === 0 && dy === 0)) bot.path.pop();
      if (!bot.path.length) bot.destination = null;
    }
  }
}
export type Snapshot = ReturnType<Simulation["snapshot"]>;
