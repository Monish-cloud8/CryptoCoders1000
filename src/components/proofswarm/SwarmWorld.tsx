import {
  Component,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type ErrorInfo,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
} from "react";
import { Canvas, useFrame, useThree } from "@react-three/fiber";
import { Html } from "@react-three/drei/web/Html.js";
import { useGLTF } from "@react-three/drei/core/Gltf.js";
import * as THREE from "three";
import { ChatIcon, CloseIcon, EyeIcon, SendIcon, TerminalIcon } from "../Icons";
import { displayRole, agentCanReceive } from "../../workspace/swarm";
import { nodeRole, nodeState, type NodeState } from "../../workspace/swarmGraph";
import { agentHandle, isOperatorDirectMessage, readableStatus } from "../../workspace/squadChat";
import { createWorldRenderLoop, type WorldRenderLoop } from "../../workspace/swarmWorldRenderLoop";
import { cloneWorldAvatar, disposeWorldAvatar } from "../../workspace/swarmWorldAssets";
import {
  MAX_SWARM_WORLD_AGENTS,
  swarmWorldCameraPlan,
  swarmWorldLayout,
  swarmWorldMovementBounds,
  swarmWorldOperatorSpawn,
  swarmWorldStandingPosition,
  type SwarmWorldStation,
} from "../../workspace/swarmWorld";
import type { AgentMessage, SwarmAgentRecord, SwarmAgentStatus } from "../../types";
import "./SwarmWorld.css";

type WorldSend = (agentId: string, content: string) => Promise<boolean>;

type SwarmWorldProps = {
  agents: SwarmAgentRecord[];
  messages: AgentMessage[];
  projectName: string;
  starting: boolean;
  active: boolean;
  reconciled: boolean;
  sending: boolean;
  selectedAgentId: string | null;
  onSelectChatTarget: (handle: string) => void;
  onClearChatTarget: () => void;
  onOpenChat: (handle: string) => void;
  onShowTerminal: (agentId: string) => void;
  onSendMessage: WorldSend;
};

const STATE_LABEL: Record<NodeState, string> = {
  starting: "starting",
  idle: "idle",
  working: "working",
  blocked: "blocked",
  done: "complete",
  stopped: "stopped",
  failed: "failed",
};

function handleOf(agent: SwarmAgentRecord): string {
  return agent.handle.trim() || agent.id;
}

function worldVisualState(status: SwarmAgentStatus): NodeState {
  // Verification is a distinct real status, not proof that an agent is still
  // actively working. Keep the exact wording in labels and avoid animating it.
  return status === "awaiting_verification" ? "idle" : nodeState(status);
}

function detectsWebGl(): boolean {
  try {
    const canvas = document.createElement("canvas");
    const context = canvas.getContext("webgl2") || canvas.getContext("webgl");
    const supported = context !== null;
    context?.getExtension("WEBGL_lose_context")?.loseContext();
    return supported;
  } catch {
    return false;
  }
}

function useReducedMotionPreference(): boolean {
  const [reduced, setReduced] = useState(() =>
    typeof window !== "undefined" && window.matchMedia("(prefers-reduced-motion: reduce)").matches,
  );
  useEffect(() => {
    const query = window.matchMedia("(prefers-reduced-motion: reduce)");
    const update = () => setReduced(query.matches);
    query.addEventListener("change", update);
    return () => query.removeEventListener("change", update);
  }, []);
  return reduced;
}

class SceneErrorBoundary extends Component<
  { children: ReactNode; onError: (message: string) => void },
  { failed: boolean }
> {
  state = { failed: false };

  static getDerivedStateFromError() {
    return { failed: true };
  }

  componentDidCatch(error: unknown, _info: ErrorInfo) {
    this.props.onError(error instanceof Error ? error.message : "The WebGL scene could not initialize.");
  }

  render() {
    return this.state.failed ? null : this.props.children;
  }
}

function dampAngle(current: number, target: number, speed: number, delta: number): number {
  let difference = ((target - current + Math.PI) % (Math.PI * 2)) - Math.PI;
  if (difference < -Math.PI) difference += Math.PI * 2;
  return current + difference * (1 - Math.exp(-speed * delta));
}

const WORLD_MODELS = {
  // Keep a revision token on authored GLBs that can change without a filename
  // change. Drei/useGLTF caches by URL, so this guarantees the desktop app does
  // not keep rendering the older office that still had decorative desk pods.
  // Use a distinct filename, not only a query string. Drei's loader cache can
  // retain the old office scene across hot reloads even when a query changes.
  office: "/models/swarm-world/swarm_office_no_pendants.glb",
  table: "/models/swarm-world/swarm_shared_table.glb",
  station: "/models/swarm-world/swarm_station.glb?rev=reachable-keyboard-v3-20261005",
  agent: "/models/swarm-world/swarm_agent.glb?rev=connected-hands-v3-20261005",
  player: "/models/swarm-world/swarm_player.glb",
} as const;

const MONITOR_SNIPPETS = [
  "await task.run()",
  "const queue = []",
  "status.sync()",
  "verify(result)",
  "route(agent)",
  "git diff --check",
  "tests.filter(pass)",
  "return next",
  "cache.refresh()",
  "workspace.scan()",
  "message.send()",
  "build.complete()",
] as const;

function seededNumber(seed: string): () => number {
  let value = 2166136261;
  for (let index = 0; index < seed.length; index += 1) {
    value ^= seed.charCodeAt(index);
    value = Math.imul(value, 16777619);
  }
  return () => {
    value += 0x6d2b79f5;
    let next = value;
    next = Math.imul(next ^ (next >>> 15), next | 1);
    next ^= next + Math.imul(next ^ (next >>> 7), next | 61);
    return ((next ^ (next >>> 14)) >>> 0) / 4294967296;
  };
}

function createMonitorTexture(agent: SwarmAgentRecord): THREE.CanvasTexture {
  const canvas = document.createElement("canvas");
  canvas.width = 512;
  canvas.height = 288;
  const context = canvas.getContext("2d");
  if (context === null) return new THREE.CanvasTexture(canvas);

  const state = worldVisualState(agent.status);
  const accent = state === "working"
    ? "#67d7f1"
    : state === "blocked"
      ? "#f0b65f"
      : state === "failed"
        ? "#ef7f87"
        : state === "done"
          ? "#76d59b"
          : "#91a8bc";
  const random = seededNumber(agent.id);
  context.fillStyle = "#08111d";
  context.fillRect(0, 0, canvas.width, canvas.height);
  context.fillStyle = "#101f31";
  context.fillRect(0, 0, canvas.width, 42);
  context.fillStyle = accent;
  context.fillRect(18, 18, 9, 9);
  context.font = "600 16px ui-monospace, SFMono-Regular, Menlo, monospace";
  context.fillText(handleOf(agent), 38, 28);
  context.fillStyle = "#6f879e";
  context.font = "13px ui-monospace, SFMono-Regular, Menlo, monospace";
  context.fillText(STATE_LABEL[state].toUpperCase(), 398, 28);

  context.font = "15px ui-monospace, SFMono-Regular, Menlo, monospace";
  for (let row = 0; row < 8; row += 1) {
    const snippet = MONITOR_SNIPPETS[Math.floor(random() * MONITOR_SNIPPETS.length)] ?? MONITOR_SNIPPETS[0];
    const indent = Math.floor(random() * 4) * 16;
    context.fillStyle = row % 3 === 0 ? accent : row % 2 === 0 ? "#b6c9d8" : "#7189a0";
    context.fillText(snippet, 24 + indent, 70 + row * 25);
    const tail = 34 + Math.floor(random() * 120);
    context.fillStyle = "rgba(111, 137, 160, 0.28)";
    context.fillRect(290 + Math.floor(random() * 30), 61 + row * 25, tail, 4);
  }

  const texture = new THREE.CanvasTexture(canvas);
  texture.colorSpace = THREE.SRGBColorSpace;
  texture.minFilter = THREE.LinearFilter;
  texture.magFilter = THREE.LinearFilter;
  texture.generateMipmaps = false;
  texture.needsUpdate = true;
  return texture;
}

