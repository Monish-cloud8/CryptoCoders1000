import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import {
  ChatIcon,
  CheckIcon,
  ClipboardIcon,
  SwarmIcon,
  UserIcon,
  UsersIcon,
} from "../Icons";
import { AgentAvatar } from "../AgentAvatar";
import {
  EVERY_AGENT,
  inlineSpans,
  isPinnedToBottom,
  messageBlocks,
  messageSegments,
  nextFeedPosition,
  readableBody,
  readableStatus,
} from "../../workspace/squadChat";
import type {
  ChatEntry,
  FeedPosition,
  MessageBlock,
  SpeakerGlyph,
} from "../../workspace/squadChat";

/**
 * An agent keeps the same portrait in the roster, channel, and messages.
 */
export function RoleAvatar({
  glyph,
  identity,
  size = 36,
  showStatus = false,
  status = "ready",
  serviceVariant = "swarm",
  className,
}: {
  glyph: SpeakerGlyph;
  identity?: string;
  size?: number;
  showStatus?: boolean;
  status?: string;
  serviceVariant?: "swarm" | "group";
  className?: string;
}) {
  const getIcon = () => {
    const iconSize = Math.max(14, Math.round(size * 0.5));
    switch (glyph) {
      case "operator":
        return <UserIcon size={iconSize} />;
      case "service":
        return serviceVariant === "group"
          ? <UsersIcon size={iconSize} />
          : <SwarmIcon size={iconSize} />;
      default:
        return <AgentAvatar identity={identity || glyph} size={size} />;
    }
  };

  return (
    <div
      className={["squad-avatar", className].filter(Boolean).join(" ")}
      data-glyph={glyph}
      data-portrait={glyph !== "operator" && glyph !== "service"}
      style={{ width: `${size}px`, height: `${size}px` }}
    >
      <div className="squad-avatar__inner">{getIcon()}</div>
      {showStatus ? (
        <span
          className="squad-avatar__status-pip"
          data-status={status}
          aria-hidden="true"
        />
      ) : null}
    </div>
  );
}

/** Keep persisted handles as the filter key, but give the roster a human name. */
function agentDisplayName(handle: string): string {
  return handle
    .replace(/([a-z\d])([A-Z])/g, "$1 $2")
    .split(/[-_]/)
    .filter(Boolean)
    .map((part) => `${part.slice(0, 1).toUpperCase()}${part.slice(1)}`)
    .join(" ");
}

type BodyProps = {
  content: string;
  projectRoot: string;
  boardsRoot: string;
  onOpenFile: (path: string) => void;
};

type ListBlock = Extract<MessageBlock, { kind: "list" }>;

function MarkdownList({
  block,
  projectRoot,
  boardsRoot,
  onOpenFile,
}: BodyProps & { block: ListBlock }) {
  const items = block.items.map((item, itemIndex) => {
    const itemNum = block.ordered ? block.start + itemIndex : null;
    return (
      <li key={itemIndex} className="squad-md__list-item">
        {block.ordered ? (
          <span className="squad-md__list-num" aria-hidden="true">
            {itemNum}.
          </span>
        ) : (
          <span className="squad-md__list-bullet" aria-hidden="true" />
        )}
        <div className="squad-md__list-content">
          <Prose
            text={item.text}
            projectRoot={projectRoot}
            boardsRoot={boardsRoot}
            onOpenFile={onOpenFile}
          />
          {item.children.map((child, childIndex) => (
            <MarkdownList
              key={childIndex}
              block={child}
              content=""
              projectRoot={projectRoot}
              boardsRoot={boardsRoot}
              onOpenFile={onOpenFile}
            />
          ))}
        </div>
      </li>
    );
  });

  return block.ordered ? (
    <ol className="squad-md__list squad-md__list--ordered" start={block.start}>
      {items}
    </ol>
  ) : (
    <ul className="squad-md__list squad-md__list--unordered">{items}</ul>
  );
}

