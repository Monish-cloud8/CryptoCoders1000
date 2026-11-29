import { useEffect, useId, useState } from "react";
import { CheckIcon, ChevronIcon } from "../Icons";
import type { SessionEvent, ToolCategory } from "../../workspace/chatEvents";

const ACTIONS: Record<ToolCategory, string> = {
  read: "Read", edit: "Edit", command: "Run", web: "Search", computer: "Computer", other: "Tool",
};

/** A trace of one real user turn; completion is driven by the transcript. */
export function ThinkingState({ events, working }: {
  events: SessionEvent[];
  working: boolean;
}) {
  const traceId = useId();
  const [manualExpanded, setManualExpanded] = useState<boolean | null>(null);
  const [selectedTool, setSelectedTool] = useState<string | null>(null);
  const [seconds, setSeconds] = useState<number | null>(null);
  useEffect(() => {
    if (!working) return;
    const started = Date.now();
    const update = () => setSeconds(Math.max(1, Math.floor((Date.now() - started) / 1000)));
    update();
    const timer = window.setInterval(update, 1000);
    return () => window.clearInterval(timer);
  }, [working]);

  const calls = events.flatMap((event) => event.kind === "tools" ? event.calls : []);
  const busy = working ? [...calls].reverse().find((call) => !call.done) : undefined;
  const failed = events.some((event) => event.kind === "error");
  const expanded = manualExpanded ?? (working && calls.length > 0);
  const active = busy?.category === "web" ? "Searching the web" : busy ? "Running tools" : "Thinking";
  const duration = seconds === null ? "" : seconds >= 60
    ? ` for ${Math.floor(seconds / 60)}m ${seconds % 60}s` : ` for ${seconds} seconds`;
  const done = failed ? "Activity ended with an error" : calls.length > 0
    ? `Ran ${calls.length} tool${calls.length === 1 ? "" : "s"}` : `Thought${duration}`;

  return (
    <section className="agent-thinking" data-working={working}>
      <button type="button" className="agent-thinking__header" aria-expanded={expanded}
        aria-label={working ? active : done} aria-controls={traceId} onClick={() => setManualExpanded(!expanded)}>
        <svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
          <path d="M12 2l2.4 7.2L22 12l-7.6 2.8L12 22l-2.4-7.2L2 12l7.6-2.8z" />
        </svg>
        <span className="agent-thinking__label" role="status">{working ? active : done}</span>
        <span className="agent-thinking__chevron" data-expanded={expanded}><ChevronIcon size={14} /></span>
      </button>
      <div className="agent-thinking__collapse" data-expanded={expanded} id={traceId} inert={!expanded}>
        <div className="agent-thinking__overflow">
          <div className="agent-thinking__trace">
            {calls.map((call, index) => {
              const key = `${index}:${call.id}`;
              const selected = selectedTool === key;
              const running = working && !call.done;
              return (
                <div className="agent-thinking__item" key={key}>
                  <button type="button" className="agent-thinking__row" data-selected={selected}
                    aria-expanded={selected} aria-controls={`${traceId}-${index}`}
                    onClick={() => setSelectedTool(selected ? null : key)}>
                    {running ? <span className="agent-thinking__spinner" aria-label="In progress" /> :
                      <span className="agent-thinking__check" aria-label={call.errored ? "Failed" : call.done ? "Complete" : "Ended"}>
                        {call.errored ? "!" : call.done ? <CheckIcon size={14} /> : "−"}
                      </span>}
                    <span className="agent-thinking__action">{ACTIONS[call.category]}</span>
                    <span className="agent-thinking__secondary" data-mono={call.category !== "web"}
                      title={call.label}>{call.file || call.label || call.name}</span>
                    {call.added > 0 || call.removed > 0 ? <span className="chat-tools__stats">
                      <span className="chat-tools__added">+{call.added}</span>{" "}
                      <span className="chat-tools__removed">−{call.removed}</span>
                    </span> : null}
                  </button>
                  <div id={`${traceId}-${index}`} hidden={!selected} className="agent-thinking__detail">
                    <span>{call.name} · {call.errored ? "Failed" : running ? "In progress" : call.done ? "Complete" : "Ended"}</span>
                    {call.input && <pre className="chat-tools__body">{call.input}</pre>}
                    {call.result && <pre className="chat-tools__body">{call.result}</pre>}
                  </div>
                </div>
              );
            })}
            {working && !busy ? <div className="agent-thinking__row agent-thinking__waiting">
              <span className="agent-thinking__spinner" aria-hidden="true" />
              <span>{calls.length ? "Thinking" : "Waiting for agent activity"}</span>
            </div> : null}
            {!working && calls.length === 0 ? <div className="agent-thinking__row agent-thinking__waiting">
              <CheckIcon size={14} /><span>No tool activity was reported</span>
            </div> : null}
          </div>
        </div>
      </div>
    </section>
  );
}
