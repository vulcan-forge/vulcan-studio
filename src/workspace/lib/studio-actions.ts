import { studioAdapters, type Robot } from "../../../packages/sdk";
import type { Simulation, Snapshot } from "../../app/simulator/fleet";
import { missionParameters, type MissionContext, type missionStore } from "./missions";
import type { RobotSnapshot } from "./robot-runtime";

type Args = Record<string, unknown>;
export type StudioAction = (name: string, args: Args) => unknown;
type Board = typeof missionStore;

export function workspaceContext(robots: readonly Robot[], connected: readonly string[],
  fleets: MissionContext["fleets"], snapshot?: RobotSnapshot | null) {
  return {
    robots: robots.map(robot => {
      const adapter = studioAdapters.resolve(robot);
      const status = adapter && snapshot?.robotId === robot.id
        ? adapter.getStatus(robot, snapshot) : undefined;
      return {
        id: robot.id, name: robot.name, model: robot.model,
        connected: connected.includes(robot.id),
        adapter: adapter?.id ?? null, capabilities: adapter?.capabilities ?? [],
        cameras: adapter?.cameras ?? [], status,
      };
    }),
    fleets,
  };
}

export function simulatorContext(snapshot: Snapshot) {
  const robots = snapshot.robots.map(({ id, name }) => ({
    id, name, model: "Sourccey", connected: true, capabilities: ["movement", "navigation"],
  }));
  return { robots, fleets: [{ name: "Simulation", members: robots.map(({ id }) => ({ id })) }] };
}

// Keep planning data independent from executable commands. Neither mission text
// nor a claimed capability is interpreted as a robot command.
function boardAction(store: Board, context: MissionContext, name: string, args: Args) {
  if (name === "robots_list") return { robots: context.robots };
  if (name === "missions_list") {
    return { missions: store.list().map(({ id, title, status, tasks, updatedAt }) =>
      ({ id, title, status, tasks: tasks.length, updatedAt })) };
  }
  const key = name.replace("_", ".");
  if (!Object.hasOwn(missionParameters, key)) throw Error("Unknown Studio action.");
  const result = store.dispatch(key, args, context);
  return Array.isArray(result) ? { fleets: result } : result;
}

export function simulationAction(simulation: Simulation, store: Board, name: string, args: Args) {
  if (name.startsWith("simulation_")) return simulation.command(name, args);
  if (name === "fleet_stop") {
    if (String(args.fleet_name).toLowerCase() !== "simulation") throw Error("Unknown virtual fleet.");
    return simulation.command("simulation_stop");
  }
  const snapshot = simulation.snapshot();
  if (name === "studio_get_status") return { view: "simulator", ...snapshot };
  return boardAction(store, simulatorContext(snapshot), name, args);
}

export function workspaceAction(
  store: Board, context: MissionContext, selected: string | null,
  actions: { openSimulator: () => void; stop: (name: string) => Promise<string> },
  name: string, args: Args,
) {
  if (name === "studio_get_status") return { view: "workspace", selected, robots: context.robots };
  if (name === "studio_open_simulator") {
    if (context.robots.some(r => r.connected)) throw Error("Disconnect physical robots first.");
    actions.openSimulator();
    return { status: "opening", view: "simulator" };
  }
  if (name === "fleet_stop") {
    const match = context.fleets.filter(f => f.name.toLowerCase() === String(args.fleet_name).toLowerCase());
    if (match.length !== 1) throw Error("Fleet missing or ambiguous.");
    return actions.stop(match[0]!.name).then(message => ({ message }));
  }
  return boardAction(store, context, name, args);
}
