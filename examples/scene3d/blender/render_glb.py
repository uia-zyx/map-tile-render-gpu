"""Fixed offline Blender script. Invoke with render.py, not a web server."""
import argparse
import json
from pathlib import Path
import sys
import time

import bpy
from mathutils import Vector


def arguments():
    p = argparse.ArgumentParser()
    p.add_argument("--source", required=True)
    p.add_argument("--output", required=True)
    p.add_argument("--engine", choices=("cycles", "eevee"), required=True)
    p.add_argument("--device", choices=("cpu", "cuda", "optix", "hip", "oneapi", "metal", "auto"), required=True)
    p.add_argument("--size", type=int, required=True)
    p.add_argument("--samples", type=int, required=True)
    p.add_argument("--view", choices=("nadir", "oblique"), required=True)
    p.add_argument("--no-denoise", action="store_true")
    return p.parse_args(sys.argv[sys.argv.index("--") + 1:])


def configure_device(scene, engine, device):
    if engine == "eevee":
        if device != "auto":
            raise ValueError("EEVEE uses the host graphics backend; select device auto")
        # Blender 4.3 background mode does not expose gpu.platform before render.
        return {"selection": "auto; graphics driver selected by EEVEE",
                "physical_gpu_verified": False}
    if device == "cpu":
        scene.cycles.device = "CPU"
        return {"selection": "cpu"}
    if device == "auto":
        raise ValueError("Select CPU or an explicit Cycles compute device")
    prefs = bpy.context.preferences.addons["cycles"].preferences
    try:
        prefs.compute_device_type = device.upper()
        prefs.refresh_devices()
    except (TypeError, RuntimeError) as exc:
        raise RuntimeError(f"Requested Cycles {device}: unsupported device backend in this Blender build; no CPU fallback") from exc
    devices = [d for d in prefs.devices if d.type == device.upper()]
    if not devices:
        raise RuntimeError(f"Requested Cycles {device}: no matching device found; no CPU fallback")
    for d in prefs.devices:
        d.use = d.type == device.upper()
    scene.cycles.device = "GPU"
    return {"selection": device, "devices": [d.name for d in devices]}


def main():
    a = arguments()
    started = time.monotonic()
    bpy.ops.wm.read_factory_settings(use_empty=True)
    bpy.ops.import_scene.gltf(filepath=a.source)
    scene = bpy.context.scene
    meshes = [o for o in scene.objects if o.type == "MESH"]
    if not meshes:
        raise ValueError("No mesh geometry in GLB")
    bounds = [o.matrix_world @ Vector(v) for o in meshes for v in o.bound_box]
    lo = Vector(tuple(min(v[i] for v in bounds) for i in range(3)))
    hi = Vector(tuple(max(v[i] for v in bounds) for i in range(3)))
    center = (lo + hi) / 2
    span = max(hi[i] - lo[i] for i in range(3))
    if not span > 0:
        raise ValueError("Empty scene bounds")
    direction = Vector((0, 0, 1) if a.view == "nadir" else (0.25, -0.5, 1)).normalized()
    bpy.ops.object.camera_add(location=center + direction * span * 2)
    camera = bpy.context.object
    camera.rotation_euler = (-direction).to_track_quat("-Z", "Y").to_euler()
    camera.data.type = "ORTHO"
    camera.data.clip_start = max(span / 100000, 0.001)
    camera.data.clip_end = span * 10
    scene.camera = camera
    bpy.context.view_layer.update()
    inv = camera.matrix_world.inverted()
    projected = [inv @ v for v in bounds]
    camera.data.ortho_scale = max(max(v[i] for v in projected) - min(v[i] for v in projected)
                                 for i in (0, 1)) * 1.05
    bpy.ops.object.light_add(type="SUN", location=center + Vector((1, -1, 2)) * span)
    sun = bpy.context.object
    sun.rotation_euler = Vector((-0.45, 0.35, -1)).to_track_quat("-Z", "Y").to_euler()
    sun.data.energy = 3.0
    sun.data.angle = 0.035
    scene.world = bpy.data.worlds.new("RustMap experiment sky")
    scene.world.use_nodes = True
    bg = scene.world.node_tree.nodes.get("Background")
    bg.inputs["Color"].default_value = (0.45, 0.55, 0.70, 1.0)
    bg.inputs["Strength"].default_value = 0.5
    scene.render.engine = "CYCLES" if a.engine == "cycles" else "BLENDER_EEVEE_NEXT"
    device = configure_device(scene, a.engine, a.device)
    if a.engine == "cycles":
        scene.cycles.samples = a.samples
        scene.cycles.use_denoising = not a.no_denoise
    else:
        scene.eevee.taa_render_samples = a.samples
    scene.render.resolution_x = a.size
    scene.render.resolution_y = a.size
    scene.render.resolution_percentage = 100
    scene.render.image_settings.file_format = "PNG"
    scene.render.filepath = a.output
    scene.view_settings.view_transform = "AgX"
    source_meshes = {o.data.as_pointer(): o.data for o in meshes}
    metadata = {"engine": a.engine, "device": device, "blender": bpy.app.version_string,
                "size": a.size, "samples": a.samples,
                "denoise": a.engine == "cycles" and not a.no_denoise,
                "mesh_objects": len(meshes), "unique_meshes": len(source_meshes),
                "source_faces": sum(len(o.data.polygons) for o in meshes),
                "unique_mesh_faces": sum(len(data.polygons) for data in source_meshes.values()),
                "unique_mesh_vertices": sum(len(data.vertices) for data in source_meshes.values()),
                "camera": {"view": a.view, "location": list(camera.location),
                           "rotation": list(camera.rotation_euler), "ortho_scale": camera.data.ortho_scale},
                "source_bounds": [list(lo), list(hi)]}
    before = time.monotonic()
    bpy.ops.render.render(write_still=True)
    metadata["render_seconds"] = time.monotonic() - before
    metadata["total_seconds"] = time.monotonic() - started
    Path(a.output + ".json").write_text(json.dumps(metadata, indent=2) + "\n")


if __name__ == "__main__":
    main()
