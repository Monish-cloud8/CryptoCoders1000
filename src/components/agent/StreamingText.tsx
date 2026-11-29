import { useContext, useEffect, useId, useMemo, useRef, useState } from "react";
import { ClipboardIcon, RefreshIcon } from "../Icons";
import { ChatMarkdown } from "../workspace/ChatMarkdown";
import { TerminalLinksContext } from "../workspace/EmbeddedTerminal";
import { parseMarkdown, type BlockNode, type InlineNode } from "../../workspace/chatMarkdown";

type Source = { name: string; domain: string; href: string };

function responseSources(text: string): Source[] {
  const sources = new Map<string, Source>();
  const inline = (nodes: InlineNode[]) => {
    for (const node of nodes) {
      if (node.kind === "strong" || node.kind === "em") inline(node.children);
      if (node.kind !== "link") continue;
      try {
        const url = new URL(node.href);
        if (url.protocol !== "https:" && url.protocol !== "http:") continue;
        const domain = url.hostname.replace(/^www\./, "");
        sources.set(url.href, { name: node.text === node.href ? domain : node.text, domain, href: url.href });
      } catch { /* Incomplete streamed URLs are not sources yet. */ }
    }
  };
  const blocks = (nodes: BlockNode[]) => {
    for (const node of nodes) {
      if (node.kind === "paragraph" || node.kind === "heading") inline(node.children);
      if (node.kind === "list") node.items.forEach(inline);
      if (node.kind === "quote") blocks(node.children);
      if (node.kind === "table") { node.headers.forEach(inline); node.rows.forEach((row) => row.forEach(inline)); }
    }
  };
  blocks(parseMarkdown(text));
  return [...sources.values()];
}

/** Streams at the provider's pace and enables actions once the response ends. */
export function StreamingText({ text, streaming, responseKey, onRetry, followUps = [], onFollowUp }: {
  text: string;
  streaming: boolean;
  responseKey: string;
  onRetry?: () => void;
  followUps?: string[];
  onFollowUp: (text: string) => void;
}) {
  const links = useContext(TerminalLinksContext);
  const sourcesId = useId();
  const sources = useMemo(() => responseSources(text), [text]);
  const [sourcesOpen, setSourcesOpen] = useState(false);
  const [copyState, setCopyState] = useState("");
  const copyTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const feedbackKey = `proofstack.responseFeedback:${responseKey}`;
  const [feedback, setFeedback] = useState<string | null>(() => {
    try { return localStorage.getItem(feedbackKey); } catch { return null; }
  });
  useEffect(() => () => { if (copyTimer.current) clearTimeout(copyTimer.current); }, []);
  const rate = (value: string) => {
    const next = feedback === value ? null : value;
    setFeedback(next);
    try { if (next) localStorage.setItem(feedbackKey, next); else localStorage.removeItem(feedbackKey); } catch { /* Feedback remains usable for this session. */ }
  };
  const copy = async () => {
    try { await navigator.clipboard.writeText(text); setCopyState("Copied"); }
    catch { setCopyState("Could not copy"); }
    if (copyTimer.current) clearTimeout(copyTimer.current);
    copyTimer.current = setTimeout(() => setCopyState(""), 1800);
  };

  return (
    <div className="agent-streaming" data-streaming={streaming}>
      <ChatMarkdown text={text} streaming={streaming} citationChips />
      {streaming ? <span className="agent-streaming__caret" aria-hidden="true" /> : text.trim() ? <>
        <div className="agent-streaming__actions">
          <button type="button" aria-label="Copy response" title="Copy response" onClick={() => void copy()}><ClipboardIcon size={15} /></button>
          {onRetry && <button type="button" aria-label="Retry response" title="Retry response" onClick={onRetry}><RefreshIcon size={15} /></button>}
          {(["up", "down"] as const).map((value) => <button key={value} type="button"
            aria-label={value === "up" ? "Helpful response" : "Unhelpful response"}
            title={value === "up" ? "Helpful — saved on this device" : "Unhelpful — saved on this device"}
            aria-pressed={feedback === value} onClick={() => rate(value)}>
            <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" style={{ transform: value === "down" ? "rotate(180deg)" : undefined }}>
              <path d="M7 10v12M15 5.88L14 10h5.83a2 2 0 0 1 1.92 2.56l-2.33 8A2 2 0 0 1 17.5 22H4a2 2 0 0 1-2-2v-8a2 2 0 0 1 2-2h2.76a2 2 0 0 0 1.79-1.11L12 2a3.13 3.13 0 0 1 3 3.88z" />
            </svg>
          </button>)}
          {sources.length > 0 && <button type="button" className="agent-streaming__sources-toggle" aria-expanded={sourcesOpen} aria-controls={sourcesId} onClick={() => setSourcesOpen(!sourcesOpen)}>
            <span className="agent-streaming__avatars" aria-hidden="true">{sources.slice(0, 3).map((source) => <span className="agent-streaming__avatar" key={source.href}>{source.domain[0].toUpperCase()}</span>)}</span>
            {sources.length} source{sources.length === 1 ? "" : "s"}
          </button>}
          <span className="agent-streaming__copy-status" role="status">{copyState}</span>
        </div>
        <div className="agent-streaming__sources-collapse" data-open={sourcesOpen} id={sourcesId} inert={!sourcesOpen}>
          <div className="agent-streaming__sources-overflow"><div className="agent-streaming__sources">
            {sources.map((source) => <a href={source.href} key={source.href} onClick={(event) => { event.preventDefault(); links.onOpenUrl(source.href); }}>
              <span className="agent-streaming__avatar" aria-hidden="true">{source.domain[0].toUpperCase()}</span>
              <span className="agent-streaming__source-name">{source.name}</span><span className="agent-streaming__domain">{source.domain}</span>
            </a>)}
          </div></div>
        </div>
        {followUps.length > 0 && <div className="agent-streaming__followups">
          <p>Follow-ups</p>
          {followUps.map((prompt) => <button type="button" key={prompt} onClick={() => onFollowUp(prompt)}>
            <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M9 10l-5 5 5 5M20 4v7a4 4 0 0 1-4 4H4" /></svg>{prompt}
          </button>)}
        </div>}
      </> : null}
    </div>
  );
}
