import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { RoleLegend, type Role } from "./RoleGlyph";
import {
  ChatIcon,
  CrownIcon,
  EyeIcon,
  HammerIcon,
  SearchIcon,
  TerminalIcon,
} from "../Icons";
import { displayRole } from "../../workspace/swarm";
import { readableStatus } from "../../workspace/squadChat";
import { usePageVisibility } from "../../workspace/usePageVisibility";
import {
  buildBezierPath,
  elapsedLabel,
  graphEdges,
  graphTiers,
  quietLabel,
} from "../../workspace/swarmGraph";
import type { GraphNode, GraphTier, NodeRole, Point } from "../../workspace/swarmGraph";
import type { AgentMessage, SwarmAgentRecord } from "../../types";

/** How often the elapsed clocks tick. The dashboard poll is its own cadence. */
const TICK_MS = 2_000;

/**
 * Where the board opens: far enough out that a five-agent squad and the wires
 * between it are one picture rather than a column you scroll down.
 */
const DEFAULT_SCALE = 0.72;
const MIN_SCALE = 0.25;
const MAX_SCALE = 1.6;
/** One notch of the wheel, or one press of the zoom buttons. */
const ZOOM_STEP = 1.12;
/** Past this much movement a press is a pan, not a click on what is under it. */
const DRAG_SLOP_PX = 4;
/** The grid square, at 100%. Drawn in CSS; sized and offset from the view. */
const GRID_PX = 40;

/** The board's position and magnification, in the field's own pixel space. */
interface View {
  x: number;
  y: number;
  scale: number;
}

const HOME: View = { x: 0, y: 0, scale: DEFAULT_SCALE };

const clampScale = (scale: number) => Math.min(MAX_SCALE, Math.max(MIN_SCALE, scale));

/**
 * Zooms about a point, keeping whatever is under it under it.
 *
 * Zooming about the origin instead is the thing that makes a canvas feel
 * broken: the card you were looking at leaves the screen and you have to go
 * and find it again.
 */
function zoomAbout(view: View, factor: number, at: { x: number; y: number }): View {
  const scale = clampScale(view.scale * factor);
  const applied = scale / view.scale;
  return {
    scale,
    x: at.x - (at.x - view.x) * applied,
    y: at.y - (at.y - view.y) * applied,
  };
}

/** A card's measured place in the field, in the field's own pixel space. */
interface Box {
  x: number;
  y: number;
  w: number;
  h: number;
}

const topOf = (box: Box): Point => ({ x: box.x + box.w / 2, y: box.y });
const bottomOf = (box: Box): Point => ({ x: box.x + box.w / 2, y: box.y + box.h });

function RoleMark({ role }: { role: NodeRole }) {
  switch (role) {
    case "coordinator":
      return <CrownIcon size={14} />;
    case "builder":
      return <HammerIcon size={14} />;
    case "scout":
      return <SearchIcon size={14} />;
    case "reviewer":
      return <EyeIcon size={14} />;
    default:
      return <TerminalIcon size={14} />;
  }
}

const TIER_LABEL: Record<NodeRole, string> = {
  coordinator: "coordinators",
  builder: "builders",
  reviewer: "reviewers",
  scout: "scouts",
  agent: "agents",
};

function Card({
  node,
  now,
  messages,
  selected,
  measure,
  onSelect,
}: {
  node: GraphNode;
  now: number;
  messages: number;
  selected: boolean;
  measure: (element: HTMLButtonElement | null) => void;
  onSelect: () => void;
}) {
  return (
    <button
      type="button"
      ref={measure}
      className="sgraph__card"
      data-role={node.role}
      data-state={node.state}
      data-selected={selected}
      // Clicking a card opens its details and clicking it again closes them,
      // which nothing announced: the button reported neither that it was
      // selected nor that it was a toggle.
      aria-pressed={selected}
      onClick={onSelect}
    >
      <span className="sgraph__card-head">
        <span className="sgraph__badge" aria-hidden="true">
          <RoleMark role={node.role} />
        </span>
        <span className="sgraph__handle">{node.handle}</span>
        <span className="sgraph__count">
          <ChatIcon size={11} />
          <span>{messages}</span>
          <span className="visually-hidden"> messages</span>
        </span>
      </span>

      <span className="sgraph__status">
        <span className="sgraph__dot" data-state={node.state} aria-hidden="true" />
        <span className="sgraph__role">{displayRole(node.agent.role)}</span>
        <span className="sgraph__elapsed">{elapsedLabel(node.agent, now)}</span>
      </span>

      {/* The state gets a whole line rather than a third slot in the row
          above. At 260px "SECURITY REVIEWER" and "needs permission" cannot
          both fit, and truncating the half that says a pane is waiting on a
          person is the wrong half to lose. */}
      <span className="sgraph__log">
        <span className="sgraph__state" data-state={node.state}>
          {readableStatus(node.agent.status)} · {node.agent.runtimeId}
        </span>
        <span>{quietLabel(node.agent, now)}</span>
      </span>
    </button>
  );
}