function MarkdownTable({
  headers,
  rows,
  projectRoot,
  boardsRoot,
  onOpenFile,
}: {
  headers: string[];
  rows: string[][];
  projectRoot: string;
  boardsRoot: string;
  onOpenFile: (path: string) => void;
}) {
  if (headers.length === 0 && rows.length === 0) return null;

  return (
    <div className="squad-md__table-wrap">
      <table className="squad-md__table">
        {headers.length > 0 ? (
          <thead>
            <tr>
              {headers.map((header, index) => (
                <th key={index}>
                  <Prose
                    text={header}
                    projectRoot={projectRoot}
                    boardsRoot={boardsRoot}
                    onOpenFile={onOpenFile}
                  />
                </th>
              ))}
            </tr>
          </thead>
        ) : null}
        <tbody>
          {rows.map((row, rowIndex) => (
            <tr key={rowIndex}>
              {row.map((cell, cellIndex) => (
                <td key={cellIndex}>
                  <Prose
                    text={cell}
                    projectRoot={projectRoot}
                    boardsRoot={boardsRoot}
                    onOpenFile={onOpenFile}
                  />
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function CodeBlock({ code, language }: { code: string; language: string }) {
  const [copied, setCopied] = useState(false);

  const copy = () => {
    void navigator.clipboard?.writeText(code).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 2000);
    });
  };

  const isAsciiArt =
    language.toLowerCase() === "ascii" ||
    language.toLowerCase() === "art" ||
    /[\u2500-\u257F\u2580-\u259F]/.test(code);

  return (
    <div className="squad-md__code-box" data-ascii={isAsciiArt}>
      <div className="squad-md__code-head">
        <span className="squad-md__lang-tag">
          {language.length > 0 ? language.toUpperCase() : isAsciiArt ? "ASCII" : "CODE"}
        </span>
        <button
          type="button"
          className="squad-md__copy-btn"
          onClick={copy}
          title="Copy code to clipboard"
        >
          {copied ? (
            <>
              <CheckIcon size={12} />
              <span>Copied</span>
            </>
          ) : (
            <>
              <ClipboardIcon size={12} />
              <span>Copy</span>
            </>
          )}
        </button>
      </div>
      <pre className="squad-md__block" data-language={language || null}>
        <code>{code}</code>
      </pre>
    </div>
  );
}

type ProseProps = Omit<BodyProps, "content"> & { text: string };

/** Matches @agent-handle or @all-agents in text */
const MENTION_REGEX = /(@[a-zA-Z0-9_-]+)/g;

function MentionSpan({ mention }: { mention: string }) {
  const isAll = mention.toLowerCase() === "@all" || mention.toLowerCase() === "@all-agents";
  return (
    <span
      className={`squad-md__mention ${isAll ? "squad-md__mention--all" : ""}`}
      title={isAll ? "Mentioning all agents" : `Mentioning ${mention.slice(1)}`}
    >
      {mention}
    </span>
  );
}

/** Prose with file paths, inline code, bold, and mentions formatted cleanly. */
function Prose({ text, projectRoot, boardsRoot, onOpenFile }: ProseProps) {
  const spans = useMemo(() => inlineSpans(text), [text]);

  return (
    <>
      {spans.map((span, spanIndex) => {
        const inner = messageSegments(span.text, { projectRoot, boardsRoot }).map(
          (segment, index) => {
            const { path } = segment;
            if (path !== null) {
              return (
                <button
                  key={index}
                  type="button"
                  className="squad-msg__file"
                  data-board={segment.board}
                  title={path}
                  onClick={() => onOpenFile(path)}
                >
                  <span className="squad-msg__file-icon" aria-hidden="true">
                    {segment.board ? "▤" : "📄"}
                  </span>
                  <span>{segment.text}</span>
                </button>
              );
            }

            // Split segment text by @mentions
            const parts = segment.text.split(MENTION_REGEX);
            if (parts.length === 1) return segment.text;

            return (
              <span key={index}>
                {parts.map((part, partIndex) => {
                  if (part.startsWith("@") && part.length > 1) {
                    return <MentionSpan key={partIndex} mention={part} />;
                  }
                  return part;
                })}
              </span>
            );
          },
        );

        if (span.code) return <code key={spanIndex} className="squad-md__code">{inner}</code>;
        if (span.strong) return <strong key={spanIndex} className="squad-md__strong">{inner}</strong>;
        return <span key={spanIndex}>{inner}</span>;
      })}
    </>
  );
}

/**
 * Renders structured agent markdown messages with Discord-like clarity.
 */
function Body({ content, projectRoot, boardsRoot, onOpenFile }: BodyProps) {
  const blocks = useMemo<MessageBlock[]>(
    () => messageBlocks(readableBody(content)),
    [content],
  );

  return (
    <div className="squad-msg__body">
      {blocks.map((block, index) => {
        if (block.kind === "code") {
          return (
            <CodeBlock
              key={index}
              code={block.text}
              language={block.language}
            />
          );
        }
        if (block.kind === "table") {
          return (
            <MarkdownTable
              key={index}
              headers={block.headers}
              rows={block.rows}
              projectRoot={projectRoot}
              boardsRoot={boardsRoot}
              onOpenFile={onOpenFile}
            />
          );
        }
        if (block.kind === "heading") {
          return (
            <h4 key={index} className={`squad-md__heading squad-md__heading--${block.level}`}>
              <Prose
                text={block.text}
                projectRoot={projectRoot}
                boardsRoot={boardsRoot}
                onOpenFile={onOpenFile}
              />
            </h4>
          );
        }
        if (block.kind === "quote") {
          return (
            <blockquote key={index} className="squad-md__quote">
              <Prose
                text={block.text}
                projectRoot={projectRoot}
                boardsRoot={boardsRoot}
                onOpenFile={onOpenFile}
              />
            </blockquote>
          );
        }
        if (block.kind === "list") {
          return (
            <MarkdownList
              key={index}
              block={block}
              content=""
              projectRoot={projectRoot}
              boardsRoot={boardsRoot}
              onOpenFile={onOpenFile}
            />
          );
        }
        return (
          <p key={index} className="squad-msg__text">
            <Prose
              text={block.text}
              projectRoot={projectRoot}
              boardsRoot={boardsRoot}
              onOpenFile={onOpenFile}
            />
          </p>
        );
      })}
    </div>
  );
}

type ChatBubbleProps = {
  entry: ChatEntry;
  projectRoot: string;
  boardsRoot: string;
  fresh: boolean;
  onOpenFile: (path: string) => void;
  onLoadFullMessage: (messageId: string) => void;
  loadingFullMessageIds: string[];
  onAcknowledge: (messageId: string) => void;
  onOpenTerminal?: (agentId: string) => void;
};

/**
 * Discord-style Chat Message Bubble.
 */
function ChatBubble({
  entry,
  projectRoot,
  boardsRoot,
  fresh,
  onOpenFile,
  onLoadFullMessage,
  loadingFullMessageIds,
  onAcknowledge,
}: ChatBubbleProps) {
  const { message } = entry;
  const at = new Date(message.createdAt);
  const [copied, setCopied] = useState(false);

  const copyMessage = () => {
    void navigator.clipboard?.writeText(message.content).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 2000);
    });
  };

  const recipients = useMemo(() => {
    if (entry.to === "all agents") return ["all-agents"];
    if (entry.to === "operator log" || entry.to === "no one") return [entry.to];
    return entry.to.split(", ").map((t) => t.trim());
  }, [entry.to]);

  const roleLabel =
    entry.glyph === "operator"
      ? "YOU"
      : entry.glyph === "service"
      ? "SYSTEM"
      : "AGENT";

  return (
    <article
      className="squad-msg"
      data-glyph={entry.glyph}
      data-urgent={entry.urgent}
      data-continues={entry.continues}
      data-fresh={fresh}
    >
      {/* Discord-style Hover Action Bar */}
      <div className="squad-msg__actions" aria-hidden="true">
        <button
          type="button"
          className="squad-msg__action-btn"
          title="Copy message text"
          onClick={copyMessage}
        >
          {copied ? <CheckIcon size={12} /> : <ClipboardIcon size={12} />}
        </button>
      </div>

      <div className="squad-msg__avatar-col">
        {entry.continues ? (
          <time
            className="squad-msg__hovertime"
            dateTime={at.toISOString()}
            aria-label={`Sent at ${at.toLocaleTimeString()}`}
          >
            {at.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}
          </time>
        ) : (
          <RoleAvatar
            glyph={entry.glyph}
            identity={entry.from}
            size={36}
            showStatus
            status={entry.urgent ? "urgent" : "ready"}
          />
        )}
      </div>

      <div className="squad-msg__main">
        {entry.continues ? null : (
          <header className="squad-msg__head">
            <div className="squad-msg__sender-wrap">
              <strong className="squad-msg__author" data-role={entry.glyph}>
                {entry.from}
              </strong>
              <span className="squad-msg__badge" data-role={entry.glyph}>
                {roleLabel}
              </span>
            </div>

            {/* Discord-style blue mention bubble */}
            <div className="squad-msg__recipients" aria-label={`Sent to ${entry.to}`}>
              <span className="squad-msg__to-label" aria-hidden="true">to</span>
              {recipients.map((target) => (
                <span
                  key={target}
                  className={`squad-msg__mention-pill ${
                    target === "all-agents" ? "squad-msg__mention-pill--all" : ""
                  }`}
                >
                  <span className="squad-msg__mention-at" aria-hidden="true">@</span>
                  <span>{target}</span>
                </span>
              ))}
            </div>

            <span className="squad-msg__kind-pill">
              {readableStatus(message.messageType)}
            </span>

            {entry.urgent ? (
              <span className="squad-msg__urgent-badge">
                ⚡ URGENT
              </span>
            ) : null}

            <time
              className="squad-msg__time"
              dateTime={at.toISOString()}
              title={at.toLocaleString()}
            >
              {at.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}
            </time>
          </header>
        )}

        {entry.notice ? (
          <details className="squad-msg__notice">
            <summary>{message.subject}</summary>
            <Body
              content={message.content}
              projectRoot={projectRoot}
              boardsRoot={boardsRoot}
              onOpenFile={onOpenFile}
            />
          </details>
        ) : message.subject.length > 0 ? (
          <h3 className="squad-msg__subject">
            <Prose
              text={message.subject}
              projectRoot={projectRoot}
              boardsRoot={boardsRoot}
              onOpenFile={onOpenFile}
            />
          </h3>
        ) : null}

        {entry.notice ? null : (
          <Body
            content={message.content}
            projectRoot={projectRoot}
            boardsRoot={boardsRoot}
            onOpenFile={onOpenFile}
          />
        )}

        {message.contentTruncated === true ? (
          <button
            type="button"
            className="squad-msg__full"
            disabled={loadingFullMessageIds.includes(message.id)}
            onClick={() => onLoadFullMessage(message.id)}
          >
            {loadingFullMessageIds.includes(message.id) ? "Loading full message…" : "Show full message"}
          </button>
        ) : null}

        {entry.undelivered ? (
          <p className="squad-msg__undelivered">
            ⚠️ Never delivered — no pane was left to take it.
          </p>
        ) : entry.missed.length > 0 ? (
          <p className="squad-msg__undelivered">
            ⚠️ {entry.missed.length === 1
              ? `${entry.missed[0]} never took this — its pane had already ended.`
              : `${entry.missed.join(", ")} never took this — their panes had already ended.`}
          </p>
        ) : null}

        {entry.urgent && message.acknowledgedAt === null ? (
          <button
            type="button"
            className="squad-msg__ack"
            onClick={() => onAcknowledge(message.id)}
          >
            ✓ Acknowledge Priority Alert
          </button>
        ) : null}
      </div>
    </article>
  );
}

/** One agent in the conversation rail. */
export interface ChatFilterOption {
  handle: string;
  glyph: SpeakerGlyph;
  status: string;
}

/** An agent whose pane is holding a question, and cannot send until it is answered. */
export interface StalledAgent {
  id: string;
  handle: string;
  status: string;
}

type ChatFeedProps = {
  entries: ChatEntry[];
  visible: boolean;
  hidden: number;
  hiddenExact: boolean;
  onShowEarlier: () => void;
  filters: ChatFilterOption[];
  filter: string;
  onFilter: (handle: string) => void;
  projectRoot: string;
  boardsRoot: string;
  onOpenFile: (path: string) => void;
  onLoadFullMessage: (messageId: string) => void;
  loadingFullMessageIds: string[];
  onAcknowledge: (messageId: string) => void;
  stalled: StalledAgent[];
  onOpenTerminal: (agentId: string) => void;
};

/**
 * The Swarm Chat Feed with Discord-style aesthetics.
 */
export function ChatFeed({
  entries,
  visible,
  hidden,
  hiddenExact,
  onShowEarlier,
  filters,
  filter,
  onFilter,
  projectRoot,
  boardsRoot,
  onOpenFile,
  onLoadFullMessage,
  loadingFullMessageIds,
  onAcknowledge,
  stalled,
  onOpenTerminal,
}: ChatFeedProps) {
  const view = useRef<HTMLDivElement>(null);
  const [position, setPosition] = useState<FeedPosition>({ follow: true, unread: 0 });
  const total = hidden + entries.length;
  const seen = useRef(total);
  const atBottom = useRef(true);
  const openedAt = useRef(Date.now());
  const hasOpened = useRef(false);
  const anchor = useRef<number | null>(null);
  const appliedFilter = useRef(filter);

  const toLatest = () => {
    const box = view.current;
    if (box === null) return;
    box.scrollTop = box.scrollHeight;
    atBottom.current = true;
    setPosition({ follow: true, unread: 0 });
  };

  useLayoutEffect(() => {
    if (!visible || hasOpened.current) return;
    const box = view.current;
    if (box === null) return;
    hasOpened.current = true;
    openedAt.current = Date.now();
    seen.current = total;
    box.scrollTop = box.scrollHeight;
    atBottom.current = true;
    setPosition({ follow: true, unread: 0 });
  }, [visible, total]);

  useLayoutEffect(() => {
    if (!visible || appliedFilter.current === filter) return;
    appliedFilter.current = filter;
    const box = view.current;
    if (box === null) return;
    box.scrollTop = box.scrollHeight;
    atBottom.current = true;
    setPosition({ follow: true, unread: 0 });
  }, [filter, visible]);

  useLayoutEffect(() => {
    if (!visible) return;
    const box = view.current;
    if (box === null || anchor.current === null) return;
    box.scrollTop += box.scrollHeight - anchor.current;
    anchor.current = null;
  }, [entries.length, visible]);

  useEffect(() => {
    if (!visible) {
      const arrived = total - seen.current;
      seen.current = total;
      if (hasOpened.current && arrived > 0) {
        setPosition((current) =>
          nextFeedPosition(false, arrived, current.unread),
        );
      }
      return;
    }
    const box = view.current;
    if (box === null) return;
    const arrived = total - seen.current;
    seen.current = total;
    if (arrived <= 0) return;
    const next = nextFeedPosition(atBottom.current, arrived, position.unread);
    setPosition(next);
    if (next.follow) box.scrollTop = box.scrollHeight;
  }, [total, position.unread, visible]);

  const [announcement, setAnnouncement] = useState("");
  const announcedId = useRef<string | null>(null);
  const newest = entries.length === 0 ? undefined : entries[entries.length - 1];
  const newestId = newest?.message.id ?? null;
  const selectedAgent = filters.find((option) => option.handle === filter) ?? null;
  const selectedName = selectedAgent === null
    ? "Group"
    : agentDisplayName(selectedAgent.handle);

  useEffect(() => {
    if (!visible || newest === undefined || newestId === null) return;
    const previous = announcedId.current;
    announcedId.current = newestId;
    if (previous === null || previous === newestId) return;
    setAnnouncement(`${newest.from} to ${newest.to}: ${newest.message.subject}`);
  }, [newestId, visible]);

  useEffect(() => {
    announcedId.current = null;
    setAnnouncement("");
  }, [filter]);

  return (
    <div className="squad-chat">
      <aside className="squad-chat__sidebar" aria-label="Swarm conversations">
        <div className="squad-chat__sidebar-head">
          <div className="squad-chat__sidebar-brand">
            <span className="squad-chat__sidebar-brand-mark" aria-hidden="true">
              <ChatIcon size={15} />
            </span>
            <span>
              <strong>Swarm chat</strong>
              <small>{filters.length} agents in this run</small>
            </span>
          </div>
        </div>

        <div className="squad-chat__sidebar-scroll">
          <span className="squad-chat__section-label">CHANNEL</span>
          <button
            type="button"
            className="squad-chat__conversation"
            data-kind="group"
            data-active={filter === EVERY_AGENT}
            aria-pressed={filter === EVERY_AGENT}
            onClick={() => onFilter(EVERY_AGENT)}
          >
            <RoleAvatar glyph="service" serviceVariant="group" size={30} />
            <span className="squad-chat__conversation-copy">
              <strong>Group</strong>
              <small>All agents coordinating</small>
            </span>
            <span className="squad-chat__conversation-count">{filters.length}</span>
          </button>

          <div className="squad-chat__section-heading">
            <span className="squad-chat__section-label">DIRECT MESSAGES</span>
            <span className="squad-chat__section-count">{filters.length}</span>
          </div>
          <div className="squad-chat__conversation-list">
            {filters.map((option) => (
              <button
                key={option.handle}
                type="button"
                className="squad-chat__conversation"
                data-kind="direct"
                data-glyph={option.glyph}
                data-active={filter === option.handle}
                aria-label={`Direct message with ${agentDisplayName(option.handle)}`}
                aria-pressed={filter === option.handle}
                onClick={() => onFilter(option.handle)}
              >
                <RoleAvatar
                  glyph={option.glyph}
                  identity={option.handle}
                  size={32}
                  showStatus
                  status={option.status}
                />
                <span className="squad-chat__conversation-copy">
                  <strong>{agentDisplayName(option.handle)}</strong>
                  <small>{readableStatus(option.status)}</small>
                </span>
              </button>
            ))}
          </div>
        </div>

        <div className="squad-chat__sidebar-foot">
          <span className="squad-chat__sidebar-live-dot" aria-hidden="true" />
          <span>Live coordination</span>
        </div>
      </aside>

      <section className="squad-chat__main" aria-label={selectedAgent === null ? "Group chat" : `Direct message with ${selectedName}`}>
        <header className="squad-chat__channel-head">
          <RoleAvatar
            glyph={selectedAgent === null ? "service" : selectedAgent.glyph}
            identity={selectedAgent?.handle}
            size={selectedAgent === null ? 36 : 38}
            showStatus
            status={selectedAgent === null ? "ready" : selectedAgent.status}
            serviceVariant={selectedAgent === null ? "group" : "swarm"}
          />
          <div className="squad-chat__channel-copy">
            <h2>{selectedName}</h2>
            <p>
              {selectedAgent === null
                ? "All agents coordinating in one shared channel"
                : `Direct message · ${readableStatus(selectedAgent.status)}`}
            </p>
          </div>
          <div className="squad-chat__channel-meta">
            <span className="squad-chat__live-chip">
              <span aria-hidden="true" />
              Live
            </span>
            <span className="squad-chat__message-count">{entries.length} visible</span>
          </div>
        </header>

        <p className="visually-hidden" role="status">
          {announcement}
        </p>

        {/* Discord Pinned Prompt Alert */}
        {stalled.length > 0 ? (
          <div className="squad-chat__stalled" role="status">
            <div className="squad-chat__stalled-content">
              <span className="squad-chat__stalled-icon" aria-hidden="true">⚠️</span>
              <p>
                {stalled.length === 1
                  ? `${stalled[0].handle} is waiting for prompt confirmation in its terminal.`
                  : `${stalled.length} agents are waiting for prompt confirmation in their terminals.`}
              </p>
            </div>
            <ul className="squad-chat__stalled-list">
              {stalled.map((agent) => (
                <li key={agent.id}>
                  <button
                    type="button"
                    className="squad-chat__stalled-btn"
                    onClick={() => onOpenTerminal(agent.id)}
                  >
                    <span>Open {agent.handle}</span>
                    <span className="squad-chat__stalled-status">({readableStatus(agent.status)})</span>
                  </button>
                </li>
              ))}
            </ul>
          </div>
        ) : null}

        <div
          className="squad-chat__scroll"
          ref={view}
          role="log"
          aria-label="Swarm conversation"
          aria-live="off"
          onScroll={(event) => {
            const box = event.currentTarget;
            const pinned = isPinnedToBottom({
              scrollTop: box.scrollTop,
              scrollHeight: box.scrollHeight,
              clientHeight: box.clientHeight,
            });
            atBottom.current = pinned;
            setPosition((previous) => {
              if (pinned) {
                return previous.follow && previous.unread === 0
                  ? previous
                  : { follow: true, unread: 0 };
              }
              return previous.follow ? { follow: false, unread: previous.unread } : previous;
            });
          }}
        >
          {hidden > 0 ? (
            <button
              type="button"
              className="squad-chat__earlier"
              onClick={() => {
                anchor.current = view.current?.scrollHeight ?? null;
                onShowEarlier();
              }}
            >
              {hiddenExact
                ? `Load earlier messages (${hidden} hidden)`
                : "Load earlier history"}
            </button>
          ) : null}

          {entries.length === 0 ? (
            <div className="squad-chat__empty-state">
              <div className="squad-chat__empty-orb-wrap">
                <RoleAvatar
                  glyph={selectedAgent === null ? "service" : selectedAgent.glyph}
                  identity={selectedAgent?.handle}
                  size={selectedAgent === null ? 44 : 52}
                  showStatus={selectedAgent !== null}
                  status={selectedAgent?.status}
                  serviceVariant={selectedAgent === null ? "group" : "swarm"}
                  className="squad-chat__empty-avatar"
                />
              </div>
              <h3>{selectedAgent === null ? "Welcome to the Group channel" : `No messages with ${selectedName} yet`}</h3>
              <p>
                {filter !== EVERY_AGENT
                  ? `Messages to and from ${selectedName} will appear here.`
                  : stalled.length > 0
                  ? "Agents are waiting for prompt response to begin transmitting."
                  : "The coordinator will distribute tasks to scouts and builders shortly."}
              </p>
            </div>
          ) : (
            entries.map((entry) => (
              <ChatBubble
                key={entry.message.id}
                entry={entry}
                projectRoot={projectRoot}
                boardsRoot={boardsRoot}
                fresh={visible && entry.message.createdAt > openedAt.current}
                onOpenFile={onOpenFile}
                onLoadFullMessage={onLoadFullMessage}
                loadingFullMessageIds={loadingFullMessageIds}
                onAcknowledge={onAcknowledge}
                onOpenTerminal={onOpenTerminal}
              />
            ))
          )}
        </div>

        {position.follow ? null : (
          <button type="button" className="squad-chat__jump" onClick={toLatest}>
            <span>
              {position.unread > 0
                ? `${position.unread} new message${position.unread === 1 ? "" : "s"}`
                : "Jump to latest"}
            </span>
            <span aria-hidden="true">↓</span>
          </button>
        )}
      </section>
    </div>
  );
}
