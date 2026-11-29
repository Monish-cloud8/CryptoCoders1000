import { createContext, memo, useContext, useEffect, useState, type ReactNode } from "react";
import { ClipboardIcon } from "../Icons";
import { TerminalLinksContext } from "./EmbeddedTerminal";
import {
  fenceLanguage,
  parseMarkdown,
  type BlockNode,
  type InlineNode,
} from "../../workspace/chatMarkdown";

/**
 * Colorized HTML for one fence, from the Monaco chunk the editor already
 * ships. Loaded lazily so a transcript with no code never pays for it, and
 * cached because the same block re-renders on every streamed token.
 */
const colorized = new Map<string, string>();

async function colorize(code: string, language: string): Promise<string | null> {
  try {
    const monaco = await import(
      "monaco-editor/esm/vs/editor/editor.api"
    );
    await import("monaco-editor/esm/vs/basic-languages/monaco.contribution.js");
    // The token-derived theme CodeEditor defines at module load. Importing it
    // for effect keeps one definition of what code looks like in this app.
    await import("./CodeEditor");
    monaco.editor.setTheme("proofstack");
    return await monaco.editor.colorize(code, language, { tabSize: 2 });
  } catch {
    return null;
  }
}

function isAsciiArt(language: string, code: string): boolean {
  return (
    ["ascii", "ascii-art", "art"].includes(language) ||
    (["", "text", "txt", "plaintext"].includes(language) &&
      /[+|/\\_\-]{2,}/.test(code) &&
      code.split("\n").length > 1)
  );
}

function Fence({ language, code }: { language: string; code: string }) {
  const monacoLanguage = fenceLanguage(language);
  const ascii = isAsciiArt(language, code);
  const key = `${monacoLanguage}:::${code}`;
  const [html, setHtml] = useState<string | null>(colorized.get(key) ?? null);
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (colorized.has(key)) {
      setHtml(colorized.get(key) ?? null);
      return;
    }
    let cancelled = false;
    void colorize(code, monacoLanguage).then((result) => {
      if (cancelled || result === null) return;
      colorized.set(key, result);
      if (colorized.size > 200) {
        for (const stale of colorized.keys()) {
          if (colorized.size <= 200) break;
          colorized.delete(stale);
        }
      }
      setHtml(result);
    });
    return () => {
      cancelled = true;
    };
  }, [key, code, monacoLanguage]);

  return (
    <div className={`chatmd__fence${ascii ? " chatmd__ascii" : ""}`}>
      <div className="chatmd__fence-bar">
        <span className="chatmd__fence-lang">
          {language.length > 0 ? language : "code"}
        </span>
        <button
          type="button"
          className="chatmd__copy"
          title="Copy code"
          onClick={() => {
            void navigator.clipboard?.writeText(code).then(() => {
              setCopied(true);
              setTimeout(() => setCopied(false), 1_200);
            });
          }}
        >
          <ClipboardIcon size={12} />
          {copied ? "Copied" : "Copy"}
        </button>
      </div>
      {html === null ? (
        <pre className="chatmd__code">{code}</pre>
      ) : (
        // Monaco's colorizer builds this HTML from the code text itself,
        // escaping as it tokenises — nothing from the model goes in raw.
        <pre
          className="chatmd__code"
          dangerouslySetInnerHTML={{ __html: html }}
        />
      )}
    </div>
  );
}

const IMPORTANT_TERMS_REGEX = /\b(effort:|plan:|status:|credits:|model:|mode:|provider:|cost:|tokens:|build:|ultra|high|medium|low|connected|success|failed|completed|approved|denied|credits)\b/i;

function renderTextWithEmphasis(text: string): ReactNode {
  if (!text || !IMPORTANT_TERMS_REGEX.test(text)) {
    return text;
  }
  const parts = text.split(/(\b(?:effort:|plan:|status:|credits:|model:|mode:|provider:|cost:|tokens:|build:|ultra|high|medium|low|connected|success|failed|completed|approved|denied|credits)\b)/gi);
  if (parts.length <= 1) return text;
  return parts.map((part, i) => {
    if (i % 2 === 1) {
      return (
        <strong key={i} className="chatmd__keyword">
          {part}
        </strong>
      );
    }
    return part;
  });
}

const PresentationContext = createContext({ streaming: false, citationChips: false });