function TierHeading({ tier }: { tier: GraphTier }) {
  return (
    <p className="sgraph__tier-head" data-role={tier.role}>
      <span className="sgraph__rule" aria-hidden="true" />
      <span className="sgraph__tier-mark" aria-hidden="true">
        <RoleMark role={tier.role} />
      </span>
      <span className="sgraph__tier-name">{TIER_LABEL[tier.role]}</span>
      <span className="sgraph__tier-count">({tier.nodes.length})</span>
      <span className="sgraph__rule" aria-hidden="true" />
    </p>
  );
}

type SwarmGraphProps = {
  agents: SwarmAgentRecord[];
  messages: AgentMessage[];
  /**
   * True while the run exists but its panes have not been checked yet. The
   * empty box then says the squad is coming up rather than that it has no
   * agents — and when there really are none, it says that instead.
   */
  starting: boolean;
  onOpenTerminal: (agentId: string) => void;
  onOpenChat: (handle: string) => void;
};

/**
 * The squad as a chain of command: coordinators at the top, then the builders
 * they brief, the reviewers judging that work, and the scouts below.
 *
 * This is the first screen a new ProofSwarm workspace opens on, so it answers
 * the two questions an operator has before they have read anything — who is in
 * here, and is any of it moving — from the recorded statuses alone. A wire
 * pulses only while a real message is inside its window; nothing here animates
 * to look busy.
 *
 * The cards are laid out by flexbox and then measured, rather than placed at
 * computed coordinates, so the wires stay pinned to card edges through a
 * resize, a wrapped row, and a squad of any size.
 */
