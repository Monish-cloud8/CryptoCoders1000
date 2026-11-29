import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { AgentIcon } from "../AgentIcon";
import { Button } from "../Button";
import { PlugIcon, PlusIcon, SearchIcon } from "../Icons";
import {
  cancelProviderOAuth,
  connectCustomPlugin,
  connectPlugin,
  connectPluginDatabase,
  disconnectPlugin,
  errorMessage,
  openDocumentation,
  pluginState,
  providerOAuthConfig,
  providerOAuthStatus,
  refreshProviderConnection,
  reopenProviderOAuth,
  startProviderOAuth,
  verifyPluginConnection,
} from "../../lib/api";
import {
  nextPollDelayMs,
  offersProofStackOAuth,
  pendingExpired,
  pollOutcome,
  usesBrowserAuthorization,
  waitingLine,
} from "../../workspace/providerOAuth";
import { agentProvider } from "../../workspace/agents";
import type {
  ConnectionStatus,
  CustomPluginInput,
  DatabaseCredentialsInput,
  OAuthConfigView,
  PluginEntry,
  PluginsView,
  RuntimeDetection,
} from "../../types";

/** Deterministic tile hue per plugin id, so the list reads as brands. */
function tileHue(id: string): number {
  let hash = 0;
  for (let index = 0; index < id.length; index += 1) {
    hash = (hash * 31 + id.charCodeAt(index)) % 360;
  }
  return hash;
}

/** Tile colors per well-known brand id; unknown ids get a stable hue. */
const BRAND_COLORS: Record<string, { bg: string; fg: string }> = {
  x: { bg: "#000000", fg: "#ffffff" },
  apollo: { bg: "#101408", fg: "#c7f04a" },
  vidiq: { bg: "#2574f5", fg: "#ffffff" },
  higgsfield: { bg: "#d7f94c", fg: "#111111" },
  fal: { bg: "#14060c", fg: "#f43b86" },
  youtube: { bg: "#ff0033", fg: "#ffffff" },
  github: { bg: "#161b22", fg: "#ffffff" },
  linear: { bg: "#2a2b31", fg: "#8f94e8" },
  stripe: { bg: "#635bff", fg: "#ffffff" },
  cloudflare: { bg: "#1a1a1a", fg: "#f38020" },
  gmail: { bg: "#111111", fg: "#ea4335" },
  slack: { bg: "#4a154b", fg: "#ffffff" },
  notion: { bg: "#111111", fg: "#ffffff" },
  sentry: { bg: "#1a1420", fg: "#a586ff" },
  atlassian: { bg: "#12203a", fg: "#2684ff" },
  figma: { bg: "#1e1e22", fg: "#a259ff" },
  supabase: { bg: "#0f1f16", fg: "#3ecf8e" },
  vercel: { bg: "#000000", fg: "#ffffff" },
  posthog: { bg: "#1f1208", fg: "#f54e00" },
  zapier: { bg: "#20141f", fg: "#ff4f00" },
  canva: { bg: "#141414", fg: "#00c4cc" },
  deepwiki: { bg: "#121212", fg: "#94a3b8" },
  context7: { bg: "#0d1520", fg: "#38bdf8" },
  gitlab: { bg: "#241230", fg: "#fc6d26" },
  circleci: { bg: "#111111", fg: "#e8e8ea" },
  "brave-search": { bg: "#1f0d08", fg: "#fb542b" },
  elevenlabs: { bg: "#111111", fg: "#e8e8ea" },
  postgres: { bg: "#152a3b", fg: "#69aede" },
  linkedin: { bg: "#0a66c2", fg: "#ffffff" },
  instagram: { bg: "#d62976", fg: "#ffffff" },
  tiktok: { bg: "#010101", fg: "#ffffff" },
  reddit: { bg: "#ff4500", fg: "#ffffff" },
  discord: { bg: "#5865f2", fg: "#ffffff" },
  wordpress: { bg: "#21759b", fg: "#ffffff" },
  shopify: { bg: "#5e8e3e", fg: "#ffffff" },
  mailchimp: { bg: "#ffe01b", fg: "#241c15" },
  klaviyo: { bg: "#101408", fg: "#c7f04a" },
  hubspot: { bg: "#ff7a59", fg: "#ffffff" },
  buffer: { bg: "#168eea", fg: "#ffffff" },
  semrush: { bg: "#ff642d", fg: "#ffffff" },
  ahrefs: { bg: "#054ada", fg: "#ffffff" },
  "google-drive": { bg: "#0e1512", fg: "#34a853" },
  airtable: { bg: "#1a1405", fg: "#fcb400" },
  "google-analytics": { bg: "#141005", fg: "#f9ab00" },
  "search-console": { bg: "#0f141d", fg: "#5b9bff" },
  exa: { bg: "#0a0a0a", fg: "#ffffff" },
  asana: { bg: "#f06a6a", fg: "#ffffff" },
  box: { bg: "#0061d5", fg: "#ffffff" },
  intercom: { bg: "#1f8ded", fg: "#ffffff" },
  monday: { bg: "#ff3d57", fg: "#ffffff" },
  workday: { bg: "#0875e1", fg: "#ffffff" },
};

/**
 * Simplified vector marks for every service in the catalog; user-added custom
 * servers fall back to their initial. Each is drawn here — no fetched assets,
 * so the screen renders offline — and stays faithful to the real logo's
 * shape: X's sharp cross, GitHub's octocat silhouette, YouTube's rounded play
 * button, Stripe's wordmark S, Linear's segmented circle, Cloudflare's cloud,
 * Supabase's bolt, Gmail's M envelope, Slack's pinwheel, Discord's Clyde,
 * Reddit's snoo, Drive's three panels, Airtable's fan, GA's bars, and so on.
 */
