"""Build the optional lightweight preview from V1.1/robot/urdf/Sourccey.urdf.
Run from Studio root with numpy, scipy and fast-simplification installed.
Only the checked-in GLB is needed to build or run Studio.
"""

import json
import struct
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

import fast_simplification
import numpy as np
from scipy.spatial.transform import Rotation


def vector(element, attribute):
    return [float(x) for x in element.get(attribute, "0 0 0").split()]


def build(source):
    robot = ET.parse(source).getroot()
    binary = bytearray()
    views, accessors, meshes, materials = [], [], [], []

    def accessor(array, triangles=False):
        binary.extend(bytes(-len(binary) % 4))
        views.append(dict(buffer=0, byteOffset=len(binary), byteLength=array.nbytes))
        binary.extend(array.tobytes())
        info = dict(bufferView=len(views)-1, count=len(array))
        if triangles:
            info.update(componentType=5123, type="SCALAR")
        else:
            info.update(componentType=5126, type="VEC3", min=array.min(0).tolist(), max=array.max(0).tolist())
        accessors.append(info)
        return len(accessors)-1

    nodes = {link.get("name"): dict(name=link.get("name")) for link in robot.findall("link")}
    names = list(nodes)
    for joint in robot.findall("joint"):
        parent = nodes[joint.find("parent").get("link")]
        child = joint.find("child").get("link")
        parent.setdefault("children", []).append(names.index(child))
        origin = joint.find("origin")
        nodes[child].update(translation=vector(origin, "xyz"),
                            rotation=Rotation.from_euler("xyz", vector(origin, "rpy")).as_quat().tolist())
        if joint.find("axis") is not None:
            nodes[child]["extras"] = dict(axis=vector(joint.find("axis"), "xyz"))

    for link in robot.findall("link"):
        primitives = []
        for visual in link.findall("visual"):
            mesh = visual.find("geometry/mesh")
            if visual.find("origin") is not None:
                raise ValueError("Expected V1.1 visual vertices in link coordinates")
            stl = np.fromfile(source.parent / mesh.get("filename"), dtype="(3,)f4,(3,3)f4,u2", offset=84)
            # Weld submillimetre fabrication details before simplifying for mobile GPUs.
            grid = 1.0 if len(stl) > 80000 else 0.5
            vertices, indices = np.unique(np.rint(stl["f1"].reshape(-1, 3) / grid) * grid,
                                          axis=0, return_inverse=True)
            triangles = indices.reshape(-1, 3).astype(np.int32)
            triangles = triangles[(np.diff(np.sort(triangles), axis=1) != 0).all(axis=1)]
            count = min(len(triangles), max(300, round(len(stl)**0.69)))
            points, faces = fast_simplification.simplify(vertices * vector(mesh, "scale"), triangles,
                                                        target_count=count)
            if not len(faces) or len(points) > 65535:
                raise ValueError(mesh.get("filename"))
            color = vector(visual.find("material/color"), "rgba")
            linear = [((v + 0.055) / 1.055)**2.4 for v in color[:3]]
            materials.append(dict(pbrMetallicRoughness=dict(baseColorFactor=linear+[1], metallicFactor=0.07,
                                                             roughnessFactor=0.67)))
            positions = accessor(points.astype("<f4"))
            primitives.append(dict(attributes=dict(POSITION=positions), material=len(materials)-1,
                                   indices=accessor(faces.astype("<u2").ravel(), True)))
        if primitives:
            nodes[link.get("name")]["mesh"] = len(meshes)
            meshes.append(dict(primitives=primitives))

    binary.extend(bytes(-len(binary) % 4))
    gltf = dict(asset=dict(version="2.0", generator="Vulcan Studio V1.1 preview"),
                scene=0, scenes=[dict(nodes=[names.index("base_link")])], nodes=list(nodes.values()),
                buffers=[dict(byteLength=len(binary))], bufferViews=views, accessors=accessors,
                meshes=meshes, materials=materials)
    data = json.dumps(gltf, separators=(",", ":")).encode()
    data += b" " * (-len(data) % 4)
    header = struct.pack("<4s4I", b"glTF", 2, 28+len(data)+len(binary), len(data), 0x4E4F534A)
    return header + data + struct.pack("<II", len(binary), 0x004E4942) + binary


if __name__ == "__main__":
    Path("public/sourccey-v11.glb").write_bytes(build(Path(sys.argv[1])))
