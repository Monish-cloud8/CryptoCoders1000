from __future__ import annotations

import math
import shutil
from pathlib import Path

import bpy
from mathutils import Vector


ROOT = Path(__file__).resolve().parents[2]
ASSET_DIR = ROOT / "assets" / "swarm-world"
SOURCE_DIR = ASSET_DIR / "blender" / "source"
OUT_DIR = ROOT / "public" / "models" / "swarm-world"
SOURCE_DIR.mkdir(parents=True, exist_ok=True)
OUT_DIR.mkdir(parents=True, exist_ok=True)


def reset_scene(scene_name: str) -> None:
    for obj in list(bpy.data.objects):
        bpy.data.objects.remove(obj, do_unlink=True)
    scene = bpy.context.scene
    scene.name = scene_name
    for other in list(bpy.data.scenes):
        if other != scene:
            bpy.data.scenes.remove(other)
    for action in list(bpy.data.actions):
        bpy.data.actions.remove(action)
    for datablocks in (bpy.data.meshes, bpy.data.curves, bpy.data.cameras, bpy.data.lights, bpy.data.armatures):
        for datablock in list(datablocks):
            datablocks.remove(datablock)
    for col in list(bpy.data.collections):
        if col.name != "Collection":
            bpy.data.collections.remove(col)


def material(name: str, color, rough=0.65, metallic=0.0, emission=None, emission_strength=0.0):
    mat = bpy.data.materials.get(name) or bpy.data.materials.new(name)
    mat.use_nodes = True
    mat.diffuse_color = color
    bsdf = mat.node_tree.nodes.get("Principled BSDF")
    if bsdf:
        if "Base Color" in bsdf.inputs:
            bsdf.inputs["Base Color"].default_value = color
        if "Roughness" in bsdf.inputs:
            bsdf.inputs["Roughness"].default_value = rough
        if "Metallic" in bsdf.inputs:
            bsdf.inputs["Metallic"].default_value = metallic
        if "Alpha" in bsdf.inputs:
            bsdf.inputs["Alpha"].default_value = color[3]
        if emission is not None:
            key = "Emission Color" if "Emission Color" in bsdf.inputs else "Emission"
            if key in bsdf.inputs:
                bsdf.inputs[key].default_value = (*emission, 1.0)
            if "Emission Strength" in bsdf.inputs:
                bsdf.inputs["Emission Strength"].default_value = emission_strength
    if color[3] < 1:
        mat.surface_render_method = "DITHERED"
    return mat


PALETTE = {
    "cream": material("Office_Cream", (0.82, 0.77, 0.69, 1), 0.82),
    "floor": material("Light_Oak_Floor", (0.62, 0.49, 0.34, 1), 0.84),
    "warm_white": material("Warm_White", (0.93, 0.90, 0.84, 1), 0.82),
    "wall": material("Warm_Gray_Wall", (0.40, 0.39, 0.37, 1), 0.85),
    "charcoal": material("Charcoal", (0.045, 0.055, 0.065, 1), 0.55, 0.12),
    "wood": material("Walnut_Wood", (0.30, 0.12, 0.045, 1), 0.50),
    "wood_light": material("Oak_Wood", (0.64, 0.38, 0.16, 1), 0.60),
    "brass": material("Warm_Brass", (0.64, 0.38, 0.10, 1), 0.32, 0.62),
    "metal": material("Dark_Metal", (0.12, 0.14, 0.15, 1), 0.34, 0.62),
    "glass": material("Glass", (0.38, 0.58, 0.64, 0.22), 0.10),
    "blue": material("Accent_Blue", (0.13, 0.31, 0.43, 1), 0.55),
    "green": material("Plant_Green", (0.08, 0.31, 0.16, 1), 0.88),
    "green2": material("Plant_Green_Light", (0.20, 0.46, 0.23, 1), 0.90),
    "rug": material("Rug", (0.24, 0.27, 0.26, 1), 0.96),
    "screen": material("Screen", (0.05, 0.13, 0.18, 1), 0.28, 0.08, (0.07, 0.24, 0.34), 1.2),
    "light": material("Warm_Emitter", (1.0, 0.78, 0.50, 1), 0.32, 0.0, (1.0, 0.67, 0.34), 2.4),
    "skin": material("Skin_Base", (0.80, 0.61, 0.49, 1), 0.78),
    "skin_light": material("Skin_Light", (0.90, 0.73, 0.61, 1), 0.78),
    "shirt": material("Shirt_Base", (0.008, 0.009, 0.012, 1), 0.78),
    "shirt2": material("Shirt_Trim", (0.06, 0.07, 0.08, 1), 0.70),
    "pants": material("Pants_Base", (0.025, 0.040, 0.070, 1), 0.82),
    "hair": material("Hair_Base", (0.012, 0.010, 0.012, 1), 0.84),
    "eye_white": material("Eye_White", (0.92, 0.91, 0.86, 1), 0.65),
    "eye_dark": material("Eye_Dark", (0.02, 0.03, 0.035, 1), 0.58),
    "mouth": material("Mouth", (0.35, 0.08, 0.07, 1), 0.75),
    "shoe": material("Shoe", (0.90, 0.88, 0.83, 1), 0.66),
    "accent": material("Accessory_Base", (0.88, 0.46, 0.055, 1), 0.30, 0.42),
    "gem_red": material("Crown_Gem_Red", (0.72, 0.035, 0.025, 1), 0.28, 0.12),
    "gem_blue": material("Crown_Gem_Blue", (0.035, 0.22, 0.78, 1), 0.24, 0.14),
}


def collection(name: str):
    col = bpy.data.collections.get(name) or bpy.data.collections.new(name)
    if col.name not in bpy.context.scene.collection.children:
        bpy.context.scene.collection.children.link(col)
    return col


def move_to(obj, col):
    for old in list(obj.users_collection):
        old.objects.unlink(obj)
    col.objects.link(obj)
    return obj


def assign(obj, mat):
    if hasattr(obj.data, "materials"):
        obj.data.materials.append(mat)
    return obj


