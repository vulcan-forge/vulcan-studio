"use client";

import { memo, useLayoutEffect, useState } from "react";
import type { Simulation } from "../../app/simulator/fleet";
import { useAgentSurface } from "../hooks/use-agent-surface";
import { createMissionStore } from "../lib/missions";
import { simulationAction, simulatorContext } from "../lib/studio-actions";
import { MissionBoard } from "./mission-board";

export const SimulatorMissions = memo(function SimulatorMissions({ simulation }: { simulation: Simulation }) {
  const [board] = useState(createMissionStore);
  const [context, setContext] = useState(() => simulatorContext(simulation.snapshot()));
  useLayoutEffect(() => simulation.subscribe(name => {
    if (name === "simulation_reset" || name === "simulation_load_environment") {
      // A fresh world can reuse robot IDs. Do not inherit the previous assignments.
      board.resetSession();
    }
    if (["simulation_spawn_robot", "simulation_reset", "simulation_load_environment"].includes(name))
      setContext(simulatorContext(simulation.snapshot()));
  }), [simulation, board]);
  useAgentSurface("simulator", (name, args) => simulationAction(simulation, board, name, args));
  return <MissionBoard context={context} store={board} />;
});
