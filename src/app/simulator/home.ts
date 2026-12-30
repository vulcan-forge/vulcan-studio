import * as T from "three";
import { RoundedBoxGeometry } from "three/examples/jsm/geometries/RoundedBoxGeometry.js";
import { mergeGeometries } from "three/examples/jsm/utils/BufferGeometryUtils.js";
import { bounds, center as midpoint, doorways, furniture, opening, pad, partitions } from "./motion";

// Bake the static furnishings into one vertex-coloured mesh. Room coordinates match the URDF.
export function home() {
  const pieces: T.BufferGeometry[] = [];
  function add(geometry: T.BufferGeometry, color: string, x: number, y: number, z: number) {
    const g = geometry.index ? geometry.toNonIndexed() : geometry;
    g.deleteAttribute("uv");
    const rgb = new T.Color(color);
    const colors = new Float32Array(g.getAttribute("position").count * 3);
    for (let i = 0; i < colors.length; i += 3) rgb.toArray(colors, i);
    g.setAttribute("color", new T.BufferAttribute(colors, 3));
    pieces.push(g.translate(x, y, z));
  }
  function box(c: string, x: number, y: number, z: number, w: number, d: number, h: number, r = 0) {
    add(r ? new RoundedBoxGeometry(w, d, h, 2, r) : new T.BoxGeometry(w, d, h), c, x, y, z);
  }
  function cylinder(c: string, x: number, y: number, z: number, r: number, h: number, bottom = r) {
    add(new T.CylinderGeometry(r, bottom, h, 24).rotateX(Math.PI / 2), c, x, y, z);
  }

  const white = "#f8f1df",
    oak = "#b77749",
    walnut = "#744535",
    brass = "#bc863f";
  const { west, east, north: y, south } = bounds;
  const width = east - west,
    depth = y - south;
  box(walnut, midpoint.x, midpoint.y, -0.115, width, depth, 0.18);
  for (let j = 0; j < 37; j++) {
    const split = ((j * 1.83) % 4) - 2;
    for (const [a, b] of [
      [west, split],
      [split, east],
    ] as const) {
      box(
        ["#dcb58d", "#e4c299", "#dfbc95", "#d8af88"][(j + (a === west ? 0 : 1)) % 4]!,
        (a + b) / 2,
        south + ((j + 0.5) * depth) / 37,
        -0.015,
        b - a - 0.005,
        depth / 37 - 0.004,
        0.03,
      );
    }
  }
  // Hide the tall back walls and their decoration when the follow camera
  // crosses the edge of the floor plan.
  const floor = pieces.splice(0);
  box("#e9decc", west - 0.045, midpoint.y, 1.32, 0.09, depth, 2.64);
  box("#a7c2bd", midpoint.x, y + 0.045, 1.32, width + 0.18, 0.09, 2.64);
  box(white, west, midpoint.y, 0.06, 0.05, depth, 0.12);
  box(white, midpoint.x, y, 0.06, width, 0.05, 0.12);

  // Window, sill and a pair of framed prints.
  box("#b6e3fc", 1.67, y - 0.025, 1.5, 2.14, 0.04, 1.58);
  for (const i of [-1, 0, 1]) {
    box(white, 1.67 + i * 1.07, y - 0.061, 1.5, 0.055, 0.074, 1.64);
    box(white, 1.67, y - 0.065, 1.5 + i * 0.79, 2.18, 0.075, 0.055);
  }
  box(white, 1.67, y - 0.085, 0.68, 2.29, 0.18, 0.065);
  for (const i of [-1, 1]) {
    const cx = -0.84 + i * 0.42;
    box(walnut, cx, y - 0.03, 1.62, 0.69, 0.06, 0.94);
    box(white, cx, y - 0.064, 1.62, 0.63, 0.012, 0.88);
    add(new T.CircleGeometry(0.2, 32).rotateX(Math.PI / 2), i === 1 ? "#cc7755" : "#d8a94a", cx, y - 0.073, 1.73);
    box(i === 1 ? "#315868" : "#578b78", cx, y - 0.077, 1.44, 0.5, 0.01, 0.27);
  }

  box("#252c37", -2.95, furniture.cabinet.y, 1.32, 0.065, 1.72, 1.0);
  box("#37404f", -2.91, furniture.cabinet.y, 1.32, 0.02, 1.65, 0.93);
  const material = new T.MeshLambertMaterial({ vertexColors: true });
  const backdrop = new T.Mesh(mergeGeometries(pieces), material);
  backdrop.receiveShadow = true;
  pieces.length = 0;
  pieces.push(...floor);
  const s = furniture.sofa;
  box("#33585e", s.x, s.y, 0.24, s.width, s.depth, 0.32, 0.08);
  box("#457079", s.x, s.y + 0.32, 0.58, 2.36, 0.26, 0.73, 0.1);
  for (const i of [-1, 1]) {
    box("#52838a", s.x + i * 0.5, s.y - 0.1, 0.47, 0.99, 0.71, 0.19, 0.07);
    box("#42727a", s.x + i * 1.11, s.y, 0.48, 0.21, 0.91, 0.44, 0.075);
    add(
      new RoundedBoxGeometry(0.36, 0.19, 0.36, 3, 0.085).rotateY(i * 0.16).rotateX(-0.22),
      i === 1 ? "#ffd493" : "#ed9661",
      s.x + i * 0.76,
      s.y + 0.02,
      0.72,
    );
  }
  const t = furniture.table;
  box("#c56e4d", t.x, t.y, 0.008, 2.52, 1.58, 0.016);
  box("#f4cb98", t.x, t.y, 0.017, 2.36, 1.42, 0.003);
  box("#ce7958", t.x, t.y, 0.02, 2.28, 1.34, 0.004);
  for (const i of [-1, 1])
    for (const j of [-1, 1]) cylinder(walnut, t.x + 0.46 * i, t.y + 0.19 * j, 0.21, 0.04, 0.39);
  box(oak, t.x, t.y, 0.436, t.width, t.depth, 0.08, 0.035);
  box("#294756", t.x - 0.19, t.y, 0.5, 0.31, 0.24, 0.05);
  box(white, t.x - 0.17, t.y, 0.54, 0.24, 0.21, 0.03);
  cylinder(white, t.x + 0.29, t.y, 0.55, 0.07, 0.15, 0.055);
  cylinder(walnut, t.x + 0.29, t.y, 0.626, 0.059, 0.003);

  const c = furniture.cabinet;
  box(oak, c.x, c.y, 0.34, c.width, c.depth, 0.56, 0.032);
  for (const i of [-1, 0, 1]) box("#db9c62", c.x + 0.23, c.y + i * 0.594, 0.34, 0.018, 0.56, 0.49);
  const l = furniture.lamp;
  cylinder(brass, l.x, l.y, 0.025, 0.19, 0.05);
  cylinder(brass, l.x, l.y, 0.78, 0.019, 1.5);
  cylinder("#ffdfa3", l.x, l.y, 1.57, 0.17, 0.34, 0.27);
  const p = furniture.plant;
  cylinder("#c67251", p.x, p.y, 0.205, 0.215, 0.41, 0.154);
  for (let i = 0; i < 12; i++) {
    const a = i * 2.4;
    add(
      new T.SphereGeometry(1, 10, 8)
        .scale(0.09, 0.045, 0.41)
        .rotateY(0.35 + (i % 4) * 0.2)
        .rotateZ(a),
      i % 2 ? "#40855f" : "#639b62",
      p.x + 0.15 * Math.cos(a),
      p.y + 0.15 * Math.sin(a),
      0.68 + (i % 3) * 0.08,
    );
  }

  // Kitchen with tiled floor, worktops, sink and hob.
  for (let i = 0; i < 8; i++)
    for (let j = 0; j < 9; j++)
      box(
        (i + j) % 2 ? "#d8dbce" : "#e4e5d8",
        3 + ((i + 0.5) * 4.2) / 8,
        -2.35 + ((j + 0.5) * 4.7) / 9,
        0.002,
        4.2 / 8 - 0.008,
        4.7 / 9 - 0.008,
        0.004,
      );
  const { counter, fridge, island, desk, chair, shelf, bed, dresser } = furniture;
  for (const b of [counter, island]) {
    box("#538477", b.x, b.y, 0.45, b.width, b.depth, 0.88);
    box(white, b.x, b.y, 0.925, b.width + 0.05, b.depth + 0.05, 0.07, 0.025);
    const count = b === counter ? 6 : 3;
    for (let i = 0; i < count; i++) {
      const x = b.x - b.width / 2 + ((i + 0.5) * b.width) / count;
      box("#75a193", x, b.y - b.depth / 2, 0.48, b.width / count - 0.025, 0.035, 0.78);
      box(brass, x, b.y - b.depth / 2 - 0.03, 0.78, 0.18, 0.04, 0.03);
    }
  }
  box("#425364", 4.59, 1.98, 0.965, 0.73, 0.53, 0.018);
  for (const i of [-1, 1])
    for (const j of [-1, 1]) cylinder("#1f303f", 4.59 + i * 0.17, 1.98 + j * 0.125, 0.982, 0.106, 0.02);
  box("#91a5ad", 5.67, 2, 0.969, 0.72, 0.46, 0.018);
  cylinder("#74838d", 5.67, 2.26, 1.1, 0.027, 0.27);
  box("#74838d", 5.67, 2.17, 1.23, 0.055, 0.2, 0.055);
  box("#d5dfe1", fridge.x, fridge.y, 0.96, fridge.width, fridge.depth, 1.92, 0.055);
  box("#657786", 6.39, 1.13, 0.58, 0.02, 0.85, 0.024);
  box("#657786", 6.37, 0.82, 1.1, 0.05, 0.035, 0.6);
  for (const x of [4.47, 5.51, 6.55]) box(white, x, 2.16, 1.92, 1.01, 0.36, 0.73, 0.025);
  cylinder("#ba623f", island.x, island.y, 1.02, 0.2, 0.11, 0.12);
  for (const i of [-1, 0, 1])
    add(new T.SphereGeometry(0.08, 10, 8), i ? "#f6a92c" : "#a3bf44", island.x + i * 0.105, island.y, 1.1);

  // Office and bedroom.
  box("#698c91", -1.45, -4.44, 0.009, 2.46, 2.55, 0.018);
  box(oak, desk.x, desk.y, 0.76, desk.width, desk.depth, 0.08);
  for (const i of [-1, 1]) box(walnut, desk.x, desk.y + i * 0.94, 0.39, 0.74, 0.09, 0.75);
  box("#293345", -2.74, desk.y, 1.18, 0.075, 0.94, 0.6);
  box("#85bfce", -2.696, desk.y, 1.19, 0.015, 0.86, 0.49);
  box("#293345", -2.32, desk.y, 0.82, 0.2, 0.54, 0.04);
  cylinder("#3a464c", chair.x, chair.y, 0.24, 0.095, 0.44, 0.24);
  box("#b95238", chair.x, chair.y, 0.49, chair.width, chair.depth, 0.14, 0.06);
  box("#c46849", chair.x + 0.24, chair.y, 0.75, 0.1, chair.depth, 0.55, 0.04);
  box(walnut, shelf.x, shelf.y, 0.55, shelf.width, shelf.depth, 1.1);
  for (let i = 0; i < 14; i++)
    for (const h of [0.32, 0.84])
      box(
        ["#dcb16a", "#607f7b", "#b95b3a", white][i % 4]!,
        shelf.x - 0.9 + i * 0.137,
        shelf.y - 0.22,
        h,
        0.126,
        0.06,
        0.4 - (i % 3) * 0.044,
      );
  box("#f4d6c1", 6.2, -3.99, 0.009, 1.94, 2.91, 0.018);
  box(walnut, bed.x, bed.y, 0.22, bed.width, bed.depth, 0.38, 0.04);
  box(white, bed.x, bed.y, 0.49, bed.width, bed.depth, 0.24, 0.08);
  box("#7889ba", bed.x, bed.y - 0.34, 0.61, bed.width, 1.44, 0.18, 0.07);
  box("#b2c2e9", bed.x, bed.y - 0.78, 0.71, bed.width, 0.32, 0.05);
  for (const i of [-1, 1]) box(white, bed.x + i * 0.35, -2.84, 0.69, 0.62, 0.43, 0.17, 0.08);
  box(oak, dresser.x, dresser.y, 0.39, dresser.width, dresser.depth, 0.78, 0.03);
  for (const h of [0.16, 0.4, 0.64]) box(brass, dresser.x, dresser.y - 0.33, h, 0.32, 0.04, 0.045);

  // Low cutaway walls keep the robot visible outside. The camera sees the same
  // openings with full-height partitions, door casings and lintels.
  function dividers(full: boolean) {
    const height = full ? 2.64 : 0.54;
    for (const b of partitions) {
      box("#dbcabb", b.x, b.y, height / 2, b.width, b.depth, height);
      box(white, b.x, b.y, height, b.width + 0.008, b.depth + 0.008, 0.025);
    }
    for (const door of doorways) {
      const { x, y, vertical } = door;
      const trim = (color: string, offset: number, z: number, span: number, h: number) => {
        box(
          color,
          x + (vertical ? 0 : offset),
          y + (vertical ? offset : 0),
          z,
          vertical ? 0.19 : span,
          vertical ? span : 0.19,
          h,
        );
      };
      const jamb = full ? 2.1 : 0.91;
      for (const side of [-1, 1]) trim(oak, side * (opening / 2 + 0.045), jamb / 2, 0.09, jamb);
      trim("#40988c", 0, 0.008, opening, 0.012);
      if (full) {
        trim("#dbcabb", 0, 2.37, opening, 0.54);
        trim(oak, 0, 2.145, opening + 0.18, 0.09);
      }
    }
  }
  const mesh = new T.Mesh(mergeGeometries(pieces), material);
  mesh.receiveShadow = true;
  pieces.length = 0;
  dividers(false);
  for (const x of [west, east]) box(white, x, midpoint.y, 0.065, 0.045, depth, 0.13);
  for (const y of [bounds.north, south]) box(white, midpoint.x, y, 0.065, width, 0.045, 0.13);
  const cutaway = new T.Mesh(mergeGeometries(pieces), mesh.material);
  cutaway.receiveShadow = true;
  // Close the cutaway only for the onboard camera.
  pieces.length = 0;
  dividers(true);
  box("#efe2cf", east + 0.045, midpoint.y, 1.32, 0.09, depth, 2.64);
  box("#bad3cf", midpoint.x, south - 0.045, 1.32, width, 0.09, 2.64);
  box(white, midpoint.x, south, 0.06, width, 0.05, 0.12);
  box(white, east, midpoint.y, 0.06, 0.05, depth, 0.12);
  box(white, midpoint.x, midpoint.y, 2.67, width, depth, 0.06);
  const walls = new T.Mesh(mergeGeometries(pieces), mesh.material);
  const ring = new T.Mesh(new T.RingGeometry(pad.radius - 0.055, pad.radius, 64), new T.MeshBasicMaterial());
  ring.position.set(pad.x, pad.y, 0.024);
  const center = new T.Mesh(
    new T.CircleGeometry(pad.radius, 64),
    new T.MeshBasicMaterial({ transparent: true, opacity: 0.32 }),
  );
  ring.add(center);
  return { mesh, backdrop, walls, cutaway, ring, center };
}