function BrandGlyph({ id }: { id: string }) {
  const stroke = {
    width: 18,
    height: 18,
    viewBox: "0 0 24 24",
    fill: "none",
    stroke: "currentColor",
    strokeWidth: 2.1,
    strokeLinecap: "round",
    strokeLinejoin: "round",
    "aria-hidden": true,
  } as const;
  const filled = {
    width: 18,
    height: 18,
    viewBox: "0 0 24 24",
    fill: "currentColor",
    stroke: "none",
    "aria-hidden": true,
  } as const;
  switch (id) {
    /* The X mark: the official solid glyph with its notched stroke. */
    case "x":
      return (
        <svg {...filled}>
          <path d="M18.901 1.153h3.68l-8.04 9.19L24 22.846h-7.406l-5.8-7.584-6.638 7.584H.474l8.6-9.83L0 1.154h7.594l5.243 6.932ZM17.61 20.644h2.039L6.486 3.24H4.298Z" />
        </svg>
      );
    /* Apollo's spark: six radiating points. */
    case "apollo":
      return (
        <svg {...stroke} strokeWidth={2.3}>
          <path d="M12 3v18M3 12h18M5.6 5.6l12.8 12.8M18.4 5.6 5.6 18.4" />
          <circle cx="12" cy="12" r="3" fill="currentColor" stroke="none" />
        </svg>
      );
    /* vidIQ: the official icon mark — ink play-V beside the IQ letters. */
    case "vidiq":
      return (
        <svg width={18} height={18} viewBox="0 0 16 16" aria-hidden="true">
          <path d="m3 3 12 5-12 5V3Z" fill="#0a0d15" />
          <path
            fill="#f7f7f7"
            fillRule="evenodd"
            clipRule="evenodd"
            d="m11.506 9.708 1.122 1.094-.857.873-1.158-1.129c-.43.205-.989.31-1.706.31-2.01 0-2.939-.882-2.939-2.901 0-1.96 1.009-2.9 2.94-2.9 1.854 0 2.942.94 2.944 2.9 0 .711-.101 1.299-.346 1.753ZM8.907 6.555c-.857 0-1.396.507-1.396 1.4 0 .892.533 1.411 1.396 1.4.845-.009 1.388-.437 1.396-1.4.009-.895-.538-1.4-1.396-1.4ZM5.59 5.107H3.965v5.644H5.59V5.107Z"
          />
        </svg>
      );
    /* Higgsfield: the official cursive wave script — the same mark as the
       app icon, bold black on lime (verbatim vector from higgs-icon.svg). */
    case "higgsfield":
      return (
        <svg width={18} height={10.5} viewBox="0.8 2.3 19.7 11.5" aria-hidden="true">
          <path
            d="M13.5666 7.90737L13.5559 7.80523C13.4554 6.82497 12.7309 4.9807 10.7211 4.9807C9.22965 4.9807 8.10302 6.27684 7.10874 7.41957C6.31534 8.33471 5.62793 9.11974 4.87153 9.11974C4.67049 9.10123 4.41138 9.01294 4.25279 8.81319C4.10997 8.63194 4.07298 8.39969 4.14697 8.12097C4.26326 7.67965 4.92975 7.27082 5.63308 6.83416C6.01909 6.60191 6.41586 6.35568 6.69089 6.11877C7.48428 5.4452 7.88621 4.9574 7.88621 4.17236C7.88621 3.38733 7.39437 2.99701 6.98183 2.82975C6.15675 2.49536 4.94567 2.69046 4.1735 3.27587C4.05721 3.36882 3.94077 3.45698 3.83495 3.54061C3.05747 4.14919 2.53395 4.56268 1.33333 4.24667V5.51951C2.92527 6.13741 4.26341 4.9574 4.77116 4.41393C5.16247 4.05624 5.57501 3.84717 5.88188 3.84717H5.8978C6.03531 3.85183 6.1516 3.8983 6.23635 3.98193C6.37387 4.12136 6.42678 4.28396 6.40025 4.46507C6.34203 4.84607 5.89249 5.29192 5.06741 5.77972C4.09951 6.35115 2.48119 7.3081 2.35414 8.51129C2.25893 9.37543 2.76668 10.2394 3.56007 10.5738C5.41112 11.345 6.53776 10.0164 7.73293 8.61343C8.64791 7.53103 9.51529 6.50443 10.7212 6.50443C11.8054 6.50443 12.2073 7.29412 12.2073 7.79124V7.88886L12.1015 7.90737C9.47299 8.3162 8.03964 10.481 8.03964 11.4798C8.03964 12.4785 9.00223 13.3334 10.1869 13.3334C11.5727 13.3334 13.2862 12.2928 13.5612 9.36611L13.5719 9.2593H20V7.9075L13.5666 7.90737ZM12.1332 9.40779C11.9217 11.1591 10.9009 11.9768 10.2822 11.9768C10.0018 11.9768 9.61051 11.7723 9.61051 11.3915C9.61051 10.9641 10.3351 9.668 11.964 9.28247L12.1544 9.24066L12.1332 9.40779Z"
            fill="#111111"
          />
        </svg>
      );
    /* fal: the four-lobe rosette with the punched center hole. */
    case "fal":
      return (
        <svg {...filled} fillRule="evenodd">
          <path d="M6.72 12A4.2 4.2 0 1 1 12 6.72 4.2 4.2 0 1 1 17.28 12 4.2 4.2 0 1 1 12 17.28 4.2 4.2 0 1 1 6.72 12Zm5.28-5.2a5.2 5.2 0 1 0 0 10.4 5.2 5.2 0 0 0 0-10.4Z" />
        </svg>
      );
    /* YouTube: rounded rectangle with the play triangle cut out. */
    case "youtube":
      return (
        <svg {...filled}>
          <path d="M21.4 7.2a2.6 2.6 0 0 0-1.83-1.84C17.9 4.9 12 4.9 12 4.9s-5.9 0-7.57.46A2.6 2.6 0 0 0 2.6 7.2 27.2 27.2 0 0 0 2.14 12a27.2 27.2 0 0 0 .46 4.8 2.6 2.6 0 0 0 1.83 1.84c1.67.46 7.57.46 7.57.46s5.9 0 7.57-.46a2.6 2.6 0 0 0 1.83-1.84A27.2 27.2 0 0 0 21.86 12a27.2 27.2 0 0 0-.46-4.8ZM9.94 14.87V9.13L14.98 12l-5.04 2.87Z" />
        </svg>
      );
    /* GitHub: the octocat silhouette, drawn from the widely embedded mark. */
    case "github":
      return (
        <svg {...filled} viewBox="0 0 16 16">
          <path d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27s1.36.09 2 .27c1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.01 8.01 0 0 0 16 8c0-4.42-3.58-8-8-8Z" />
        </svg>
      );
    /* Linear: the ring built from curved segments sweeping up-right. */
    case "linear":
      return (
        <svg {...filled} viewBox="0 0 24 24">
          <path d="M2.9 14.6l6.5 6.5A9.26 9.26 0 0 1 2.9 14.6Zm-.62-3.3 10.42 10.42a9.06 9.06 0 0 0 2.4-.53L2.81 8.88a9.06 9.06 0 0 0-.53 2.42Zm1.35-4.1L16.8 20.37a9.2 9.2 0 0 0 1.77-1.24L4.87 5.43a9.2 9.2 0 0 0-1.24 1.77Zm2.9-3.34L17.14 17.47A9.22 9.22 0 0 0 21.2 10.8C21.2 5.94 17.26 2 12.4 2c-2 0-3.85.64-5.37 1.72l-.5.14Z" />
        </svg>
      );
    /* Asana: three dots in a triangle — the official mark. */
    case "asana":
      return (
        <svg {...filled}>
          <circle cx="12" cy="6.2" r="3.1" />
          <circle cx="6.4" cy="16.3" r="3.1" />
          <circle cx="17.6" cy="16.3" r="3.1" />
        </svg>
      );
    /* monday.com: the layered m / board mark. */
    case "monday":
      return (
        <svg {...stroke} strokeWidth={2.2}>
          <path d="M5 18V8.5L9.5 15 14 8.5V18" fill="none" />
          <path d="M16.5 18V11.5L19.5 15.5" fill="none" />
        </svg>
      );
    /* Stripe: the official wordmark S. */
    case "stripe":
      return (
        <svg {...filled}>
          <path d="M13.976 9.15c-2.172-.806-3.356-1.426-3.356-2.409 0-.831.683-1.305 1.901-1.305 2.227 0 4.515.858 6.09 1.631l.89-5.494C18.252.975 15.697 0 12.165 0 9.667 0 7.589.654 6.104 1.872 4.56 3.147 3.757 4.992 3.757 7.218c0 4.039 2.467 5.76 6.476 7.219 2.585.92 3.445 1.574 3.445 2.583 0 .98-.84 1.545-2.354 1.545-1.875 0-4.965-.921-6.99-2.109l-.9 5.555C5.175 22.99 8.385 24 11.714 24c2.641 0 4.843-.624 6.328-1.813 1.664-1.305 2.525-3.236 2.525-5.732 0-4.128-2.524-5.851-6.594-7.305h.003z" />
        </svg>
      );
    /* Cloudflare: the two-lobe cloud. */
    case "cloudflare":
      return (
        <svg {...filled} viewBox="0 0 24 24">
          <path d="M16.9 16.3H7.2a2.9 2.9 0 0 1-1.1-.21 3.1 3.1 0 0 1-1.94-3.4 3.14 3.14 0 0 1 3.05-2.6c.24 0 .48.03.71.09a4.35 4.35 0 0 1 4.6-4.06 4.42 4.42 0 0 1 4.11 3.53 3.57 3.57 0 0 1 3.25 3.56 3.1 3.1 0 0 1-2.98 3.09Z" />
        </svg>
      );
    /* Gmail: the official M envelope silhouette. */
    case "gmail":
      return (
        <svg {...filled}>
          <path d="M24 5.457v13.909c0 .904-.732 1.636-1.636 1.636h-3.819V11.73L12 16.64l-6.545-4.91v9.273H1.636A1.636 1.636 0 0 1 0 19.366V5.457c0-2.023 2.309-3.178 3.927-1.964L5.455 4.64 12 9.548l6.545-4.91 1.528-1.145C21.69 2.28 24 3.434 24 5.457z" />
        </svg>
      );
    /* Slack: the official four-color octothorpe, verbatim press-kit paths. */
    case "slack":
      return (
        <svg width={18} height={18} viewBox="0 0 127 127" aria-hidden="true">
          <path
            d="M27.2 80c0 7.3-5.9 13.2-13.2 13.2C6.7 93.2.8 87.3.8 80c0-7.3 5.9-13.2 13.2-13.2h13.2V80zm6.6 0c0-7.3 5.9-13.2 13.2-13.2 7.3 0 13.2 5.9 13.2 13.2v33c0 7.3-5.9 13.2-13.2 13.2-7.3 0-13.2-5.9-13.2-13.2V80z"
            fill="#E01E5A"
          />
          <path
            d="M47 27c-7.3 0-13.2-5.9-13.2-13.2C33.8 6.5 39.7.6 47 .6c7.3 0 13.2 5.9 13.2 13.2V27H47zm0 6.7c7.3 0 13.2 5.9 13.2 13.2 0 7.3-5.9 13.2-13.2 13.2H13.9C6.6 60.1.7 54.2.7 46.9c0-7.3 5.9-13.2 13.2-13.2H47z"
            fill="#36C5F0"
          />
          <path
            d="M99.9 46.9c0-7.3 5.9-13.2 13.2-13.2 7.3 0 13.2 5.9 13.2 13.2 0 7.3-5.9 13.2-13.2 13.2H99.9V46.9zm-6.6 0c0 7.3-5.9 13.2-13.2 13.2-7.3 0-13.2-5.9-13.2-13.2V13.8C66.9 6.5 72.8.6 80.1.6c7.3 0 13.2 5.9 13.2 13.2v33.1z"
            fill="#2EB67D"
          />
          <path
            d="M80.1 99.8c7.3 0 13.2 5.9 13.2 13.2 0 7.3-5.9 13.2-13.2 13.2-7.3 0-13.2-5.9-13.2-13.2V99.8h13.2zm0-6.6c-7.3 0-13.2-5.9-13.2-13.2 0-7.3 5.9-13.2 13.2-13.2h33.1c7.3 0 13.2 5.9 13.2 13.2 0 7.3-5.9 13.2-13.2 13.2H80.1z"
            fill="#ECB22E"
          />
        </svg>
      );
    /* Notion: the square page with its serif N. */
    case "notion":
      return <span className="plug__glyph-letter">N</span>;
    /* Sentry: the broken arc that only closes near the top. */
    case "sentry":
      return (
        <svg {...stroke} strokeWidth={2.3}>
          <path d="M12 4 3.5 19h4.2L12 11.4l1.9 3.3a4.6 4.6 0 0 0-4.3 4.3h11L12 4Z" />
        </svg>
      );
    /* Atlassian: the two-peaks A. */
    case "atlassian":
      return (
        <svg {...filled} viewBox="0 0 24 24">
          <path d="M7.6 11.2c-.3-.35-.85-.3-1.07.1L2.05 19.6a.62.62 0 0 0 .55.9h6.6a.6.6 0 0 0 .55-.34c1.42-2.94.56-7.4-2.15-8.96ZM11.6 3.34c-2.63 4.16-2.46 8.76-.72 12.24l3.2 6.58c.1.21.31.34.55.34h6.6a.62.62 0 0 0 .55-.9L12.7 3.34a.61.61 0 0 0-1.1 0Z" />
        </svg>
      );
    /* Figma: three of its five circles — enough to read as Figma here. */
    case "figma":
      return (
        <svg {...stroke} strokeWidth={1.9}>
          <circle cx="14.5" cy="7.5" r="3.3" />
          <path d="M7.9 4.2h3.3v6.6H7.9a3.3 3.3 0 1 1 0-6.6ZM7.9 10.8h3.3v6.6H7.9a3.3 3.3 0 1 1 0-6.6Z" />
        </svg>
      );
    /* Supabase: the lightning bolt. */
    case "supabase":
      return (
        <svg {...filled}>
          <path d="M13 2 4.5 13.5H11L10 22l8.5-11.5H12L13 2Z" />
        </svg>
      );
    /* Vercel: the solid equilateral triangle. */
    case "vercel":
      return (
        <svg {...filled}>
          <path d="M12 4.5 21 19.5H3L12 4.5Z" />
        </svg>
      );
    /* PostHog: the hedgehog spike profile, simplified to its crest. */
    case "posthog":
      return (
        <svg {...stroke} strokeWidth={2}>
          <circle cx="10.5" cy="14.5" r="5" />
          <path d="M14 10.5 20 4.5M11.5 9.5 16 5M8.5 9.8 6.5 5.5" />
        </svg>
      );
    /* Zapier: the four-point orange spark. */
    case "zapier":
      return (
        <svg {...filled}>
          <path d="M12 2.5 14 9.6l7.1-2-5.1 5.4 5.1 5.4-7.1-2L12 23.5 10 16.4l-7.1 2L8 12.99 2.9 7.6l7.1 2L12 2.5Z" />
        </svg>
      );
    /* Canva: the circle with its swoosh opening. */
    case "canva":
      return (
        <svg {...stroke} strokeWidth={2}>
          <circle cx="12" cy="12" r="8.6" />
          <path d="M15.8 13.6a4.2 4.2 0 1 1-1.2-5.4" />
        </svg>
      );
    /* GitLab: the tanuki simplified to its V-and-wings silhouette. */
    case "gitlab":
      return (
        <svg {...filled}>
          <path d="m12 21.5-3.1-9.5h6.2L12 21.5ZM8.9 12 12 2.5 15.1 12H8.9ZM12 2.5 22 9.7l-1.4 1.9L12 2.5ZM12 2.5 2 9.7l1.4 1.9L12 2.5Z" />
        </svg>
      );
    /* CircleCI: the ring around the dot. */
    case "circleci":
      return (
        <svg {...stroke} strokeWidth={2.3}>
          <circle cx="12" cy="12" r="7" />
          <circle cx="12" cy="12" r="2.6" fill="currentColor" stroke="none" />
        </svg>
      );
    /* PostgreSQL: the elephant head with its trunk curling down. */
    case "postgres":
      return (
        <svg {...stroke} strokeWidth={2.3}>
          <circle cx="13" cy="10.6" r="6.4" fill="currentColor" stroke="none" />
          <path d="M8.8 9.2C6.5 10.1 5.3 12.4 5.9 15c.5 2 2.1 3.5 4.1 3.8" fill="none" />
        </svg>
      );
    /* DeepWiki: the open book. */
    case "deepwiki":
      return (
        <svg {...stroke} strokeWidth={1.9}>
          <path d="M12 6.4C10 4.9 7.4 4.2 4.2 4.2v13.4c3.2 0 5.8.7 7.8 2.2 2-1.5 4.6-2.2 7.8-2.2V4.2c-3.2 0-5.8.7-7.8 2.2Z" />
          <path d="M12 6.4v13.4" />
        </svg>
      );
    /* Context7: concentric arcs forming a C. */
    case "context7":
      return (
        <svg {...stroke} strokeWidth={2.1}>
          <path d="M16.6 6.2a7.6 7.6 0 1 0 0 11.6" />
          <path d="M16.2 9.4a3.4 3.4 0 1 0 0 5.2" />
        </svg>
      );
    case "linkedin":
      return <span className="plug__glyph-letter">in</span>;
    /* Instagram: the camera outline, lens and flash dot. */
    case "instagram":
      return (
        <svg {...stroke} strokeWidth={1.9}>
          <rect x="3.6" y="3.6" width="16.8" height="16.8" rx="4.6" />
          <circle cx="12" cy="12" r="4.1" />
          <circle cx="17.1" cy="6.9" r="1.15" fill="currentColor" stroke="none" />
        </svg>
      );
    /* TikTok: the eighth note with its flag. */
    case "tiktok":
      return (
        <svg {...filled}>
          <path d="M14.5 3c.4 2.7 2.1 4.4 4.8 4.7v3.1c-1.8 0-3.4-.55-4.8-1.5v6.2a5.9 5.9 0 1 1-5.9-5.9c.34 0 .68.03 1 .09v3.21a2.8 2.8 0 1 0 1.9 2.65V3h3Z" />
        </svg>
      );
    /* Reddit: the snoo — oval head, ears, antenna, eyes and grin. */
    case "reddit":
      return (
        <svg {...stroke} strokeWidth={1.9}>
          <ellipse cx="12" cy="13.8" rx="8" ry="5.4" />
          <circle cx="3.4" cy="11.4" r="1.7" />
          <circle cx="20.6" cy="11.4" r="1.7" />
          <path d="M12 8.5 13.8 4.4" />
          <circle cx="14.6" cy="3.5" r="1.4" />
          <circle cx="9.2" cy="13.4" r="1.25" fill="currentColor" stroke="none" />
          <circle cx="14.8" cy="13.4" r="1.25" fill="currentColor" stroke="none" />
          <path d="M8.9 16.2c1.9 1.6 4.3 1.6 6.2 0" />
        </svg>
      );
    /* Discord: Clyde's silhouette punched with its two round eyes. */
    case "discord":
      return (
        <svg {...filled} fillRule="evenodd">
          <path d="M9.1 4.9c1.9-.35 3.9-.35 5.8 0 .34.06.64.26.83.55 2.53 3.72 3.54 7.66 3.15 11.85-.05.51-.45.91-.96 1-1.55.28-3.1.41-4.27.43l-.9-1.78a10.9 10.9 0 0 1-2.5 0l-.9 1.78c-1.17-.02-2.72-.15-4.27-.43a1.08 1.08 0 0 1-.96-1C3.73 13.11 4.74 9.17 7.27 5.45c.19-.29.49-.49.83-.55Zm-.2 8.46a1.63 1.63 0 1 0 0-3.26 1.63 1.63 0 0 0 0 3.26Zm6.2 0a1.63 1.63 0 1 0 0-3.26 1.63 1.63 0 0 0 0 3.26Z" />
        </svg>
      );
    /* WordPress: the ringed W. */
    case "wordpress":
      return (
        <svg {...stroke} strokeWidth={1.8}>
          <circle cx="12" cy="12" r="8.7" />
          <path d="m6.7 9.2 2.5 7.4 2.8-7.7 2.8 7.7 2.5-7.4" />
        </svg>
      );
    /* Shopify: the shopping bag with its handle. */
    case "shopify":
      return (
        <svg {...stroke} strokeWidth={1.9}>
          <path d="M6.7 8.6h10.6l-.85 10.9A1.7 1.7 0 0 1 14.75 21H9.25a1.7 1.7 0 0 1-1.7-1.5L6.7 8.6Z" />
          <path d="M9.4 8.4V6.9a2.6 2.6 0 0 1 5.2 0v1.5" />
        </svg>
      );
    /* Mailchimp: the chimp face — ears, eyes and smile inside the head. */
    case "mailchimp":
      return (
        <svg {...stroke} strokeWidth={1.9}>
          <circle cx="4.6" cy="11.6" r="1.9" />
          <circle cx="19.4" cy="11.6" r="1.9" />
          <circle cx="12" cy="12.6" r="6.9" />
          <circle cx="9.5" cy="11.4" r="1.05" fill="currentColor" stroke="none" />
          <circle cx="14.5" cy="11.4" r="1.05" fill="currentColor" stroke="none" />
          <path d="M9.1 15c1.8 1.5 4 1.5 5.8 0" />
        </svg>
      );
    /* Klaviyo: the bold geometric K. */
    case "klaviyo":
      return (
        <svg {...filled}>
          <path d="M6 4h3.1v6.3L14.6 4h4L11.7 12l6.9 8h-4.1L9.1 13.6V20H6Z" />
        </svg>
      );
    /* HubSpot: the sprocket — hub circle with three dotted arms. */
    case "hubspot":
      return (
        <svg {...stroke} strokeWidth={2}>
          <circle cx="10.4" cy="14.2" r="4.7" />
          <path d="m13.7 10.9 3.6-4.2M6.5 10.3 5 8.6M15.1 14.2h3.3" fill="none" />
          <circle cx="18.1" cy="5.7" r="1.5" fill="currentColor" stroke="none" />
          <circle cx="4.4" cy="7.8" r="1.2" fill="currentColor" stroke="none" />
          <circle cx="19.7" cy="14.2" r="1.2" fill="currentColor" stroke="none" />
        </svg>
      );
    /* Intercom: the messenger bubble with the smile arc. */
    case "intercom":
      return (
        <svg {...stroke} strokeWidth={2}>
          <path d="M5.2 6.4h13.6a1.8 1.8 0 0 1 1.8 1.8v7.2a1.8 1.8 0 0 1-1.8 1.8H9.4L5 20.2V8.2a1.8 1.8 0 0 1 0.2-1.8Z" />
          <path d="M8.2 11.2v2.4M12 10v3.6M15.8 11.2v2.4" fill="none" />
        </svg>
      );
    /* Buffer: the stack — solid diamond over two bands. */
    case "buffer":
      return (
        <svg {...stroke} strokeWidth={2.2}>
          <path
            d="M12 3.2 20.2 7 12 10.8 3.8 7 12 3.2Z"
            fill="currentColor"
            stroke="none"
          />
          <path d="m4.6 12.1 7.4 3.5 7.4-3.5M4.6 16.3 12 19.8l7.4-3.5" fill="none" />
        </svg>
      );
    /* Semrush: the open orbit around an offset dot. */
    case "semrush":
      return (
        <svg {...stroke} strokeWidth={2.8}>
          <path d="M19.6 9.1A8.2 8.2 0 1 0 20.2 12" fill="none" />
          <circle cx="12.6" cy="11.4" r="2.5" fill="currentColor" stroke="none" />
        </svg>
      );
    /* Ahrefs: the sharp angular A. */
    case "ahrefs":
      return (
        <svg {...filled}>
          <path d="M12 3.6 20.9 20.4h-4.9L12 13.4l-4 7H3.1L12 3.6Z" />
        </svg>
      );
    /* Google Drive: the official three-color triangular mark. */
    case "google-drive":
      return (
        <svg {...filled}>
          <path fill="#188038" d="M9 2h6l-3 6-3-6Z" />
          <path fill="#34A853" d="M9 2 1 15h7l4-7-3-6Z" />
          <path fill="#FBBC04" d="m15 2 8 13h-7l-4-7 3-6Z" />
          <path fill="#1967D2" d="M1 15h7l-4 6-3-6Z" />
          <path fill="#4285F4" d="M8 15h8l4 6H4l4-6Z" />
          <path fill="#EA4335" d="M16 15h7l-3 6-4-6Z" />
        </svg>
      );
    /* Box: the open cube / folder silhouette. */
    case "box":
      return (
        <svg {...stroke} strokeWidth={2}>
          <path d="M4.5 8.2 12 4.5l7.5 3.7v7.6L12 19.5 4.5 15.8V8.2Z" />
          <path d="M4.5 8.2 12 12l7.5-3.8M12 12v7.5" fill="none" />
        </svg>
      );
    /* Workday: the W mark. */
    case "workday":
      return (
        <svg {...stroke} strokeWidth={2.2}>
          <path d="M3.8 6.2 7.2 17.8 12 9.4l4.8 8.4 3.4-11.6" fill="none" />
        </svg>
      );
    /* Airtable: the three-face fan — kite top, twin base panels. */
    case "airtable":
      return (
        <svg {...filled}>
          <path d="m12 3.8 9.2 3.6L12 11 2.8 7.4 12 3.8ZM2.8 9v7.2l8.4 3.6v-7.2L2.8 9Zm18.4 0-8.4 3.6v7.2l8.4-3.6V9Z" />
        </svg>
      );
    /* Google Analytics: the ascending signal bars. */
    case "google-analytics":
      return (
        <svg {...filled}>
          <circle cx="4.9" cy="18.6" r="2.5" />
          <rect x="9.4" y="11" width="5" height="10.1" rx="2.5" />
          <rect x="16.4" y="3.4" width="5" height="17.7" rx="2.5" />
        </svg>
      );
    /* Search Console: the lens with a keyed center. */
    case "search-console":
      return (
        <svg {...stroke} strokeWidth={2}>
          <circle cx="10.3" cy="10.3" r="6.4" />
          <path d="m15.2 15.2 5.3 5.3" fill="none" />
          <circle cx="10.3" cy="10.3" r="1.5" fill="currentColor" stroke="none" />
        </svg>
      );
    case "exa":
      return <span className="plug__glyph-letter">exa</span>;
    /* ElevenLabs: the twin bars. */
    case "elevenlabs":
      return (
        <svg {...filled}>
          <path d="M7 4h3.6v16H7zM13.4 4H17v16h-3.6z" />
        </svg>
      );
    /* Brave: the faceted shield with its brow chevron cut out. */
    case "brave-search":
      return (
        <svg {...filled} fillRule="evenodd">
          <path d="m12 2.8 3.1 1.5 3.4-.5 2.3 3.9-1.1 2.7.9 3-3.4 3.4-2.4 3.4H9.2l-2.4-3.4-3.4-3.4.9-3-1.1-2.7 2.3-3.9 3.4.5L12 2.8Zm-2.8 7.2 2.8 2.6 2.8-2.6-1.5-1.4h-2.6l-1.5 1.4Z" />
        </svg>
      );
    default:
      return null;
  }
}