const AGENT_PALETTES = [
  { shirt: "#111418", pants: "#202b3b", hair: "#1f1713" },
  { shirt: "#171a1e", pants: "#263248", hair: "#241914" },
  { shirt: "#0d1115", pants: "#1d2939", hair: "#181311" },
  { shirt: "#1c2025", pants: "#2b3342", hair: "#2a1d18" },
  { shirt: "#14191f", pants: "#233041", hair: "#1d1512" },
] as const;

function applyShadows(root: THREE.Object3D) {
  root.traverse((child) => {
    if (child instanceof THREE.Mesh) {
      child.castShadow = true;
      child.receiveShadow = true;
    }
  });
}

function cloneStaticScene(scene: THREE.Group) {
  const clone = scene.clone(true);
  applyShadows(clone);
  return clone;
}

function OfficeAsset({ projectName }: { projectName: string }) {
  const { scene } = useGLTF(WORLD_MODELS.office);
  const model = useMemo(() => cloneStaticScene(scene), [scene]);
  return (
    <>
      <primitive object={model} />
      <Html
        transform
        center
        distanceFactor={7.2}
        position={[0, 3.22, 10.14]}
        rotation={[0, Math.PI, 0]}
        style={{ pointerEvents: "none" }}
      >
        <div className="sworld-wall-display" aria-hidden="true">
          <span>FLAGFORGE AI · SWARM WORLD</span>
          <strong>{projectName}</strong>
          <small>LIVE OPERATIONS FLOOR</small>
        </div>
      </Html>
    </>
  );
}

function CollaborationTable({ radius }: { radius: number }) {
  const { scene } = useGLTF(WORLD_MODELS.table);
  const model = useMemo(() => cloneStaticScene(scene), [scene]);
  const radialScale = radius / 3.15;
  return <primitive object={model} scale={[radialScale, 1, radialScale]} />;
}

function StationAsset({
  agent,
  station,
  status,
  coordinator,
}: {
  agent: SwarmAgentRecord;
  station: SwarmWorldStation;
  status: SwarmAgentStatus;
  coordinator: boolean;
}) {
  const { scene } = useGLTF(WORLD_MODELS.station);
  const model = useMemo(() => {
    const cloned = cloneStaticScene(scene);
    const screen = cloned.getObjectByName("MonitorScreen");
    if (screen instanceof THREE.Mesh && screen.material instanceof THREE.MeshStandardMaterial) {
      screen.material = screen.material.clone();
    }
    return cloned;
  }, [scene]);
  const monitorTexture = useMemo(() => createMonitorTexture(agent), [agent.id, agent.handle, agent.status]);
  const yaw = -station.angle - Math.PI / 2;
  useEffect(() => {
    const screen = model.getObjectByName("MonitorScreen");
    if (!(screen instanceof THREE.Mesh) || !(screen.material instanceof THREE.MeshStandardMaterial)) return;
    screen.material.map = monitorTexture;
    screen.material.emissiveMap = monitorTexture;
    screen.material.color.set("#ffffff");
    screen.material.emissive.set("#ffffff");
    screen.material.emissiveIntensity = status === "working" ? 1.15 : 0.72;
    screen.material.needsUpdate = true;
  }, [model, monitorTexture, status]);
  useEffect(() => () => monitorTexture.dispose(), [monitorTexture]);
  useEffect(() => () => {
    const screen = model.getObjectByName("MonitorScreen");
    if (screen instanceof THREE.Mesh && screen.material instanceof THREE.Material) screen.material.dispose();
  }, [model]);
  return (
    <group position={[station.avatar[0], 0, station.avatar[1]]} rotation={[0, yaw, 0]}>
      <primitive object={model} />
      {coordinator ? (
        <mesh position={[0, 0.045, -0.86]} rotation={[-Math.PI / 2, 0, 0]}>
          <ringGeometry args={[0.54, 0.68, 36]} />
          <meshBasicMaterial color="#f3bd59" transparent opacity={0.82} />
        </mesh>
      ) : null}
    </group>
  );
}

function configureAgentAppearance(root: THREE.Object3D, variant: number) {
  const palette = AGENT_PALETTES[variant % AGENT_PALETTES.length];
  const tinted = new Map<THREE.Material, THREE.MeshStandardMaterial>();
  root.traverse((child) => {
    if (!(child instanceof THREE.Mesh)) return;
    const color = child.name.startsWith("Shirt") ? palette.shirt
      : child.name.startsWith("Pants") ? palette.pants
        : child.name.startsWith("Hair") ? palette.hair : null;
    if (color !== null && child.material instanceof THREE.MeshStandardMaterial) {
      const source = child.material;
      let material = tinted.get(source);
      if (!material) {
        material = source.clone();
        material.color.set(color);
        tinted.set(source, material);
      }
      child.material = material;
    }
    child.castShadow = true;
    child.receiveShadow = true;
  });
}

