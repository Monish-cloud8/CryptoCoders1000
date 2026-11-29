import assert from "node:assert/strict";
import test from "node:test";
import { readFile } from "node:fs/promises";
import * as THREE from "three";
import { GLTFLoader } from "three/examples/jsm/loaders/GLTFLoader.js";
import { cloneWorldAvatar, disposeWorldAvatar } from "./swarmWorldAssets.ts";

function meshes(root: THREE.Object3D): THREE.SkinnedMesh[] {
  const result: THREE.SkinnedMesh[] = [];
  root.traverse((child) => { if (child instanceof THREE.SkinnedMesh) result.push(child); });
  return result;
}

for (const filename of ["swarm_agent.glb", "swarm_player.glb"]) {
  test(`${filename} shares one skin within each character and isolates characters`, async () => {
    const bytes = await readFile(new URL(`../../public/models/swarm-world/${filename}`, import.meta.url));
    const gltf = await new GLTFLoader().parseAsync(bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength), "");
    const original = meshes(gltf.scene);
    assert.ok(original.length > 20, "exercise the real multipart characters");
    const first = cloneWorldAvatar(gltf.scene);
    const second = cloneWorldAvatar(gltf.scene);
    const cloned = meshes(first);
    const other = meshes(second);
    assert.equal(new Set(cloned.map((mesh) => mesh.skeleton)).size, new Set(original.map((mesh) => mesh.skeleton)).size);
    for (let index = 0; index < cloned.length; index++) {
      assert.notEqual(cloned[index].skeleton, original[index].skeleton);
      assert.notEqual(cloned[index].skeleton, other[index].skeleton);
      assert.equal(cloned[index].geometry, original[index].geometry);
      assert.equal(cloned[index].material, original[index].material);
      assert.deepEqual(cloned[index].bindMatrix.elements, original[index].bindMatrix.elements);
      assert.notEqual(cloned[index].skeleton.bones[0], original[index].skeleton.bones[0]);
    }
    disposeWorldAvatar(first, gltf.scene);
    disposeWorldAvatar(second, gltf.scene);
  });
}

test("avatar cleanup releases private skins/materials once and preserves shared assets", () => {
  const source = new THREE.Group();
  const bone = new THREE.Bone();
  source.add(bone);
  const skin = new THREE.Skeleton([bone]);
  const geometry = new THREE.BufferGeometry();
  const material = new THREE.MeshStandardMaterial();
  for (let index = 0; index < 2; index++) {
    const mesh = new THREE.SkinnedMesh(geometry, material);
    mesh.bind(skin);
    source.add(mesh);
  }
  const root = cloneWorldAvatar(source);
  const cloned = meshes(root);
  const privateMaterial = material.clone();
  cloned.forEach((mesh) => { mesh.material = privateMaterial; });
  const texture = new THREE.DataTexture(new Float32Array(16), 2, 2);
  cloned[0].skeleton.boneTexture = texture;
  let sharedDisposals = 0, ownDisposals = 0, skinDisposals = 0;
  geometry.addEventListener("dispose", () => sharedDisposals++);
  material.addEventListener("dispose", () => sharedDisposals++);
  privateMaterial.addEventListener("dispose", () => ownDisposals++);
  texture.addEventListener("dispose", () => skinDisposals++);
  disposeWorldAvatar(root, source);
  assert.equal(sharedDisposals, 0);
  assert.equal(ownDisposals, 1);
  assert.equal(skinDisposals, 1);
});