function Tile({ entry }: { entry: PluginEntry }) {
  const colors =
    BRAND_COLORS[entry.id] ?? {
      bg: `hsl(${tileHue(entry.id)} 45% 20%)`,
      fg: `hsl(${tileHue(entry.id)} 80% 78%)`,
    };
  const glyph = BrandGlyph({ id: entry.id });
  return (
    <span
      className="plug__tile"
      style={{ backgroundColor: colors.bg, color: colors.fg }}
      aria-hidden="true"
    >
      {glyph ?? entry.displayName.charAt(0).toUpperCase()}
    </span>
  );
}

/**
 * The connect experience is decided by Rust's audited per-provider flow —
 * never by the shape of the entry. One-click sign-in providers show no
 * fields at all; Google/HubSpot ask only for their own OAuth client;
 * paste-key providers name exactly one secret and where it comes from;
 * PostgreSQL gets its own database form; free services simply enable; and
 * vendors without a hosted server say so plainly in the advanced path.
 */
function SetupSteps({ entry }: { entry: PluginEntry }) {
  if (entry.setupSteps.length === 0) return null;
  return (
    <div className="plug__perms">
      <p className="plug__detail-label">Setup</p>
      <ol className="plug__steps">
        {entry.setupSteps.map((step) => (
          <li key={step}>{step}</li>
        ))}
      </ol>
    </div>
  );
}

