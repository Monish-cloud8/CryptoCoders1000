/**
 * Browser tabs and the prompt the design tool sends to an agent.
 *
 * All of it is plain values: what tabs exist, which one is showing, and how a
 * picked element becomes text a CLI agent can act on. Rust owns the actual
 * webview and is the authority on what address may be opened — the check here
 * exists so the address bar can say "that is not a web address" before a round
 * trip, never to decide what gets loaded.
 */

export interface BrowserTab {
  id: string;
  /** What the user typed or clicked, already normalized for display. */
  url: string;
  /** Falls back to the host until the page reports something better. */
  title: string;
  /** Explicit address submissions; page-reported URL changes do not reload. */
  navigation?: number;
}

export interface BrowserState {
  tabs: BrowserTab[];
  activeId: string | null;
}

/** The page a new tab opens on. Local by design: this browser is for dev work. */
export const DEFAULT_URL = "http://localhost:3000";

export function emptyBrowser(): BrowserState {
  return { tabs: [], activeId: null };
}

/**
 * Completes a bare host and refuses anything that is not http(s).
 *
 * Returns null rather than throwing: an address bar mid-typing is not an
 * error state, it is just not ready.
 */
export function normalizeAddress(input: string): string | null {
  const trimmed = input.trim();
  if (trimmed.length === 0) return null;
  if (/[\x00-\x1f\x7f]/.test(trimmed)) return null;

  const local = /^(localhost|127(?:\.\d+){3}|\[::1\])(?=[:/]|$)/i.test(trimmed);
  const candidate = /^[a-z][a-z0-9+.-]*:\/\//i.test(trimmed)
    ? trimmed
    : `${local ? "http" : "https"}://${trimmed}`;

  try {
    const parsed = new URL(candidate);
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") return null;
    return parsed.toString();
  } catch {
    return null;
  }
}

/** The short label a tab shows before its page has a better idea. */
export function tabLabel(tab: BrowserTab): string {
  if (!tab.url) return "New tab";
  if (tab.title.trim().length > 0) return tab.title;
  try {
    const parsed = new URL(tab.url);
    return parsed.host + (parsed.pathname === "/" ? "" : parsed.pathname);
  } catch {
    return tab.url;
  }
}

export function openTab(
  state: BrowserState,
  id: string,
  url: string,
): BrowserState {
  return {
    tabs: [...state.tabs, { id, url, title: "" }],
    activeId: id,
  };
}

export function closeBrowserTab(state: BrowserState, id: string): BrowserState {
  const index = state.tabs.findIndex((tab) => tab.id === id);
  if (index === -1) return state;
  const tabs = state.tabs.filter((tab) => tab.id !== id);
  if (state.activeId !== id) return { ...state, tabs };
  if (tabs.length === 0) return { tabs, activeId: null };
  return { tabs, activeId: tabs[Math.max(0, index - 1)]?.id ?? null };
}

export function setTabUrl(
  state: BrowserState,
  id: string,
  url: string,
): BrowserState {
  return {
    ...state,
    tabs: state.tabs.map((tab) => (tab.id === id ? { ...tab, url, title: "", navigation: (tab.navigation ?? 0) + 1 } : tab)),
  };
}

export function activeBrowserTab(state: BrowserState): BrowserTab | null {
  return state.tabs.find((tab) => tab.id === state.activeId) ?? null;
}

export interface DesignRequest {
  selector: string;
  snippet: string;
  text: string;
  url: string;
  /** What the user actually wants done. The only free-form part. */
  instruction: string;
  /** Project-relative path of an attached file, when there is one. */
  attachment: string | null;
}

/**
 * The message an agent receives when you pick an element and describe a change.
 *
 * Written as a briefing rather than a blob: the instruction leads, because
 * that is the request, and the captured markup follows as evidence. The
 * snippet is fenced so a CLI that renders markdown does not try to interpret
 * the HTML, and the whole thing ends in a newline because it is about to be
 * submitted to a prompt.
 */
export function designPrompt(request: DesignRequest): string {
  const lines = [
    request.instruction.trim(),
    "",
    "Context — I selected this element in the built-in browser:",
    `- page: ${request.url}`,
    `- selector: ${request.selector}`,
  ];

  if (request.text.trim().length > 0) {
    lines.push(`- visible text: ${collapse(request.text)}`);
  }
  if (request.attachment !== null) {
    lines.push(`- attached file: ${request.attachment}`);
  }

  lines.push("", "```html", request.snippet.trim(), "```", "");
  return lines.join("\n");
}

/** One line, so a multi-line label cannot reshape the briefing around it. */
function collapse(value: string): string {
  const flat = value.replace(/\s+/g, " ").trim();
  return flat.length > 120 ? `${flat.slice(0, 119)}…` : flat;
}