def cube(name, dims, loc=(0, 0, 0), mat=None, bevel=0.06, col=None, rot=(0, 0, 0)):
    bpy.ops.mesh.primitive_cube_add(location=loc, rotation=rot)
    obj = bpy.context.object
    obj.name = name
    obj.dimensions = dims
    bpy.ops.object.transform_apply(location=False, rotation=False, scale=True)
    if bevel:
        mod = obj.modifiers.new("RoundedEdges", "BEVEL")
        mod.width = bevel
        mod.segments = 2
    if mat:
        assign(obj, mat)
    if col:
        move_to(obj, col)
    return obj


def cyl(name, radius, depth, loc=(0, 0, 0), mat=None, verts=16, col=None, rot=(0, 0, 0)):
    bpy.ops.mesh.primitive_cylinder_add(vertices=verts, radius=radius, depth=depth, location=loc, rotation=rot)
    obj = bpy.context.object
    obj.name = name
    if mat:
        assign(obj, mat)
    if col:
        move_to(obj, col)
    return obj


def cone(name, radius1, radius2, depth, loc=(0, 0, 0), mat=None, verts=8, col=None, rot=(0, 0, 0)):
    bpy.ops.mesh.primitive_cone_add(
        vertices=verts,
        radius1=radius1,
        radius2=radius2,
        depth=depth,
        location=loc,
        rotation=rot,
    )
    obj = bpy.context.object
    obj.name = name
    if mat:
        assign(obj, mat)
    if col:
        move_to(obj, col)
    return obj


def sphere(name, radius, loc=(0, 0, 0), mat=None, col=None, scale=(1, 1, 1), subdivisions=2):
    bpy.ops.mesh.primitive_ico_sphere_add(subdivisions=subdivisions, radius=radius, location=loc)
    obj = bpy.context.object
    obj.name = name
    obj.scale = scale
    bpy.ops.object.transform_apply(location=False, rotation=False, scale=True)
    if mat:
        assign(obj, mat)
    if col:
        move_to(obj, col)
    return obj


def torus(name, major, minor, loc=(0, 0, 0), rot=(0, 0, 0), mat=None, col=None):
    bpy.ops.mesh.primitive_torus_add(major_radius=major, minor_radius=minor, major_segments=24, minor_segments=8, location=loc, rotation=rot)
    obj = bpy.context.object
    obj.name = name
    if mat:
        assign(obj, mat)
    if col:
        move_to(obj, col)
    return obj


def text_mesh(name, body, loc, size, mat, col, extrude=0.012):
    bpy.ops.object.text_add(location=loc, rotation=(math.radians(90), 0, 0))
    obj = bpy.context.object
    obj.name = name
    obj.data.body = body
    obj.data.align_x = "CENTER"
    obj.data.align_y = "CENTER"
    obj.data.size = size
    obj.data.extrude = extrude
    obj.data.bevel_depth = 0.004
    assign(obj, mat)
    move_to(obj, col)
    bpy.context.view_layer.objects.active = obj
    obj.select_set(True)
    bpy.ops.object.convert(target="MESH")
    return obj


def plant(name, loc, scale, col):
    x, y, z = loc
    cyl(f"{name}_Pot", 0.34 * scale, 0.54 * scale, (x, y, z + 0.27 * scale), PALETTE["wood_light"], 12, col)
    cyl(f"{name}_Soil", 0.28 * scale, 0.04 * scale, (x, y, z + 0.55 * scale), PALETTE["charcoal"], 12, col)
    for i in range(8):
        a = i / 8 * math.tau
        leaf = sphere(
            f"{name}_Leaf_{i}",
            0.38 * scale,
            (x + math.cos(a) * 0.20 * scale, y + math.sin(a) * 0.20 * scale, z + (0.88 + (i % 3) * 0.17) * scale),
            PALETTE["green"] if i % 2 else PALETTE["green2"],
            col,
            (0.48, 0.25, 1.2),
        )
        leaf.rotation_euler[2] = a
        leaf.rotation_euler[0] = math.radians(20 + (i % 3) * 7)


def desk_cluster(prefix: str, x: float, y: float, facing: float, col):
    # Dense reference-style background workstations. These are environmental
    # dressing only; live swarm agents still use the one shared circular table.
    for row in range(2):
        for column in range(3):
            local_x = (column - 1) * 1.75
            local_y = row * 1.65
            c, s = math.cos(facing), math.sin(facing)
            px = x + local_x * c - local_y * s
            py = y + local_x * s + local_y * c
            top = cube(f"{prefix}_Desk_{row}_{column}", (1.45, 0.72, 0.10), (px, py, 0.78), PALETTE["warm_white"], 0.05, col, (0, 0, facing))
            # slab legs in the clean, pale reference style
            for side in (-1, 1):
                lx = px + math.cos(facing) * side * 0.58
                ly = py + math.sin(facing) * side * 0.58
                cube(f"{prefix}_Leg_{row}_{column}_{side}", (0.12, 0.54, 0.72), (lx, ly, 0.39), PALETTE["warm_white"], 0.035, col, (0, 0, facing))
            # monitor with slightly smiling screen accent
            mx = px - math.sin(facing) * 0.03
            my = py + math.cos(facing) * 0.07
            cube(f"{prefix}_Monitor_{row}_{column}", (0.70, 0.08, 0.43), (mx, my, 1.16), PALETTE["charcoal"], 0.04, col, (0, 0, facing))
            screen = cube(f"{prefix}_Screen_{row}_{column}", (0.60, 0.018, 0.34), (mx - math.sin(facing) * 0.045, my + math.cos(facing) * 0.045, 1.16), PALETTE["screen"], 0.025, col, (0, 0, facing))
            screen.name += "_Decorative"
            cyl(f"{prefix}_Stem_{row}_{column}", 0.035, 0.30, (px, py, 0.92), PALETTE["metal"], 10, col)
            # Compact background chairs make these pods read as furnished work
            # areas without introducing fake live-agent characters.
            chair_offset = 0.72
            cx = px - math.sin(facing) * chair_offset
            cy = py + math.cos(facing) * chair_offset
            cube(f"{prefix}_ChairSeat_{row}_{column}", (0.58, 0.52, 0.12), (cx, cy, 0.48), PALETTE["charcoal"], 0.08, col, (0, 0, facing))
            cube(
                f"{prefix}_ChairBack_{row}_{column}",
                (0.60, 0.12, 0.70),
                (cx - math.sin(facing) * 0.18, cy + math.cos(facing) * 0.18, 0.84),
                PALETTE["charcoal"],
                0.09,
                col,
                (0, 0, facing),
            )
            cyl(f"{prefix}_ChairStem_{row}_{column}", 0.045, 0.42, (cx, cy, 0.24), PALETTE["metal"], 10, col)