function AuthorizeConnect({
  entry,
  busy,
  oauthConfig,
  onStartOAuth,
}: {
  entry: PluginEntry;
  busy: boolean;
  oauthConfig: OAuthConfigView | null;
  onStartOAuth: () => void;
}) {
  // The scopes FlagForge AI will actually request, when the config already knows them.
  const scopes = oauthConfig?.scopes ?? [];
  // A redirect URI the provider may ask the user to register on their own
  // OAuth client (Google Workspace, HubSpot, and the like).
  const redirectUri = oauthConfig?.redirectUri ?? null;

  return (
    <div className="plug__connect">
      <p className="plug__card-line">
        FlagForge AI opens {entry.displayName}&apos;s sign-in page in your
        browser. Approve it there, and the grant is stored in your OS secure credential store —
        FlagForge AI never sees or stores your {entry.displayName} password.
      </p>
      {scopes.length > 0 ? (
        <div className="plug__perms">
          <p className="plug__detail-label">FlagForge AI will request</p>
          <ul>
            {scopes.map((scope) => (
              <li key={scope}>
                <code>{scope}</code>
              </li>
            ))}
          </ul>
        </div>
      ) : entry.permissions.length > 0 ? (
        <div className="plug__perms">
          <p className="plug__detail-label">FlagForge AI will request</p>
          <ul>
            {entry.permissions.map((permission) => (
              <li key={permission}>{permission}</li>
            ))}
          </ul>
        </div>
      ) : null}
      {redirectUri ? (
        <p className="plug__card-line muted">
          If your OAuth client asks for a redirect URI, register{" "}
          <code>{redirectUri}</code>.
        </p>
      ) : null}
      <div className="plug__actions">
        <Button disabled={busy} onClick={onStartOAuth}>
          {busy ? "Opening authorize page…" : "Authenticate"}
        </Button>
        {entry.documentationUrl ? (
          <Button
            variant="ghost"
            onClick={() => void openDocumentation(entry.documentationUrl)}
          >
            Docs
          </Button>
        ) : null}
      </div>
    </div>
  );
}

/** The user's own registered OAuth client — Google Workspace, HubSpot. */
function OauthClientConnect({
  entry,
  storeAvailable,
  busy,
  oauthConfig,
  onConnect,
}: {
  entry: PluginEntry;
  storeAvailable: boolean;
  busy: boolean;
  /** Carries the redirect URI this provider may ask the user to register. */
  oauthConfig: OAuthConfigView | null;
  onConnect: (clientId: string, clientSecret: string) => void;
}) {
  const [clientId, setClientId] = useState("");
  const [clientSecret, setClientSecret] = useState("");
  const redirectUri = oauthConfig?.redirectUri ?? null;

  return (
    <div className="plug__connect">
      <p className="plug__card-line">
        {entry.displayName} signs you in through its own page, using an OAuth
        client you register once. FlagForge AI keeps both parts in your OS
        secure credential store, then opens the sign-in the moment you save them.
      </p>
      <SetupSteps entry={entry} />
      {redirectUri ? (
        <p className="plug__card-line muted">
          If your OAuth client asks for a redirect URI, register{" "}
          <code>{redirectUri}</code>.
        </p>
      ) : null}
      {storeAvailable ? (
        <>
          <label className="plug__field">
            <span>OAuth client ID</span>
            <input
              type="text"
              className="task__input"
              autoComplete="off"
              value={clientId}
              onChange={(event) => setClientId(event.currentTarget.value)}
            />
          </label>
          <label className="plug__field">
            <span>OAuth client secret</span>
            <input
              type="password"
              className="task__input"
              autoComplete="off"
              value={clientSecret}
              onChange={(event) => setClientSecret(event.currentTarget.value)}
            />
          </label>
        </>
      ) : (
        <p className="muted">
          Connecting needs secure storage, which is unavailable. FlagForge AI
          never falls back to plain text.
        </p>
      )}
      <div className="plug__actions">
        <Button
          disabled={
            busy ||
            !storeAvailable ||
            clientId.trim().length === 0 ||
            clientSecret.trim().length === 0
          }
          onClick={() =>
            onConnect(clientId.trim(), clientSecret.trim())
          }
        >
          {busy ? "Connecting…" : `Save & continue to ${entry.displayName}`}
        </Button>
        {entry.documentationUrl ? (
          <Button
            variant="ghost"
            onClick={() => void openDocumentation(entry.documentationUrl)}
          >
            Docs
          </Button>
        ) : null}
      </div>
    </div>
  );
}

