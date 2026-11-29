import { useCallback, useEffect, useId, useRef, useState } from "react";
import { BellIcon, CloseIcon } from "../Icons";
import { noticeText } from "../../workspace/notifications";
import type { FinishedNotice } from "../../workspace/notifications";

export interface NotificationBellApi {
  notices: readonly FinishedNotice[];
  /** Notices the operator has not seen — the red dot on the corner. */
  unreadCount: number;
  /** Increases once per arriving notice; each change shakes the bell. */
  bellPulse: number;
  onJump: (notice: FinishedNotice) => void;
  onDismiss: (id: string) => void;
  onMarkAllRead: () => void;
}

/**
 * Every notice the app produces, behind one icon in the titlebar.
 *
 * This replaced the old stack of toasts in the bottom corner. A pile of
 * pop-ups over the working area blocked the view it was reporting on, and
 * grew with every agent that settled; the bell is a single fixed point that
 * dings and shakes when news arrives, shows a red dot while anything is
 * unread, and lists everything behind a click.
 *
 * Opening the panel is reading it: the operator is looking at the list, so
 * nothing in it is unseen any more and the dot goes away.
 */
export function NotificationBell({
  notices,
  unreadCount,
  bellPulse,
  onJump,
  onDismiss,
  onMarkAllRead,
}: NotificationBellApi) {
  const [open, setOpen] = useState(false);
  const anchor = useRef<HTMLDivElement | null>(null);
  const first = useRef<HTMLButtonElement | null>(null);
  const panelId = useId();

  const close = useCallback(() => setOpen(false), []);

  // Click-away and Escape, the way every other popover in the shell closes.
  useEffect(() => {
    if (!open) return;
    const onDown = (event: MouseEvent) => {
      if (!anchor.current?.contains(event.target as Node)) close();
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") close();
    };
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey);
    };
  }, [open, close]);

  // Opening is reading. The list is on screen, so nothing in it is unseen —
  // including anything that arrives while the panel stays open.
  useEffect(() => {
    if (open) onMarkAllRead();
  }, [open, notices, onMarkAllRead]);

  // Opening with the keyboard has to land somewhere.
  useEffect(() => {
    if (open) first.current?.focus();
  }, [open]);

  return (
    <div className="bell" ref={anchor}>
      <button
        type="button"
        className="tbar__btn bell__btn"
        onClick={() => setOpen((current) => !current)}
        aria-expanded={open}
        aria-haspopup="dialog"
        aria-controls={open ? panelId : undefined}
        title="Notifications"
        aria-label={
          unreadCount > 0
            ? `Notifications (${unreadCount} unread)`
            : "Notifications"
        }
      >
        {/* Keyed by the pulse, so each arriving notice remounts the icon and
            the shake replays from the start — no animation bookkeeping. */}
        <span key={bellPulse} className="bell__icon" data-ring={bellPulse > 0}>
          <BellIcon size={16} />
        </span>
        {unreadCount > 0 ? (
          <span className="bell__dot" aria-hidden="true" />
        ) : null}
      </button>

      {open ? (
        <div
          className="bell__panel"
          id={panelId}
          role="dialog"
          aria-label="Notifications"
        >
          <p className="bell__head">Notifications</p>

          {notices.length === 0 ? (
            <p className="bell__empty">Nothing needs your attention.</p>
          ) : (
            <ul className="bell__list">
              {notices.map((notice, index) => (
                <li
                  key={notice.id}
                  className="bell__row"
                  data-kind={notice.kind ?? "waiting"}
                >
                  {notice.workspaceId !== "" ? (
                    <button
                      type="button"
                      className="bell__jump"
                      ref={index === 0 ? first : undefined}
                      onClick={() => {
                        close();
                        onJump(notice);
                      }}
                      title="Jump to pane"
                    >
                      {noticeText(notice)}
                    </button>
                  ) : (
                    <span className="bell__message">{noticeText(notice)}</span>
                  )}
                  <button
                    type="button"
                    className="bell__dismiss"
                    ref={
                      index === 0 && notice.workspaceId === "" ? first : undefined
                    }
                    aria-label="Dismiss"
                    onClick={() => onDismiss(notice.id)}
                  >
                    <CloseIcon size={12} />
                  </button>
                </li>
              ))}
            </ul>
          )}
        </div>
      ) : null}
    </div>
  );
}
