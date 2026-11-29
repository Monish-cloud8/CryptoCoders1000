import { useEffect, useState } from "react";
import {
  AlertIcon,
  ChevronRightIcon,
  ShieldCheckIcon,
  SwarmIcon,
  TerminalIcon,
} from "../components/Icons";
import { Mark } from "../components/Mark";
import {
  HOME_HEADLINE,
  PRODUCT_MODES,
  PROOF_STATEMENT,
} from "../workspace/home";
import { runtimeStatus } from "../workspace/shell";
import type { RuntimeDetection, WorkspaceConfiguration } from "../types";

type HomeProps = {
  configurations: WorkspaceConfiguration[];
  /** Saved ProofSwarm records. Counted only — never invented. */
  swarms: WorkspaceConfiguration[];
  /** Panes with a process alive right now, across every saved workspace. */
  liveSessions: number;
  runtimes: RuntimeDetection[] | null;
  error: string | null;
  onOpenProofSpace: () => void;
  onOpenProofSwarm: () => void;
  onOpenProofCheck: () => void;
  onOpenWorkspace: (configuration: WorkspaceConfiguration) => void;
};

/**
 * The launcher: the mark, one line about what this is, and the ways in.
 *
 * A centred column rather than a dashboard. Nothing is open yet, so there is
 * no state to report and no reason to fill the screen — the mark holds the
 * middle and the choices sit under it as one short list.
 *
 * The recent-workspaces list that used to live here is gone: the sidebar
 * already lists every saved workspace and is always on screen, so this was the
 * same information twice.
 */
export function Home({
  runtimes,
  error,
  onOpenProofSpace,
  onOpenProofSwarm,
  onOpenProofCheck,
}: HomeProps) {
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (!(event.metaKey || event.ctrlKey) || event.shiftKey) return;
      if (
        event.key !== "1" &&
        event.key !== "2" &&
        event.key !== "3"
      ) {
        return;
      }
      event.preventDefault();
      if (event.key === "1") onOpenProofSpace();
      else if (event.key === "2") onOpenProofSwarm();
      else onOpenProofCheck();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [onOpenProofSpace, onOpenProofSwarm, onOpenProofCheck]);

  // The idle mark animation stops when the window loses focus: this is a
  // desktop app people leave open, and an unseen loop is pure heat.
  const [focused, setFocused] = useState(() => document.hasFocus());
  useEffect(() => {
    const onFocus = () => setFocused(true);
    const onBlur = () => setFocused(false);
    window.addEventListener("focus", onFocus);
    window.addEventListener("blur", onBlur);
    return () => {
      window.removeEventListener("focus", onFocus);
      window.removeEventListener("blur", onBlur);
    };
  }, []);

  const runtime = runtimeStatus(runtimes);

  return (
    <section className="home">
      <div className="home__inner">
        {/* The mark in a tile, then the wordmark under it. This is the only
            surface in the app where the mark is the largest thing on screen. */}
        <div className="home__tile">
          <Mark size={44} label="FlagForge AI" idle={focused} />
        </div>
        <span className="home__wordmark">FlagForge AI</span>

        <p className="home__lede">{HOME_HEADLINE}</p>

        {error ? (
          <p className="home__error" role="alert">
            <AlertIcon size={15} />
            {error}
          </p>
        ) : null}

        {/* One row per way in, stacked. Comparing three products side by side
            asks you to read three labels at once and tells you nothing about
            what is behind them; stacked rows are read top to bottom and have
            room for the line that says what each one does. None of them opens
            a folder picker: every row routes into the app's own creation flow,
            which asks for a directory as one answer among several rather than
            as the toll gate in front of the product. */}
        <div className="home__actions">
          {PRODUCT_MODES.map((mode, index) => (
            <button
              key={mode.id}
              type="button"
              className="home__action"
              data-variant={index === 0 ? "primary" : "secondary"}
              onClick={
                mode.id === "proofspace"
                  ? onOpenProofSpace
                  : mode.id === "proofswarm"
                    ? onOpenProofSwarm
                    : onOpenProofCheck
              }
            >
              <span className="home__action-icon" aria-hidden="true">
                {mode.id === "proofspace" ? (
                  <TerminalIcon size={16} />
                ) : mode.id === "proofswarm" ? (
                  <SwarmIcon size={16} />
                ) : (
                  <ShieldCheckIcon size={16} />
                )}
              </span>
              <span className="home__action-text">
                <span className="home__action-title">{mode.title}</span>
                <span className="home__action-note">{mode.description}</span>
              </span>
              {/* The right edge stays empty until the pointer is on the row —
                  the affordance arrives where the eye already is. */}
              <span className="home__action-go" aria-hidden="true">
                <ChevronRightIcon size={16} />
              </span>
            </button>
          ))}
        </div>

        <footer className="home__foot">
          <p className="home__runtime" data-tone={runtime.tone}>
            <span className="home__runtime-dot" aria-hidden="true" />
            {runtime.label}
          </p>
          <p className="home__statement">{PROOF_STATEMENT}</p>
        </footer>
      </div>
    </section>
  );
}