function AgentAvatar({
  agent,
  station,
  focused,
  variant,
  reducedMotion,
  playerPosition,
  onSelect,
}: {
  agent: SwarmAgentRecord;
  station: SwarmWorldStation;
  focused: boolean;
  variant: number;
  reducedMotion: boolean;
  playerPosition: React.MutableRefObject<THREE.Vector3>;
  onSelect: () => void;
}) {
  const { scene, animations } = useGLTF(WORLD_MODELS.agent);
  const root = useMemo(() => {
    const cloned = cloneWorldAvatar(scene);
    configureAgentAppearance(cloned, variant);
    return cloned;
  }, [scene, variant]);
  const mixer = useMemo(() => new THREE.AnimationMixer(root), [root]);
  const group = useRef<THREE.Group>(null);
  const activeAction = useRef<THREE.AnimationAction | null>(null);
  const transitionAction = useRef<THREE.AnimationAction | null>(null);
  const transitionPhase = useRef<"standing-up" | "sitting-down" | null>(null);
  const focusedRef = useRef(focused);
  const baseClipName = agent.status === "working" ? "Typing" : "SeatedIdle";
  const baseClipNameRef = useRef(baseClipName);
  const lastFocused = useRef<boolean | null>(null);
  const seatedYaw = -station.angle - Math.PI / 2;
  const [standingX, standingZ] = swarmWorldStandingPosition(station);

  const findClip = useCallback((name: string) =>
    animations.find((candidate) => candidate.name === name || candidate.name.startsWith(`${name}.`)) ?? null,
  [animations]);

  const playLoop = useCallback((name: string, from: THREE.AnimationAction | null = activeAction.current) => {
    const clip = findClip(name);
    if (clip === null) return null;
    const action = mixer.clipAction(clip);
    if (activeAction.current === action && action.isRunning() && transitionPhase.current === null) {
      if (reducedMotion) {
        action.time = name === "Typing" ? Math.min(clip.duration * 0.25, clip.duration) : 0;
        mixer.update(0);
      }
      return action;
    }
    action.reset();
    action.enabled = true;
    action.paused = false;
    action.setEffectiveWeight(1);
    action.setEffectiveTimeScale(1);
    action.setLoop(THREE.LoopRepeat, Infinity);
    action.clampWhenFinished = false;
    action.play();
    if (from !== null && from !== action) {
      if (reducedMotion) from.stop();
      else action.crossFadeFrom(from, 0.16, true);
    }
    activeAction.current = action;
    if (reducedMotion) {
      action.time = name === "Typing" ? Math.min(clip.duration * 0.25, clip.duration) : 0;
      mixer.update(0);
    }
    return action;
  }, [findClip, mixer, reducedMotion]);

  const playStandTransition = useCallback((phase: "standing-up" | "sitting-down") => {
    const clip = findClip("StandUp");
    if (clip === null) {
      transitionAction.current = null;
      transitionPhase.current = null;
      playLoop(phase === "standing-up" ? "StandingIdle" : baseClipNameRef.current);
      return;
    }
    const action = mixer.clipAction(clip);
    const previous = activeAction.current;

    if (transitionAction.current === action && transitionPhase.current !== null) {
      // A quick second click should reverse the movement from its current pose,
      // not snap to one end and restart the whole stand/sit animation.
      action.paused = false;
      action.setEffectiveTimeScale(phase === "standing-up" ? 1 : -1);
      transitionPhase.current = phase;
      return;
    }

    action.reset();
    action.enabled = true;
    action.paused = false;
    action.setEffectiveWeight(1);
    action.setLoop(THREE.LoopOnce, 1);
    action.clampWhenFinished = true;
    action.time = phase === "standing-up" ? 0 : clip.duration;
    action.setEffectiveTimeScale(phase === "standing-up" ? 1 : -1);
    action.play();
    if (previous !== null && previous !== action) {
      action.crossFadeFrom(previous, 0.14, true);
    }
    activeAction.current = action;
    transitionAction.current = action;
    transitionPhase.current = phase;
  }, [findClip, mixer, playLoop]);

  focusedRef.current = focused;
  baseClipNameRef.current = baseClipName;

  useEffect(() => {
    const wasFocused = lastFocused.current;
    lastFocused.current = focused;
    if (reducedMotion) {
      transitionAction.current = null;
      transitionPhase.current = null;
      playLoop(focused ? "StandingIdle" : baseClipName);
      return;
    }
    if (wasFocused === null) {
      if (focused) playStandTransition("standing-up");
      else playLoop(baseClipName);
      return;
    }
    if (focused !== wasFocused) {
      playStandTransition(focused ? "standing-up" : "sitting-down");
      return;
    }
    // Status can change while the agent is seated. Do not interrupt a sit-down
    // already in progress; its finished handler will pick up the newest base clip.
    if (!focused && transitionPhase.current === null) playLoop(baseClipName);
  }, [baseClipName, focused, playLoop, playStandTransition, reducedMotion]);

  useEffect(() => {
    const onFinished = (event: { action: THREE.AnimationAction }) => {
      if (event.action !== transitionAction.current) return;
      const phase = transitionPhase.current;
      transitionAction.current = null;
      transitionPhase.current = null;
      if (focusedRef.current) {
        playLoop("StandingIdle", event.action);
      } else if (phase === "sitting-down") {
        playLoop(baseClipNameRef.current, event.action);
      } else {
        // Focus changed on the same frame the stand finished. Finish the user's
        // newer intent instead of briefly freezing in the wrong pose.
        playStandTransition("sitting-down");
      }
    };
    mixer.addEventListener("finished", onFinished);
    return () => mixer.removeEventListener("finished", onFinished);
  }, [mixer, playLoop, playStandTransition]);

  useEffect(() => () => {
    mixer.stopAllAction();
    mixer.uncacheRoot(root);
    disposeWorldAvatar(root, scene);
    activeAction.current = null;
    transitionAction.current = null;
    transitionPhase.current = null;
  }, [mixer, root, scene]);

  useFrame((_, delta) => {
    if (!reducedMotion) mixer.update(delta);
    const object = group.current;
    if (!object) return;
    let standProgress = focused ? 1 : 0;
    const transition = transitionAction.current;
    if (!reducedMotion && transition !== null && transitionPhase.current !== null) {
      const duration = transition.getClip().duration;
      standProgress = duration <= 0
        ? standProgress
        : THREE.MathUtils.clamp(transition.time / duration, 0, 1);
    }
    // Smoothstep keeps the feet near the chair while the hips first rise, then
    // makes the visible side-step as the body straightens. Reversing StandUp
    // automatically reverses this exact path back into the seat.
    standProgress = standProgress * standProgress * (3 - 2 * standProgress);
    object.position.x = THREE.MathUtils.lerp(station.avatar[0], standingX, standProgress);
    object.position.z = THREE.MathUtils.lerp(station.avatar[1], standingZ, standProgress);
    let targetYaw = seatedYaw;
    if (focused) {
      const dx = playerPosition.current.x - station.avatar[0];
      const dz = playerPosition.current.z - station.avatar[1];
      targetYaw = Math.atan2(dx, dz);
    }
    object.rotation.y = reducedMotion
      ? targetYaw
      : dampAngle(object.rotation.y, targetYaw, 7.5, delta);
  });

  return (
    <group
      ref={group}
      position={[station.avatar[0], 0, station.avatar[1]]}
      rotation={[0, seatedYaw, 0]}
      onClick={(event) => {
        event.stopPropagation();
        onSelect();
      }}
    >
      <primitive object={root} />
    </group>
  );
}

function OperatorAvatar({
  position,
  heading,
  moving,
  reducedMotion,
}: {
  position: React.MutableRefObject<THREE.Vector3>;
  heading: React.MutableRefObject<number>;
  moving: React.MutableRefObject<boolean>;
  reducedMotion: boolean;
}) {
  const { scene, animations } = useGLTF(WORLD_MODELS.player);
  const root = useMemo(() => {
    const cloned = cloneWorldAvatar(scene);
    applyShadows(cloned);
    return cloned;
  }, [scene]);
  const mixer = useMemo(() => new THREE.AnimationMixer(root), [root]);
  const group = useRef<THREE.Group>(null);
  const activeAction = useRef<THREE.AnimationAction | null>(null);
  const lastMoving = useRef<boolean | null>(null);

  useEffect(() => {
    lastMoving.current = null;
  }, [reducedMotion]);
  useEffect(() => () => {
    mixer.stopAllAction();
    mixer.uncacheRoot(root);
    disposeWorldAvatar(root, scene);
    activeAction.current = null;
    lastMoving.current = null;
  }, [mixer, root, scene]);

  useFrame((_, delta) => {
    if (!group.current) return;
    group.current.position.copy(position.current);
    group.current.rotation.y = heading.current;
    if (lastMoving.current !== moving.current) {
      const clipName = moving.current && !reducedMotion ? "Walk" : "StandingIdle";
      const clip = animations.find((candidate) => candidate.name === clipName);
      if (clip) {
        const next = mixer.clipAction(clip);
        next.reset();
        next.setLoop(THREE.LoopRepeat, Infinity);
        next.play();
        activeAction.current?.stop();
        activeAction.current = next;
        if (reducedMotion) mixer.update(0);
      }
      lastMoving.current = moving.current;
    }
    if (!reducedMotion) mixer.update(delta);
  });

  return (
    <group ref={group} scale={0.82}>
      <primitive object={root} />
    </group>
  );
}

function AgentNameplate({
  agent,
  station,
  selected,
  onSelect,
}: {
  agent: SwarmAgentRecord;
  station: SwarmWorldStation;
  selected: boolean;
  onSelect: () => void;
}) {
  const state = worldVisualState(agent.status);
  return (
    <Html
      position={[station.avatar[0], 2.58, station.avatar[1]]}
      center
      distanceFactor={8.8}
      zIndexRange={[60, 10]}
      style={{ pointerEvents: "auto" }}
    >
      <button
        type="button"
        className="sworld-label"
        data-state={state}
        data-selected={selected}
        aria-pressed={selected}
        tabIndex={-1}
        onClick={(event) => {
          event.stopPropagation();
          onSelect();
        }}
        aria-label={`${handleOf(agent)}, ${displayRole(agent.role)}, ${readableStatus(agent.status)}`}
      >
        <span className="sworld-label__leader" aria-hidden="true" />
        <span className="sworld-label__head">
          <strong>{handleOf(agent)}</strong>
          <span className="sworld-label__state" data-state={state}>{STATE_LABEL[state]}</span>
        </span>
        <span className="sworld-label__role">
          {nodeRole(agent) === "coordinator" ? "★ " : ""}{displayRole(agent.role)} · {readableStatus(agent.status)}
        </span>
      </button>
    </Html>
  );
}

