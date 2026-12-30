/**
 * A session-local task board. Assignments and reported results are text only.
 * This module has no access to the robot runtime, permissions or motor controls.
 */
export type MissionTask = Readonly<{
  id: string;
  robotId: string;
  task: string;
  capability?: string;
  fleet?: string;
  status: "assigned" | "cancelled" | "completed";
  result?: string;
}>;

export type Mission = Readonly<{
  id: string;
  title: string;
  status: "active" | "paused" | "cancelled" | "completed";
  tasks: readonly MissionTask[];
  createdAt: number;
  updatedAt: number;
}>;

/** Supplied by Studio at dispatch time. Never take these values from the model. */
export type MissionContext = {
  robots: readonly { id: string; name?: string; connected: boolean; capabilities: readonly string[] }[];
  fleets: readonly { name: string; members: readonly { id: string }[] }[];
};

export const missionParameters = {
  "missions.create": { required: ["title"], optional: [] },
  "missions.list": { required: [], optional: [] },
  "missions.get": { required: ["mission_id"], optional: [] },
  "missions.delegate": { required: ["mission_id", "robot_id", "task"], optional: ["capability"] },
  "missions.pause": { required: ["mission_id"], optional: [] },
  "missions.resume": { required: ["mission_id"], optional: [] },
  "missions.cancel": { required: ["mission_id"], optional: [] },
  "missions.complete_task": { required: ["mission_id", "task_id"], optional: ["result"] },
  "fleet.assign_task": { required: ["mission_id", "fleet_name", "task"], optional: ["capability"] },
  "fleet.get_status": { required: [], optional: ["fleet_name"] },
} as const;

const maxMissions = 32;
const maxTasks = 64;
const lengths: Record<string, number> = {
  title: 120, task: 512, result: 1024, mission_id: 64, task_id: 64,
  robot_id: 256, fleet_name: 32, capability: 128,
};

function field(name: string, value: unknown): string {
  const limit = lengths[name]!;
  if (typeof value !== "string" || !value.trim() || value.length > limit || value.includes("\0"))
    throw Error(`Expected ${name} to contain 1–${limit} characters.`);
  return value.trim();
}

function findFleet(name: string, context: MissionContext) {
  const key = field("fleet_name", name).toLowerCase();
  const fleets = context.fleets.filter(f => f.name.toLowerCase() === key);
  if (fleets.length !== 1) throw Error("Fleet is missing or ambiguous.");
  const fleet = fleets[0]!;
  if (!fleet.members.length || fleet.members.length > maxTasks ||
      new Set(fleet.members.map(m => m.id)).size !== fleet.members.length)
    throw Error("Fleet must have 1–64 unique members.");
  return fleet;
}

function findRobot(id: string, context: MissionContext) {
  const robots = context.robots.filter(r => r.id === id);
  if (robots.length > 1) throw Error("Ambiguous robot id.");
  return robots[0];
}

