import * as T from "three";
import { GLTFLoader } from "three/examples/jsm/loaders/GLTFLoader.js";
import { OrbitControls } from "three/examples/jsm/controls/OrbitControls.js";
import { home } from "./home";
import { center as midpoint, parked } from "./motion";
import type { Snapshot } from "./fleet";

function dispose(root: T.Object3D) {
  root.traverse((node) => {
    if (!(node instanceof T.Mesh)) return;
    node.geometry.dispose();
    for (const m of [node.material].flat()) m.dispose();
  });
}

export async function createScene(canvas: HTMLCanvasElement, signal: AbortSignal) {
  const res = await fetch("/sourccey-v11.glb", { signal });
  if (!res.ok) throw new Error("Missing robot preview");
  const robot = (await new GLTFLoader().parseAsync(await res.arrayBuffer(), "")).scene;
  if (signal.aborted) {
    dispose(robot);
    return;
  }

  const renderer = new T.WebGLRenderer({ canvas, antialias: true, alpha: true });
  renderer.setPixelRatio(Math.min(devicePixelRatio, 1.5));
  renderer.shadowMap.enabled = true;
  renderer.shadowMap.type = T.PCFShadowMap;
  const scene = new T.Scene();
  const { mesh, backdrop, walls, cutaway, ring, center } = home();
  walls.visible = false;
  const sun = new T.DirectionalLight(0xfff3d9, 2.2);
  sun.target.position.set(midpoint.x, midpoint.y, 0);
  sun.position.set(midpoint.x + 5, midpoint.y - 5, 10);
  sun.castShadow = true;
  sun.shadow.mapSize.set(1024, 1024);
  Object.assign(sun.shadow.camera, { left: -7, right: 7, top: 7, bottom: -7, near: 0.1, far: 22 });
  sun.shadow.normalBias = 0.012;
  mesh.castShadow = true;
  scene.add(
    mesh,
    backdrop,
    walls,
    cutaway,
    ring,
    robot,
    sun,
    sun.target,
    new T.HemisphereLight(0xfffaff, 0xffdfc3, 1.65),
  );

  robot.traverse((node) => {
    if (node instanceof T.Mesh) {
      node.castShadow = true;
      node.geometry.computeVertexNormals();
    }
  });
  // The original and all clones share the same geometry and materials.
  function rig(model: T.Group) {
    return {
      model,
      gantry: model.getObjectByName("gantry")!,
      wheels: model.getObjectByName("base_link")!.children.filter((n) => n.name.endsWith("_wheel")),
    };
  }
  const template = robot.clone();
  const rigs = [rig(robot)];
  const arrow = new T.Mesh(new T.CircleGeometry(0.093, 3), new T.MeshBasicMaterial({ color: 0x167bff }));
  arrow.position.set(0.35, 0, 0.03);
  robot.add(arrow);
  const camera = new T.PerspectiveCamera(46, 1, 0.035, 80);
  camera.up.set(0, 0, 1);
  const controls = new OrbitControls(camera, canvas);
  controls.enablePan = false;
  controls.minPolarAngle = 0.12;
  controls.maxPolarAngle = 1.36;
  controls.minAzimuthAngle = 0.02;
  controls.maxAzimuthAngle = Math.PI / 2 - 0.02;
  controls.minDistance = 2;
  controls.maxDistance = 18;
  const eyes = new T.PerspectiveCamera(78, 1, 0.025, 20);
  eyes.up.set(0, 0, 1);
  eyes.lookAt(1, 0, -0.35);
  eyes.position.set(0.212, 0, 0.95);
  rigs[0]!.gantry.add(eyes);

  const follow = new T.PerspectiveCamera(58, 1, 0.035, 30);
  follow.up.set(0, 0, 1);
  follow.position.set(-1.15, 0, 4.6);
  follow.lookAt(1.15, 0, 0.1);
  robot.add(follow);
  let active = camera;
  const render = () => renderer.render(scene, active);
  function resetCamera() {
    const distance = Math.max(15.6, 17.5 / camera.aspect);
    controls.target.set(midpoint.x, midpoint.y, 0.52);
    camera.position.set(0.29, -0.67, 0.69).normalize().multiplyScalar(distance).add(controls.target);
    controls.maxDistance = Math.max(18, distance);
    controls.update();
  }
  function resize() {
    const { clientWidth: w, clientHeight: h } = canvas;
    if (!w || !h) return;
    renderer.setSize(w, h, false);
    camera.aspect = eyes.aspect = follow.aspect = w / h;
    follow.updateProjectionMatrix();
    camera.updateProjectionMatrix();
    eyes.updateProjectionMatrix();
    resetCamera();
    render();
  }
  const observer = new ResizeObserver(resize);
  observer.observe(canvas);
  controls.addEventListener("change", render);
  resize();
  return {
    resetCamera,
    draw(snapshot: Snapshot, view: "Home" | "Follow" | "Eyes") {
      while (rigs.length < snapshot.robots.length) {
        const model = template.clone();
        scene.add(model);
        rigs.push(rig(model));
      }
      for (let i = 0; i < rigs.length; i++) {
        const { model, gantry, wheels } = rigs[i]!;
        const p = snapshot.robots[i];
        model.visible = !!p;
        if (!p) continue;
        model.position.set(p.x, p.y, 0);
        model.rotation.z = p.yaw;
        gantry.position.z = p.lift;
        for (const wheel of wheels) wheel.rotation.y = p.spin;
        if (p.id !== snapshot.selected) continue;
        if (arrow.parent !== model) {
          model.add(arrow, follow);
          gantry.add(eyes);
        }
        ring.material.color.set(parked(p) ? 0x3ade93 : 0xff9208);
      }
      center.material.color.copy(ring.material.color);
      active = view === "Eyes" ? eyes : view === "Follow" ? follow : camera;
      walls.visible = view === "Eyes";
      backdrop.visible = view !== "Follow";
      cutaway.visible = arrow.visible = !walls.visible;
      controls.enabled = view === "Home";
      render();
    },
    dispose() {
      observer.disconnect();
      controls.removeEventListener("change", render);
      controls.dispose();
      sun.shadow.dispose();
      dispose(scene);
      renderer.dispose();
    },
  };
}