function WarmLighting() {
  return (
    <>
      <hemisphereLight args={["#fff3df", "#806d5a", 1.85]} />
      <ambientLight intensity={0.55} />
      <directionalLight
        castShadow
        position={[5.5, 11, 7.5]}
        intensity={2.15}
        color="#fff0d2"
        shadow-mapSize-width={512}
        shadow-mapSize-height={512}
      />
      <pointLight position={[-7, 4.6, -5]} intensity={18} distance={15} color="#ffc98a" />
      <pointLight position={[7, 4.2, 4]} intensity={12} distance={13} color="#b7d7e6" />
    </>
  );
}

function GalaxySky() {
  const stars = useMemo(() => {
    const geometry = new THREE.BufferGeometry();
    const count = 1800;
    const positions = new Float32Array(count * 3);
    const colors = new Float32Array(count * 3);
    let seed = 0x51f15e;
    const random = () => {
      seed = (seed * 1664525 + 1013904223) >>> 0;
      return seed / 0x100000000;
    };
    const tintA = new THREE.Color("#dfe8ff");
    const tintB = new THREE.Color("#9fb8ff");
    const tintC = new THREE.Color("#d0a7ff");
    for (let index = 0; index < count; index += 1) {
      const radius = 34 + random() * 18;
      const theta = random() * Math.PI * 2;
      const phi = Math.acos(2 * random() - 1);
      const offset = index * 3;
      positions[offset] = Math.sin(phi) * Math.cos(theta) * radius;
      positions[offset + 1] = Math.cos(phi) * radius;
      positions[offset + 2] = Math.sin(phi) * Math.sin(theta) * radius;
      const tint = random() < 0.72 ? tintA : random() < 0.62 ? tintB : tintC;
      colors[offset] = tint.r;
      colors[offset + 1] = tint.g;
      colors[offset + 2] = tint.b;
    }
    geometry.setAttribute("position", new THREE.BufferAttribute(positions, 3));
    geometry.setAttribute("color", new THREE.BufferAttribute(colors, 3));
    return geometry;
  }, []);

  const galaxyBand = useMemo(() => {
    const geometry = new THREE.BufferGeometry();
    const count = 650;
    const positions = new Float32Array(count * 3);
    const colors = new Float32Array(count * 3);
    let seed = 0x9e3779b9;
    const random = () => {
      seed = (seed * 1103515245 + 12345) >>> 0;
      return seed / 0x100000000;
    };
    const blue = new THREE.Color("#78a9ff");
    const violet = new THREE.Color("#b38cff");
    for (let index = 0; index < count; index += 1) {
      const angle = random() * Math.PI * 2;
      const radius = 39 + (random() - 0.5) * 7;
      const offset = index * 3;
      positions[offset] = Math.cos(angle) * radius;
      positions[offset + 1] = (random() - 0.5) * 5.5 + Math.sin(angle * 2.0) * 1.1;
      positions[offset + 2] = Math.sin(angle) * radius;
      const tint = random() > 0.5 ? blue : violet;
      colors[offset] = tint.r;
      colors[offset + 1] = tint.g;
      colors[offset + 2] = tint.b;
    }
    geometry.setAttribute("position", new THREE.BufferAttribute(positions, 3));
    geometry.setAttribute("color", new THREE.BufferAttribute(colors, 3));
    return geometry;
  }, []);

  useEffect(() => () => {
    stars.dispose();
    galaxyBand.dispose();
  }, [galaxyBand, stars]);

  return (
    <>
      <color attach="background" args={["#02040d"]} />
      <mesh scale={52}>
        <sphereGeometry args={[1, 32, 20]} />
        <meshBasicMaterial color="#080b22" side={THREE.BackSide} />
      </mesh>
      <points geometry={stars} frustumCulled={false}>
        <pointsMaterial size={0.12} sizeAttenuation vertexColors transparent opacity={0.95} depthWrite={false} />
      </points>
      <points geometry={galaxyBand} rotation={[0.34, 0, -0.22]} frustumCulled={false}>
        <pointsMaterial size={0.18} sizeAttenuation vertexColors transparent opacity={0.76} depthWrite={false} />
      </points>
    </>
  );
}

