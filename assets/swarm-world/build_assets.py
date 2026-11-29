from __future__ import annotations

import math
import os
from pathlib import Path

import bpy
from mathutils import Vector


ROOT = Path(__file__).resolve().parents[2]
SOURCE_DIR = ROOT / "assets" / "swarm-world"
OUT_DIR = ROOT / "public" / "models" / "swarm-world"
OUT_DIR.mkdir(parents=True, exist_ok=True)


def clear_scene() -> None:
    # This generator is intentionally a whole-file rebuild. Delete objects from
    # *every* scene, not only the active one: live BlenderMCP validation imports
    # use a temporary scene, and leaving the old authoring scene alive causes the
    # named export collections to be reused with duplicate geometry on rerun.
    for obj in list(bpy.data.objects):
        bpy.data.objects.remove(obj, do_unlink=True)

    active_scene = bpy.context.scene
    active_scene.name = "SwarmWorld"
    for scene in list(bpy.data.scenes):
        if scene != active_scene:
            bpy.data.scenes.remove(scene)

    for name in ("OFFICE", "TABLE", "CHAIR", "MONITOR", "CHARACTER", "glTF_not_exported"):
        existing = bpy.data.collections.get(name)
        if existing is not None:
            bpy.data.collections.remove(existing)

    # Re-running the generator in the same live Blender session must not leave
    # compatible orphan actions behind. In ACTIONS export mode Blender will
    # otherwise export every compatible copy (SeatedIdle.001, .002, ...), which
    # turns three intended clips into duplicates in agent.glb.
    reusable_actions = {"SeatedIdle", "SeatedWorking", "StandUp"}
    for action in list(bpy.data.actions):
        if action.name.split(".", 1)[0] in reusable_actions:
            bpy.data.actions.remove(action)
    for datablocks in (
        bpy.data.meshes,
        bpy.data.curves,
        bpy.data.cameras,
        bpy.data.lights,
        bpy.data.armatures,
    ):
        for datablock in list(datablocks):
            datablocks.remove(datablock)


def mat(name: str, color: tuple[float, float, float, float], rough=0.65, metallic=0.0,
        emission: tuple[float, float, float] | None = None, emission_strength=0.0) -> bpy.types.Material:
    existing = bpy.data.materials.get(name)
    if existing:
        return existing
    material = bpy.data.materials.new(name)
    material.use_nodes = True
    material.diffuse_color = color
    bsdf = material.node_tree.nodes.get("Principled BSDF")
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
    return material


CREAM = mat("Office_Cream", (0.78, 0.73, 0.65, 1), 0.88)
WALL = mat("Office_Wall", (0.49, 0.44, 0.38, 1), 0.82)
WOOD = mat("Warm_Wood", (0.32, 0.16, 0.075, 1), 0.55)
WOOD_LIGHT = mat("Warm_Wood_Light", (0.55, 0.31, 0.14, 1), 0.6)
CHARCOAL = mat("Charcoal", (0.055, 0.068, 0.075, 1), 0.58, 0.12)
METAL = mat("Brushed_Metal", (0.17, 0.18, 0.18, 1), 0.34, 0.65)
BRASS = mat("Brass", (0.58, 0.35, 0.11, 1), 0.3, 0.65)
GREEN = mat("Plant_Green", (0.11, 0.29, 0.16, 1), 0.9)
GREEN_2 = mat("Plant_Green_2", (0.21, 0.42, 0.22, 1), 0.92)
GLASS = mat("Glass", (0.42, 0.58, 0.62, 0.22), 0.14, 0.0)
SCREEN = mat("MonitorScreen", (0.12, 0.36, 0.43, 1), 0.3, 0.15, (0.12, 0.44, 0.55), 1.2)
LIGHT = mat("WarmLight", (0.95, 0.76, 0.48, 1), 0.35, 0.0, (1.0, 0.72, 0.4), 2.0)