function PasteKeyConnect({
  entry,
  storeAvailable,
  busy,
  onConnect,
}: {
  entry: PluginEntry;
  storeAvailable: boolean;
  busy: boolean;
  onConnect: (secret: string) => void;
}) {
  const [secret, setSecret] = useState("");
  const label = entry.keyLabel ?? "Access token";

  return (
    <div className="plug__connect">
      {storeAvailable ? (
        <label className="plug__field">
          <span>{label}</span>
          <input
            type="password"
            className="task__input"
            placeholder={`Paste your ${label.toLowerCase()}`}
            autoComplete="off"
            value={secret}
            onChange={(event) => setSecret(event.currentTarget.value)}
          />
          {entry.keyUrl ? (
            <a
              className="plug__key-link"
              href="#"
              onClick={(event) => {
                event.preventDefault();
                void openDocumentation(entry.keyUrl!);
              }}
            >
              Create one in {entry.displayName}&apos;s dashboard ↗
            </a>
          ) : null}
        </label>
      ) : (
        <p className="muted">
          Connecting needs secure storage, which is unavailable. FlagForge AI
          never falls back to plain text.
        </p>
      )}
      <div className="plug__actions">
        <Button
          disabled={busy || !storeAvailable || secret.trim().length === 0}
          onClick={() => onConnect(secret.trim())}
        >
          {busy ? "Connecting…" : `Connect ${entry.displayName}`}
        </Button>
        {entry.documentationUrl ? (
          <Button
            variant="ghost"
            onClick={() => void openDocumentation(entry.documentationUrl)}
          >
            Docs
          </Button>
        ) : null}
      </div>
    </div>
  );
}

const SSL_MODES = [
  ["require", "Require TLS"],
  ["prefer", "Prefer TLS"],
  ["disable", "No TLS"],
] as const;

/** A real database connection form — never forced through anything else. */
function DatabaseConnect({
  entry,
  storeAvailable,
  busy,
  onConnect,
}: {
  entry: PluginEntry;
  storeAvailable: boolean;
  busy: boolean;
  onConnect: (credentials: DatabaseCredentialsInput) => void;
}) {
  const [host, setHost] = useState("localhost");
  const [port, setPort] = useState("5432");
  const [database, setDatabase] = useState("");
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [sslMode, setSslMode] = useState<"disable" | "prefer" | "require">(
    "prefer",
  );

  const portNumber = Number.parseInt(port, 10);
  const valid =
    host.trim().length > 0 &&
    Number.isInteger(portNumber) &&
    portNumber >= 1 &&
    portNumber <= 65535 &&
    database.trim().length > 0 &&
    username.trim().length > 0 &&
    password.length > 0;

  return (
    <div className="plug__connect">
      <p className="plug__card-line">
        This is a direct database connection, not an account sign-in. The
        assembled connection string goes straight into your OS secure credential store and
        is handed only to the database server at launch.
      </p>
      {storeAvailable ? (
        <>
          <div className="plug__db-grid">
            <label className="plug__field">
              <span>Host</span>
              <input
                type="text"
                className="task__input"
                value={host}
                onChange={(event) => setHost(event.currentTarget.value)}
              />
            </label>
            <label className="plug__field">
              <span>Port</span>
              <input
                type="number"
                min={1}
                max={65535}
                className="task__input"
                value={port}
                onChange={(event) => setPort(event.currentTarget.value)}
              />
            </label>
          </div>
          <label className="plug__field">
            <span>Database</span>
            <input
              type="text"
              className="task__input"
              value={database}
              onChange={(event) => setDatabase(event.currentTarget.value)}
            />
          </label>
          <div className="plug__db-grid">
            <label className="plug__field">
              <span>Username</span>
              <input
                type="text"
                className="task__input"
                autoComplete="off"
                value={username}
                onChange={(event) => setUsername(event.currentTarget.value)}
              />
            </label>
            <label className="plug__field">
              <span>Password</span>
              <input
                type="password"
                className="task__input"
                autoComplete="new-password"
                value={password}
                onChange={(event) => setPassword(event.currentTarget.value)}
              />
            </label>
          </div>
          <div className="plug__segmented" role="radiogroup" aria-label="TLS">
            {SSL_MODES.map(([value, label]) => (
              <button
                key={value}
                type="button"
                role="radio"
                aria-checked={sslMode === value}
                data-selected={sslMode === value}
                onClick={() => setSslMode(value)}
              >
                {label}
              </button>
            ))}
          </div>
        </>
      ) : (
        <p className="muted">
          Connecting needs secure storage, which is unavailable. FlagForge AI
          never falls back to plain text.
        </p>
      )}
      <div className="plug__actions">
        <Button
          disabled={busy || !storeAvailable || !valid}
          onClick={() =>
            onConnect({
              host: host.trim(),
              port: portNumber,
              database: database.trim(),
              username: username.trim(),
              password,
              sslMode,
            })
          }
        >
          {busy ? "Connecting…" : `Connect ${entry.displayName}`}
        </Button>
        {entry.documentationUrl ? (
          <Button
            variant="ghost"
            onClick={() => void openDocumentation(entry.documentationUrl)}
          >
            Docs
          </Button>
        ) : null}
      </div>
    </div>
  );
}

/** Free services enable; they never fake a connection. */
function EnableCard({
  entry,
  busy,
  onEnable,
}: {
  entry: PluginEntry;
  busy: boolean;
  onEnable: () => void;
}) {
  return (
    <div className="plug__connect">
      <p className="plug__card-line">
        ✓ Available — this connector needs no account and stores nothing.{" "}
        {entry.summary.replace(/\.\s*Free, no account\.$/, ".")}
      </p>
      <div className="plug__actions">
        <Button disabled={busy} onClick={onEnable}>
          {busy ? "Enabling…" : "Enable"}
        </Button>
        {entry.documentationUrl ? (
          <Button
            variant="ghost"
            onClick={() => void openDocumentation(entry.documentationUrl)}
          >
            Docs
          </Button>
        ) : null}
      </div>
    </div>
  );
}

/**
 * The advanced path: the vendor publishes no hosted endpoint, so the card
 * says exactly that and asks for an https URL plus the provider-named
 * credential. Shown only where the audit confirmed no better flow exists.
 */
function ConfigurableConnect({
  entry,
  storeAvailable,
  busy,
  onConnect,
}: {
  entry: PluginEntry;
  storeAvailable: boolean;
  busy: boolean;
  onConnect: (endpoint: string, secret: string) => void;
}) {
  const [endpoint, setEndpoint] = useState("");
  const [secret, setSecret] = useState("");

  return (
    <div className="plug__connect">
      <SetupSteps entry={entry} />
      <label className="plug__field">
        <span>MCP endpoint</span>
        <input
          type="url"
          className="task__input"
          placeholder="https://…"
          value={endpoint}
          onChange={(event) => setEndpoint(event.currentTarget.value)}
        />
      </label>
      {storeAvailable ? (
        <label className="plug__field">
          <span>{entry.keyLabel ?? "Access token"}</span>
          <input
            type="password"
            className="task__input"
            autoComplete="off"
            value={secret}
            onChange={(event) => setSecret(event.currentTarget.value)}
          />
          {entry.keyUrl ? (
            <a
              className="plug__key-link"
              href="#"
              onClick={(event) => {
                event.preventDefault();
                void openDocumentation(entry.keyUrl!);
              }}
            >
              Create one at {new URL(entry.keyUrl).hostname} ↗
            </a>
          ) : null}
        </label>
      ) : (
        <p className="muted">
          Connecting needs secure storage, which is unavailable. FlagForge AI
          never falls back to plain text.
        </p>
      )}
      <div className="plug__actions">
        <Button
          disabled={
            busy ||
            endpoint.trim().length === 0 ||
            !storeAvailable ||
            secret.trim().length === 0
          }
          onClick={() => onConnect(endpoint.trim(), secret.trim())}
        >
          {busy ? "Connecting…" : "Connect"}
        </Button>
        {entry.documentationUrl ? (
          <Button
            variant="ghost"
            onClick={() => void openDocumentation(entry.documentationUrl)}
          >
            Docs
          </Button>
        ) : null}
      </div>
    </div>
  );
}

/** Dispatches to the one card shape this provider's audit calls for. */
function ConnectForm({
  entry,
  storeAvailable,
  busy,
  oauthConfig,
  onStartOAuth,
  onConnect,
}: {
  entry: PluginEntry;
  storeAvailable: boolean;
  busy: boolean;
  /** ProofStack-owned OAuth metadata when the environment has it; null until
   * the lookup resolves or for providers that never offer it. */
  oauthConfig: OAuthConfigView | null;
  /** Runs the official authorization-code flow for this provider. */
  onStartOAuth: () => void;
  onConnect: (input: ConnectInvocation) => void;
}) {
  switch (entry.flow) {
    case "authorize":
      return (
        <AuthorizeConnect
          entry={entry}
          busy={busy}
          oauthConfig={oauthConfig}
          onStartOAuth={onStartOAuth}
        />
      );
    case "oauthClient":
      return (
        <OauthClientConnect
          entry={entry}
          storeAvailable={storeAvailable}
          busy={busy}
          oauthConfig={oauthConfig}
          onConnect={(clientId, clientSecret) =>
            onConnect({ kind: "oauthClient", clientId, clientSecret })
          }
        />
      );
    case "database":
      return (
        <DatabaseConnect
          entry={entry}
          storeAvailable={storeAvailable}
          busy={busy}
          onConnect={(credentials) => onConnect({ kind: "database", credentials })}
        />
      );
    case "enable":
      return (
        <EnableCard
          entry={entry}
          busy={busy}
          onEnable={() => onConnect({ kind: "plain" })}
        />
      );
    case "configurable":
      return (
        <ConfigurableConnect
          entry={entry}
          storeAvailable={storeAvailable}
          busy={busy}
          onConnect={(endpoint, secret) =>
            onConnect({ kind: "withEndpoint", endpoint, secret })
          }
        />
      );
    default:
      return (
        <PasteKeyConnect
          entry={entry}
          storeAvailable={storeAvailable}
          busy={busy}
          onConnect={(secret) => onConnect({ kind: "withSecret", secret })}
        />
      );
  }
}