function ThirdPersonRig({
  layout,
  stations,
  agents,
  focusedId,
  terminalFocusId,
  active,
  reducedMotion,
  playerPosition,
  playerHeading,
  playerMoving,
  resetToken,
  renderLoop,
}: {
  layout: ReturnType<typeof swarmWorldLayout>;
  stations: SwarmWorldStation[];
  agents: SwarmAgentRecord[];
  focusedId: string | null;
  terminalFocusId: string | null;
  active: boolean;
  reducedMotion: boolean;
  playerPosition: React.MutableRefObject<THREE.Vector3>;
  playerHeading: React.MutableRefObject<number>;
  playerMoving: React.MutableRefObject<boolean>;
  resetToken: number;
  renderLoop: WorldRenderLoop;
}) {
  const { camera, gl } = useThree();
  const keys = useRef(new Set<string>());
  const dragging = useRef(false);
  const lastPointer = useRef<[number, number] | null>(null);
  const azimuth = useRef(Math.PI);
  const polar = useRef(1.02);
  const plan = useMemo(() => swarmWorldCameraPlan(layout), [layout]);
  const movementBounds = useMemo(() => swarmWorldMovementBounds(layout), [layout]);
  const distance = useRef(plan.followDistance);
  const initialized = useRef(false);
  const vectors = useMemo(() => ({
    forward: new THREE.Vector3(), right: new THREE.Vector3(), move: new THREE.Vector3(),
    next: new THREE.Vector3(), towardCenter: new THREE.Vector3(), target: new THREE.Vector3(),
    outward: new THREE.Vector3(), desired: new THREE.Vector3(), agent: new THREE.Vector3(),
    player: new THREE.Vector3(), offset: new THREE.Vector3(), safe: new THREE.Vector2(),
  }), []);

  useEffect(() => {
    if (!initialized.current) {
      const [spawnX, spawnZ] = swarmWorldOperatorSpawn(layout);
      playerPosition.current.set(spawnX, 0, spawnZ);
      distance.current = plan.followDistance;
      initialized.current = true;
    }
  }, [layout.roomHalfSize, plan.followDistance, playerPosition]);

  useEffect(() => {
    if (!initialized.current) return;
    azimuth.current = Math.PI;
    polar.current = 1.02;
    distance.current = plan.followDistance;
  }, [plan.followDistance, resetToken]);

  useEffect(() => {
    const canvas = gl.domElement;
    const keyDown = (event: KeyboardEvent) => {
      if (!active) return;
      const target = event.target as HTMLElement | null;
      if (target?.closest("input, textarea, select, button, a, [role='button'], [contenteditable='true']")) return;
      if (["KeyW", "KeyA", "KeyS", "KeyD", "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"].includes(event.code)) {
        keys.current.add(event.code);
        renderLoop.setInteracting(true);
        event.preventDefault();
      }
    };
    const keyUp = (event: KeyboardEvent) => {
      if (!keys.current.delete(event.code)) return;
      renderLoop.setInteracting(keys.current.size > 0 || dragging.current);
    };
    const blur = () => {
      keys.current.clear();
      dragging.current = false;
      lastPointer.current = null;
      playerMoving.current = false;
      renderLoop.setInteracting(false);
    };
    const pointerDown = (event: PointerEvent) => {
      if (!active || (event.button !== 0 && event.button !== 2)) return;
      if (event.button === 2) event.preventDefault();
      dragging.current = true;
      renderLoop.setInteracting(true);
      lastPointer.current = [event.clientX, event.clientY];
      canvas.setPointerCapture?.(event.pointerId);
    };
    const pointerMove = (event: PointerEvent) => {
      if (!dragging.current || lastPointer.current === null || !active) return;
      const [x, y] = lastPointer.current;
      azimuth.current -= (event.clientX - x) * 0.006;
      // Match direct-manipulation expectations for right/left drag: dragging
      // downward should move the camera view downward, and dragging upward
      // should move it upward. The previous sign made vertical orbit feel
      // inverted on a mouse/trackpad.
      polar.current = THREE.MathUtils.clamp(polar.current - (event.clientY - y) * 0.0045, 0.56, 1.42);
      lastPointer.current = [event.clientX, event.clientY];
    };
    const pointerUp = (event: PointerEvent) => {
      dragging.current = false;
      renderLoop.setInteracting(keys.current.size > 0);
      lastPointer.current = null;
      if (canvas.hasPointerCapture?.(event.pointerId)) canvas.releasePointerCapture(event.pointerId);
    };
    const contextMenu = (event: MouseEvent) => {
      if (active) event.preventDefault();
    };
    const wheel = (event: WheelEvent) => {
      if (!active) return;
      event.preventDefault();
      const scale = event.deltaMode === WheelEvent.DOM_DELTA_LINE
        ? 0.22
        : event.deltaMode === WheelEvent.DOM_DELTA_PAGE
          ? 2.4
          : event.ctrlKey
            ? 0.028
            : 0.012;
      distance.current = THREE.MathUtils.clamp(
        distance.current + event.deltaY * scale,
        plan.minDistance,
        plan.maxDistance,
      );
      renderLoop.wake();
    };
    window.addEventListener("keydown", keyDown, { passive: false });
    window.addEventListener("keyup", keyUp);
    window.addEventListener("blur", blur);
    canvas.addEventListener("pointerdown", pointerDown);
    canvas.addEventListener("pointermove", pointerMove);
    canvas.addEventListener("pointerup", pointerUp);
    canvas.addEventListener("pointercancel", pointerUp);
    canvas.addEventListener("contextmenu", contextMenu);
    canvas.addEventListener("wheel", wheel, { passive: false });
    return () => {
      window.removeEventListener("keydown", keyDown);
      window.removeEventListener("keyup", keyUp);
      window.removeEventListener("blur", blur);
      canvas.removeEventListener("pointerdown", pointerDown);
      canvas.removeEventListener("pointermove", pointerMove);
      canvas.removeEventListener("pointerup", pointerUp);
      canvas.removeEventListener("pointercancel", pointerUp);
      canvas.removeEventListener("contextmenu", contextMenu);
      canvas.removeEventListener("wheel", wheel);
      keys.current.clear();
      dragging.current = false;
      lastPointer.current = null;
      playerMoving.current = false;
      renderLoop.setInteracting(false);
    };
  }, [active, gl, plan.maxDistance, plan.minDistance, playerMoving, renderLoop]);

  useFrame((_, delta) => {
    if (!active) return;
    const forwardAmount =
      (keys.current.has("KeyW") || keys.current.has("ArrowUp") ? 1 : 0)
      - (keys.current.has("KeyS") || keys.current.has("ArrowDown") ? 1 : 0);
    const sideAmount =
      (keys.current.has("KeyD") || keys.current.has("ArrowRight") ? 1 : 0)
      - (keys.current.has("KeyA") || keys.current.has("ArrowLeft") ? 1 : 0);
    playerMoving.current = focusedId === null && terminalFocusId === null && (forwardAmount !== 0 || sideAmount !== 0);

    if (focusedId === null && terminalFocusId === null && (forwardAmount !== 0 || sideAmount !== 0)) {
      const forward = vectors.forward.set(-Math.sin(azimuth.current), 0, -Math.cos(azimuth.current));
      const right = vectors.right.set(Math.cos(azimuth.current), 0, -Math.sin(azimuth.current));
      const move = vectors.move.copy(forward).multiplyScalar(forwardAmount).addScaledVector(right, sideAmount).normalize();
      const next = vectors.next.copy(playerPosition.current).addScaledVector(move, delta * 3.1);
      const exclusion = movementBounds.tableExclusionRadius;
      next.x = THREE.MathUtils.clamp(next.x, movementBounds.minX, movementBounds.maxX);
      next.z = THREE.MathUtils.clamp(next.z, movementBounds.minZ, movementBounds.maxZ);
      const radial = Math.hypot(next.x, next.z);
      if (radial < exclusion) {
        const safe = vectors.safe.set(next.x, next.z).normalize().multiplyScalar(exclusion);
        if (safe.lengthSq() > 0) {
          next.x = safe.x;
          next.z = safe.y;
        }
      }
      playerPosition.current.copy(next);
      playerHeading.current = Math.atan2(move.x, move.z);
    }

    const towardCenter = vectors.towardCenter.set(-playerPosition.current.x, 0, -playerPosition.current.z);
    if (towardCenter.lengthSq() > 0.001) towardCenter.normalize().multiplyScalar(1.05);
    let target = vectors.target.set(
      playerPosition.current.x + towardCenter.x,
      plan.targetHeight,
      playerPosition.current.z + towardCenter.z,
    );
    if (terminalFocusId !== null) {
      const index = agents.findIndex((agent) => agent.id === terminalFocusId);
      const station = stations[index];
      if (station) {
        const monitorTarget = vectors.target.set(station.monitor[0], 1.45, station.monitor[1]);
        const outward = vectors.outward.set(station.monitor[0], 0, station.monitor[1]).normalize();
        const desired = vectors.desired.copy(monitorTarget).addScaledVector(outward, 0.92);
        desired.y = 1.62;
        if (reducedMotion) camera.position.copy(desired);
        else camera.position.lerp(desired, 1 - Math.exp(-8.5 * delta));
        camera.lookAt(monitorTarget);
        return;
      }
    }
    let desiredDistance = distance.current;
    if (focusedId !== null) {
      const index = agents.findIndex((agent) => agent.id === focusedId);
      const station = stations[index];
      if (station) {
        const standing = swarmWorldStandingPosition(station);
        const agentTarget = vectors.agent.set(standing[0], 1.35, standing[1]);
        const playerTarget = vectors.player.set(playerPosition.current.x, 1.15, playerPosition.current.z);
        target = playerTarget.lerp(agentTarget, 0.58);
        desiredDistance = THREE.MathUtils.clamp(distance.current * 0.82, 4.4, 7.0);
      }
    }
    const sinPolar = Math.sin(polar.current);
    const offset = vectors.offset.set(
      Math.sin(azimuth.current) * sinPolar * desiredDistance,
      Math.cos(polar.current) * desiredDistance,
      Math.cos(azimuth.current) * sinPolar * desiredDistance,
    );
    const desired = vectors.desired.copy(target).add(offset);
    // The camera gets a wider envelope than the player so zooming out reveals
    // the full office and the galaxy sky instead of hitting the old tight box.
    desired.x = THREE.MathUtils.clamp(desired.x, movementBounds.minX - 4.5, movementBounds.maxX + 4.5);
    desired.z = THREE.MathUtils.clamp(desired.z, movementBounds.minZ - 4.5, movementBounds.maxZ + 4.5);
    desired.y = THREE.MathUtils.clamp(desired.y, 1.6, 9.5);
    if (reducedMotion) camera.position.copy(desired);
    else camera.position.lerp(desired, 1 - Math.exp(-5.2 * delta));
    camera.lookAt(target);
  });

  return null;
}