SKIN = mat("Skin", (0.66, 0.39, 0.25, 1), 0.76)
SHIRT = mat("Shirt", (0.17, 0.38, 0.62, 1), 0.72)
PANTS = mat("Pants", (0.08, 0.12, 0.18, 1), 0.8)
HAIR = mat("Hair", (0.075, 0.052, 0.043, 1), 0.86)
EYE = mat("Eyes", (0.025, 0.028, 0.03, 1), 0.72)
SHOE = mat("Shoes", (0.04, 0.045, 0.055, 1), 0.62)
ACCENT = mat("Accessory", (0.89, 0.57, 0.16, 1), 0.52)


def assign(obj: bpy.types.Object, material: bpy.types.Material) -> bpy.types.Object:
    if hasattr(obj.data, "materials"):
        obj.data.materials.append(material)
    return obj


def cube(name, dims, loc=(0, 0, 0), material=None, bevel=0.06, collection=None):
    bpy.ops.mesh.primitive_cube_add(location=loc)
    obj = bpy.context.object
    obj.name = name
    obj.dimensions = dims
    bpy.ops.object.transform_apply(location=False, rotation=False, scale=True)
    if bevel:
        mod = obj.modifiers.new("Soft edges", "BEVEL")
        mod.width = bevel
        mod.segments = 2
    if material:
        assign(obj, material)
    if collection:
        move_to_collection(obj, collection)
    return obj


def cylinder(name, radius, depth, loc=(0, 0, 0), material=None, vertices=16, collection=None):
    bpy.ops.mesh.primitive_cylinder_add(vertices=vertices, radius=radius, depth=depth, location=loc)
    obj = bpy.context.object
    obj.name = name
    if material:
        assign(obj, material)
    if collection:
        move_to_collection(obj, collection)
    return obj


def sphere(name, radius, loc=(0, 0, 0), material=None, collection=None, scale=(1, 1, 1)):
    bpy.ops.mesh.primitive_ico_sphere_add(subdivisions=2, radius=radius, location=loc)
    obj = bpy.context.object
    obj.name = name
    obj.scale = scale
    bpy.ops.object.transform_apply(location=False, rotation=False, scale=True)
    if material:
        assign(obj, material)
    if collection:
        move_to_collection(obj, collection)
    return obj


def torus(name, major, minor, loc=(0, 0, 0), rot=(0, 0, 0), material=None, collection=None):
    bpy.ops.mesh.primitive_torus_add(major_radius=major, minor_radius=minor, major_segments=20,
                                    minor_segments=6, location=loc, rotation=rot)
    obj = bpy.context.object
    obj.name = name
    if material:
        assign(obj, material)
    if collection:
        move_to_collection(obj, collection)
    return obj


def collection(name: str) -> bpy.types.Collection:
    col = bpy.data.collections.get(name) or bpy.data.collections.new(name)
    if col not in list(bpy.context.scene.collection.children):
        bpy.context.scene.collection.children.link(col)
    return col


def move_to_collection(obj: bpy.types.Object, col: bpy.types.Collection) -> None:
    for old in list(obj.users_collection):
        old.objects.unlink(obj)
    col.objects.link(obj)


def plant(name: str, loc, col):
    x, y, z = loc
    pot = cylinder(f"{name}_Pot", 0.38, 0.58, (x, y, z + 0.29), WOOD_LIGHT, 12, col)
    cylinder(f"{name}_Soil", 0.31, 0.05, (x, y, z + 0.59), CHARCOAL, 12, col)
    for i in range(9):
        angle = i / 9 * math.tau
        leaf = sphere(
            f"{name}_Leaf_{i}", 0.42,
            (x + math.cos(angle) * 0.25, y + math.sin(angle) * 0.25, z + 1.05 + (i % 3) * 0.18),
            GREEN if i % 2 else GREEN_2, col, (0.55, 0.28, 1.15),
        )
        leaf.rotation_euler[2] = angle
        leaf.rotation_euler[0] = math.radians(18 + (i % 3) * 8)
    return pot