function ProseText({ text }: { text: string }) {
  const { streaming, citationChips } = useContext(PresentationContext);
  if (!streaming && !citationChips) return <>{renderTextWithEmphasis(text)}</>;
  return <>{text.split(/(\s+)/).map((word, index) => /\s/.test(word) ? word :
    <span key={index} className={streaming ? "agent-streaming__word" : undefined}>{renderTextWithEmphasis(word)}</span>
  )}</>;
}

function Inline({ nodes }: { nodes: InlineNode[] }) {
  const links = useContext(TerminalLinksContext);
  const presentation = useContext(PresentationContext);
  return (
    <>
      {nodes.map((node, index) => {
        switch (node.kind) {
          case "text":
            return <ProseText key={index} text={node.text} />;
          case "code":
            return (
              <code key={index} className="chatmd__inline-code">
                {node.text}
              </code>
            );
          case "strong":
            return (
              <strong key={index}>
                <Inline nodes={node.children} />
              </strong>
            );
          case "em":
            return (
              <em key={index}>
                <Inline nodes={node.children} />
              </em>
            );
          case "link": {
            let domain = "";
            try { domain = new URL(node.href).hostname.replace(/^www\./, ""); } catch { /* Keep original link text. */ }
            return (
              <a
                key={index}
                className={presentation.citationChips && domain ? "chatmd__link agent-streaming__source-chip" : "chatmd__link"}
                href={node.href}
                title={presentation.citationChips ? `${node.text} · ${domain}` : undefined}
                onClick={(event) => {
                  // The app's own browser panel, beside the pane — the same
                  // rule terminal links follow.
                  event.preventDefault();
                  links.onOpenUrl(node.href);
                }}
              >
                {presentation.citationChips && domain ? <><span className="agent-streaming__avatar" aria-hidden="true">{domain[0].toUpperCase()}</span>{node.text}</> : node.text}
              </a>
            );
          }
        }
      })}
    </>
  );
}

function Block({ block }: { block: BlockNode }) {
  switch (block.kind) {
    case "paragraph":
      return (
        <p className="chatmd__p">
          <Inline nodes={block.children} />
        </p>
      );
    case "heading":
      return (
        <div className="chatmd__heading" data-level={Math.min(block.level, 4)}>
          <span className="chatmd__heading-mark" aria-hidden="true" />
          <span><Inline nodes={block.children} /></span>
        </div>
      );
    case "list":
      return block.ordered ? (
        <ol className="chatmd__list">
          {block.items.map((item, index) => (
            <li key={index}>
              <Inline nodes={item} />
            </li>
          ))}
        </ol>
      ) : (
        <ul className="chatmd__list">
          {block.items.map((item, index) => (
            <li key={index}>
              <Inline nodes={item} />
            </li>
          ))}
        </ul>
      );
    case "quote":
      return (
        <blockquote className="chatmd__quote">
          <span className="chatmd__quote-mark" aria-hidden="true">“</span>
          <div>{block.children.map((child, index) => <Block key={index} block={child} />)}</div>
        </blockquote>
      );
    case "table":
      return (
        <div className="chatmd__table-wrap">
          <table className="chatmd__table">
            <thead>
              <tr>
                {block.headers.map((header, index) => (
                  <th key={index}><Inline nodes={header} /></th>
                ))}
              </tr>
            </thead>
            <tbody>
              {block.rows.map((row, rowIndex) => (
                <tr key={rowIndex}>
                  {row.map((cell, cellIndex) => (
                    <td key={cellIndex}><Inline nodes={cell} /></td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      );
    case "fence":
      return <Fence language={block.language} code={block.code} />;
    case "rule":
      return <hr className="chatmd__rule" />;
  }
}

/** Assistant prose in markdown. Memoized: props are primitives, so an unchanged
 * message skips the re-parse when its transcript re-renders. */
export const ChatMarkdown = memo(function ChatMarkdown({ text, streaming = false, citationChips = false }: {
  text: string;
  streaming?: boolean;
  citationChips?: boolean;
}) {
  const blocks = parseMarkdown(text);
  return (
    <PresentationContext.Provider value={{ streaming, citationChips }}>
    <div className="chatmd">
      {blocks.map((block, index) => (
        <Block key={index} block={block} />
      ))}
    </div>
    </PresentationContext.Provider>
  );
});