function WorldScene({
  agents,
  selectedId,
  focusedId,
  terminalFocusId,
  projectName,
  active,
  reducedMotion,
  resetViewToken,
  onSelect,
}: {
  agents: SwarmAgentRecord[];
  selectedId: string | null;
  focusedId: string | null;
  terminalFocusId: string | null;
  projectName: string;
  active: boolean;
  reducedMotion: boolean;
  resetViewToken: number;
  onSelect: (id: string) => void;
}) {
  const layout = useMemo(() => swarmWorldLayout(agents.length), [agents.length]);
  const advance = useThree((state) => state.advance);
  const width = useThree((state) => state.size.width);
  const height = useThree((state) => state.size.height);
  const renderLoop = useMemo(() => createWorldRenderLoop(
    (elapsed) => advance(elapsed, false),
    {
      now: () => performance.now(),
      schedule: (callback, delay) => window.setTimeout(callback, delay),
      cancel: (timer) => window.clearTimeout(timer),
    },
  ), [advance]);
  // Polling replaces agent records; only visual changes should wake the GPU.
  const visualKey = agents.map((agent) => `${agent.id}:${agent.handle}:${agent.status}`).join("|");
  const animating = !reducedMotion && agents.some((agent) => agent.status === "working");
  useEffect(() => {
    renderLoop.start();
    return () => renderLoop.stop();
  }, [renderLoop]);
  useEffect(() => {
    renderLoop.setAnimating(animating);
    // StandUp spans roughly 1.2s in the authored rig; leave a little margin so
    // the one-shot stand/sit transition always reaches its finished callback
    // even when no worker is otherwise keeping the decorative loop alive.
    renderLoop.wake(1_600);
  }, [renderLoop, animating, visualKey, selectedId, focusedId, terminalFocusId, projectName, reducedMotion, resetViewToken, width, height]);
  const playerPosition = useRef(new THREE.Vector3(0, 0, -4));
  const playerHeading = useRef(0);
  const playerMoving = useRef(false);
  return (
    <>
      <GalaxySky />
      <WarmLighting />
      <OfficeAsset projectName={projectName} />
      <CollaborationTable radius={layout.tableRadius} />
      {agents.map((agent, index) => {
        const station = layout.stations[index];
        if (!station) return null;
        return (
          <group key={agent.id}>
            <StationAsset
              agent={agent}
              station={station}
              status={agent.status}
              coordinator={nodeRole(agent) === "coordinator"}
            />
            <AgentAvatar
              agent={agent}
              station={station}
              focused={agent.id === focusedId}
              variant={index}
              reducedMotion={reducedMotion}
              playerPosition={playerPosition}
              onSelect={() => onSelect(agent.id)}
            />
            <AgentNameplate
              agent={agent}
              station={station}
              selected={agent.id === selectedId}
              onSelect={() => onSelect(agent.id)}
            />
          </group>
        );
      })}
      <OperatorAvatar
        position={playerPosition}
        heading={playerHeading}
        moving={playerMoving}
        reducedMotion={reducedMotion}
      />
      <ThirdPersonRig
        layout={layout}
        stations={layout.stations}
        agents={agents}
        focusedId={focusedId}
        terminalFocusId={terminalFocusId}
        active={active}
        reducedMotion={reducedMotion}
        playerPosition={playerPosition}
        playerHeading={playerHeading}
        playerMoving={playerMoving}
        resetToken={resetViewToken}
        renderLoop={renderLoop}
      />
    </>
  );
}

function WorldContextEvents({ onError }: { onError: (message: string) => void }) {
  const gl = useThree((state) => state.gl);
  useEffect(() => {
    const lost = (event: Event) => {
      event.preventDefault();
      onError("The graphics context was lost.");
    };
    gl.domElement.addEventListener("webglcontextlost", lost);
    // R3F intentionally loses the context after unmounting a Canvas. Remove
    // this listener first so a tab switch cannot tear down the next renderer.
    return () => gl.domElement.removeEventListener("webglcontextlost", lost);
  }, [gl, onError]);
  return null;
}

function senderLabel(message: AgentMessage, agents: SwarmAgentRecord[]): string {
  if (message.userOrigin) return "You";
  if (message.senderAgentId === null) return "FlagForge AI";
  const sender = agents.find((agent) => agent.id === message.senderAgentId);
  return sender ? handleOf(sender) : "Agent";
}