def build_office() -> bpy.types.Collection:
    col = collection("OFFICE")
    cube("Floor", (25, 21, 0.18), (0, 0, -0.09), CREAM, 0.02, col)
    cube("CollaborationRug", (13.5, 12.5, 0.035), (0, 0.4, 0.02), mat("Rug", (0.26, 0.29, 0.28, 1), 0.95), 0.08, col)
    cube("BackWall", (22, 0.22, 5.8), (0, -9.8, 2.9), WALL, 0.03, col)
    cube("BackWallInset", (10.2, 0.16, 3.8), (0, -9.64, 3.0), mat("DisplayWall", (0.16, 0.18, 0.17, 1), 0.66), 0.08, col)

    # Warm wood slats around the dynamic project display.
    for i in range(-11, 12):
        if -6 <= i <= 6:
            continue
        cube(f"Slat_{i}", (0.16, 0.13, 4.7), (i * 0.36, -9.48, 2.65), WOOD_LIGHT, 0.025, col)
    cube("DisplayFrameTop", (8.2, 0.15, 0.11), (0, -9.42, 4.83), BRASS, 0.03, col)
    cube("DisplayFrameBottom", (8.2, 0.15, 0.11), (0, -9.42, 1.18), BRASS, 0.03, col)
    cube("DisplayFrameL", (0.11, 0.15, 3.7), (-4.08, -9.42, 3.0), BRASS, 0.03, col)
    cube("DisplayFrameR", (0.11, 0.15, 3.7), (4.08, -9.42, 3.0), BRASS, 0.03, col)

    # Side glass partitions and dark metal mullions.
    for side in (-1, 1):
        x = side * 8.5
        cube(f"Glass_{side}", (0.08, 12.5, 4.2), (x, -0.8, 2.1), GLASS, 0.015, col)
        for y in (-6.2, -2.2, 1.8, 5.8):
            cube(f"GlassMullion_{side}_{y}", (0.12, 0.12, 4.35), (x - side * 0.05, y, 2.15), METAL, 0.02, col)
        cube(f"GlassRail_{side}", (0.12, 12.6, 0.1), (x - side * 0.05, -0.8, 4.25), METAL, 0.02, col)

    # Ceiling beams and warm fixtures create visible depth instead of a void.
    for x in (-6.2, -2.1, 2.1, 6.2):
        cube(f"Beam_{x}", (0.16, 17.8, 0.18), (x, -0.4, 5.45), WOOD, 0.03, col)
    for x in (-5.5, 0, 5.5):
        for y in (-5.8, 0.2, 5.4):
            cylinder(f"PendantStem_{x}_{y}", 0.025, 0.55, (x, y, 5.0), METAL, 10, col)
            sphere(f"Pendant_{x}_{y}", 0.18, (x, y, 4.67), LIGHT, col, (1.0, 1.0, 0.68))

    # Lounge/storage silhouettes frame the collaboration area.
    for side in (-1, 1):
        x = side * 9.7
        cube(f"SideCabinet_{side}", (2.6, 1.15, 1.0), (x, 4.9, 0.5), WOOD, 0.08, col)
        cube(f"BenchSeat_{side}", (2.8, 1.0, 0.34), (x, -5.4, 0.48), mat("Upholstery", (0.28, 0.34, 0.32, 1), 0.9), 0.12, col)
        cube(f"BenchBack_{side}", (2.8, 0.3, 1.15), (x, -5.82, 1.05), mat("Upholstery", (0.28, 0.34, 0.32, 1), 0.9), 0.12, col)

    for loc, name in [((-8.0, -7.6, 0), "PlantA"), ((8.0, -7.6, 0), "PlantB"),
                      ((-10.0, 1.8, 0), "PlantC"), ((10.0, 1.8, 0), "PlantD")]:
        plant(name, loc, col)

    # Sculptural decor / shelves.
    for side in (-1, 1):
        x = side * 10.3
        for z in (1.3, 2.25, 3.2):
            cube(f"Shelf_{side}_{z}", (2.2, 0.34, 0.09), (x, -7.6, z), WOOD_LIGHT, 0.03, col)
        sphere(f"Decor_{side}", 0.34, (x, -7.58, 2.57), BRASS, col, (1.0, 0.55, 1.25))
    return col