export function createMissionStore() {
  let rows: readonly Mission[] = Object.freeze([]);
  const listeners = new Set<() => void>();
  const list = () => rows;
  function subscribe(listener: () => void) {
    listeners.add(listener);
    return () => { listeners.delete(listener); };
  }
  function resetSession() {
    rows = Object.freeze([]);
    for (const listener of listeners) listener();
  }
  function get(id: string) {
    const key = field("mission_id", id);
    const mission = rows.find(m => m.id === key);
    if (!mission) throw Error("Mission not found.");
    return mission;
  }
  function save(mission: Mission) {
    const next = Object.freeze({ ...mission, tasks: Object.freeze(mission.tasks), updatedAt: Date.now() });
    const others = rows.filter(m => m.id !== mission.id);
    if (others.length === maxMissions) {
      const index = others.findLastIndex(m => m.status === "completed" || m.status === "cancelled");
      if (index === -1) throw Error("Mission limit reached. Complete or cancel a mission first.");
      others.splice(index, 1);
    }
    rows = Object.freeze([next, ...others]);
    for (const listener of listeners) listener();
    return next;
  }
  function create(title: string) {
    const now = Date.now();
    return save({
      id: crypto.randomUUID(), title: field("title", title), status: "active", tasks: [],
      createdAt: now, updatedAt: now,
    });
  }
  function active(id: string) {
    const mission = get(id);
    if (mission.status !== "active") throw Error("Mission must be active.");
    return mission;
  }
  function pause(id: string) {
    return save({ ...active(id), status: "paused" });
  }
  function resume(id: string) {
    const mission = get(id);
    if (mission.status !== "paused") throw Error("Mission must be paused.");
    return save({ ...mission, status: "active" });
  }
  function cancel(id: string) {
    const mission = get(id);
    if (mission.status === "cancelled") return mission;
    if (mission.status === "completed") throw Error("Mission already completed.");
    const tasks = mission.tasks.map(t => t.status === "assigned"
      ? Object.freeze({ ...t, status: "cancelled" as const }) : t);
    return save({ ...mission, tasks, status: "cancelled" });
  }
  function completeTask(id: string, taskId: string, result?: string) {
    const mission = active(id);
    const key = field("task_id", taskId);
    const task = mission.tasks.find(t => t.id === key);
    if (task?.status !== "assigned") throw Error("No assigned task with this ID.");
    const report = result === undefined ? {} : { result: field("result", result) };
    const tasks = mission.tasks.map(t => t === task
      ? Object.freeze({ ...t, ...report, status: "completed" as const }) : t);
    return save({ ...mission, tasks, status: tasks.every(t => t.status === "completed") ? "completed" : "active" });
  }

  // Validate the entire assignment against one snapshot before publishing any changes.
  function assign(id: string, targets: readonly string[], text: string, context: MissionContext,
                  required?: string, fleet?: string) {
    const mission = active(id);
    const task = field("task", text);
    const capability = required === undefined ? undefined : field("capability", required);
    if (mission.tasks.length + targets.length > maxTasks) throw Error("Mission task limit reached.");
    const added = targets.map(robotId => {
      const robot = findRobot(robotId, context);
      if (!robot?.connected) throw Error("Connect every target robot before delegating.");
      if (capability && !robot.capabilities.includes(capability))
        throw Error(`Robot ${robotId} does not declare ${capability}.`);
      if (mission.tasks.some(t => t.robotId === robotId && t.status === "assigned" && t.task === task))
        throw Error("Task already assigned to this robot.");
      return Object.freeze({
        id: crypto.randomUUID(), robotId, task, status: "assigned" as const,
        ...(capability && { capability }), ...(fleet && { fleet }),
      });
    });
    return save({ ...mission, tasks: [...mission.tasks, ...added] });
  }
  function delegate(id: string, robotId: string, task: string, context: MissionContext, capability?: string) {
    return assign(id, [field("robot_id", robotId)], task, context, capability);
  }
  function assignTask(id: string, name: string, task: string, context: MissionContext, capability?: string) {
    const fleet = findFleet(name, context);
    return assign(id, fleet.members.map(m => m.id), task, context, capability, fleet.name);
  }
  function fleetStatus(name: string, context: MissionContext) {
    const fleet = findFleet(name, context);
    const members = fleet.members.map(({ id }) => {
      const robot = findRobot(id, context);
      let assigned = 0;
      for (const mission of rows) for (const task of mission.tasks)
        if (task.robotId === id && task.status === "assigned") assigned++;
      return { id, connected: robot?.connected ?? false, capabilities: [...(robot?.capabilities ?? [])], assigned };
    });
    return { name: fleet.name, members };
  }

  function dispatch(name: string, args: Record<string, unknown>, context: MissionContext) {
    if (!Object.hasOwn(missionParameters, name)) throw Error("Unknown mission tool.");
    const tool = name as keyof typeof missionParameters;
    const { required, optional } = missionParameters[tool];
    const fields: readonly string[] = [...required, ...optional];
    if (!args || typeof args !== "object" || Array.isArray(args) || Object.keys(args).some(k => !fields.includes(k)))
      throw Error("Unexpected mission arguments.");
    const data: Record<string, string> = {};
    for (const key of required) data[key] = field(key, Object.hasOwn(args, key) ? args[key] : undefined);
    for (const key of optional) if (Object.hasOwn(args, key)) data[key] = field(key, args[key]);
    const id = data.mission_id!;
    switch (tool) {
      case "missions.create": return create(data.title!);
      case "missions.list": return list();
      case "missions.get": return get(id);
      case "missions.delegate": return delegate(id, data.robot_id!, data.task!, context, data.capability);
      case "missions.pause": return pause(id);
      case "missions.resume": return resume(id);
      case "missions.cancel": return cancel(id);
      case "missions.complete_task": return completeTask(id, data.task_id!, data.result);
      case "fleet.assign_task": return assignTask(id, data.fleet_name!, data.task!, context, data.capability);
      case "fleet.get_status": return data.fleet_name
        ? fleetStatus(data.fleet_name, context) : context.fleets.map(f => fleetStatus(f.name, context));
    }
  }
  return { list, subscribe, resetSession, get, create, delegate, assignTask, fleetStatus, pause, resume, cancel, completeTask, dispatch };
}

export const missionStore = createMissionStore();