def build_office() -> bpy.types.Collection:
    col = collection("SWARM_OFFICE")
    # Substantial floor and inset collaboration zone.
    cube("OfficeFloor", (28.0, 23.0, 0.20), (0, 0, -0.10), PALETTE["floor"], 0.02, col)
    # Low-profile plank seams keep the floor warm and legible without textures.
    for y in range(-10, 11, 2):
        cube(f"FloorSeam_{y}", (27.0, 0.025, 0.008), (0, y, 0.008), PALETTE["wood"], 0.0, col)
    cube("CollaborationFloorInset", (15.5, 13.2, 0.035), (0, 1.15, 0.02), PALETTE["rug"], 0.08, col)
    cube("BackWall", (25.0, 0.25, 6.5), (0, -10.6, 3.25), PALETTE["wall"], 0.03, col)
    cube("DisplayWall", (11.4, 0.16, 4.45), (0, -10.38, 3.35), PALETTE["charcoal"], 0.10, col)
    cube("ProjectDisplaySurface", (8.4, 0.06, 2.65), (0, -10.26, 3.42), PALETTE["charcoal"], 0.08, col)
    # A simple native ProofStack mark lives in the GLB; the real project folder
    # name is drawn dynamically by React on this named display surface.
    cube("ProofStackMarkStem", (0.08, 0.05, 1.55), (-3.45, -10.18, 3.42), PALETTE["brass"], 0.02, col)
    cube("ProofStackMarkTop", (0.48, 0.05, 0.15), (-3.18, -10.18, 3.86), PALETTE["warm_white"], 0.04, col, (0, 0, math.radians(-22)))
    cube("ProofStackMarkBottom", (0.48, 0.05, 0.15), (-3.18, -10.18, 2.98), PALETTE["warm_white"], 0.04, col, (0, 0, math.radians(22)))
    for side in (-1, 1):
        sx = side * 5.55
        cube(f"DisplayWoodWing_{side}", (1.55, 0.18, 4.55), (sx, -10.28, 3.3), PALETTE["wood"], 0.05, col)
        for i in range(5):
            cube(f"DisplaySlat_{side}_{i}", (0.13, 0.08, 4.2), (sx + side * (i - 2) * 0.22, -10.12, 3.3), PALETTE["wood_light"], 0.02, col)
    cube("DisplayTopTrim", (11.4, 0.12, 0.11), (0, -10.13, 5.53), PALETTE["brass"], 0.025, col)
    cube("DisplayBottomCredenza", (8.2, 0.78, 0.72), (0, -9.92, 0.44), PALETTE["wood"], 0.08, col)

    # Glass-walled office pods create the depth seen in the references.
    for side in (-1, 1):
        x = side * 9.0
        cube(f"GlassPartition_{side}", (0.08, 15.5, 4.55), (x, -0.8, 2.28), PALETTE["glass"], 0.015, col)
        for y in (-7.5, -3.7, 0.1, 3.9, 7.0):
            cube(f"GlassMullion_{side}_{y}", (0.11, 0.11, 4.65), (x - side * 0.045, y, 2.32), PALETTE["metal"], 0.018, col)
        cube(f"GlassTopRail_{side}", (0.12, 15.6, 0.10), (x - side * 0.045, -0.8, 4.57), PALETTE["metal"], 0.02, col)
        cube(f"GlassBaseRail_{side}", (0.12, 15.6, 0.08), (x - side * 0.045, -0.8, 0.10), PALETTE["metal"], 0.02, col)

    # Side lounges, shelving and coffee bar add believable peripheral depth.
    for side in (-1, 1):
        x = side * 10.6
        cube(f"LoungeSeat_{side}", (2.4, 1.05, 0.38), (x, 2.4, 0.46), PALETTE["blue"], 0.13, col)
        cube(f"LoungeBack_{side}", (2.4, 0.30, 1.20), (x, 2.82, 1.08), PALETTE["blue"], 0.13, col)
        cube(f"SideCabinet_{side}", (2.8, 0.86, 1.02), (x, -6.9, 0.52), PALETTE["wood"], 0.08, col)
        for z in (1.55, 2.45, 3.35):
            cube(f"Shelf_{side}_{z}", (2.35, 0.36, 0.09), (x, -8.45, z), PALETTE["wood_light"], 0.025, col)
        for j in range(4):
            cube(f"Book_{side}_{j}", (0.16, 0.28, 0.46 + 0.08 * (j % 2)), (x + (j - 1.5) * 0.25, -8.38, 1.80), PALETTE["shirt"] if j % 2 else PALETTE["accent"], 0.02, col)

    cube("CoffeeBar", (5.0, 1.0, 1.05), (-5.7, 9.1, 0.53), PALETTE["wood"], 0.08, col)
    cube("CoffeeBarTop", (5.2, 1.15, 0.10), (-5.7, 9.1, 1.08), PALETTE["warm_white"], 0.04, col)
    for i in range(3):
        cyl(f"CoffeeStool_{i}", 0.30, 0.08, (-7.1 + i * 1.4, 7.95, 0.66), PALETTE["charcoal"], 16, col)
        cyl(f"CoffeeStoolStem_{i}", 0.055, 0.58, (-7.1 + i * 1.4, 7.95, 0.34), PALETTE["metal"], 12, col)

    # Plants frame the center without becoming isolated props.
    for loc, scale, name in [
        ((-7.9, -8.8, 0), 1.05, "PlantA"), ((7.9, -8.8, 0), 1.05, "PlantB"),
        ((-10.5, 0.5, 0), 1.15, "PlantC"), ((10.5, 0.5, 0), 1.15, "PlantD"),
        ((-8.2, 8.1, 0), 0.90, "PlantE"), ((8.2, 8.1, 0), 0.90, "PlantF"),
    ]:
        plant(name, loc, scale, col)

    return col


