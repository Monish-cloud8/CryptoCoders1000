import type { ReactNode } from "react";

type TerminalFlipContainerProps = {
  flipped: boolean;
  front: ReactNode;
  back: ReactNode;
};

/** Both faces stay in the tree so an xterm's PTY subscription never changes. */
export function TerminalFlipContainer({
  flipped,
  front,
  back,
}: TerminalFlipContainerProps) {
  return (
    <div className="terminal-flip" data-flipped={flipped}>
      <div className="terminal-flip__inner">
        <div className="terminal-flip__face terminal-flip__front" aria-hidden={flipped}>
          {front}
        </div>
        <div className="terminal-flip__face terminal-flip__back" aria-hidden={!flipped}>
          {back}
        </div>
      </div>
    </div>
  );
}
