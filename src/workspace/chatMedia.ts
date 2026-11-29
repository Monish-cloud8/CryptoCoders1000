import type { SessionEvent, ToolCall } from "./chatEvents.ts";

export type ChatMediaKind = "image" | "video";

export interface ChatMediaReference {
  source: string;
  kind: ChatMediaKind;
  name: string;
}

const IMAGE_EXTENSIONS = new Set([
  "avif",
  "bmp",
  "gif",
  "heic",
  "jpeg",
  "jpg",
  "png",
  "svg",
  "tif",
  "tiff",
  "webp",
]);

const VIDEO_EXTENSIONS = new Set([
  "m4v",
  "mkv",
  "mov",
  "mp4",
  "mpeg",
  "mpg",
  "webm",
]);

const MEDIA_EXTENSION_PATTERN =
  "(?:avif|bmp|gif|heic|jpe?g|png|svg|tiff?|webp|m4v|mkv|mov|mp4|mpeg|mpg|webm)";

function mediaKindFromExtension(value: string): ChatMediaKind | null {
  const clean = value.split(/[?#]/, 1)[0] ?? value;
  const dot = clean.lastIndexOf(".");
  if (dot < 0) return null;
  const extension = clean.slice(dot + 1).toLowerCase();
  if (IMAGE_EXTENSIONS.has(extension)) return "image";
  if (VIDEO_EXTENSIONS.has(extension)) return "video";
  return null;
}

function looksLikeComputerUseCapture(value: string): boolean {
  return /screenshot|get_window_state|(?:^|[\\/_-])cua(?:[\\/_-]|$)/i.test(value);
}

function hintFromLabel(value: string): ChatMediaKind | null {
  const lower = value.toLowerCase();
  if (
    /(?:^|[_\s-])(image|photo|picture|thumbnail|poster|screenshot|cua)(?:$|[_\s-])/.test(
      lower,
    ) ||
    lower.includes("get_window_state")
  ) {
    return "image";
  }
  if (/(?:^|[_\s-])(video|clip|movie|animation)(?:$|[_\s-])/.test(lower)) {
    return "video";
  }
  return null;
}

function cleanSource(raw: string): string {
  let value = raw.trim();
  value = value.replace(/^[`'"“”‘’([{<]+/, "");
  value = value.replace(/[`'"“”‘’\])}>.,;:!?]+$/, "");
  value = value.replace(/\\ /g, " ");
  if (value.startsWith("file://")) {
    try {
      return decodeURIComponent(new URL(value).pathname);
    } catch {
      return value.replace(/^file:\/\/+/, "/");
    }
  }
  return value;
}

function mediaName(source: string): string {
  try {
    if (/^https?:\/\//i.test(source)) {
      const pathname = decodeURIComponent(new URL(source).pathname);
      return pathname.split("/").filter(Boolean).pop() || "Generated media";
    }
  } catch {
    // Fall through to the path-only name below.
  }
  return source.split(/[\\/]/).filter(Boolean).pop() || "Generated media";
}

function addCandidate(
  target: ChatMediaReference[],
  seen: Set<string>,
  raw: string,
  hint: ChatMediaKind | null = null,
): void {
  const source = cleanSource(raw);
  if (source.length === 0) return;
  const extensionKind = mediaKindFromExtension(source);
  const kind =
    looksLikeComputerUseCapture(source) && extensionKind === "image"
      ? "image"
      : (extensionKind ?? hint);
  if (kind === null || seen.has(source)) return;
  seen.add(source);
  target.push({ source, kind, name: mediaName(source) });
}

function collectJsonMedia(
  value: unknown,
  target: ChatMediaReference[],
  seen: Set<string>,
  inheritedHint: ChatMediaKind | null = null,
): void {
  if (typeof value === "string") {
    addCandidate(target, seen, value, inheritedHint);
    return;
  }
  if (Array.isArray(value)) {
    for (const entry of value) collectJsonMedia(entry, target, seen, inheritedHint);
    return;
  }
  if (typeof value !== "object" || value === null) return;

  const record = value as Record<string, unknown>;
  const mime = [record.mime_type, record.mimeType, record.content_type, record.contentType]
    .find((entry): entry is string => typeof entry === "string");
  const mimeHint: ChatMediaKind | null =
    mime?.toLowerCase().startsWith("image/")
      ? "image"
      : mime?.toLowerCase().startsWith("video/")
        ? "video"
        : inheritedHint;

  for (const [key, entry] of Object.entries(record)) {
    collectJsonMedia(entry, target, seen, hintFromLabel(key) ?? mimeHint);
  }
}

/** Finds generated image/video references in tool output or assistant prose. */
export function extractChatMedia(text: string): ChatMediaReference[] {
  if (text.trim().length === 0) return [];
  const media: ChatMediaReference[] = [];
  const seen = new Set<string>();

  const trimmed = text.trim();
  if (
    (trimmed.startsWith("{") && trimmed.endsWith("}")) ||
    (trimmed.startsWith("[") && trimmed.endsWith("]"))
  ) {
    try {
      collectJsonMedia(JSON.parse(trimmed), media, seen);
    } catch {
      // Mixed tool output can contain status text around JSON. Regex passes
      // below still recover paths and URLs from that shape.
    }
  }

  const markdownImage = /!\[[^\]]*\]\(([^)]+)\)/gi;
  for (const match of text.matchAll(markdownImage)) {
    if (match[1]) addCandidate(media, seen, match[1], "image");
  }

  const labeledUrl = /\b(image|photo|picture|thumbnail|video|clip|movie)(?:[_\s-]*(?:url|uri|link|src|source|output))?\s*[:=]\s*[`"']?(https?:\/\/[^\s<>`"']+)/gi;
  for (const match of text.matchAll(labeledUrl)) {
    const label = match[1] ?? "";
    const source = match[2];
    if (source) addCandidate(media, seen, source, hintFromLabel(label));
  }

  const markdownLink = /\[([^\]]+)\]\((https?:\/\/[^)]+)\)/gi;
  for (const match of text.matchAll(markdownLink)) {
    const hint = hintFromLabel(match[1] ?? "");
    if (hint !== null && match[2]) addCandidate(media, seen, match[2], hint);
  }

  const quoted = new RegExp(
    "[`\\\"']([^`\\\"'\\r\\n]+?\\." + MEDIA_EXTENSION_PATTERN + "(?:[?#][^`\\\"'\\r\\n]*)?)[`\\\"']",
    "gi",
  );
  for (const match of text.matchAll(quoted)) {
    if (match[1]) addCandidate(media, seen, match[1]);
  }

  const url = new RegExp(
    "https?:\\/\\/[^\\s<>\\\"'`]+?\\." + MEDIA_EXTENSION_PATTERN + "(?:[?#][^\\s<>\\\"'`]*)?",
    "gi",
  );
  for (const match of text.matchAll(url)) addCandidate(media, seen, match[0]);

  const fileUrl = new RegExp(
    "file:\\/\\/\\/[^\\r\\n<>\\\"'`]+?\\." + MEDIA_EXTENSION_PATTERN + "(?:[?#][^\\s<>\\\"'`]*)?",
    "gi",
  );
  for (const match of text.matchAll(fileUrl)) addCandidate(media, seen, match[0]);

  const unixPath = new RegExp(
    "(?:^|[\\s=(,:])((?:\\/[^\\r\\n<>\\\"'`]+?)\\." + MEDIA_EXTENSION_PATTERN + "(?:[?#][^\\s<>\\\"'`]*)?)",
    "gim",
  );
  for (const match of text.matchAll(unixPath)) {
    const candidate = match[1];
    if (candidate && !candidate.startsWith("//") && !candidate.includes("://")) {
      addCandidate(media, seen, candidate);
    }
  }

  const windowsPath = new RegExp(
    "(?:^|[\\s=(,:])([A-Za-z]:\\\\[^\\r\\n<>\\\"'`]+?\\." + MEDIA_EXTENSION_PATTERN + "(?:[?#][^\\s<>\\\"'`]*)?)",
    "gim",
  );
  for (const match of text.matchAll(windowsPath)) {
    if (match[1]) addCandidate(media, seen, match[1]);
  }

  return media;
}

function toolCallMedia(call: ToolCall): ChatMediaReference[] {
  const fromResult = call.result === null ? [] : extractChatMedia(call.result);
  if (fromResult.length > 0) return fromResult;

  const captureHint = [call.name, call.label, call.file ?? ""].join("\n");
  if (
    call.category === "computer" ||
    looksLikeComputerUseCapture(captureHint)
  ) {
    return extractChatMedia(
      [call.file, call.label, call.input].filter(Boolean).join("\n"),
    );
  }

  // ffmpeg and similar tools often report progress without repeating the
  // output filename, leaving the command itself as the artifact reference.
  // Restrict that fallback to shell-style commands so a generation plugin's
  // reference image is never mistaken for its newly-generated result.
  if (call.category !== "command") return [];
  const commandMedia = extractChatMedia(
    [call.file, call.label, call.input].filter(Boolean).join("\n"),
  );
  const output = commandMedia[commandMedia.length - 1];
  return output === undefined ? [] : [output];
}

/** Media beside each event, deduplicated in transcript order. */
export function agentMediaByEvent(
  events: ReadonlyArray<SessionEvent>,
): Map<number, ChatMediaReference[]> {
  const byEvent = new Map<number, ChatMediaReference[]>();
  const seen = new Set<string>();

  for (const event of events) {
    let candidates: ChatMediaReference[] = [];
    if (event.kind === "tools") {
      candidates = event.calls.flatMap(toolCallMedia);
    } else if (event.kind === "assistant") {
      candidates = extractChatMedia(event.text);
    }
    if (candidates.length === 0) continue;

    const fresh = candidates.filter((media) => {
      if (seen.has(media.source)) return false;
      seen.add(media.source);
      return true;
    });
    if (fresh.length > 0) byEvent.set(event.id, fresh);
  }
  return byEvent;
}
