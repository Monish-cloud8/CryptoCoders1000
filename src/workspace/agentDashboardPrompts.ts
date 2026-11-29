/**
 * Short-lived task labels shared by workspace panes and the app-wide dashboard.
 * Raw prompt text is discarded here and is never added to local storage.
 */

export interface AgentDashboardPrompt {
  /** Short gerund title shown on the dashboard card, e.g. "Doing a security check". */
  taskTitle: string;
  /** Slightly longer task sentence for the card subtitle. */
  taskLabel: string;
  /** In-memory source only. Never written to local storage. */
  sourcePrompt: string;
  submittedAt: number;
  lastOutputAt: number | null;
  settledAt: number | null;
}

export interface AgentDashboardTaskCopy {
  title: string;
  label: string;
}

const prompts = new Map<string, AgentDashboardPrompt>();
const outputTails = new Map<string, string>();
const listeners = new Set<() => void>();
let revision = 0;

const MAX_REMEMBERED_PROMPTS = 256;
const MAX_TASK_TITLE_WORDS = 5;
const MAX_TASK_TITLE_LENGTH = 42;
const MAX_TASK_LABEL_WORDS = 12;
const MAX_TASK_LABEL_LENGTH = 96;
const OUTPUT_TAIL_LENGTH = 128;
const ANSI_ESCAPE = /\x1b\[[0-?]*[ -/]*[@-~]/g;

const ACTIONS: Record<string, string> = {
  add: "Adding",
  analyze: "Analyzing",
  analyse: "Analyzing",
  audit: "Auditing",
  build: "Building",
  check: "Checking",
  clean: "Cleaning",
  compare: "Comparing",
  configure: "Configuring",
  create: "Creating",
  debug: "Debugging",
  deploy: "Deploying",
  design: "Designing",
  diagnose: "Diagnosing",
  document: "Documenting",
  do: "Doing",
  draft: "Drafting",
  explain: "Explaining",
  explore: "Exploring",
  find: "Finding",
  fix: "Fixing",
  generate: "Generating",
  improve: "Improving",
  implement: "Implementing",
  inspect: "Inspecting",
  install: "Installing",
  integrate: "Integrating",
  investigate: "Investigating",
  look: "Looking",
  make: "Making",
  migrate: "Migrating",
  optimize: "Optimizing",
  patch: "Patching",
  plan: "Planning",
  polish: "Polishing",
  refactor: "Refactoring",
  remove: "Removing",
  rename: "Renaming",
  repair: "Repairing",
  replace: "Replacing",
  research: "Researching",
  review: "Reviewing",
  rewrite: "Rewriting",
  run: "Running",
  scan: "Scanning",
  search: "Searching",
  secure: "Securing",
  ship: "Shipping",
  start: "Starting",
  stop: "Stopping",
  launch: "Launching",
  open: "Opening",
  serve: "Serving",
  setup: "Setting up",
  enable: "Enabling",
  disable: "Disabling",
  restart: "Restarting",
  connect: "Connecting",
  clear: "Clearing",
  summarize: "Summarizing",
  test: "Testing",
  trace: "Tracing",
  tweak: "Tweaking",
  update: "Updating",
  verify: "Verifying",
  write: "Writing",
};

const FILLER_PREFIX =
  /^(?:(?:hey|hi|hello)[, ]+)?(?:(?:please|kindly)\s+)?(?:(?:can|could|would|will)\s+you\s+(?:please\s+)?|i need you to\s+|i want you to\s+|i(?:'d| would) like you to\s+|please\s+|do me a favor and\s+|go ahead and\s+|just\s+|quickly\s+|simply\s+)/i;

const QUESTION_PREFIX =
  /^(?:is|are|does|did|has|have|what|why|where|when|who|which|whether)\b/i;

const FUNCTION_WORDS = new Set([
  "a",
  "an",
  "the",
  "this",
  "that",
  "these",
  "those",
  "my",
  "our",
  "your",
  "their",
  "its",
  "it",
  "i",
  "me",
  "we",
  "they",
  "you",
  "and",
  "or",
  "but",
  "so",
  "if",
  "then",
  "than",
  "as",
  "of",
  "on",
  "in",
  "at",
  "to",
  "for",
  "from",
  "with",
  "via",
  "into",
  "onto",
  "over",
  "under",
  "across",
  "against",
  "between",
  "among",
  "without",
  "within",
  "through",
  "during",
  "until",
  "unless",
  "whether",
  "because",
  "while",
  "when",
  "where",
  "which",
  "who",
  "whom",
  "whose",
  "after",
  "before",
  "using",
  "versus",
  "vs",
  "is",
  "are",
  "was",
  "were",
  "be",
  "been",
  "being",
  "do",
  "does",
  "did",
  "not",
  "no",
  "nor",
  "also",
  "just",
  "even",
  "still",
  "really",
  "actually",
  "currently",
  "directly",
  "simply",
  "only",
  "very",
  "there",
  "here",
  "part",
  "able",
]);

const GENERIC_NOUNS = new Set([
  "problem",
  "issue",
  "error",
  "thing",
  "stuff",
  "way",
  "ones",
  "something",
  "anything",
  "everything",
]);

const ADVERBS = new Set([
  "directly",
  "really",
  "currently",
  "actually",
  "simply",
  "quickly",
  "slowly",
  "properly",
  "correctly",
  "instead",
  "already",
  "always",
  "never",
  "still",
  "just",
  "also",
  "even",
  "only",
  "very",
]);

const PRODUCTS = new Set([
  "codex",
  "claude",
  "openai",
  "chatgpt",
  "github",
  "gitlab",
  "stripe",
  "prisma",
  "supabase",
  "vite",
  "react",
  "tauri",
  "electron",
  "next",
  "nextjs",
  "node",
  "rust",
  "python",
  "docker",
  "aws",
  "gcp",
  "vercel",
  "cloudflare",
  "grok",
  "xcode",
  "ios",
  "android",
]);

const PLACES = new Set([
  "chat",
  "chats",
  "dashboard",
  "sidebar",
  "settings",
  "terminal",
  "terminals",
  "page",
  "tab",
  "inbox",
  "composer",
  "modal",
  "dialog",
  "menu",
  "header",
  "footer",
  "navbar",
  "toolbar",
  "editor",
  "preview",
  "panel",
  "drawer",
  "workspace",
  "home",
  "profile",
  "login",
  "signup",
  "checkout",
  "billing",
  "onboarding",
  "agent",
]);

const DANGLING = new Set([
  "a",
  "an",
  "the",
  "this",
  "that",
  "these",
  "those",
  "my",
  "our",
  "your",
  "and",
  "or",
  "but",
  "so",
  "if",
  "as",
  "of",
  "on",
  "in",
  "at",
  "to",
  "for",
  "from",
  "with",
  "via",
  "into",
  "onto",
  "where",
  "when",
  "which",
  "who",
  "whom",
  "whose",
  "while",
  "because",
  "after",
  "before",
  "than",
  "then",
  "using",
  "it",
  "its",
  "is",
  "are",
  "was",
  "were",
  "be",
  "not",
  "do",
  "does",
  "did",
]);

const TRAILING_PLEA =
  /\s*,?\s*(?:so\s+)?(?:please\s+)?(?:fix|do|handle|help(?:\s+me)?)\s+(?:this|it|that)\s*$/i;

const SLASH_COMMAND =
  /^\/([A-Za-z][\w.:-]*)(?:\s+(.*))?$/;

/** CLI control commands. These are not coding tasks for the dashboard. */
const SLASH_COPY: Record<string, AgentDashboardTaskCopy> = {
  usage: { title: "Checking usage", label: "Checking usage" },
  cost: { title: "Checking usage", label: "Checking usage" },
  clear: { title: "Clearing the session", label: "Clearing the session" },
  help: { title: "Showing help", label: "Showing help" },
  compact: { title: "Compacting context", label: "Compacting the conversation" },
  status: { title: "Checking status", label: "Checking status" },
  model: { title: "Switching model", label: "Switching model" },
  login: { title: "Signing in", label: "Signing in" },
  logout: { title: "Signing out", label: "Signing out" },
  settings: { title: "Opening settings", label: "Opening settings" },
  exit: { title: "Exiting the session", label: "Exiting the session" },
  quit: { title: "Exiting the session", label: "Exiting the session" },
  skills: { title: "Listing skills", label: "Listing skills" },
  init: { title: "Initializing", label: "Initializing" },
  diff: { title: "Showing the diff", label: "Showing the diff" },
  undo: { title: "Undoing the last change", label: "Undoing the last change" },
  copy: { title: "Copying output", label: "Copying output" },
  resume: { title: "Resuming the session", label: "Resuming the session" },
  new: { title: "Starting a new session", label: "Starting a new session" },
  reset: { title: "Resetting the session", label: "Resetting the session" },
  theme: { title: "Changing the theme", label: "Changing the theme" },
  vim: { title: "Toggling vim mode", label: "Toggling vim mode" },
  mcp: { title: "Managing MCP", label: "Managing MCP" },
  memory: { title: "Updating memory", label: "Updating memory" },
  export: { title: "Exporting the session", label: "Exporting the session" },
  approvals: { title: "Updating approvals", label: "Updating approvals" },
  permissions: { title: "Updating permissions", label: "Updating permissions" },
  fast: { title: "Switching mode", label: "Switching mode" },
  mode: { title: "Switching mode", label: "Switching mode" },
};

const PROBLEM_FRAME =
  /^(?:the\s+)?(?:problem|issue|bug|error|thing)\s+(?:where|that|with|in which)\s+/i;

const CONTEXT_PREAMBLE =
  /^(?:in|on|inside|within)\s+(?:the\s+)?(?:[\w-]+\s+){0,4}(?:part\s+)?(?:of\s+)?(?:my|the|this|our)\s+(?:app|application|project|codebase|code|product|repo|repository)\s+(?:it\s+)?/i;

const FAILURE =
  /^(?:(.+?)\s+)?(?:doesn'?t|does\s+not|isn'?t|is\s+not|don'?t|do\s+not|won'?t|will\s+not|can'?t|cannot|doesnt|isnt|dont|wont|cant)\s+(\w+)\s*(.*)$/i;

function displayToken(word: string): string {
  const trimmed = word.replace(/^[^A-Za-z0-9./_+-]+|[^A-Za-z0-9./_+-]+$/g, "");
  if (trimmed.length === 0) return word;
  if (/[./\\]/.test(trimmed) || /^[A-Z0-9]{2,}s?$/.test(trimmed)) return trimmed;
  const lower = trimmed.toLowerCase();
  if (PRODUCTS.has(lower)) return lower.charAt(0).toUpperCase() + lower.slice(1);
  return lower;
}

function bare(word: string): string {
  return word.toLowerCase().replace(/[^a-z0-9./_+-]/g, "");
}

function isDistinctive(word: string): boolean {
  const token = bare(word);
  if (token.length === 0) return false;
  if (FUNCTION_WORDS.has(token) || ADVERBS.has(token) || GENERIC_NOUNS.has(token)) {
    return false;
  }
  if (/^[A-Z]{2,}s?$/.test(word.replace(/[^A-Za-z]/g, ""))) return true;
  if (PRODUCTS.has(token) || PLACES.has(token) || /[./\\]/.test(token) || /\d/.test(token)) {
    return true;
  }
  return token.length >= 3;
}

function contentCount(words: string[]): number {
  return words.filter((word) => isDistinctive(word)).length;
}

function trimDangling(words: string[]): string[] {
  const next = [...words];
  while (next.length > 1 && DANGLING.has(bare(next[next.length - 1]))) next.pop();
  return next;
}

function clipComplete(
  words: string[],
  maxWords: number,
  maxLength: number,
): string {
  const kept = trimDangling(words.slice(0, maxWords));
  let phrase = kept.join(" ").trim();
  if (phrase.length <= maxLength) return phrase;
  const shorter = trimDangling(
    phrase.slice(0, maxLength).trimEnd().split(/\s+/).slice(0, -1),
  );
  return shorter.join(" ").trim();
}

function leadingNounPhrase(tokens: string[]): string[] {
  const phrase: string[] = [];
  for (const word of tokens) {
    const token = bare(word);
    if (token.length === 0) continue;
    if (
      phrase.length === 0 &&
      (token === "a" || token === "an" || token === "the" || token === "this" || token === "that")
    ) {
      phrase.push(displayToken(word));
      continue;
    }
    if (phrase.length > 0 && (FUNCTION_WORDS.has(token) || token === "that" || token === "which")) {
      break;
    }
    if (!isDistinctive(word) && token !== "a" && token !== "an" && token !== "the") break;
    phrase.push(displayToken(word));
    if (contentCount(phrase) >= 3) break;
  }
  const last = phrase.length > 0 ? bare(phrase[phrase.length - 1]) : "";
  if (GENERIC_NOUNS.has(last) && contentCount(phrase) <= 1) return [];
  return trimDangling(phrase);
}

function firstProduct(tokens: string[]): string | null {
  for (const word of tokens) {
    const token = bare(word);
    if (PRODUCTS.has(token)) return displayToken(word);
    if (/[./\\]/.test(word)) return displayToken(word);
  }
  return null;
}

function firstPlace(tokens: string[]): string | null {
  for (let index = 0; index < tokens.length; index += 1) {
    const token = bare(tokens[index]);
    if (!PLACES.has(token)) continue;
    const previous = index > 0 ? bare(tokens[index - 1]) : "";
    if (previous === "in" || previous === "on" || previous === "at" || previous === "the") {
      return displayToken(tokens[index]);
    }
    if (index === tokens.length - 1) return displayToken(tokens[index]);
  }
  return null;
}

function firstPromptLine(text: string): string {
  return (
    text
      .split(/\r?\n/)
      .map((line) => line.replace(/\s+/g, " ").trim())
      .find((line) => line.length > 0) ?? ""
  );
}

function slashInvocation(
  text: string,
): { name: string; args: string } | null {
  const match = SLASH_COMMAND.exec(firstPromptLine(text));
  if (match === null) return null;
  return { name: match[1].toLowerCase(), args: (match[2] ?? "").trim() };
}

function dropContextPreamble(text: string): string {
  return text.replace(CONTEXT_PREAMBLE, "").replace(/^(?:it\s+|there\s+)/i, "").trim();
}

function unwrapClause(text: string): string {
  return dropContextPreamble(text.replace(PROBLEM_FRAME, "").trim());
}

function cleanPrompt(text: string): string {
  let task = text
    .split(/\r?\n/)
    .map((line) => line.replace(/\s+/g, " ").trim())
    .find((line) => line.length > 0)
    ?.replace(/^(?:[-*#>]\s*)+/, "")
    .replace(/^\/+/, "")
    .replace(/^["'“”]+|["'“”]+$/g, "") ?? "";

  for (let pass = 0; pass < 4; pass += 1) {
    const next = task.replace(FILLER_PREFIX, "");
    if (next === task) break;
    task = next;
  }

  task = task
    .replace(/@[\w./-]+/g, " ")
    .replace(TRAILING_PLEA, "")
    .replace(/[.!?]+$/, "")
    .replace(/\s+[-–—]\s+/g, " ")
    .replace(/\s+/g, " ")
    .trim();
  return task;
}

function gerundFor(verb: string): string | null {
  const token = verb.toLowerCase().replace(/[^a-z-]/g, "");
  if (token.length < 2) return null;
  if (Object.prototype.hasOwnProperty.call(ACTIONS, token)) return ACTIONS[token];
  return null;
}

function firstActionIndex(words: string[]): number {
  return words.findIndex((word) => gerundFor(word) !== null);
}

function splitTask(task: string): { gerund: string; clause: string } {
  const words = task.split(/\s+/).filter((word) => word.length > 0);
  const leading = words.length > 0 ? gerundFor(words[0]) : null;
  if (leading !== null) {
    return { gerund: leading, clause: unwrapClause(words.slice(1).join(" ")) };
  }
  if (QUESTION_PREFIX.test(task)) {
    const clause = unwrapClause(
      task.replace(
        /^(?:what|why|where|when|who|which|whether)\s+(?:is|are|was|were|does|did|has|have|do)\s+(?:causing|wrong with)?\s*/i,
        "",
      ),
    );
    return { gerund: "Investigating", clause };
  }
  const actionAt = firstActionIndex(words);
  if (actionAt >= 0) {
    const articleAt = actionAt - 2;
    const article = articleAt >= 0 ? bare(words[articleAt]) : "";
    if (article === "a" || article === "an" || article === "the") {
      return {
        gerund: ACTIONS.do,
        clause: unwrapClause(words.slice(articleAt).join(" ")),
      };
    }
    return {
      gerund: gerundFor(words[actionAt]) ?? "Working",
      clause: unwrapClause(words.slice(actionAt + 1).join(" ")),
    };
  }
  return { gerund: "Working", clause: unwrapClause(task) };
}

function objectTokens(clause: string): string[] {
  const failure = FAILURE.exec(clause);
  if (failure !== null) {
    const subject = (failure[1] ?? "").trim();
    const verb = failure[2] ?? "";
    const rest = (failure[3] ?? "").trim();
    if (rest.length > 0) return rest.split(/\s+/);
    const pieces = [...subject.split(/\s+/), verb].filter((word) => word.length > 0);
    return pieces;
  }
  return clause.split(/\s+/).filter((word) => word.length > 0);
}

function assembleObject(tokens: string[], wide: boolean): string[] {
  if (tokens.length === 0) return [];
  const particle = bare(tokens[0] ?? "");
  const hasParticle =
    particle === "at" ||
    particle === "into" ||
    particle === "up" ||
    particle === "over" ||
    particle === "through" ||
    particle === "after";
  const source = hasParticle ? tokens.slice(1) : tokens;
  const nounPhrase = leadingNounPhrase(source);
  const nounContents = contentCount(nounPhrase);
  const product = firstProduct(source);
  const namedProduct =
    product !== null && PRODUCTS.has(bare(product)) ? product : null;
  const path = source.find((word) => /[./\\]/.test(word)) ?? null;
  const place = firstPlace(source);
  const assembled: string[] = [];
  const seen = new Set<string>();
  const push = (word: string | null) => {
    if (word === null || word.length === 0) return;
    const key = bare(word);
    if (key.length === 0 || seen.has(key)) return;
    seen.add(key);
    assembled.push(word);
  };

  if (hasParticle) push(displayToken(tokens[0]));
  const prependProduct = namedProduct !== null && nounContents <= 2
    ? namedProduct
    : product !== null && nounContents <= 1
      ? product
      : null;
  if (prependProduct !== null) push(prependProduct);
  if (nounPhrase.length > 0) {
    for (const word of nounPhrase) {
      if (bare(word) === bare(prependProduct ?? "")) continue;
      push(word);
    }
  } else {
    for (const word of source) {
      if (!isDistinctive(word)) continue;
      push(displayToken(word));
      if (contentCount(assembled) >= (wide ? 5 : 3)) break;
    }
  }

  if (place !== null && !seen.has(bare(place)) && nounContents <= 1) {
    push("in");
    push(place);
  }
  if (wide && path !== null && !seen.has(bare(path))) {
    push("in");
    push(displayToken(path));
  }
  return trimDangling(assembled);
}

function phraseFor(
  gerund: string,
  object: string[],
  maxWords: number,
  maxLength: number,
): string {
  if (object.length === 0) return gerund;
  return clipComplete([gerund, ...object], maxWords, maxLength);
}

function copyFromTask(task: string): AgentDashboardTaskCopy {
  if (task.length === 0) return { title: "", label: "" };

  const split = splitTask(task);
  const tokens = objectTokens(split.clause);
  const titleObject = assembleObject(tokens, false);
  const labelObject = assembleObject(tokens, true);
  const title = phraseFor(
    split.gerund,
    titleObject,
    MAX_TASK_TITLE_WORDS,
    MAX_TASK_TITLE_LENGTH,
  );
  const label = phraseFor(
    split.gerund,
    labelObject.length > 0 ? labelObject : titleObject,
    MAX_TASK_LABEL_WORDS,
    MAX_TASK_LABEL_LENGTH,
  );
  if (title.length === 0) return { title: "", label: "" };
  return {
    title,
    label: label.length >= title.length ? label : title,
  };
}

/** Turns a submitted prompt into a short live title and a slightly longer label. */
export function agentDashboardTaskCopy(text: string): AgentDashboardTaskCopy {
  const slash = slashInvocation(text);
  if (slash !== null) {
    const mapped = SLASH_COPY[slash.name];
    if (mapped !== undefined && slash.args.length === 0) return mapped;
    const copy = copyFromTask(`${slash.name} ${slash.args}`.trim());
    if (copy.title.length > 0 && !/^Working\b/i.test(copy.title)) return copy;
    const running = `Running /${slash.name}`;
    return { title: running, label: running };
  }
  return copyFromTask(cleanPrompt(text));
}

/** CLI builtins like /usage are already titled locally; do not spend a summarizer turn. */
export function agentDashboardPromptNeedsProviderSummary(text: string): boolean {
  const slash = slashInvocation(text);
  if (slash === null) return true;
  if (SLASH_COPY[slash.name] !== undefined) return false;
  return slash.args.length > 0;
}

export function rememberAgentDashboardPrompt(
  sessionId: string,
  text: string,
): void {
  const copy = agentDashboardTaskCopy(text);
  if (sessionId.length === 0 || copy.title.length === 0) return;
  prompts.set(sessionId, {
    taskTitle: copy.title,
    taskLabel: copy.label,
    sourcePrompt: text,
    submittedAt: Date.now(),
    lastOutputAt: null,
    settledAt: null,
  });
  outputTails.delete(sessionId);
  while (prompts.size > MAX_REMEMBERED_PROMPTS) {
    const oldest = prompts.keys().next().value;
    if (oldest === undefined) break;
    prompts.delete(oldest);
    outputTails.delete(oldest);
  }
  revision += 1;
  for (const listener of listeners) listener();
}

/** Replaces the local fallback title with the coding-CLI activity label. */
export function applyAgentDashboardSummary(
  sessionId: string,
  summary: string,
): void {
  const prompt = prompts.get(sessionId);
  if (prompt === undefined) return;
  const title = summary.replace(/\s+/g, " ").trim();
  if (title.length === 0) return;
  if (prompt.taskTitle === title && prompt.taskLabel === title) return;
  prompts.set(sessionId, {
    ...prompt,
    taskTitle: title,
    taskLabel: title,
  });
  revision += 1;
  for (const listener of listeners) listener();
}

/** Records output only for a task the user actually submitted. */
export function recordAgentDashboardOutput(
  sessionId: string,
  data: string,
  at = Date.now(),
): void {
  const prompt = prompts.get(sessionId);
  if (prompt === undefined || at < prompt.submittedAt || prompt.settledAt !== null) return;

  // PTY chunks can divide the interruption message anywhere. Keep only a
  // short tail, and discard it once the turn is known to have stopped.
  const output = `${outputTails.get(sessionId) ?? ""}${data}`.replace(ANSI_ESCAPE, "");
  const interrupted = /conversation interrupted/i.test(output);
  if (interrupted) outputTails.delete(sessionId);
  else outputTails.set(sessionId, output.slice(-OUTPUT_TAIL_LENGTH));
  prompts.set(sessionId, {
    ...prompt,
    lastOutputAt: at,
    settledAt: interrupted ? at : null,
  });
  if (interrupted) {
    revision += 1;
    for (const listener of listeners) listener();
  }
}

export function agentDashboardPrompt(
  sessionId: string,
): AgentDashboardPrompt | null {
  return prompts.get(sessionId) ?? null;
}

export function agentDashboardPromptRevision(): number {
  return revision;
}

export function subscribeAgentDashboardPrompts(
  listener: () => void,
): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}