export function SwarmWorld({
  agents,
  messages,
  projectName,
  starting,
  active,
  reconciled,
  sending,
  selectedAgentId,
  onSelectChatTarget,
  onClearChatTarget,
  onOpenChat,
  onShowTerminal,
  onSendMessage,
}: SwarmWorldProps) {
  const visibleAgents = useMemo(() => agents.slice(0, MAX_SWARM_WORLD_AGENTS), [agents]);
  const [worldDraft, setWorldDraft] = useState("");
  const [sendError, setSendError] = useState<string | null>(null);
  const [focusedId, setFocusedId] = useState<string | null>(null);
  const [terminalFocusId, setTerminalFocusId] = useState<string | null>(null);
  const [resetViewToken, setResetViewToken] = useState(0);
  const [rendererReady, setRendererReady] = useState(false);
  const [rendererError, setRendererError] = useState<string | null>(null);
  const [rendererKey, setRendererKey] = useState(0);
  const [webglSupported, setWebglSupported] = useState(detectsWebGl);
  const [conversationPosition, setConversationPosition] = useState<{ x: number; y: number } | null>(null);
  const contextRecoveryAttempts = useRef(0);
  const showTerminalTimer = useRef<number | null>(null);
  const worldRootRef = useRef<HTMLDivElement>(null);
  const conversationRef = useRef<HTMLElement>(null);
  const conversationDrag = useRef<{
    pointerId: number;
    startX: number;
    startY: number;
    originX: number;
    originY: number;
  } | null>(null);
  const reducedMotion = useReducedMotionPreference();
  const selectedId = visibleAgents.some((agent) => agent.id === selectedAgentId)
    ? selectedAgentId
    : null;

  const selectedAgent = useMemo(
    () => visibleAgents.find((agent) => agent.id === selectedId) ?? null,
    [selectedId, visibleAgents],
  );
  const selectedMessages = useMemo(() => {
    if (selectedId === null) return [];
    return messages
      .filter((message) => isOperatorDirectMessage(message, selectedId))
      .slice(-50);
  }, [messages, selectedId]);

  const clampConversationPosition = useCallback((x: number, y: number) => {
    const root = worldRootRef.current;
    const panel = conversationRef.current;
    if (root === null || panel === null) return { x, y };
    const padding = 8;
    return {
      x: THREE.MathUtils.clamp(x, padding, Math.max(padding, root.clientWidth - panel.offsetWidth - padding)),
      y: THREE.MathUtils.clamp(y, padding, Math.max(padding, root.clientHeight - panel.offsetHeight - padding)),
    };
  }, []);

  const beginConversationDrag = useCallback((event: ReactPointerEvent<HTMLElement>) => {
    if (event.button !== 0 || (event.target as HTMLElement).closest("button, input, textarea, a")) return;
    const root = worldRootRef.current;
    const panel = conversationRef.current;
    if (root === null || panel === null) return;
    const rootRect = root.getBoundingClientRect();
    const panelRect = panel.getBoundingClientRect();
    const origin = clampConversationPosition(panelRect.left - rootRect.left, panelRect.top - rootRect.top);
    setConversationPosition(origin);
    conversationDrag.current = {
      pointerId: event.pointerId,
      startX: event.clientX,
      startY: event.clientY,
      originX: origin.x,
      originY: origin.y,
    };
    event.currentTarget.setPointerCapture(event.pointerId);
    event.preventDefault();
  }, [clampConversationPosition]);

  const moveConversation = useCallback((event: ReactPointerEvent<HTMLElement>) => {
    const drag = conversationDrag.current;
    if (drag === null || drag.pointerId !== event.pointerId) return;
    setConversationPosition(clampConversationPosition(
      drag.originX + event.clientX - drag.startX,
      drag.originY + event.clientY - drag.startY,
    ));
  }, [clampConversationPosition]);

  const endConversationDrag = useCallback((event: ReactPointerEvent<HTMLElement>) => {
    const drag = conversationDrag.current;
    if (drag === null || drag.pointerId !== event.pointerId) return;
    conversationDrag.current = null;
    if (event.currentTarget.hasPointerCapture(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId);
    }
  }, []);

  useEffect(() => {
    if (selectedAgentId !== null && selectedId === null) {
      onClearChatTarget();
      setFocusedId(null);
      setWorldDraft("");
    }
  }, [onClearChatTarget, selectedAgentId, selectedId]);

  useEffect(() => {
    if (focusedId !== null && focusedId !== selectedId) setFocusedId(null);
  }, [focusedId, selectedId]);

  useEffect(() => {
    if (terminalFocusId !== null && terminalFocusId !== selectedId) setTerminalFocusId(null);
  }, [selectedId, terminalFocusId]);

  useEffect(() => {
    if (selectedAgent === null) return;
    const frame = window.requestAnimationFrame(() => {
      const root = worldRootRef.current;
      const panel = conversationRef.current;
      if (root === null || panel === null) return;
      setConversationPosition((current) => current === null
        ? clampConversationPosition(
          root.clientWidth - panel.offsetWidth - 16,
          root.clientHeight - panel.offsetHeight - 56,
        )
        : clampConversationPosition(current.x, current.y));
    });
    return () => window.cancelAnimationFrame(frame);
  }, [clampConversationPosition, selectedAgent]);

  useEffect(() => {
    const root = worldRootRef.current;
    if (root === null || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => {
      setConversationPosition((current) => current === null
        ? current
        : clampConversationPosition(current.x, current.y));
    });
    observer.observe(root);
    if (conversationRef.current !== null) observer.observe(conversationRef.current);
    return () => observer.disconnect();
  }, [clampConversationPosition, selectedAgent]);

  useEffect(() => () => {
    if (showTerminalTimer.current !== null) window.clearTimeout(showTerminalTimer.current);
  }, []);

  useEffect(() => {
    if (!active) setRendererReady(false);
  }, [active]);

  // WebKit can lose the R3F context during a burst of Vite hot reloads. Make
  // one bounded remount attempt so the live World can recover without touching
  // the swarm or its terminal sessions. If the replacement context also fails,
  // keep the explicit Retry 3D fallback instead of entering a retry loop.
  useEffect(() => {
    if (
      !active ||
      rendererError !== "The graphics context was lost." ||
      contextRecoveryAttempts.current >= 3
    ) return;
    contextRecoveryAttempts.current += 1;
    const timer = window.setTimeout(() => {
      setWebglSupported(detectsWebGl());
      setRendererError(null);
      setRendererReady(false);
      setRendererKey((current) => current + 1);
    }, 350);
    return () => window.clearTimeout(timer);
  }, [active, rendererError]);

  const selectAgent = useCallback(
    (id: string) => {
      const agent = visibleAgents.find((entry) => entry.id === id);
      if (!agent) return;
      if (showTerminalTimer.current !== null) {
        window.clearTimeout(showTerminalTimer.current);
        showTerminalTimer.current = null;
        setTerminalFocusId(null);
      }
      if (selectedId !== id) setWorldDraft("");
      setSendError(null);
      setFocusedId(id);
      onSelectChatTarget(agentHandle(agents, agent.id));
    },
    [agents, onSelectChatTarget, selectedId, visibleAgents],
  );

  const closeConversation = useCallback(() => {
    if (showTerminalTimer.current !== null) {
      window.clearTimeout(showTerminalTimer.current);
      showTerminalTimer.current = null;
    }
    setFocusedId(null);
    setTerminalFocusId(null);
    onClearChatTarget();
    setWorldDraft("");
    setSendError(null);
  }, [onClearChatTarget]);

  const showTerminal = useCallback(() => {
    if (selectedAgent === null) return;
    const agentId = selectedAgent.id;
    if (showTerminalTimer.current !== null) window.clearTimeout(showTerminalTimer.current);
    setFocusedId(agentId);
    setTerminalFocusId(agentId);
    const delay = reducedMotion ? 140 : 820;
    showTerminalTimer.current = window.setTimeout(() => {
      showTerminalTimer.current = null;
      setTerminalFocusId((current) => (current === agentId ? null : current));
      onShowTerminal(agentId);
    }, delay);
  }, [onShowTerminal, reducedMotion, selectedAgent]);

  const submitWorldMessage = useCallback(async () => {
    if (selectedAgent === null || sending || !reconciled || !agentCanReceive(selectedAgent)) return;
    const content = worldDraft.trim();
    if (!content) return;
    setSendError(null);
    const sent = await onSendMessage(selectedAgent.id, content);
    if (sent) setWorldDraft("");
    else setSendError("FlagForge AI could not confirm the send. Check Chat before retrying.");
  }, [onSendMessage, reconciled, selectedAgent, sending, worldDraft]);

  if (agents.length === 0) {
    return (
      <div className="sworld sworld--empty">
        <div className="sworld__empty-card" role="status">
          <span className="sworld__eyebrow">{projectName}</span>
          <strong>{starting ? "Preparing the operations floor…" : "No agents are in this swarm."}</strong>
          <p>
            {starting
              ? "Stations appear here as the live squad comes online."
              : "The World stays empty until this workspace has real agent records. Chat remains available in its tab."}
          </p>
        </div>
      </div>
    );
  }

  return (
    <div ref={worldRootRef} className="sworld" data-selected={selectedAgent !== null}>
      <div className="sworld__scene-shell" aria-label={`3D Swarm World for ${projectName}`}>
        {active && webglSupported && rendererError === null ? (
          <SceneErrorBoundary key={rendererKey} onError={setRendererError}>
            <Canvas
              shadows
              dpr={1}
              frameloop="never"
              camera={{ fov: 50, near: 0.1, far: 80 }}
              gl={{ antialias: true, alpha: false, powerPreference: "low-power" }}
              onPointerMissed={(event) => {
                // A selected World agent and its floating DM are one interaction.
                // Clicking empty World space should therefore deselect both,
                // rather than only dropping camera focus and leaving a stale DM
                // from the previous agent on screen. Ignore non-primary clicks
                // so right-drag camera orbit does not dismiss the conversation.
                if (event.button === 0 && selectedAgent !== null) closeConversation();
              }}
              onCreated={() => {
                setRendererReady(true);
              }}
            >
              <WorldContextEvents onError={setRendererError} />
              <WorldScene
                agents={visibleAgents}
                selectedId={selectedId}
                focusedId={focusedId}
                terminalFocusId={terminalFocusId}
                projectName={projectName}
                active={active}
                reducedMotion={reducedMotion}
                resetViewToken={resetViewToken}
                onSelect={selectAgent}
              />
            </Canvas>
          </SceneErrorBoundary>
        ) : null}

        {active && !rendererReady && webglSupported && rendererError === null ? (
          <div className="sworld__loading" role="status">
            <span className="sworld__loading-orbit" aria-hidden="true" />
            Initializing 3D World…
          </div>
        ) : null}

        {!webglSupported || rendererError !== null ? (
          <div className="sworld__render-fallback" role="alert">
            <strong>3D World is unavailable</strong>
            <p>
              {rendererError ?? "WebGL is not available in this desktop webview."} The live roster and Chat are still usable.
            </p>
            <button
              type="button"
              onClick={() => {
                contextRecoveryAttempts.current = 0;
                setWebglSupported(detectsWebGl());
                setRendererError(null);
                setRendererReady(false);
                setRendererKey((current) => current + 1);
              }}
            >
              Retry 3D
            </button>
          </div>
        ) : null}
      </div>

      <div className="sworld__topbar">
        <div className="sworld__project">
          <span>ACTIVE PROJECT</span>
          <strong>{projectName}</strong>
        </div>
        <div className="sworld__summary" aria-label={`${agents.length} agents in the live swarm`}>
          <span>{agents.length} agent{agents.length === 1 ? "" : "s"}</span>
          <span>{agents.filter((agent) => agent.status === "working").length} working</span>
          <span>{agents.filter((agent) => worldVisualState(agent.status) === "blocked").length} blocked</span>
        </div>
        <button
          type="button"
          className="sworld__mouse-button"
          aria-pressed={focusedId !== null}
          onClick={() => {
            if (focusedId !== null) closeConversation();
            else setResetViewToken((current) => current + 1);
          }}
          disabled={!rendererReady || rendererError !== null}
        >
          {focusedId !== null ? "Return to floor" : "Reset view"}
        </button>
      </div>

      <aside className="sworld__roster" aria-label="Swarm agents">
        <div className="sworld__roster-head">
          <strong>Live roster</strong>
          <span>{visibleAgents.length}/{MAX_SWARM_WORLD_AGENTS}</span>
        </div>
        <div className="sworld__roster-list">
          {visibleAgents.map((agent) => {
            const state = worldVisualState(agent.status);
            const rosterState = state === "working" ? "working" : "idle";
            return (
              <button
                type="button"
                key={agent.id}
                className="sworld__roster-agent"
                data-state={rosterState}
                data-selected={selectedId === agent.id}
                aria-pressed={selectedId === agent.id}
                onClick={() => selectAgent(agent.id)}
              >
                <span className="sworld__roster-dot" data-state={rosterState} aria-hidden="true" />
                <span className="sworld__roster-copy">
                  <strong>{handleOf(agent)}</strong>
                  <span>{displayRole(agent.role)}</span>
                </span>
                <span className="sworld__roster-state">{rosterState}</span>
              </button>
            );
          })}
        </div>
      </aside>

      {selectedAgent !== null ? (
        <aside
          ref={conversationRef}
          className="sworld__conversation"
          aria-label={`Direct message with ${handleOf(selectedAgent)}`}
          style={conversationPosition === null ? undefined : {
            left: conversationPosition.x,
            top: conversationPosition.y,
            right: "auto",
            bottom: "auto",
          } satisfies CSSProperties}
        >
          <header
            className="sworld__conversation-head"
            onPointerDown={beginConversationDrag}
            onPointerMove={moveConversation}
            onPointerUp={endConversationDrag}
            onPointerCancel={endConversationDrag}
          >
            <div className="sworld__conversation-identity">
              <div className="sworld__conversation-copy">
                <div className="sworld__conversation-title-row">
                  <span
                    className="sworld__conversation-presence"
                    data-state={selectedAgent.status === "working" ? "working" : "idle"}
                    aria-hidden="true"
                  />
                  <strong>{handleOf(selectedAgent)}</strong>
                </div>
                <small>
                  {displayRole(selectedAgent.role)} · {selectedAgent.status === "working" ? "working" : "idle"} · direct message
                </small>
              </div>
            </div>
            <button type="button" className="sworld__close" onClick={closeConversation} aria-label="Close direct message">
              <CloseIcon size={13} />
            </button>
          </header>

          <div className="sworld__messages" aria-live="polite" aria-relevant="additions text">
            {selectedMessages.length === 0 ? (
              <div className="sworld__messages-empty">
                <strong>No direct messages yet</strong>
                <p>Messages sent here are only between you and {handleOf(selectedAgent)}.</p>
              </div>
            ) : (
              selectedMessages.map((message) => (
                <article
                  key={message.id}
                  className="sworld__message"
                  data-user={message.userOrigin}
                  data-agent={message.senderAgentId === selectedAgent.id}
                >
                  <div className="sworld__message-meta">
                    <strong>{senderLabel(message, agents)}</strong>
                    <time dateTime={new Date(message.createdAt).toISOString()}>
                      {new Date(message.createdAt).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" })}
                    </time>
                  </div>
                  {message.subject.trim() ? <span className="sworld__message-subject">{message.subject}</span> : null}
                  <p>{message.content}</p>
                  {message.contentTruncated ? (
                    <small className="sworld__delivery">Message preview truncated · open full Chat to load the complete body</small>
                  ) : null}
                  {message.userOrigin ? (
                    <small className="sworld__delivery">{message.deliveryState.replace(/_/g, " ")}</small>
                  ) : null}
                </article>
              ))
            )}
          </div>

          <div className="sworld__conversation-actions">
            <button
              type="button"
              className="sworld__action sworld__action--terminal"
              onClick={showTerminal}
            >
              <TerminalIcon size={13} />
              <span>Show Terminal</span>
            </button>
            <button
              type="button"
              className="sworld__action"
              onClick={() => {
                if (focusedId === selectedAgent.id) closeConversation();
                else setFocusedId(selectedAgent.id);
              }}
            >
              <EyeIcon size={13} />
              <span>{focusedId === selectedAgent.id ? "Return" : "Focus"}</span>
            </button>
            <button
              type="button"
              className="sworld__action"
              onClick={() => onOpenChat(agentHandle(agents, selectedAgent.id))}
            >
              <ChatIcon size={13} />
              <span>Open Chat</span>
            </button>
          </div>

          <div className="sworld__composer">
            <div className="sworld__composer-head">
              <label htmlFor="sworld-message">Message {handleOf(selectedAgent)}</label>
            </div>
            <div className="sworld__composer-box">
              <textarea
                id="sworld-message"
                rows={2}
                value={worldDraft}
                disabled={sending || !reconciled || !agentCanReceive(selectedAgent)}
                placeholder={
                  !reconciled
                    ? "Checking whether this agent is reachable…"
                    : agentCanReceive(selectedAgent)
                      ? `Message ${handleOf(selectedAgent)}…`
                      : "This agent can no longer receive messages."
                }
                onChange={(event) => setWorldDraft(event.target.value)}
                onKeyDown={(event) => {
                  if (event.key === "Enter" && !event.shiftKey) {
                    event.preventDefault();
                    void submitWorldMessage();
                  }
                }}
              />
              <button
                type="button"
                className="sworld__send-button"
                aria-label={`Send message to ${handleOf(selectedAgent)}`}
                disabled={sending || !reconciled || !agentCanReceive(selectedAgent) || worldDraft.trim().length === 0}
                onClick={() => void submitWorldMessage()}
              >
                <SendIcon size={15} />
              </button>
            </div>
            <div className="sworld__composer-foot">
              <span className={sendError ? "sworld__composer-error" : undefined}>
                {sendError ?? (sending ? "Sending…" : "Enter to send · Shift+Enter for a new line")}
              </span>
            </div>
          </div>
        </aside>
      ) : null}

      <div className="sworld__controls-hint" role="note">
        <span><kbd>WASD</kbd> move your avatar</span>
        <span><kbd>Drag</kbd> or <kbd>Right-drag</kbd> orbit</span>
        <span><kbd>Wheel / pinch</kbd> camera distance</span>
        <span>Click an agent to focus and chat</span>
        {reducedMotion ? <span>Reduced motion enabled</span> : null}
      </div>

      {agents.length > MAX_SWARM_WORLD_AGENTS ? (
        <div className="sworld__limit-note" role="status">
          World currently renders the first {MAX_SWARM_WORLD_AGENTS} of {agents.length} agents.
        </div>
      ) : null}
    </div>
  );
}
