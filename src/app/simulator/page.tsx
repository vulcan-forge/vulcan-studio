"use client";

import Link from "next/link";
import { useCallback, useEffect, useRef, useState } from "react";
import { SimulatorMissions } from "@/workspace/components/simulator-missions";
import { Simulation, maxRobots, type Snapshot } from "./fleet";
import {
  ArrowDown,
  ArrowLeft,
  ArrowRight,
  ArrowUp,
  Box,
  Camera,
  ChevronLeft,
  ChevronsDown,
  ChevronsUp,
  Map as MapIcon,
  Navigation,
  RotateCcw,
  RotateCw,
  Square,
} from "lucide-react";
import {
  bounds,
  distance,
  doorways,
  furniture,
  keys,
  opening,
  pad,
  parked,
  partitions,
  rooms,
  roomAt,
  type Key,
} from "./motion";
import styles from "./simulator.module.css";

const shortcuts: Record<string, Key> = {
  KeyW: "w",
  KeyA: "a",
  KeyS: "s",
  KeyD: "d",
  KeyZ: "z",
  KeyX: "x",
  KeyQ: "q",
  KeyE: "e",
  ArrowUp: "w",
  ArrowLeft: "a",
  ArrowDown: "s",
  ArrowRight: "d",
  PageUp: "q",
  PageDown: "e",
};
const icons = {
  z: RotateCcw,
  w: ArrowUp,
  x: RotateCw,
  a: ArrowLeft,
  s: ArrowDown,
  d: ArrowRight,
  q: ChevronsUp,
  e: ChevronsDown,
};
const views = { Home: Box, Follow: Navigation, Eyes: Camera, Map: MapIcon };
type View = keyof typeof views;
type Scene = NonNullable<Awaited<ReturnType<typeof import("./scene").createScene>>>;

function FloorPlan({ fleet }: { fleet: Snapshot }) {
  const pose = fleet.robots.find((b) => b.id === fleet.selected)!;
  return (
    <svg
      className={styles.map}
      viewBox={`${bounds.west - 0.2} ${-bounds.north - 0.2} ${bounds.east - bounds.west + 0.4} ${bounds.north - bounds.south + 0.4}`}
      role="img"
      aria-label="Home map. The arrow marks Sourccey's heading. Teal lines show open doorways."
    >
      <rect
        x={bounds.west}
        y={-bounds.north}
        width={bounds.east - bounds.west}
        height={bounds.north - bounds.south}
        rx=".08"
        fill="#293745"
        stroke="#ced3d6"
        strokeWidth=".1"
      />
      {partitions.map((b, i) => (
        <rect
          key={i}
          x={b.x - b.width / 2}
          y={-b.y - b.depth / 2}
          width={b.width}
          height={b.depth}
          fill="#ced3d6"
        />
      ))}
      {doorways.map(({ x, y, vertical }, i) => (
        <path
          key={i}
          transform={`translate(${x} ${-y}) rotate(${vertical ? 90 : 0})`}
          d={`M${-opening / 2} 0 h${opening}`}
          stroke="#5ce2ca"
          strokeWidth=".06"
          strokeDasharray=".12 .07"
        />
      ))}
      {Object.entries(furniture).map(([name, b]) => (
        <rect
          key={name}
          x={b.x - b.width / 2}
          y={-b.y - b.depth / 2}
          width={b.width}
          height={b.depth}
          rx=".08"
          fill="#7b8d99"
        >
          <title>{name}</title>
        </rect>
      ))}
      {rooms.map((r) => (
        <text
          key={r.name}
          x={r.x}
          y={-r.y + 1.48}
          fontSize=".31"
          textAnchor="middle"
          fontWeight="600"
          stroke="#293745"
          strokeWidth=".055"
          paintOrder="stroke"
          fill={roomAt(pose) === r ? "#ffc37b" : "#f1f5f9"}
        >
          {r.name}
        </text>
      ))}
      <circle
        cx={pad.x}
        cy={-pad.y}
        r={pad.radius}
        fillOpacity=".2"
        fill="#ffac47"
        stroke={parked(pose) ? "#68f5ac" : "#ffac47"}
        strokeWidth=".05"
      />
      {fleet.robots.map((b) => (
        <g key={b.id} transform={`translate(${b.x} ${-b.y}) rotate(${(-b.yaw * 180) / Math.PI})`}>
          <title>{b.name}</title>
          <circle
            r=".25"
            fill={b.id === pose.id ? "#167af0" : "#23776b"}
            stroke="#81c6ff"
            strokeWidth=".025"
          />
          <path d="M.18 0L-.12 -.14L-.05 0L-.12 .14Z" fill="white" />
        </g>
      ))}
    </svg>
  );
}