/** What one connect invocation carries, per flow. */
export type ConnectInvocation =
  | { kind: "plain" }
  | { kind: "withSecret"; secret: string }
  | { kind: "withEndpoint"; endpoint: string; secret: string }
  | { kind: "oauthClient"; clientId: string; clientSecret: string }
  | { kind: "database"; credentials: DatabaseCredentialsInput };

/** One connected row's detail: status, app-wide reach, and actions. */
function ConnectedDetail({
  view,
  entry,
  capableAgents,
  busy,
  testNote,
  onDisconnect,
  onReconnect,
  onTest,
}: {
  view: PluginsView;
  entry: PluginEntry;
  capableAgents: RuntimeDetection[];
  busy: boolean;
  /** The outcome of the last explicit connection test for this row, if any. */
  testNote: { pluginId: string; ok: boolean; message: string } | null;
  onDisconnect: () => void;
  /** Re-opens this provider's connect card (legacy credentials, errors). */
  onReconnect: () => void;
  /** Checks the live connection against the provider's real endpoint. */
  onTest: () => void;
}) {
  const connection = view.connections.find(
    (candidate) => candidate.pluginId === entry.id,
  );
  const status = connection?.status ?? "connected";

  return (
    <div className="plug__detail">
      {status !== "connected" ? (
        <div
          className={`plug__banner plug__banner--${
            status === "error" ? "error" : "warn"
          }`}
          role="status"
        >
          <p>
            {status === "reauthorizationRequired"
              ? `Legacy authentication detected. ${entry.displayName} now signs in through its own page.`
              : `FlagForge AI can't reach this ${entry.displayName} credential.`}
          </p>
          <Button variant="secondary" disabled={busy} onClick={onReconnect}>
            {busy ? "Connecting…" : "Reconnect"}
          </Button>
        </div>
      ) : null}

      {capableAgents.length === 0 ? (
        <p className="muted">
          No installed agent loads plugins yet. This connection will become
          available automatically when an MCP-capable agent is detected.
        </p>
      ) : (
        <>
          <p className="plug__detail-label">Available to every supported agent</p>
          <div className="plug__agents">
            {capableAgents.map((agent) => (
              <span key={agent.runtimeId} className="plug__agent">
                <AgentIcon iconKey={agent.iconKey} size={14} colored />
                {agent.displayName}
              </span>
            ))}
          </div>
        </>
      )}

      {connection && !connection.authKind.startsWith("oauth") ? (
        <p className="muted">
          Credential saved
          {connection.lastFourCharacters
            ? ` (…${connection.lastFourCharacters})`
            : ""}
          . Connecting again replaces it; disconnecting removes it.
        </p>
      ) : (
        <p className="muted">
          Signed in through {entry.displayName}&apos;s page. The grant is stored
          in your OS secure credential store and handed to supported agents when they launch.
        </p>
      )}

      {testNote ? (
        <p
          className={testNote.ok ? "plug__testnote" : "plug__testnote plug__testnote--error"}
          role="status"
        >
          {testNote.message}
        </p>
      ) : null}

      <div className="plug__actions">
        {entry.transport ? (
          <Button variant="secondary" disabled={busy} onClick={onTest}>
            {busy ? "Testing…" : "Test connection"}
          </Button>
        ) : null}
        {entry.documentationUrl ? (
          <Button
            variant="ghost"
            onClick={() => void openDocumentation(entry.documentationUrl)}
          >
            Documentation
          </Button>
        ) : null}
        <Button variant="ghost" disabled={busy} onClick={onDisconnect}>
          Disconnect
        </Button>
      </div>
    </div>
  );
}

/** The row's right-hand pill: one honest word per state. */
function StatusPill({
  status,
  busy,
  expanded,
  onToggle,
}: {
  status: ConnectionStatus;
  busy: boolean;
  expanded: boolean;
  onToggle: () => void;
}) {
  return (
    <button
      type="button"
      className="plug__pill"
      data-state={status}
      data-expanded={expanded}
      aria-expanded={expanded}
      onClick={onToggle}
    >
      <span className="plug__dot" aria-hidden="true" />
      {busy
        ? "Connecting…"
        : {
            connected: "Connected",
            expired: "Expired",
            reauthorizationRequired: "Reconnect needed",
            error: "Connection failed",
          }[status]}
    </button>
  );
}

function AddServerForm({
  busy,
  onAdd,
  onCancel,
}: {
  busy: boolean;
  onAdd: (input: CustomPluginInput) => void;
  onCancel: () => void;
}) {
  const [name, setName] = useState("");
  const [summary, setSummary] = useState("");
  const [transport, setTransport] = useState<"remote" | "stdio">("remote");
  const [auth, setAuth] = useState<"oauth" | "bearer" | "none">("oauth");
  const [url, setUrl] = useState("");
  const [commandText, setCommandText] = useState("");
  const [secret, setSecret] = useState("");

  const command = commandText.trim().split(/\s+/).filter(Boolean);
  const needsSecret = auth === "bearer";

  // A local command has no sign-in page of its own: it always needs its
  // environment value up front, so the OAuth choice only exists for hosted.
  useEffect(() => {
    if (transport === "stdio") setAuth("bearer");
  }, [transport]);

  return (
    <div className="plug__add-form">
      <header className="plug__form-head">
        <h3 className="plug__name">New MCP server</h3>
        <p className="plug__summary">
          Added on this machine only — never published to the catalog.
        </p>
      </header>

      <label className="plug__field">
        <span>Name</span>
        <input
          type="text"
          className="task__input"
          value={name}
          onChange={(event) => setName(event.currentTarget.value)}
        />
      </label>

      <label className="plug__field">
        <span>What it does</span>
        <input
          type="text"
          className="task__input"
          placeholder="One line, shown only in this screen"
          value={summary}
          onChange={(event) => setSummary(event.currentTarget.value)}
        />
      </label>

      <div className="plug__field">
        <span>Transport</span>
        <div
          className="plug__segmented"
          role="radiogroup"
          aria-label="Transport"
        >
          <button
            type="button"
            role="radio"
            aria-checked={transport === "remote"}
            data-selected={transport === "remote"}
            onClick={() => setTransport("remote")}
          >
            Hosted URL
          </button>
          <button
            type="button"
            role="radio"
            aria-checked={transport === "stdio"}
            data-selected={transport === "stdio"}
            onClick={() => setTransport("stdio")}
          >
            Local command
          </button>
        </div>
      </div>

      {transport === "remote" ? (
        <label className="plug__field">
          <span>Endpoint</span>
          <input
            type="url"
            className="task__input"
            placeholder="https://…"
            value={url}
            onChange={(event) => setUrl(event.currentTarget.value)}
          />
        </label>
      ) : (
        <label className="plug__field">
          <span>Command to run</span>
          <input
            type="text"
            className="task__input"
            placeholder="npx -y some-mcp-server"
            value={commandText}
            onChange={(event) => setCommandText(event.currentTarget.value)}
          />
        </label>
      )}

      <div className="plug__field">
        <span>Authentication</span>
        <div
          className="plug__segmented"
          role="radiogroup"
          aria-label="Authentication"
        >
          {(transport === "remote"
            ? ([
                ["oauth", "Sign-in (OAuth)"],
                ["bearer", "Bearer token"],
                ["none", "No auth"],
              ] as const)
            : ([
                ["bearer", "Bearer token"],
                ["none", "None"],
              ] as const)
          ).map(([value, label]) => (
            <button
              key={value}
              type="button"
              role="radio"
              aria-checked={auth === value}
              data-selected={auth === value}
              onClick={() => setAuth(value)}
            >
              {label}
            </button>
          ))}
        </div>
      </div>

      {needsSecret ? (
        <label className="plug__field">
          <span>{transport === "stdio" ? "Environment value" : "Token"}</span>
          <input
            type="password"
            className="task__input"
            value={secret}
            onChange={(event) => setSecret(event.currentTarget.value)}
          />
        </label>
      ) : null}

      <p className="plug__hint">
        Sign-in servers authenticate through their own page on first use —
        nothing is stored here. Bearer tokens go to your OS secure credential
        store.
      </p>

      <div className="plug__actions">
        <Button
          disabled={
            busy ||
            name.trim().length === 0 ||
            (transport === "remote"
              ? url.trim().length === 0
              : command.length === 0) ||
            (needsSecret && secret.trim().length === 0)
          }
          onClick={() =>
            onAdd({
              displayName: name.trim(),
              summary: summary.trim(),
              transport:
                transport === "remote"
                  ? { kind: "remote", url: url.trim() }
                  : { kind: "stdio", command },
              headerName: needsSecret ? "Authorization" : null,
              secret: needsSecret ? secret.trim() : null,
            })
          }
        >
          Add server
        </Button>
        <Button variant="ghost" onClick={onCancel}>
          Cancel
        </Button>
      </div>
    </div>
  );
}

/** The renderer's view of one in-flight ProofStack-owned OAuth flow. Mirrors
 * the native state machine but carries no secret — only which step it is on. */
type OAuthUIFlow = {
  providerId: string;
  displayName: string;
  phase:
    | { kind: "starting" }
    | { kind: "waiting"; authorizationUrl: string; expiresAt: number }
    | { kind: "failed"; error: string };
};

/** Shown in place of the connect card while an official sign-in is in flight
 * or has just failed. Never pretends a connection that has not happened. */