def build_shared_table() -> bpy.types.Collection:
    col = collection("SWARM_SHARED_TABLE")
    cyl("SharedTableTop", 3.15, 0.24, (0, 0, 0.82), PALETTE["wood_light"], 48, col)
    cyl("SharedTableApron", 3.02, 0.18, (0, 0, 0.68), PALETTE["wood"], 48, col)
    cyl("SharedTablePedestal", 1.10, 0.60, (0, 0, 0.34), PALETTE["charcoal"], 32, col)
    cyl("SharedTableFoot", 1.70, 0.10, (0, 0, 0.06), PALETTE["metal"], 32, col)
    torus("SharedTableOuterTrim", 2.95, 0.035, (0, 0, 0.955), mat=PALETTE["brass"], col=col)
    torus("SharedTableInnerTrim", 1.28, 0.026, (0, 0, 0.955), mat=PALETTE["brass"], col=col)
    cyl("SharedTableHub", 0.78, 0.08, (0, 0, 0.99), PALETTE["charcoal"], 24, col)
    torus("SharedTableHubTrim", 0.69, 0.024, (0, 0, 1.035), mat=PALETTE["brass"], col=col)
    for i in range(12):
        angle = i / 12 * math.tau
        strip = cube(
            f"SharedTableInlay_{i}",
            (0.028, 1.26, 0.012),
            (math.cos(angle) * 2.05, math.sin(angle) * 2.05, 0.951),
            PALETTE["brass"],
            0.0,
            col,
            (0, 0, -angle),
        )
        strip.name = f"SharedTableInlay_{i}"
    return col


def build_station() -> bpy.types.Collection:
    col = collection("SWARM_STATION")
    # Station local -Y points toward the shared table. Keep the chair only 0.30 m
    # behind the avatar origin so it matches swarmWorldLayout's avatar/chair
    # radius delta; the old 0.86 m offset left the sitter perched in empty space.
    cube("ChairSeat", (0.78, 0.70, 0.16), (0, 0.30, 0.58), PALETTE["charcoal"], 0.11, col)
    back = cube("ChairBack", (0.80, 0.18, 0.92), (0, 0.58, 1.03), PALETTE["charcoal"], 0.12, col)
    back.rotation_euler[0] = math.radians(-8)
    for side in (-1, 1):
        cube(f"ChairArm_{side}", (0.08, 0.55, 0.08), (side * 0.42, 0.37, 0.82), PALETTE["metal"], 0.035, col)
    cyl("ChairStem", 0.07, 0.50, (0, 0.30, 0.28), PALETTE["metal"], 12, col)
    for i in range(5):
        a = i / 5 * math.tau
        leg = cube(f"ChairLeg_{i}", (0.06, 0.58, 0.06), (math.sin(a) * 0.24, 0.30 + math.cos(a) * 0.24, 0.08), PALETTE["metal"], 0.025, col)
        leg.rotation_euler[2] = -a
        sphere(f"ChairWheel_{i}", 0.07, (math.sin(a) * 0.50, 0.30 + math.cos(a) * 0.50, 0.055), PALETTE["charcoal"], col, (1, 0.65, 1))

    # Station local -Y points toward the table center. The monitor/keyboard are
    # fully inside the circular tabletop, while the screen itself is mounted on
    # the +Y (agent-facing) side of the monitor body. The old screen was on the
    # inward side, so agents were literally looking at the back of the monitor.
    cube("MonitorBody", (0.94, 0.10, 0.60), (0, -0.94, 1.44), PALETTE["charcoal"], 0.07, col)
    cube("MonitorScreen", (0.82, 0.018, 0.47), (0, -0.885, 1.45), PALETTE["screen"], 0.03, col)
    cyl("MonitorStem", 0.045, 0.38, (0, -0.94, 1.17), PALETTE["metal"], 12, col)
    cube("MonitorBase", (0.52, 0.34, 0.055), (0, -0.90, 0.975), PALETTE["metal"], 0.04, col)
    # Keyboard and mouse sit directly on the shared circular tabletop. The old
    # wooden tray extended beyond the table rim in the runtime scene and made
    # the peripherals look like they were floating beside the desk.
    # Keep the input devices near the table edge so the compact character can
    # reach them with a continuous shoulder→forearm→hand chain.
    keyboard = cube("Keyboard", (0.66, 0.29, 0.045), (0, -0.50, 0.968), PALETTE["charcoal"], 0.035, col)
    keyboard.rotation_euler[0] = math.radians(4)
    cube("Mouse", (0.13, 0.20, 0.055), (0.43, -0.49, 0.971), PALETTE["charcoal"], 0.05, col)
    return col


def add_bone(arm_data, name, head, tail, parent=None, connect=False):
    b = arm_data.edit_bones.new(name)
    b.head, b.tail = head, tail
    if parent:
        b.parent = arm_data.edit_bones[parent]
        b.use_connect = connect
    return b