def build_table() -> bpy.types.Collection:
    col = collection("TABLE")
    cylinder("TableTop", 3.2, 0.22, (0, 0, 0.82), WOOD_LIGHT, 48, col)
    cylinder("TableUndertray", 2.92, 0.15, (0, 0, 0.67), CHARCOAL, 48, col)
    cylinder("TablePedestal", 1.15, 0.58, (0, 0, 0.33), CHARCOAL, 32, col)
    cylinder("TableFoot", 1.7, 0.10, (0, 0, 0.06), METAL, 32, col)
    torus("TableBrassRing", 2.93, 0.035, (0, 0, 0.945), (0, 0, 0), BRASS, col)
    torus("TableInnerRing", 1.35, 0.025, (0, 0, 0.95), (0, 0, 0), BRASS, col)
    return col


def build_chair() -> bpy.types.Collection:
    col = collection("CHAIR")
    cube("ChairSeat", (0.72, 0.67, 0.15), (0, 0, 0.52), CHARCOAL, 0.10, col)
    back = cube("ChairBack", (0.72, 0.16, 0.88), (0, 0.28, 1.00), CHARCOAL, 0.10, col)
    back.rotation_euler[0] = math.radians(-7)
    cylinder("ChairStem", 0.07, 0.48, (0, 0, 0.27), METAL, 12, col)
    for i in range(5):
        a = i / 5 * math.tau
        leg = cube(f"ChairLeg_{i}", (0.06, 0.56, 0.06), (math.sin(a) * 0.22, math.cos(a) * 0.22, 0.08), METAL, 0.025, col)
        leg.rotation_euler[2] = -a
        sphere(f"ChairWheel_{i}", 0.07, (math.sin(a) * 0.48, math.cos(a) * 0.48, 0.055), CHARCOAL, col, (1, 0.65, 1))
    return col


def build_monitor() -> bpy.types.Collection:
    col = collection("MONITOR")
    cube("MonitorBody", (0.92, 0.10, 0.58), (0, 0, 1.47), CHARCOAL, 0.07, col)
    screen = cube("MonitorScreen", (0.80, 0.018, 0.45), (0, -0.059, 1.48), SCREEN, 0.03, col)
    screen.name = "MonitorScreen"
    cylinder("MonitorStem", 0.045, 0.44, (0, 0.02, 1.03), METAL, 12, col)
    cube("MonitorBase", (0.52, 0.32, 0.055), (0, 0.04, 0.82), METAL, 0.04, col)
    keyboard = cube("Keyboard", (0.65, 0.28, 0.045), (0, -0.32, 0.89), CHARCOAL, 0.035, col)
    keyboard.rotation_euler[0] = math.radians(4)
    return col