export default function Simulator() {
  const canvas = useRef<HTMLCanvasElement>(null);
  const scene = useRef<Scene | null>(null);
  const [simulation] = useState(() => new Simulation());
  const [fleet, setFleet] = useState(() => simulation.snapshot());
  const [error, setError] = useState("");
  const pose = fleet.robots.find((b) => b.id === fleet.selected)!;
  const navigating = fleet.robots.some((b) => b.destination !== null);
  function execute(name: string, args: Record<string, unknown> = {}) {
    try {
      simulation.command(name, args);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Command failed.");
    }
  }
  const [view, setView] = useState<View>("Home");
  const [status, setStatus] = useState<"loading" | "ready" | "fallback">("loading");
  const [held, setHeld] = useState<Set<Key>>(() => new Set());
  // Separate sources let a pointer and a keyboard key release independently.
  const inputs = useRef(new Map<string, Key>());
  const press = useCallback(
    (source: string, key?: Key) => {
      if (key) {
        setError("");
        inputs.current.set(source, key);
      } else {
        if (!inputs.current.delete(source)) return;
        setFleet(simulation.snapshot());
      }
      setHeld(new Set(inputs.current.values()));
    },
    [simulation],
  );
  const stop = useCallback(() => {
    simulation.command("simulation_stop");
  }, [simulation]);
  const reset = () => simulation.command("simulation_reset");
  useEffect(
    () =>
      simulation.subscribe((name, args) => {
        const next = simulation.snapshot();
        setError("");
        if (name === "simulation_reset" || name === "simulation_load_environment")
          scene.current?.resetCamera();
        if (!args.robot_id || args.robot_id === next.selected || name === "simulation_select_robot") {
          inputs.current.clear();
          setHeld(new Set());
        }
        setFleet(next);
      }),
    [simulation],
  );

  useEffect(() => {
    const controller = new AbortController();
    const target = canvas.current!;
    const fallback = () => {
      if (controller.signal.aborted) return;
      scene.current?.dispose();
      scene.current = null;
      setStatus("fallback");
      setView("Map");
    };
    target.addEventListener("webglcontextlost", fallback);
    void import("./scene")
      .then((m) => m.createScene(target, controller.signal))
      .then((instance) => {
        if (!instance) return;
        if (controller.signal.aborted) return instance.dispose();
        scene.current = instance;
        setStatus("ready");
      })
      .catch(fallback);
    return () => {
      controller.abort();
      target.removeEventListener("webglcontextlost", fallback);
      scene.current?.dispose();
      scene.current = null;
    };
  }, []);

  useEffect(() => {
    if (!held.size && !navigating && status === "ready" && view !== "Map") scene.current?.draw(fleet, view);
  }, [fleet, view, status, held, navigating]);

  useEffect(() => {
    if (!held.size && !navigating) return;
    let last = performance.now();
    let published = 0;
    function update(now: number) {
      if (held.size && !inputs.current.size) return;
      simulation.tick(held, (now - last) / 1000);
      last = now;
      const next = simulation.snapshot();
      // Render 3D at display rate. React only needs changes to counters and
      // controls at 15 Hz, except on the SVG map and at the end of a route.
      if (status === "ready" && view !== "Map") scene.current?.draw(next, view);
      if (
        view === "Map" ||
        now - published >= 1000 / 15 ||
        (navigating && !next.robots.some((b) => b.destination))
      ) {
        published = now;
        setFleet(next);
      }
      frame = requestAnimationFrame(update);
    }
    let frame = requestAnimationFrame(update);
    return () => cancelAnimationFrame(frame);
  }, [simulation, held, navigating, status, view]);

  useEffect(() => {
    function down(event: KeyboardEvent) {
      if (event.altKey || event.metaKey || event.ctrlKey || document.querySelector("dialog[open]")) return;
      if (
        event.target instanceof HTMLElement &&
        event.target.closest("input, textarea, select, dialog, [contenteditable]")
      )
        return;
      if (
        event.code === "Space" &&
        !navigating &&
        !inputs.current.size &&
        event.target instanceof HTMLButtonElement
      )
        return;
      if (event.code === "Space" || event.code === "Escape") {
        event.preventDefault();
        stop();
        return;
      }
      const key = shortcuts[event.code];
      if (!key) return;
      event.preventDefault();
      if (!event.repeat) press(event.code, key);
    }
    function up(event: KeyboardEvent) {
      press(event.code);
    }
    function focus(event: FocusEvent) {
      if (
        inputs.current.size &&
        event.target instanceof HTMLElement &&
        event.target.closest("dialog, input, textarea, select, [contenteditable]")
      ) {
        inputs.current.clear();
        setHeld(new Set());
        setFleet(simulation.snapshot());
      }
    }
    document.addEventListener("focusin", focus);
    window.addEventListener("keydown", down);
    window.addEventListener("keyup", up);
    window.addEventListener("blur", stop);
    document.addEventListener("visibilitychange", stop);
    return () => {
      document.removeEventListener("focusin", focus);
      window.removeEventListener("keydown", down);
      window.removeEventListener("keyup", up);
      window.removeEventListener("blur", stop);
      document.removeEventListener("visibilitychange", stop);
    };
  }, [press, stop, simulation, navigating]);

  function button(key: Key) {
    const Icon = icons[key];
    return (
      <button
        key={key}
        type="button"
        aria-label={keys[key]}
        title={keys[key]}
        aria-pressed={held.has(key)}
        onPointerDown={(e) => {
          if (e.button !== 0) return;
          e.currentTarget.setPointerCapture(e.pointerId);
          press(String(e.pointerId), key);
        }}
        onLostPointerCapture={(e) => press(String(e.pointerId))}
        onPointerCancel={(e) => press(String(e.pointerId))}
        onPointerUp={(e) => press(String(e.pointerId))}
        onContextMenu={(e) => e.preventDefault()}
        onClick={(e) => {
          if (e.detail === 0) {
            simulation.tick(new Set([key]), 0.05);
            setFleet(simulation.snapshot());
          }
        }}
      >
        <Icon size={19} />
        <kbd>{key.toUpperCase()}</kbd>
      </button>
    );
  }

  const success = parked(pose) && !held.size;
  return (
    <main className={styles.sim}>
      <header>
        <Link href="/" prefetch={false} aria-label="Back to Studio">
          <ChevronLeft size={19} />
          Studio
        </Link>
        <h1>
          Sourccey <span>Simulator</span>
        </h1>
        <button onClick={reset}>
          <RotateCcw size={16} /> Reset
        </button>
      </header>
      <nav className={styles.fleet} aria-label="Simulated fleet">
        <select
          aria-label="Selected robot"
          value={fleet.selected}
          onChange={(e) => {
            execute("simulation_select_robot", { robot_id: e.target.value });
            e.currentTarget.blur();
          }}
        >
          {fleet.robots.map((b) => (
            <option key={b.id} value={b.id}>
              {b.name}
            </option>
          ))}
        </select>
        <button
          aria-label="Add robot"
          title="Add robot"
          disabled={fleet.robots.length >= maxRobots}
          onClick={() => execute("simulation_spawn_robot")}
        >
          + Robot
        </button>
        <select
          aria-label="Navigate to room"
          value=""
          onChange={(e) => {
            execute("simulation_navigate", { robot_id: fleet.selected, room: e.target.value });
            e.currentTarget.blur();
          }}
        >
          <option value="" disabled>
            Go to…
          </option>
          {rooms.map((r) => (
            <option key={r.name}>{r.name}</option>
          ))}
        </select>
        <SimulatorMissions simulation={simulation} />
      </nav>
      <section className={styles.viewport} aria-label="Home simulator">
        <canvas
          ref={canvas}
          hidden={view === "Map"}
          aria-label={`Simulated Sourccey · ${roomAt(pose).name}`}
        />
        {view === "Map" && <FloorPlan fleet={fleet} />}
        {status === "loading" && view !== "Map" && <div className={styles.loading}>Loading Sourccey…</div>}
        <div className={styles.views} role="group" aria-label="Camera">
          {(Object.keys(views) as View[]).map((v) => {
            const Icon = views[v];
            return (
              <button
                key={v}
                disabled={status === "fallback" && v !== "Map"}
                aria-pressed={v === view}
                onClick={() => setView(v)}
              >
                <Icon size={16} />
                {v}
              </button>
            );
          })}
        </div>
        <div className={styles.hint}>
          {status === "fallback"
            ? "3D unavailable · Map controls active"
            : view === "Home"
              ? "Drag to orbit · Scroll or pinch to zoom"
              : view === "Follow"
                ? "Teal strips mark open doorways"
                : view === "Eyes"
                  ? "Simulated front camera"
                  : "Teal lines mark doorways"}
        </div>
      </section>
      <footer>
        <div className={styles.task}>
          <small aria-live="polite">{roomAt(pose).name} · Doorway practice</small>
          <strong aria-live="polite">
            {error ||
              (pose.destination
                ? "Going to " + pose.destination
                : pose.blocked && !held.size
                  ? "Path blocked"
                  : success
                    ? "Parked!"
                    : parked(pose)
                      ? "Release to park"
                      : roomAt(pose).name === "Bedroom"
                        ? "Park on the orange circle"
                        : "Drive through to the bedroom")}
          </strong>
          <span>
            {held.size && pose.blocked ? "Path blocked" : distance(pose).toFixed(2) + " m to center"} · Lift{" "}
            {Math.round(pose.lift * 100)} cm
          </span>
        </div>
        <div className={styles.pad} role="group" aria-label="Drive">
          {button("z")}
          {button("w")}
          {button("x")}
          {button("a")}
          {button("s")}
          {button("d")}
        </div>
        <div className={styles.lift} role="group" aria-label="Lift">
          {button("q")}
          {button("e")}
        </div>
        <button className={styles.stop} onClick={stop}>
          <Square size={15} fill="currentColor" />
          {fleet.robots.length > 1 ? "Stop all" : "Stop"}
        </button>
        <div className={styles.helper}>Hold to drive · Z/X turn · Q/E lift · Space stops</div>
      </footer>
    </main>
  );
}