def create_character_rig(col):
    arm_data = bpy.data.armatures.new("SwarmCharacterRig")
    arm = bpy.data.objects.new("SwarmCharacterRig", arm_data)
    col.objects.link(arm)
    bpy.context.view_layer.objects.active = arm
    arm.select_set(True)
    bpy.ops.object.mode_set(mode="EDIT")
    add_bone(arm_data, "Root", (0, 0, 0), (0, 0, 0.24))
    add_bone(arm_data, "Pelvis", (0, 0, 0.72), (0, 0, 0.90), "Root")
    add_bone(arm_data, "Spine", (0, 0, 0.86), (0, 0, 1.30), "Pelvis")
    add_bone(arm_data, "Neck", (0, 0, 1.27), (0, 0, 1.42), "Spine")
    add_bone(arm_data, "Head", (0, 0, 1.38), (0, 0, 1.90), "Neck")
    for side, sx in (("L", -1), ("R", 1)):
        add_bone(arm_data, f"UpperArm.{side}", (0.25 * sx, 0, 1.24), (0.37 * sx, 0, 1.04), "Spine")
        add_bone(arm_data, f"Forearm.{side}", (0.37 * sx, 0, 1.04), (0.40 * sx, -0.01, 0.84), f"UpperArm.{side}", True)
        add_bone(arm_data, f"Hand.{side}", (0.40 * sx, -0.01, 0.84), (0.40 * sx, -0.03, 0.72), f"Forearm.{side}", True)
        add_bone(arm_data, f"Thigh.{side}", (0.14 * sx, 0, 0.72), (0.14 * sx, 0, 0.45), "Pelvis")
        add_bone(arm_data, f"Shin.{side}", (0.14 * sx, 0, 0.45), (0.14 * sx, 0, 0.19), f"Thigh.{side}")
        add_bone(arm_data, f"Foot.{side}", (0.14 * sx, 0, 0.19), (0.14 * sx, -0.25, 0.10), f"Shin.{side}")
    bpy.ops.object.mode_set(mode="POSE")
    for pb in arm.pose.bones:
        pb.rotation_mode = "XYZ"
    bpy.ops.object.mode_set(mode="OBJECT")
    arm.select_set(False)
    return arm


def rigid_skin(obj, arm, bone_name):
    group = obj.vertex_groups.new(name=bone_name)
    group.add(list(range(len(obj.data.vertices))), 1.0, "REPLACE")
    world = obj.matrix_world.copy()
    obj.parent = arm
    obj.parent_type = "OBJECT"
    obj.matrix_world = world
    mod = obj.modifiers.new("SwarmCharacterRig", "ARMATURE")
    mod.object = arm