export function SwarmGraph({
  agents,
  messages,
  starting,
  onOpenTerminal,
  onOpenChat,
}: SwarmGraphProps) {
  const pageVisible = usePageVisibility();
  const [now, setNow] = useState(() => Date.now());
  const [selected, setSelected] = useState<string | null>(null);
  const [boxes, setBoxes] = useState<Map<string, Box>>(() => new Map());
  const [field, setField] = useState({ w: 0, h: 0 });
  const [view, setView] = useState<View>(HOME);
  const [panning, setPanning] = useState(false);
  const host = useRef<HTMLDivElement | null>(null);
  const canvas = useRef<HTMLDivElement | null>(null);
  const cards = useRef(new Map<string, HTMLButtonElement>());
  /** Where a press started, and whether it has become a drag. */
  const drag = useRef<{ x: number; y: number; from: View; moved: boolean } | null>(null);

  /** Pointer position in the canvas's own coordinates, which zoom is about. */
  const pointIn = (event: { clientX: number; clientY: number }) => {
    const base = canvas.current?.getBoundingClientRect();
    return {
      x: event.clientX - (base?.left ?? 0),
      y: event.clientY - (base?.top ?? 0),
    };
  };

  const nudgeZoom = (factor: number) => {
    const base = canvas.current?.getBoundingClientRect();
    setView((current) =>
      zoomAbout(current, factor, {
        x: (base?.width ?? 0) / 2,
        y: (base?.height ?? 0) / 2,
      }),
    );
  };

  // One clock for every elapsed label and every pulse, so a hundred renders do
  // not each read their own `Date.now()` and disagree by a frame.
  useEffect(() => {
    if (!pageVisible) return;
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), TICK_MS);
    return () => window.clearInterval(timer);
  }, [pageVisible]);

  const tiers = useMemo(() => graphTiers(agents), [agents]);
  const nodes = useMemo(() => tiers.flatMap((tier) => tier.nodes), [tiers]);
  const edges = useMemo(() => graphEdges(nodes, messages, now), [nodes, messages, now]);
  const roles = useMemo(
    () => new Map(nodes.map((node) => [node.agent.id, node.role])),
    [nodes],
  );
  const chosen = nodes.find((node) => node.agent.id === selected) ?? null;

  const sent = useMemo(() => {
    const counts = new Map<string, number>();
    for (const message of messages) {
      for (const id of new Set([message.senderAgentId, ...message.recipientAgentIds])) {
        if (id === null) continue;
        counts.set(id, (counts.get(id) ?? 0) + 1);
      }
    }
    return counts;
  }, [messages]);

  // Measured after paint and again on every size change, because the wires are
  // drawn in pixel space against whatever room flexbox gave the cards. The SVG
  // is absolutely positioned and cannot itself change that layout, so this
  // observer has nothing to feed back into.
  useLayoutEffect(() => {
    const box = host.current;
    if (box === null) return;

    const measure = () => {
      const base = box.getBoundingClientRect();
      // Divided by the zoom. A rect is in screen pixels and the field is
      // scaled, but the SVG lives *inside* that scaled field and draws in
      // unscaled ones — so measuring without this put every wire at the wrong
      // end of the board the moment the board was not at 100%.
      const zoom = view.scale;
      const next = new Map<string, Box>();
      for (const [id, element] of cards.current) {
        const rect = element.getBoundingClientRect();
        next.set(id, {
          x: (rect.left - base.left) / zoom,
          y: (rect.top - base.top) / zoom,
          w: rect.width / zoom,
          h: rect.height / zoom,
        });
      }
      setBoxes(next);
      setField({ w: base.width / zoom, h: base.height / zoom });
    };

    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(box);
    for (const element of cards.current.values()) observer.observe(element);
    return () => observer.disconnect();
  }, [nodes, view.scale]);

  const wires = useMemo(() => {
    const drawn = [];
    for (const edge of edges) {
      const from = boxes.get(edge.fromId);
      const to = boxes.get(edge.toId);
      if (from === undefined || to === undefined) continue;
      // The curve is always drawn downhill so it leaves one card's underside
      // and meets the next card's top. Which end sent the message is carried
      // by the direction the light travels, not by the shape of the wire.
      const downhill = from.y <= to.y;
      const upper = downhill ? from : to;
      const lower = downhill ? to : from;
      drawn.push({
        key: `${edge.fromId}|${edge.toId}`,
        d: buildBezierPath(bottomOf(upper), topOf(lower)),
        role: roles.get(edge.fromId) ?? "agent",
        active: edge.active,
        reverse: !downhill,
        junction: bottomOf(upper),
      });
    }
    return drawn;
  }, [edges, boxes, roles]);

  if (agents.length === 0) {
    return (
      <div className="sgraph sgraph--empty">
        <p>
          {starting
            ? "Starting the squad. Each agent appears here as its terminal comes up."
            : "This swarm has no agents. Its boards and conversation are still here to read."}
        </p>
      </div>
    );
  }

  return (
    <div className="sgraph">
      <span className="visually-hidden" role="status">
        {chosen === null
          ? "No agent selected."
          : `${chosen.handle} selected. ${readableStatus(chosen.agent.status)}.`}
      </span>

      {/* The board is bigger than any window it is looked at through, so the
          window moves over the board rather than the board being squeezed into
          the window. Grid, because a plain field gives a drag nothing to move
          against and the board reads as stuck. */}
      <div
        className="sgraph__canvas"
        ref={canvas}
        data-panning={panning}
        style={{
          // The grid is the board's own surface: it scales and slides with it,
          // so dragging moves something visible even out past the last card.
          backgroundSize: `${GRID_PX * view.scale}px ${GRID_PX * view.scale}px`,
          backgroundPosition: `${view.x}px ${view.y}px`,
        }}
        onPointerDown={(event) => {
          // A press that lands on a card belongs to the card. Everything else
          // is the board, and the board pans.
          if (event.button !== 0) return;
          if ((event.target as HTMLElement).closest("button") !== null) return;
          drag.current = { x: event.clientX, y: event.clientY, from: view, moved: false };
          event.currentTarget.setPointerCapture(event.pointerId);
        }}
        onPointerMove={(event) => {
          const held = drag.current;
          if (held === null) return;
          const dx = event.clientX - held.x;
          const dy = event.clientY - held.y;
          if (!held.moved && Math.abs(dx) + Math.abs(dy) < DRAG_SLOP_PX) return;
          held.moved = true;
          setPanning(true);
          setView({ ...held.from, x: held.from.x + dx, y: held.from.y + dy });
        }}
        onPointerUp={(event) => {
          drag.current = null;
          setPanning(false);
          if (event.currentTarget.hasPointerCapture(event.pointerId)) {
            event.currentTarget.releasePointerCapture(event.pointerId);
          }
        }}
        onPointerCancel={() => {
          drag.current = null;
          setPanning(false);
        }}
        onWheel={(event) => {
          // Trackpad two-finger scrolling is how a Mac pans, so plain wheel
          // pans and pinch — which arrives as ctrl+wheel — zooms.
          if (event.ctrlKey || event.metaKey) {
            const factor = event.deltaY < 0 ? ZOOM_STEP : 1 / ZOOM_STEP;
            setView((current) => zoomAbout(current, factor, pointIn(event)));
            return;
          }
          setView((current) => ({
            ...current,
            x: current.x - event.deltaX,
            y: current.y - event.deltaY,
          }));
        }}
      >
      <div
        className="sgraph__field"
        ref={host}
        style={{
          transform: `translate(${view.x}px, ${view.y}px) scale(${view.scale})`,
        }}
      >
        <svg
          className="sgraph__wires"
          width={field.w}
          height={field.h}
          viewBox={`0 0 ${Math.max(field.w, 1)} ${Math.max(field.h, 1)}`}
          aria-hidden="true"
        >
          {wires.map((wire) => (
            <g key={wire.key} data-role={wire.role} data-active={wire.active}>
              <path className="sgraph__wire" d={wire.d} />
              {/* The travelling packet is a second stroke over the same curve,
                  so a dark wire and its light share one path definition. */}
              <path
                className="sgraph__packet"
                d={wire.d}
                data-reverse={wire.reverse}
              />
            </g>
          ))}
          {/* Where several wires leave the same card, their shared origin is the
              only real convergence on the board — so that is the only place a
              junction is drawn. */}
          {wires.map((wire) => (
            <circle
              key={`j|${wire.key}`}
              className="sgraph__junction"
              cx={wire.junction.x}
              cy={wire.junction.y}
              r={2.5}
              data-role={wire.role}
              data-active={wire.active}
            />
          ))}
        </svg>

        {tiers.map((tier) => (
          <section className="sgraph__tier" key={tier.role} aria-label={TIER_LABEL[tier.role]}>
            <TierHeading tier={tier} />
            <div className="sgraph__row">
              {tier.nodes.map((node) => (
                <Card
                  key={node.agent.id}
                  node={node}
                  now={now}
                  messages={sent.get(node.agent.id) ?? 0}
                  selected={chosen?.agent.id === node.agent.id}
                  measure={(element) => {
                    if (element === null) cards.current.delete(node.agent.id);
                    else cards.current.set(node.agent.id, element);
                  }}
                  onSelect={() =>
                    setSelected((current) =>
                      current === node.agent.id ? null : node.agent.id,
                    )
                  }
                />
              ))}
            </div>
          </section>
        ))}
      </div>
      </div>

      {/* The same three moves the pointer has, for a keyboard and for anyone
          who has dragged the board somewhere they cannot find their way back
          from. */}
      <div className="sgraph__zoom">
        <button type="button" aria-label="Zoom in" onClick={() => nudgeZoom(ZOOM_STEP)}>
          +
        </button>
        <output aria-label="Zoom level">{Math.round(view.scale * 100)}%</output>
        <button type="button" aria-label="Zoom out" onClick={() => nudgeZoom(1 / ZOOM_STEP)}>
          −
        </button>
        <button type="button" onClick={() => setView(HOME)}>
          Reset
        </button>
      </div>

      {/* The key to the shapes, always on screen. Only the roles actually on
          this board, so it stays four items rather than becoming a manual. */}
      <RoleLegend
        roles={
          [...new Set(nodes.map((node) => node.role))] as ReadonlyArray<Role>
        }
      />

      {chosen !== null ? (
        <aside
          className="sgraph__detail"
          data-role={chosen.role}
          aria-label={`${chosen.handle} details`}
        >
          <header>
            <span className="sgraph__detail-mark" aria-hidden="true">
              <RoleMark role={chosen.role} />
            </span>
            <div>
              <strong>{chosen.handle}</strong>
              <small>{displayRole(chosen.agent.role)} · {chosen.agent.runtimeId}</small>
            </div>
            <button
              type="button"
              className="sgraph__close"
              aria-label={`Close ${chosen.handle} details`}
              onClick={() => setSelected(null)}
            >
              ×
            </button>
          </header>

          <dl>
            <div>
              <dt>Status</dt>
              <dd data-state={chosen.state}>{readableStatus(chosen.agent.status)}</dd>
            </div>
            <div>
              <dt>Elapsed</dt>
              <dd>{elapsedLabel(chosen.agent, now)}</dd>
            </div>
            <div>
              <dt>Loaded messages</dt>
              <dd>{sent.get(chosen.agent.id) ?? 0} messages</dd>
            </div>
          </dl>

          <div className="sgraph__detail-actions">
            <button type="button" onClick={() => onOpenTerminal(chosen.agent.id)}>
              Open terminal
            </button>
            <button type="button" onClick={() => onOpenChat(chosen.handle)}>
              Read its messages
            </button>
          </div>
        </aside>
      ) : null}
    </div>
  );
}
