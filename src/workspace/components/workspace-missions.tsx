"use client";

import { useMemo } from "react";
import { useRouter } from "next/navigation";
import type { useRobotWorkspace } from "../hooks/use-robot-workspace";
import { useAgentSurface } from "../hooks/use-agent-surface";
import { missionStore } from "../lib/missions";
import { workspaceAction, workspaceContext } from "../lib/studio-actions";
import type { Fleets } from "./fleets";
import { MissionBoard } from "./mission-board";

export function WorkspaceMissions({ w, fleets, busy }: {
  w: ReturnType<typeof useRobotWorkspace>;
  fleets: Fleets;
  busy: boolean;
}) {
  const router = useRouter();
  const { robots, connected } = w;
  const { rows } = fleets;
  const context = useMemo(() => workspaceContext(robots, connected, rows), [robots, connected, rows]);

  useAgentSurface("workspace", (name, args) => {
    // Normalize live telemetry only on a read, never at the camera refresh rate.
    const current = name === "studio_get_status" || name === "robots_list"
      ? workspaceContext(robots, connected, rows, w.runtime.snapshot) : context;
    return workspaceAction(missionStore, current, w.selected, {
      openSimulator() {
        if (busy || w.connecting || w.selected || w.connected.length || w.runtime.pending || w.runtime.snapshot?.activeOperation)
          throw Error("Finish the active operation and disconnect before opening the simulator.");
        router.push("/simulator");
      },
      async stop(fleetName) {
        const fleet = rows.find(f => f.name === fleetName);
        if (!fleet) throw Error("Fleet unavailable.");
        return fleets.execute({ action: "stop", fleet });
      },
    }, name, args);
  });
  return <MissionBoard store={missionStore} context={context} />;
}