def build_character(include_crown: bool = False, collection_name: str = "SWARM_CHARACTER") -> tuple[bpy.types.Collection, bpy.types.Object]:
    col = collection(collection_name)
    arm = create_character_rig(col)

    parts: list[tuple[bpy.types.Object, str]] = []
    # Compact chibi proportions: the head is intentionally wider than the torso,
    # with a short straight T-shirt body and no contrasting trim/belt clutter.
    torso = cube("Shirt", (0.64, 0.38, 0.56), (0, 0, 1.10), PALETTE["shirt"], 0.16, col)
    hips = cube("PantsWaist", (0.50, 0.34, 0.20), (0, 0, 0.76), PALETTE["pants"], 0.09, col)
    parts += [(torso, "Spine"), (hips, "Pelvis")]

    neck = cyl("SkinNeck", 0.09, 0.12, (0, 0, 1.36), PALETTE["skin"], 12, col)
    # Smooth rounded chibi head: broad face, soft cheeks and small chin like the
    # reference rather than a hard block/mannequin head.
    head = sphere("SkinHead", 0.41, (0, -0.005, 1.69), PALETTE["skin"], col, (1.07, 0.88, 1.0), 4)
    nose = sphere("SkinNose", 0.032, (0, -0.366, 1.61), PALETTE["skin_light"], col, (0.70, 0.42, 0.88), 2)
    parts += [(neck, "Neck"), (head, "Head"), (nose, "Head")]
    for side in (-1, 1):
        ear = sphere(f"SkinEar_{side}", 0.072, (side * 0.42, 0.0, 1.67), PALETTE["skin"], col, (0.58, 0.42, 1.0))
        # The reference eyes read primarily as tall glossy black ovals with one
        # small highlight, not as protruding white eyeballs.
        eye = sphere(f"EyeDark_{side}", 0.070, (side * 0.14, -0.365, 1.71), PALETTE["eye_dark"], col, (0.78, 0.22, 1.18), 3)
        highlight = sphere(f"EyeHighlight_{side}", 0.020, (side * 0.125, -0.383, 1.745), PALETTE["eye_white"], col, (0.72, 0.20, 0.90), 2)
        brow = cube(f"Brow_{side}", (0.115, 0.018, 0.022), (side * 0.14, -0.365, 1.84), PALETTE["hair"], 0.010, col)
        brow.rotation_euler[1] = side * math.radians(5)
        parts += [(ear, "Head"), (eye, "Head"), (highlight, "Head"), (brow, "Head")]
    mouth_l = cube("MouthSmile_L", (0.075, 0.016, 0.018), (-0.033, -0.373, 1.525), PALETTE["mouth"], 0.008, col, (0, math.radians(18), 0))
    mouth_r = cube("MouthSmile_R", (0.075, 0.016, 0.018), (0.033, -0.373, 1.525), PALETTE["mouth"], 0.008, col, (0, math.radians(-18), 0))
    parts += [(mouth_l, "Head"), (mouth_r, "Head")]

    # Smooth side-swept hair closely follows the supplied reference: a rounded
    # back cap plus a thick sculpted quiff across the forehead.
    hair_back = sphere("HairBack", 0.43, (0, 0.065, 1.88), PALETTE["hair"], col, (1.04, 0.88, 0.78), 3)
    hair_swoop = sphere("HairSwoop", 0.27, (-0.095, -0.285, 1.985), PALETTE["hair"], col, (1.55, 0.48, 0.58), 3)
    hair_side = sphere("HairSide", 0.18, (0.29, -0.13, 1.88), PALETTE["hair"], col, (0.66, 0.54, 1.15), 3)
    parts += [(hair_back, "Head"), (hair_swoop, "Head"), (hair_side, "Head")]

    # Only the third-person PLAYER asset gets the crown. Worker-agent exports
    # share the same face/body proportions but have no crown geometry at all.
    if include_crown:
        crown_base = cube("CrownBase", (0.48, 0.25, 0.10), (0, 0.03, 2.245), PALETTE["accent"], 0.040, col)
        crown_parts = [crown_base]
        for idx, x in enumerate((-0.18, -0.09, 0.0, 0.09, 0.18)):
            height = 0.19 if idx in (0, 4) else 0.23 if idx in (1, 3) else 0.28
            point = cone(
                f"CrownPoint_{idx}",
                0.060,
                0.015,
                height,
                (x, 0.03, 2.30 + height * 0.50),
                PALETTE["accent"],
                8,
                col,
            )
            crown_parts.append(point)
        for idx, x in enumerate((-0.18, -0.09, 0.0, 0.09, 0.18)):
            tip = sphere(f"CrownTip_{idx}", 0.025, (x, 0.03, 2.30 + (0.19 if idx in (0,4) else 0.23 if idx in (1,3) else 0.28)), PALETTE["accent"], col, (1,1,1), 2)
            crown_parts.append(tip)
        red_gem = sphere("CrownGemRed", 0.038, (-0.105, -0.105, 2.245), PALETTE["gem_red"], col, (1.0, 0.30, 1.0), 2)
        blue_gem = sphere("CrownGemBlue", 0.038, (0.105, -0.105, 2.245), PALETTE["gem_blue"], col, (1.0, 0.30, 1.0), 2)
        crown_parts += [red_gem, blue_gem]
        parts += [(part, "Head") for part in crown_parts]

    for side, suffix in [(-1, "L"), (1, "R")]:
        upper = cyl(f"ShirtArm.{suffix}", 0.10, 0.28, (side * 0.31, 0, 1.15), PALETTE["shirt"], 12, col)
        upper.rotation_euler[1] = math.radians(side * 8)
        fore = cyl(f"SkinForearm.{suffix}", 0.085, 0.25, (side * 0.38, -0.005, 0.94), PALETTE["skin"], 12, col)
        fore.rotation_euler[1] = math.radians(side * 3)
        hand = sphere(f"SkinHand.{suffix}", 0.095, (side * 0.40, -0.025, 0.78), PALETTE["skin_light"], col, (0.95, 0.90, 0.82), 2)
        thigh = cube(f"PantsThigh.{suffix}", (0.24, 0.28, 0.30), (side * 0.14, 0, 0.57), PALETTE["pants"], 0.07, col)
        shin = cube(f"PantsShin.{suffix}", (0.22, 0.26, 0.27), (side * 0.14, 0, 0.30), PALETTE["pants"], 0.065, col)
        shoe = cube(f"Shoe.{suffix}", (0.30, 0.40, 0.17), (side * 0.14, -0.11, 0.105), PALETTE["shoe"], 0.075, col)
        sole = cube(f"ShoeSole.{suffix}", (0.31, 0.41, 0.045), (side * 0.14, -0.11, 0.035), PALETTE["cream"], 0.022, col)
        parts += [
            (upper, f"UpperArm.{suffix}"), (fore, f"Forearm.{suffix}"), (hand, f"Hand.{suffix}"),
            (thigh, f"Thigh.{suffix}"), (shin, f"Shin.{suffix}"), (shoe, f"Foot.{suffix}"), (sole, f"Foot.{suffix}"),
        ]

    for obj, bone_name in parts:
        rigid_skin(obj, arm, bone_name)

    def reset_pose():
        for pb in arm.pose.bones:
            pb.location = (0, 0, 0)
            pb.rotation_euler = (0, 0, 0)
            pb.scale = (1, 1, 1)

    def seated_pose():
        reset_pose()
        # Settle the pelvis slightly back into the chair, lean the chest toward
        # the screen, then bend the legs forward at roughly 90 degrees. The
        # previous thigh/shin signs folded the knees backward, which is why the
        # preview looked like the character was hovering/crouching instead of
        # sitting. The seat height itself supplies the vertical cushion contact.
        arm.pose.bones["Pelvis"].location.z = -0.12
        arm.pose.bones["Spine"].rotation_euler.x = math.radians(-6)
        arm.pose.bones["Neck"].rotation_euler.x = math.radians(3)
        for side in ("L", "R"):
            side_sign = -1 if side == "L" else 1
            arm.pose.bones[f"Thigh.{side}"].rotation_euler.x = math.radians(-84)
            arm.pose.bones[f"Thigh.{side}"].rotation_euler.y = math.radians(side_sign * 3)
            arm.pose.bones[f"Shin.{side}"].rotation_euler.x = math.radians(84)
            # Reach toward the near edge of the keyboard instead of folding the
            # forearms down into the lap. Small Y rotations keep the hands about
            # shoulder-width apart over the home-row area.
            arm.pose.bones[f"UpperArm.{side}"].rotation_euler.x = math.radians(-60)
            arm.pose.bones[f"UpperArm.{side}"].rotation_euler.y = math.radians(side_sign * 6)
            arm.pose.bones[f"Forearm.{side}"].rotation_euler.x = math.radians(-5)
            arm.pose.bones[f"Forearm.{side}"].rotation_euler.y = math.radians(side_sign * 2)
            arm.pose.bones[f"Hand.{side}"].rotation_euler.x = math.radians(6)

    def typing_pose(left_press: bool):
        """Seated working pose with both hands physically over the keyboard."""
        seated_pose()
        arm.pose.bones["Spine"].rotation_euler.x = math.radians(-10)
        arm.pose.bones["Neck"].rotation_euler.x = math.radians(5)
        # Never translate a child arm bone away from its parent to reach the
        # keyboard. That was the source of the visibly detached floating hands.
        # Instead, keep the chain connected and give the chibi arms a small
        # temporary reach stretch along each bone's own length while typing.
        for side in ("L", "R"):
            side_sign = -1 if side == "L" else 1
            upper = arm.pose.bones[f"UpperArm.{side}"]
            fore = arm.pose.bones[f"Forearm.{side}"]
            upper.scale.y = 1.40
            fore.scale.y = 1.40
            upper.rotation_euler.x = math.radians(-55)
            upper.rotation_euler.y = math.radians(-side_sign * 6)
            fore.rotation_euler.x = math.radians(-18 if left_press == (side == "L") else -24)
            fore.rotation_euler.y = math.radians(-side_sign * 4)
            fore.rotation_euler.z = math.radians(side_sign * (3 if left_press else -3))
        arm.pose.bones["Hand.L"].rotation_euler.x = math.radians(12 if left_press else 4)
        arm.pose.bones["Hand.R"].rotation_euler.x = math.radians(4 if left_press else 12)

    def key(frame):
        for pb in arm.pose.bones:
            pb.keyframe_insert("location", frame=frame)
            pb.keyframe_insert("rotation_euler", frame=frame)
            pb.keyframe_insert("scale", frame=frame)

    def action(name):
        a = bpy.data.actions.new(name)
        # Keep every authored clip inside swarm_character.blend, not only the
        # currently active action. The source file must be independently editable.
        a.use_fake_user = True
        arm.animation_data_create()
        arm.animation_data.action = a
        return a

    action("SeatedIdle")
    seated_pose(); key(1)
    arm.pose.bones["Head"].rotation_euler.z = math.radians(2); key(24)
    seated_pose(); key(48)

    action("Typing")
    typing_pose(True); key(1)
    typing_pose(False); key(7)
    typing_pose(True); key(13)
    typing_pose(False); key(19)
    typing_pose(True); key(25)

    action("StandUp")
    seated_pose(); key(1)
    reset_pose(); arm.pose.bones["Spine"].rotation_euler.x = math.radians(2); key(30)

    action("TurnToUser")
    reset_pose(); key(1)
    arm.pose.bones["Root"].rotation_euler.z = math.radians(42)
    arm.pose.bones["Head"].rotation_euler.z = math.radians(-8); key(18)

    action("Walk")
    reset_pose(); key(1)
    arm.pose.bones["Thigh.L"].rotation_euler.x = math.radians(28)
    arm.pose.bones["Thigh.R"].rotation_euler.x = math.radians(-28)
    arm.pose.bones["UpperArm.L"].rotation_euler.x = math.radians(-22)
    arm.pose.bones["UpperArm.R"].rotation_euler.x = math.radians(22); key(8)
    reset_pose(); key(16)
    arm.pose.bones["Thigh.L"].rotation_euler.x = math.radians(-28)
    arm.pose.bones["Thigh.R"].rotation_euler.x = math.radians(28)
    arm.pose.bones["UpperArm.L"].rotation_euler.x = math.radians(22)
    arm.pose.bones["UpperArm.R"].rotation_euler.x = math.radians(-22); key(24)
    reset_pose(); key(32)

    action("StandingIdle")
    reset_pose(); key(1)
    arm.pose.bones["Head"].rotation_euler.z = math.radians(1.5); key(24)
    reset_pose(); key(48)

    arm.animation_data.action = bpy.data.actions["StandingIdle"] if include_crown else bpy.data.actions["SeatedIdle"]
    return col, arm