function OAuthFlowCard({
  flow,
  busy,
  onRetry,
  onCancel,
  onReopen,
}: {
  flow: OAuthUIFlow;
  busy: boolean;
  onRetry: () => void;
  onCancel: () => void;
  onReopen: () => void;
}) {
  return (
    <div className="plug__connect">
      {flow.phase.kind === "failed" ? (
        <>
          <p className="plug__card-line" role="alert">
            {flow.phase.error}
          </p>
          <div className="plug__actions">
            <Button disabled={busy} onClick={onRetry}>
              Try again
            </Button>
          </div>
        </>
      ) : (
        <>
          <p className="plug__card-line" role="status">
            {flow.phase.kind === "starting"
              ? `Starting the ${flow.displayName} sign-in…`
              : waitingLine(flow.displayName)}
          </p>
          <p className="plug__card-line muted">
            {flow.phase.kind === "starting"
              ? "Opening the provider's authorize page in your browser…"
              : "Approve access on the authorize page, then return here. If the page did not open, use Reopen sign-in page. This screen updates automatically when you return."}
          </p>
          <div className="plug__actions">
            {flow.phase.kind === "waiting" ? (
              <Button variant="secondary" disabled={busy} onClick={onReopen}>
                Reopen sign-in page
              </Button>
            ) : null}
            <Button variant="ghost" disabled={busy} onClick={onCancel}>
              Cancel
            </Button>
          </div>
        </>
      )}
    </div>
  );
}