def create_armature(col: bpy.types.Collection) -> bpy.types.Object:
    arm_data = bpy.data.armatures.new("SwarmAgentRig")
    arm = bpy.data.objects.new("SwarmAgentRig", arm_data)
    col.objects.link(arm)
    bpy.context.view_layer.objects.active = arm
    arm.select_set(True)
    bpy.ops.object.mode_set(mode="EDIT")

    def bone(name, head, tail, parent=None):
        b = arm_data.edit_bones.new(name)
        b.head = head
        b.tail = tail
        if parent:
            b.parent = arm_data.edit_bones[parent]
        return b

    bone("Root", (0, 0, 0), (0, 0, 0.22))
    bone("Pelvis", (0, 0, 0.90), (0, 0, 1.12), "Root")
    bone("Spine", (0, 0, 1.10), (0, 0, 1.58), "Pelvis")
    bone("Head", (0, 0, 1.54), (0, 0, 2.05), "Spine")
    bone("UpperArm.L", (-0.27, 0, 1.48), (-0.62, 0, 1.30), "Spine")
    bone("Forearm.L", (-0.62, 0, 1.30), (-0.74, -0.02, 0.94), "UpperArm.L")
    bone("UpperArm.R", (0.27, 0, 1.48), (0.62, 0, 1.30), "Spine")
    bone("Forearm.R", (0.62, 0, 1.30), (0.74, -0.02, 0.94), "UpperArm.R")
    bone("Thigh.L", (-0.16, 0, 0.91), (-0.16, 0, 0.48), "Pelvis")
    bone("Shin.L", (-0.16, 0, 0.48), (-0.16, 0, 0.06), "Thigh.L")
    bone("Thigh.R", (0.16, 0, 0.91), (0.16, 0, 0.48), "Pelvis")
    bone("Shin.R", (0.16, 0, 0.48), (0.16, 0, 0.06), "Thigh.R")
    bpy.ops.object.mode_set(mode="POSE")
    for pb in arm.pose.bones:
        pb.rotation_mode = "XYZ"
    bpy.ops.object.mode_set(mode="OBJECT")
    arm.select_set(False)
    return arm


def skin_to_bone(obj: bpy.types.Object, arm: bpy.types.Object, bone_name: str) -> None:
    """Rigid-weight a low-poly body part to one armature bone.

    glTF expects the armature to own the skinned mesh in the object hierarchy.
    Preserve the object's world transform while adding that parent so authoring
    placement stays unchanged and the exporter does not need to repair it.
    """
    group = obj.vertex_groups.new(name=bone_name)
    group.add(list(range(len(obj.data.vertices))), 1.0, "REPLACE")
    world = obj.matrix_world.copy()
    obj.parent = arm
    obj.parent_type = "OBJECT"
    obj.matrix_world = world
    modifier = obj.modifiers.new("SwarmAgentRig", "ARMATURE")
    modifier.object = arm