def build_player_character():
    return build_character(include_crown=True, collection_name="SWARM_PLAYER")


def build_agent_character():
    return build_character(include_crown=False, collection_name="SWARM_AGENT")


def export_collection(col, path: Path, animations=False):
    kwargs = dict(
        filepath=str(path),
        export_format="GLB",
        collection=col.name,
        export_apply=True,
        export_yup=True,
        export_materials="EXPORT",
        export_animations=animations,
    )
    if animations:
        kwargs["export_animation_mode"] = "ACTIONS"
    bpy.ops.export_scene.gltf(**kwargs)


def save_asset(build_fn, scene_name, blend_name, glb_name, animations=False):
    reset_scene(scene_name)
    result = build_fn()
    if isinstance(result, tuple):
        col = result[0]
    else:
        col = result
    blend_path = SOURCE_DIR / blend_name
    glb_path = OUT_DIR / glb_name
    bpy.ops.wm.save_as_mainfile(filepath=str(blend_path))
    export_collection(col, glb_path, animations=animations)
    return blend_path, glb_path


def import_glb(path: Path, target_col):
    before = set(bpy.context.scene.objects)
    bpy.ops.import_scene.gltf(filepath=str(path))
    imported = list(set(bpy.context.scene.objects) - before)
    for obj in imported:
        move_to(obj, target_col)
    return imported


def group_imported(imported, name, loc, yaw):
    root = bpy.data.objects.new(name, None)
    bpy.context.scene.collection.objects.link(root)
    imported_set = set(imported)
    for obj in imported:
        if obj.parent in imported_set:
            continue
        world = obj.matrix_world.copy()
        obj.parent = root
        obj.matrix_world = world
    root.location = loc
    root.rotation_euler[2] = yaw
    return root


def prepare_character_preview(imported):
    """Put an imported rig into a clean standing rest pose for review renders."""
    for obj in imported:
        if obj.type == "ARMATURE":
            obj.animation_data_clear()
            for bone in obj.pose.bones:
                bone.location = (0, 0, 0)
                bone.rotation_mode = "XYZ"
                bone.rotation_euler = (0, 0, 0)
                bone.scale = (1, 1, 1)
        # Blender's glTF importer may create a material-less helper mesh for
        # armature display. It is not part of the authored runtime character.
        if obj.type == "MESH" and len(obj.data.materials) == 0:
            obj.hide_render = True
            obj.hide_viewport = True