export function PluginsPanel({
  runtimes,
  loading,
  error,
  onRefreshRuntimes,
  heading = true,
}: {
  /** Fresh detection after every change, so enablement never goes stale. */
  runtimes: RuntimeDetection[];
  loading: boolean;
  error: string | null;
  onRefreshRuntimes: () => void;
  /** False where the page already names this section, so the title is not
   * printed twice — the settings screen does. */
  heading?: boolean;
}) {
  const [view, setView] = useState<PluginsView | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [expandedId, setExpandedId] = useState<string | null>(null);
  /** A connected row re-showing its connect card (legacy credentials). */
  const [reconnectId, setReconnectId] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [adding, setAdding] = useState(false);
  /** The outcome of the last explicit "Test connection" for one row. */
  const [testNote, setTestNote] = useState<{
    pluginId: string;
    ok: boolean;
    message: string;
  } | null>(null);

  /* --- ProofStack-owned provider OAuth ---
   * One flow at a time, mirroring the native layer. The renderer only ever
   * sees which step the flow is on; the code/tokens never leave Rust. */
  const [oauthConfigs, setOauthConfigs] = useState<Record<string, OAuthConfigView>>({});
  const [oauthFlow, setOauthFlow] = useState<OAuthUIFlow | null>(null);
  // A stable handle so callbacks and the poll loop can read the current flow
  // without re-subscribing on every step.
  const oauthFlowRef = useRef<OAuthUIFlow | null>(null);
  const oauthStartInFlightRef = useRef(false);
  useEffect(() => {
    oauthFlowRef.current = oauthFlow;
  }, [oauthFlow]);

  useEffect(() => {
    pluginState()
      .then(setView)
      .catch((cause: unknown) => setLoadError(errorMessage(cause)));
  }, []);

  // Ask the native layer, once, which providers FlagForge AI can run OAuth for.
  // Both `authorize` and `oauthClient` flows sign in through it; the lookup
  // also yields the redirect URI a user-owned client may need to register.
  useEffect(() => {
    if (!view) return;
    const oauthIds = view.entries
      .filter(
        (entry) => entry.flow === "authorize" || entry.flow === "oauthClient",
      )
      .map((entry) => entry.id);
    if (oauthIds.length === 0) return;
    let stale = false;
    Promise.all(
      oauthIds.map((id) =>
        providerOAuthConfig(id)
          .then((config) => [id, config] as const)
          .catch(() => null),
      ),
    ).then((results) => {
      if (stale) return;
      const next: Record<string, OAuthConfigView> = {};
      for (const result of results) {
        if (result) next[result[0]] = result[1];
      }
      setOauthConfigs(next);
    });
    return () => {
      stale = true;
    };
  }, [view]);

  /** Begins one official authorization and opens the provider's page. */
  const startOAuth = useCallback(async (entry: PluginEntry) => {
    const active = oauthFlowRef.current;
    if (oauthStartInFlightRef.current) return;
    if (active && active.phase.kind !== "failed") {
      if (active.providerId === entry.id) {
        if (active.phase.kind === "waiting") {
          await reopenProviderOAuth(entry.id).catch((cause: unknown) => {
            setActionError(errorMessage(cause));
          });
        }
        return;
      }
      await cancelProviderOAuth(active.providerId).catch(() => undefined);
      setOauthFlow(null);
    }
    oauthStartInFlightRef.current = true;
    setBusyId(entry.id);
    setActionError(null);
    setOauthFlow({
      providerId: entry.id,
      displayName: entry.displayName,
      phase: { kind: "starting" },
    });
    try {
      const request = await startProviderOAuth(entry.id);
      setOauthFlow({
        providerId: entry.id,
        displayName: entry.displayName,
        phase: {
          kind: "waiting",
          authorizationUrl: request.authorizationUrl,
          expiresAt: request.expiresAt,
        },
      });
      // Rust already opened the provider page using the native desktop opener.
      // The loopback listener finishes the flow when the provider redirects back.
    } catch (cause) {
      setOauthFlow({
        providerId: entry.id,
        displayName: entry.displayName,
        phase: { kind: "failed", error: errorMessage(cause) },
      });
    } finally {
      oauthStartInFlightRef.current = false;
      setBusyId((current) => (current === entry.id ? null : current));
    }
  }, []);

  /** Abandons a pending flow. Nothing was stored. */
  const cancelOAuth = useCallback(async () => {
    const current = oauthFlowRef.current;
    setOauthFlow(null);
    if (current) await cancelProviderOAuth(current.providerId).catch(() => undefined);
  }, []);

  // Poll the native flow while one is waiting on the browser. The cadence
  // eases off; a stale request stops the loop and offers a retry.
  const waitingProviderId =
    oauthFlow?.phase.kind === "waiting" ? oauthFlow.providerId : null;
  useEffect(() => {
    if (!waitingProviderId) return;
    let cancelled = false;
    let attempt = 0;
    let timer: ReturnType<typeof setTimeout>;
    const poll = async () => {
      if (cancelled) return;
      const status = await providerOAuthStatus(waitingProviderId).catch(() => null);
      if (cancelled) return;
      const outcome = pollOutcome(status);
      const flow = oauthFlowRef.current;
      if (!flow || flow.providerId !== waitingProviderId) return;
      if (outcome.kind === "connected") {
        setOauthFlow(null);
        setExpandedId(null);
        setReconnectId(null);
        pluginState()
          .then(setView)
          .catch((cause: unknown) => setActionError(errorMessage(cause)));
        return;
      }
      if (outcome.kind === "failed") {
        setOauthFlow({ ...flow, phase: { kind: "failed", error: outcome.error } });
        return;
      }
      if (outcome.kind === "keepWaiting") {
        if (pendingExpired(outcome.expiresAt, Date.now() / 1000)) {
          setOauthFlow({
            ...flow,
            phase: {
              kind: "failed",
              error: "The sign-in request expired before it finished. Try again.",
            },
          });
          return;
        }
        attempt += 1;
        timer = setTimeout(poll, nextPollDelayMs(attempt));
        return;
      }
      // Idle: the native side no longer holds this flow (cancelled elsewhere).
      setOauthFlow(null);
    };
    timer = setTimeout(poll, nextPollDelayMs(attempt));
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [waitingProviderId]);

  /** Reconnects an expired OAuth grant: refresh first, full flow as fallback. */
  const reconnectOAuth = useCallback(
    async (entry: PluginEntry) => {
      setBusyId(entry.id);
      setActionError(null);
      try {
        await refreshProviderConnection(entry.id);
        const next = await pluginState();
        setView(next);
        setExpandedId(null);
        setReconnectId(null);
      } catch {
        // The refresh token no longer works: run the official flow again.
        await startOAuth(entry);
      } finally {
        setBusyId(null);
      }
    },
    [startOAuth],
  );

  /** One reconnect path for a degraded connection. A provider FlagForge AI runs
   * OAuth for tries a silent refresh before falling back to the full flow;
   * anything else just re-opens its connect card. */
  const handleReconnect = useCallback(
    (entry: PluginEntry, authKind: string) => {
      const official =
        authKind.startsWith("oauth") &&
        offersProofStackOAuth(oauthConfigs[entry.id] ?? null);
      if (official) {
        void reconnectOAuth(entry);
      } else {
        setReconnectId(entry.id);
      }
    },
    [oauthConfigs, reconnectOAuth],
  );

  /** Every mutation returns the machine as it is afterwards. */
  const apply = useCallback(
    (pending: Promise<PluginsView>, id: string) => {
      setBusyId(id);
      setActionError(null);
      return pending
        .then(setView)
        .catch((cause: unknown) => setActionError(errorMessage(cause)))
        .finally(() => setBusyId(null));
    },
    [],
  );

  /**
   * Sends one connect invocation through the command that matches its flow.
   * Secrets go straight to the secure credential store and are never kept in this state.
   */
  const invokeConnect = useCallback(
    (entry: PluginEntry, input: ConnectInvocation): Promise<PluginsView> => {
      switch (input.kind) {
        case "database":
          return connectPluginDatabase(entry.id, input.credentials);
        case "oauthClient":
          return connectPlugin(
            entry.id,
            null,
            null,
            { clientId: input.clientId, clientSecret: input.clientSecret },
          );
        case "withEndpoint":
          return connectPlugin(entry.id, input.secret, input.endpoint);
        case "withSecret":
          return connectPlugin(entry.id, input.secret);
        default:
          return connectPlugin(entry.id, null);
      }
    },
    [],
  );

  /** Checks one live connection against its real endpoint and reports what
   * the provider answers. A refusal is persisted as a degraded status, so the
   * view is refreshed either way. */
  const testConnection = useCallback((entry: PluginEntry) => {
    setBusyId(entry.id);
    setActionError(null);
    setTestNote(null);
    verifyPluginConnection(entry.id)
      .then((next) => {
        setView(next);
        setTestNote({
          pluginId: entry.id,
          ok: true,
          message: `${entry.displayName} answered — the connection works.`,
        });
      })
      .catch((cause: unknown) => {
        setTestNote({
          pluginId: entry.id,
          ok: false,
          message: errorMessage(cause),
        });
        // A refused credential was persisted as degraded; reflect it.
        pluginState().then(setView).catch(() => undefined);
      })
      .finally(() => setBusyId(null));
  }, []);

  /**
   * Runs one connect invocation, then makes the result truthful:
   *  - an OAuth-client save immediately continues into the real sign-in;
   *  - a pasted secret, database, or endpoint connect is verified against the
   *    live provider before the row is allowed to read "Connected".
   * OAuth sign-ins already validate at the token exchange, so they skip the
   * extra check.
   */
  const handleConnectForm = useCallback(
    (entry: PluginEntry, input: ConnectInvocation) => {
      setBusyId(entry.id);
      setActionError(null);
      setTestNote(null);
      invokeConnect(entry, input)
        .then(async (next) => {
          setView(next);
          if (input.kind === "oauthClient") {
            // Client credentials are stored; now run the actual sign-in. The
            // row stays expanded so the waiting-on-browser card takes over.
            setBusyId(null);
            void startOAuth(entry);
            return;
          }
          const isSecretFlow =
            input.kind === "withSecret" ||
            input.kind === "withEndpoint" ||
            input.kind === "database" ||
            input.kind === "plain";
          if (isSecretFlow) {
            try {
              const verified = await verifyPluginConnection(entry.id);
              setView(verified);
            } catch (cause) {
              // Rejected degrades the status (already persisted); unreachable
              // leaves it. Refresh to show whichever the provider recorded.
              const refreshed = await pluginState().catch(() => null);
              if (refreshed) setView(refreshed);
              setActionError(errorMessage(cause));
              setBusyId(null);
              return; // stay expanded so the person sees the result
            }
          }
          setExpandedId(null);
          setReconnectId(null);
          setBusyId(null);
        })
        .catch((cause: unknown) => {
          setActionError(errorMessage(cause));
          setBusyId(null);
        });
    },
    [invokeConnect, startOAuth],
  );

  // Only agents with a verified per-launch MCP adapter are named here.
  const capableAgents = useMemo(
    () =>
      runtimes.filter(
        (runtime) => runtime.capabilities.mcp && agentProvider(runtime),
      ),
    [runtimes],
  );

  // One flat list in catalog order — the services people reach for first
  // lead, exactly as shipped from Rust.
  const entries = useMemo(() => {
    if (!view) return [];
    const needle = query.trim().toLowerCase();
    return view.entries.filter((entry) =>
      `${entry.displayName} ${entry.summary}`.toLowerCase().includes(needle),
    );
  }, [view, query]);

  if (!view) {
    return (
      <div>
        {error ?? loadError ?? (loading ? <p className="muted">Reading agents…</p> : null)}
        {!error && !loadError && !loading ? (
          <p className="muted">The plugin registry could not be read.</p>
        ) : null}
        <Button variant="ghost" onClick={onRefreshRuntimes}>
          Refresh
        </Button>
      </div>
    );
  }

  /** What the row's primary button says, per the audited flow. */
  const connectLabel = (entry: PluginEntry): string => {
    switch (entry.flow) {
      case "enable":
        return "Enable";
      case "configurable":
        return "Set up manually";
      case "authorize":
        return "Authenticate";
      default:
        return `Connect ${entry.displayName}`;
    }
  };

  const gatewayNote =
    capableAgents.length === 0
      ? "No installed agent loads plugins yet. Connect anyway — connections are remembered, and injection starts the moment one that can is detected."
      : `Plugins connect once to FlagForge AI and work with every supported agent. ${capableAgents
          .map((agent) => agent.displayName)
          .join(" and ")} receive them through one MCP config at launch; secret values ride the process environment resolved from your secure credential store, never an engine's configuration.`;

  return (
    <div className="plug">
      {heading ? (
        <header className="plug__head">
          <span className="plug__head-icon" aria-hidden="true">
            <PlugIcon size={20} />
          </span>
          <div>
            <h2 className="plug__title">Plugins</h2>
            <p className="plug__lede">
              Accounts and services your agents can act through.
            </p>
          </div>
        </header>
      ) : null}

      {actionError ? (
        <p className="alert" role="alert">
          {actionError}
        </p>
      ) : null}

      <div className="plug__filters">
        <div className="sset__search plug__search">
          <SearchIcon size={14} />
          <input
            type="search"
            className="sset__search-input"
            placeholder="Search plugins"
            aria-label="Search plugins"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
          />
        </div>
      </div>

      <div className="plug__list">
        {entries.map((entry) => {
          const connection = view.connections.find(
            (candidate) => candidate.pluginId === entry.id,
          );
          const connected = connection !== undefined;
          // A connected row can still be showing its connect card while a
          // reconnect is in flight.
          const showConnect =
            !connected || (reconnectId === entry.id && busyId !== entry.id);
          const expanded = expandedId === entry.id;
          const status: ConnectionStatus = connection?.status ?? "connected";
          // Every connected plugin reaches every runtime with a verified MCP
          // adapter; there is no provider-specific assignment state.
          const linkedAgents = capableAgents;
          return (
            <article key={entry.id} className="plug__row">
              <div className="plug__row-top">
                <Tile entry={entry} />
                <div className="plug__row-main">
                  <h3 className="plug__name">{entry.displayName}</h3>
                  <p className="plug__summary">{entry.summary}</p>
                  {connected && status === "connected" && linkedAgents.length > 0 ? (
                    <p className="plug__linked">
                      <span className="plug__dot" aria-hidden="true" />
                      {linkedAgents.map((agent) => (
                        <span
                          key={agent.runtimeId}
                          className="plug__linked-agent"
                          title={`${agent.displayName} acts through ${entry.displayName}`}
                        >
                          <AgentIcon iconKey={agent.iconKey} size={13} colored />
                          {agent.displayName}
                        </span>
                      ))}
                    </p>
                  ) : null}
                </div>
                <div className="plug__row-side">
                  {connected ? (
                    <StatusPill
                      status={status}
                      busy={busyId === entry.id}
                      expanded={expanded}
                      onToggle={() => {
                        setReconnectId(null);
                        setExpandedId(expanded ? null : entry.id);
                      }}
                    />
                  ) : (
                    <Button
                      disabled={busyId !== null}
                      onClick={() => {
                        setReconnectId(null);
                        if (usesBrowserAuthorization(entry.flow)) {
                          setExpandedId(entry.id);
                          void startOAuth(entry);
                          return;
                        }
                        setExpandedId(expanded ? null : entry.id);
                      }}
                    >
                      {connectLabel(entry)}
                    </Button>
                  )}
                </div>
              </div>
              {expanded ? (
                oauthFlow?.providerId === entry.id ? (
                  <OAuthFlowCard
                    flow={oauthFlow}
                    busy={busyId !== null}
                    onRetry={() => void startOAuth(entry)}
                    onCancel={() => void cancelOAuth()}
                    onReopen={() => {
                      if (oauthFlow.phase.kind === "waiting") {
                        void reopenProviderOAuth(entry.id).catch((cause) => {
                          setActionError(errorMessage(cause));
                        });
                      }
                    }}
                  />
                ) : connected && !showConnect ? (
                  <ConnectedDetail
                    view={view}
                    entry={entry}
                    capableAgents={capableAgents}
                    busy={busyId !== null}
                    testNote={testNote?.pluginId === entry.id ? testNote : null}
                    onDisconnect={() => {
                      apply(disconnectPlugin(entry.id), entry.id).then(() => {
                        setExpandedId(null);
                        setReconnectId(null);
                        setTestNote(null);
                      });
                    }}
                    onReconnect={() =>
                      handleReconnect(entry, connection?.authKind ?? "")
                    }
                    onTest={() => testConnection(entry)}
                  />
                ) : (
                  <ConnectForm
                    entry={entry}
                    storeAvailable={view.storeAvailable}
                    busy={busyId !== null}
                    oauthConfig={oauthConfigs[entry.id] ?? null}
                    onStartOAuth={() => void startOAuth(entry)}
                    onConnect={(input) => handleConnectForm(entry, input)}
                  />
                )
              ) : null}
            </article>
          );
        })}

        {entries.length === 0 ? (
          <p className="muted plug__empty">Nothing matches “{query.trim()}”.</p>
        ) : null}

        {adding ? (
          <AddServerForm
            busy={busyId !== null}
            onCancel={() => setAdding(false)}
            onAdd={(input) => {
              apply(connectCustomPlugin(input), "custom").then(() => {
                setAdding(false);
                setExpandedId(null);
              });
            }}
          />
        ) : (
          <div className="plug__dev">
            <p className="plug__detail-label">Developer</p>
            <button
              type="button"
              className="plug__devrow"
              onClick={() => setAdding(true)}
            >
              <span className="plug__tile plug__tile--dashed" aria-hidden="true">
                <PlusIcon size={16} />
              </span>
              <span className="plug__row-main">
                <span className="plug__name">Custom MCP server</span>
                <span className="plug__summary">
                  Connect an MCP server that isn&apos;t in the FlagForge AI
                  catalog.
                </span>
              </span>
            </button>
          </div>
        )}
      </div>

      <p className="plug__note">{gatewayNote}</p>
    </div>
  );
}
