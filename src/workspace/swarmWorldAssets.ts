import * as THREE from "three";
import { clone as cloneSkeleton } from "three/examples/jsm/utils/SkeletonUtils.js";

/** SkeletonUtils clones a shared skin once per mesh. Reuse it within one avatar. */
export function cloneWorldAvatar(source: THREE.Group): THREE.Group {
  const originalSkins: THREE.Skeleton[] = [];
  source.traverse((child) => {
    if (child instanceof THREE.SkinnedMesh) originalSkins.push(child.skeleton);
  });
  const avatar = cloneSkeleton(source) as THREE.Group;
  const skins = new Map<THREE.Skeleton, THREE.Skeleton>();
  let index = 0;
  // Deep cloning preserves traversal order, including meshes with duplicate names.
  avatar.traverse((child) => {
    if (!(child instanceof THREE.SkinnedMesh)) return;
    const original = originalSkins[index++];
    const shared = skins.get(original);
    if (shared) child.skeleton = shared;
    else skins.set(original, child.skeleton);
  });
  return avatar;
}

/** Dispose clone-owned materials/skins, keeping cached GLTF resources reusable. */
export function disposeWorldAvatar(root: THREE.Object3D, source: THREE.Object3D) {
  const sharedMaterials = new Set<THREE.Material>();
  source.traverse((child) => {
    if (child instanceof THREE.Mesh) {
      for (const material of [child.material].flat()) sharedMaterials.add(material);
    }
  });
  const materials = new Set<THREE.Material>();
  const skeletons = new Set<THREE.Skeleton>();
  root.traverse((child) => {
    if (child instanceof THREE.Mesh) {
      for (const material of [child.material].flat()) {
        if (!sharedMaterials.has(material)) materials.add(material);
      }
    }
    if (child instanceof THREE.SkinnedMesh) skeletons.add(child.skeleton);
  });
  materials.forEach((material) => material.dispose());
  skeletons.forEach((skeleton) => skeleton.dispose());
}