def build_character() -> tuple[bpy.types.Collection, bpy.types.Object]:
    col = collection("CHARACTER")
    arm = create_armature(col)

    # Rounded, readable proportions; individual named pieces let the runtime recolor
    # clothing/hair/accessories without duplicating geometry.
    torso = cube("Shirt", (0.62, 0.34, 0.68), (0, 0, 1.32), SHIRT, 0.16, col)
    hips = cube("PantsWaist", (0.50, 0.31, 0.25), (0, 0, 0.92), PANTS, 0.10, col)
    head = sphere("SkinHead", 0.30, (0, -0.015, 1.86), SKIN, col, (0.92, 0.86, 1.04))
    nose = sphere("SkinNose", 0.055, (0, -0.285, 1.82), SKIN, col, (0.75, 0.8, 1.0))
    for side in (-1, 1):
        sphere(f"Eye_{side}", 0.036, (side * 0.095, -0.265, 1.91), EYE, col, (0.72, 0.38, 1.0))
        brow = cube(f"Brow_{side}", (0.10, 0.025, 0.025), (side * 0.095, -0.278, 1.985), HAIR, 0.015, col)
        brow.rotation_euler[1] = side * math.radians(4)
    mouth = cube("Mouth", (0.12, 0.022, 0.022), (0, -0.29, 1.72), mat("Mouth", (0.28, 0.06, 0.05, 1), 0.8), 0.01, col)
    hair_cap = sphere("Hair", 0.306, (0, 0.005, 1.98), HAIR, col, (0.96, 0.91, 0.60))

    # Headphones and a small cap are both exported; runtime toggles them per agent.
    band = torus("Headphones", 0.31, 0.035, (0, 0.015, 1.96), (math.radians(90), 0, 0), ACCENT, col)
    for side in (-1, 1):
        sphere(f"HeadphoneCup_{side}", 0.085, (side * 0.295, 0.0, 1.88), ACCENT, col, (0.65, 0.75, 1.0))
    cap = sphere("Cap", 0.315, (0, -0.005, 2.01), ACCENT, col, (1.02, 1.0, 0.42))
    brim = cube("CapBrim", (0.30, 0.18, 0.035), (0, -0.28, 2.0), ACCENT, 0.035, col)

    arm_parts = []
    for side, suffix in [(-1, "L"), (1, "R")]:
        upper = cylinder(f"ShirtArm.{suffix}", 0.105, 0.42, (side * 0.45, 0, 1.36), SHIRT, 12, col)
        upper.rotation_euler[1] = math.radians(side * 22)
        fore = cylinder(f"SkinForearm.{suffix}", 0.085, 0.40, (side * 0.64, -0.01, 1.07), SKIN, 12, col)
        fore.rotation_euler[1] = math.radians(side * 8)
        hand = sphere(f"SkinHand.{suffix}", 0.105, (side * 0.71, -0.03, 0.86), SKIN, col, (0.9, 0.75, 1.08))
        arm_parts.append((upper, f"UpperArm.{suffix}"))
        arm_parts.append((fore, f"Forearm.{suffix}"))
        arm_parts.append((hand, f"Forearm.{suffix}"))

        thigh = cylinder(f"PantsThigh.{suffix}", 0.14, 0.44, (side * 0.16, 0, 0.69), PANTS, 12, col)
        shin = cylinder(f"PantsShin.{suffix}", 0.125, 0.43, (side * 0.16, 0, 0.27), PANTS, 12, col)
        shoe = cube(f"Shoe.{suffix}", (0.25, 0.40, 0.15), (side * 0.16, -0.10, 0.08), SHOE, 0.07, col)
        arm_parts.extend([(thigh, f"Thigh.{suffix}"), (shin, f"Shin.{suffix}"), (shoe, f"Shin.{suffix}")])

    for obj in [torso]:
        skin_to_bone(obj, arm, "Spine")
    for obj in [hips]:
        skin_to_bone(obj, arm, "Pelvis")
    for obj in [head, nose, mouth, hair_cap, band, cap, brim] + [bpy.data.objects[f"Eye_{s}"] for s in (-1, 1)] + [bpy.data.objects[f"Brow_{s}"] for s in (-1, 1)] + [bpy.data.objects[f"HeadphoneCup_{s}"] for s in (-1, 1)]:
        skin_to_bone(obj, arm, "Head")
    for obj, bone_name in arm_parts:
        skin_to_bone(obj, arm, bone_name)

    # Build reusable armature actions.
    def reset_pose():
        for pb in arm.pose.bones:
            pb.location = (0, 0, 0)
            pb.rotation_euler = (0, 0, 0)

    def seated_pose():
        reset_pose()
        arm.pose.bones["Pelvis"].location.z = -0.34
        for side in ("L", "R"):
            arm.pose.bones[f"Thigh.{side}"].rotation_euler.x = math.radians(74)
            arm.pose.bones[f"Shin.{side}"].rotation_euler.x = math.radians(-72)
            arm.pose.bones[f"UpperArm.{side}"].rotation_euler.x = math.radians(-20)
            arm.pose.bones[f"Forearm.{side}"].rotation_euler.x = math.radians(-42)

    def key_all(frame):
        for pb in arm.pose.bones:
            pb.keyframe_insert("location", frame=frame)
            pb.keyframe_insert("rotation_euler", frame=frame)

    arm.animation_data_create()
    seated = bpy.data.actions.new("SeatedIdle")
    arm.animation_data.action = seated
    seated_pose(); key_all(1); key_all(30)

    working = bpy.data.actions.new("SeatedWorking")
    arm.animation_data.action = working
    seated_pose(); key_all(1)
    arm.pose.bones["Forearm.L"].rotation_euler.y = math.radians(9)
    arm.pose.bones["Forearm.R"].rotation_euler.y = math.radians(-9)
    key_all(8)
    seated_pose()
    arm.pose.bones["Forearm.L"].rotation_euler.y = math.radians(-9)
    arm.pose.bones["Forearm.R"].rotation_euler.y = math.radians(9)
    key_all(16)
    seated_pose(); key_all(24)

    stand = bpy.data.actions.new("StandUp")
    arm.animation_data.action = stand
    seated_pose(); key_all(1)
    reset_pose(); key_all(28)

    arm.animation_data.action = seated
    return col, arm