def build_preview():
    reset_scene("SwarmWorldPreview")
    office = collection("PREVIEW_OFFICE")
    import_glb(OUT_DIR / "swarm_office.glb", office)
    table = collection("PREVIEW_TABLE")
    import_glb(OUT_DIR / "swarm_shared_table.glb", table)

    # A five-person preview makes scale and reference-style density immediately readable.
    for i in range(5):
        angle = math.pi / 2 + i / 5 * math.tau
        r = 3.95
        px, py = math.cos(angle) * r, math.sin(angle) * r + 1.0
        station = collection(f"PREVIEW_STATION_{i}")
        station_objects = import_glb(OUT_DIR / "swarm_station.glb", station)
        # After Blender re-import, character/station forward is local -Y.
        # Rotate that vector toward the table center for the authored preview.
        # (The Three.js runtime uses its equivalent Y-up yaw formula.)
        preview_yaw = angle - math.pi / 2
        group_imported(station_objects, f"StationRoot_{i}", (px, py, 0), preview_yaw)
        char = collection(f"PREVIEW_CHARACTER_{i}")
        char_objects = import_glb(OUT_DIR / "swarm_agent.glb", char)
        for obj in char_objects:
            # Blender's glTF importer creates a helper icosphere for the imported
            # armature display. It is not part of the runtime GLB and should not
            # pollute the preview render.
            if obj.type == "MESH" and len(obj.data.materials) == 0:
                obj.hide_render = True
                obj.hide_viewport = True
        group_imported(char_objects, f"CharacterRoot_{i}", (px, py, 0), preview_yaw)

    bpy.ops.object.camera_add(location=(11.8, 14.5, 6.8))
    cam = bpy.context.object
    cam.name = "PreviewCamera"
    cam.data.lens = 52
    cam.data.sensor_width = 36
    cam.rotation_euler = (Vector((0, -1.8, 1.45)) - cam.location).to_track_quat("-Z", "Y").to_euler()
    bpy.context.scene.camera = cam
    bpy.ops.object.light_add(type="AREA", location=(0, 2.5, 8.0))
    key = bpy.context.object
    key.name = "PreviewWarmKey"
    key.data.energy = 1850
    key.data.shape = "DISK"
    key.data.size = 9.0
    key.data.color = (1.0, 0.78, 0.58)
    bpy.ops.object.light_add(type="AREA", location=(-8.0, 4.0, 5.5))
    fill = bpy.context.object
    fill.name = "PreviewCoolFill"
    fill.data.energy = 900
    fill.data.size = 6.0
    fill.data.color = (0.63, 0.78, 1.0)
    scene = bpy.context.scene
    scene.render.engine = "BLENDER_EEVEE"
    scene.render.resolution_x = 1440
    scene.render.resolution_y = 900
    scene.render.resolution_percentage = 100
    scene.render.image_settings.file_format = "PNG"
    scene.render.filepath = str(ASSET_DIR / "swarm-v2-preview.png")
    scene.world.color = (0.12, 0.105, 0.09)
    bpy.ops.wm.save_as_mainfile(filepath=str(SOURCE_DIR / "swarm_preview.blend"))
    bpy.ops.render.render(write_still=True)


def build_character_preview():
    """Studio review render for the dedicated player and worker-agent assets."""
    reset_scene("SwarmCharacterPreview")
    floor_col = collection("CHARACTER_PREVIEW_STAGE")
    cube("PreviewFloor", (7.4, 5.0, 0.10), (0, 0.15, -0.05), PALETTE["wall"], 0.04, floor_col)
    cube("PreviewBackdrop", (7.4, 0.10, 4.4), (0, 1.95, 2.15), PALETTE["wall"], 0.08, floor_col)

    player_col = collection("PREVIEW_PLAYER")
    player_objects = import_glb(OUT_DIR / "swarm_player.glb", player_col)
    prepare_character_preview(player_objects)
    group_imported(player_objects, "PreviewPlayerRoot", (-1.35, 0, 0), 0)

    agent_col = collection("PREVIEW_AGENT")
    agent_objects = import_glb(OUT_DIR / "swarm_agent.glb", agent_col)
    prepare_character_preview(agent_objects)
    group_imported(agent_objects, "PreviewAgentRoot", (1.20, 0, 0), 0)

    bpy.ops.object.camera_add(location=(0, -8.6, 2.35))
    cam = bpy.context.object
    cam.name = "CharacterPreviewCamera"
    cam.data.lens = 58
    cam.rotation_euler = (Vector((0, 0, 1.18)) - cam.location).to_track_quat("-Z", "Y").to_euler()
    bpy.context.scene.camera = cam

    bpy.ops.object.light_add(type="AREA", location=(-3.2, -3.8, 5.0))
    key = bpy.context.object
    key.name = "CharacterPreviewKey"
    key.data.energy = 1150
    key.data.size = 4.0
    key.data.color = (1.0, 0.86, 0.74)
    key.rotation_euler = (Vector((0, 0, 1.2)) - key.location).to_track_quat("-Z", "Y").to_euler()
    bpy.ops.object.light_add(type="AREA", location=(3.0, -1.7, 3.8))
    fill = bpy.context.object
    fill.name = "CharacterPreviewFill"
    fill.data.energy = 700
    fill.data.size = 3.0
    fill.data.color = (0.74, 0.84, 1.0)
    fill.rotation_euler = (Vector((0, 0, 1.25)) - fill.location).to_track_quat("-Z", "Y").to_euler()

    scene = bpy.context.scene
    scene.render.engine = "BLENDER_EEVEE"
    scene.render.resolution_x = 1200
    scene.render.resolution_y = 900
    scene.render.resolution_percentage = 100
    scene.render.image_settings.file_format = "PNG"
    scene.render.filepath = str(ASSET_DIR / "swarm-character-preview.png")
    scene.world.color = (0.10, 0.10, 0.11)
    bpy.ops.wm.save_as_mainfile(filepath=str(SOURCE_DIR / "swarm_character_preview.blend"))
    bpy.ops.render.render(write_still=True)


def main():
    save_asset(build_player_character, "SwarmPlayer", "swarm_player.blend", "swarm_player.glb", animations=True)
    save_asset(build_agent_character, "SwarmAgent", "swarm_agent.blend", "swarm_agent.glb", animations=True)
    save_asset(build_office, "SwarmOffice", "swarm_office.blend", "swarm_office.glb")
    # Runtime uses a distinct filename to defeat stale Drei/GLTF hot-reload
    # caches. Keep it generated from the same canonical office source.
    shutil.copy2(OUT_DIR / "swarm_office.glb", OUT_DIR / "swarm_office_no_pendants.glb")
    save_asset(build_station, "SwarmStation", "swarm_station.blend", "swarm_station.glb")
    save_asset(build_shared_table, "SwarmSharedTable", "swarm_shared_table.blend", "swarm_shared_table.glb")
    build_character_preview()
    build_preview()
    print("Swarm World v2 assets built:")
    for path in sorted(SOURCE_DIR.glob("swarm_*.blend")):
        print("BLEND", path)
    for path in sorted(OUT_DIR.glob("swarm_*.glb")):
        print("GLB", path)


if __name__ == "__main__":
    main()