def select_collection(col: bpy.types.Collection) -> None:
    bpy.ops.object.select_all(action="DESELECT")
    for obj in col.all_objects:
        obj.hide_viewport = False
        obj.hide_render = False
        obj.select_set(True)
    if col.all_objects:
        bpy.context.view_layer.objects.active = col.all_objects[0]


def export_collection(col: bpy.types.Collection, filename: str, animations=False) -> None:
    kwargs = dict(
        filepath=str(OUT_DIR / filename),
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


def make_preview(office, table, chair, monitor, char_col, arm):
    # Keep the source .blend as an editable showroom with a 10-agent collaboration
    # circle. Runtime GLBs above remain the actual shipped assets.
    for c in (table, chair, monitor, char_col):
        for obj in c.all_objects:
            obj.hide_render = False
            obj.hide_viewport = False
    # Place the source character at one station for quick Blender inspection.
    # Every skinned mesh is parented to the armature, so move only the rig root;
    # moving each child as well would apply the station offset twice.
    arm.location.x += 4.5
    arm.location.y += 2.1
    # Camera for a warm third-person reference render.
    bpy.ops.object.camera_add(location=(9.8, 12.8, 7.2))
    cam = bpy.context.object
    cam.name = "PreviewCamera"
    bpy.context.scene.camera = cam
    direction = Vector((0, -0.6, 1.2)) - cam.location
    cam.rotation_euler = direction.to_track_quat("-Z", "Y").to_euler()
    cam.data.lens = 48
    cam.data.sensor_width = 36

    bpy.ops.object.light_add(type="AREA", location=(0, 1.5, 7.2))
    key = bpy.context.object
    key.data.energy = 1500
    key.data.shape = "DISK"
    key.data.size = 8.0
    key.data.color = (1.0, 0.78, 0.58)
    bpy.ops.object.light_add(type="AREA", location=(-7.5, 5.0, 4.8))
    fill = bpy.context.object
    fill.data.energy = 800
    fill.data.size = 5.0
    fill.data.color = (0.62, 0.78, 1.0)
    fill.rotation_euler = (math.radians(65), 0, math.radians(-25))

    scene = bpy.context.scene
    scene.render.engine = "BLENDER_EEVEE"
    scene.render.resolution_x = 1280
    scene.render.resolution_y = 720
    scene.render.resolution_percentage = 100
    scene.render.image_settings.file_format = "PNG"
    scene.render.filepath = str(SOURCE_DIR / "swarm-world-preview.png")
    scene.world.color = (0.065, 0.075, 0.08)
    bpy.ops.wm.save_as_mainfile(filepath=str(SOURCE_DIR / "swarm-world.blend"))
    bpy.ops.render.render(write_still=True)


def main():
    clear_scene()
    office = build_office()
    table = build_table()
    chair = build_chair()
    monitor = build_monitor()
    character, arm = build_character()

    # Save before export so every authoring collection is fully materialized in
    # the source file and the collection-scoped exporter sees every object.
    bpy.ops.wm.save_as_mainfile(filepath=str(SOURCE_DIR / "swarm-world.blend"))

    export_collection(office, "office.glb")
    export_collection(table, "collaboration-table.glb")
    export_collection(chair, "chair.glb")
    export_collection(monitor, "monitor.glb")
    export_collection(character, "agent.glb", animations=True)
    make_preview(office, table, chair, monitor, character, arm)
    print(f"Swarm World assets exported to {OUT_DIR}")


if __name__ == "__main__":
    main()
