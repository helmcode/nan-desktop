// The user's notification history: one row per notification, newest
// first (server order), title of its first item and "+n" when it has more,
// a dot while unseen. Pages load with the server's cursor ("Load more").
// Pressing a row reopens the notification in the notify modal as it was
// sent; closing an unseen one marks it seen.

import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { isTopLayer, useEscapeLayer } from "../escapeLayers";
import { useI18n } from "../i18n";
import { IconX } from "../icons";
import {
  announceNotifySeen,
  getNotification,
  isNotifyNotFound,
  isNotifyUnavailable,
  listHistory,
  markSeen,
  type HistoryRow,
  type Notification,
  type NotifyProfile,
} from "./api";
import { formatNotifyDate, kindLabel } from "./format";
import { NotifyModal } from "./NotifyModal";
import type { NotifyView } from "./safety";
import "./notify.css";

type Status = "loading" | "ready" | "failed";

export function NotifyHistory({
  profile,
  onClose,
  onUnavailable,
  onOpenView,
}: {
  profile: NotifyProfile;
  onClose: () => void;
  /** Module off or channel unavailable: the caller hides the feature. */
  onUnavailable: () => void;
  /** A CTA in a reopened notification asks for an app view. */
  onOpenView: (view: NotifyView) => void;
}) {
  const { t, locale } = useI18n();
  const titleId = useId();
  const panelRef = useRef<HTMLDivElement | null>(null);
  const layer = useEscapeLayer(true);

  const [rows, setRows] = useState<HistoryRow[]>([]);
  const [status, setStatus] = useState<Status>("loading");
  const [cursor, setCursor] = useState<string | null>(null);
  const [loadingMore, setLoadingMore] = useState(false);
  const [moreFailed, setMoreFailed] = useState(false);

  const [open, setOpen] = useState<Notification | null>(null);
  const [loadingId, setLoadingId] = useState<string | null>(null);
  const [failedId, setFailedId] = useState<string | null>(null);
  // A reopened notification the server no longer has: its row leaves the
  // list and a panel-level note says why (no reload, so loaded pages stay).
  const [goneNote, setGoneNote] = useState(false);
  // Index of the row that left, to move focus to the one now in its place.
  const goneIndex = useRef<number | null>(null);
  const acknowledged = useRef(new Set<string>());
  // A view CTA in a reopened critical: the panel closes after "Got it".
  const navigated = useRef(false);
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);

  const unavailableRef = useRef(onUnavailable);
  useLayoutEffect(() => {
    unavailableRef.current = onUnavailable;
  });

  const loadFirst = useCallback(() => {
    setStatus("loading");
    listHistory(profile, null).then(
      (page) => {
        if (!alive.current) return;
        setRows(page.items);
        setCursor(page.next_cursor ?? null);
        setMoreFailed(false);
        setStatus("ready");
      },
      (err: unknown) => {
        if (!alive.current) return;
        if (isNotifyUnavailable(err)) unavailableRef.current();
        else setStatus("failed");
      },
    );
  }, [profile]);

  useEffect(() => {
    loadFirst();
  }, [loadFirst]);

  const loadMore = (): void => {
    if (!cursor || loadingMore) return;
    setLoadingMore(true);
    setMoreFailed(false);
    listHistory(profile, cursor)
      .then(
        (page) => {
          if (!alive.current) return;
          setRows((prev) => {
            const known = new Set(prev.map((r) => r.id));
            return [...prev, ...page.items.filter((r) => !known.has(r.id))];
          });
          setCursor(page.next_cursor ?? null);
        },
        (err: unknown) => {
          if (!alive.current) return;
          if (isNotifyUnavailable(err)) unavailableRef.current();
          else setMoreFailed(true);
        },
      )
      .finally(() => {
        if (alive.current) setLoadingMore(false);
      });
  };

  // Focus in on open, back to where it was on close.
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    panelRef.current?.focus();
    return () => {
      if (previous && previous !== document.body && document.contains(previous)) previous.focus();
    };
  }, []);

  // Escape closes the panel when it is the innermost surface (a reopened
  // notification above it handles its own); Tab stays inside the panel.
  const closeRef = useRef(onClose);
  useLayoutEffect(() => {
    closeRef.current = onClose;
  });
  useLayoutEffect(() => {
    const onKey = (e: KeyboardEvent): void => {
      if (!isTopLayer(layer)) return;
      const panel = panelRef.current;
      if (e.key === "Escape" && !e.isComposing) {
        e.preventDefault();
        e.stopPropagation();
        closeRef.current();
        return;
      }
      if (e.key !== "Tab" || !panel) return;
      const focusables = Array.from(panel.querySelectorAll<HTMLElement>("button:not([disabled])"));
      if (focusables.length === 0) return;
      const first = focusables[0];
      const last = focusables[focusables.length - 1];
      const active = document.activeElement;
      if (!panel.contains(active)) {
        e.preventDefault();
        (e.shiftKey ? last : first).focus();
      } else if (e.shiftKey && (active === first || active === panel)) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && active === last) {
        e.preventDefault();
        first.focus();
      }
    };
    window.addEventListener("keydown", onKey, { capture: true });
    return () => window.removeEventListener("keydown", onKey, { capture: true });
  }, [layer]);

  const reopen = (id: string): void => {
    if (loadingId) return;
    setLoadingId(id);
    setFailedId(null);
    setGoneNote(false);
    getNotification(profile, id)
      .then(
        (n) => {
          if (alive.current) setOpen(n);
        },
        (err: unknown) => {
          if (!alive.current) return;
          if (isNotifyNotFound(err)) {
            setRows((prev) => {
              goneIndex.current = prev.findIndex((r) => r.id === id);
              return prev.filter((r) => r.id !== id);
            });
            setGoneNote(true);
          } else if (isNotifyUnavailable(err)) unavailableRef.current();
          else setFailedId(id);
        },
      )
      .finally(() => {
        if (alive.current) setLoadingId(null);
      });
  };

  // The row that left had focus: keep it in the panel, on the row now in its
  // place (or the one before it), else on the panel itself.
  useLayoutEffect(() => {
    const index = goneIndex.current;
    if (index === null) return;
    goneIndex.current = null;
    const panel = panelRef.current;
    if (!panel) return;
    const active = document.activeElement;
    if (active && active !== document.body && panel.contains(active)) return;
    const remaining = panel.querySelectorAll<HTMLElement>(".notify-history-row");
    const target = remaining[Math.min(Math.max(index, 0), remaining.length - 1)];
    (target ?? panel).focus();
  }, [rows]);

  const setRowSeen = (id: string, seenAt: string | null): void =>
    setRows((prev) => prev.map((r) => (r.id === id ? { ...r, seen_at: seenAt } : r)));

  // Closing a reopened unseen notification marks it seen (optimistically:
  // a failure puts the dot back so the next close posts it again).
  const closeModal = (): void => {
    const n = open;
    setOpen(null);
    if (navigated.current) onClose();
    if (!n || n.seen_at || acknowledged.current.has(n.id)) return;
    const id = n.id;
    acknowledged.current.add(id);
    setRowSeen(id, new Date().toISOString());
    markSeen(profile, id).then(announceNotifySeen, () => {
      acknowledged.current.delete(id);
      if (alive.current) setRowSeen(id, null);
    });
  };

  // A view CTA in a reopened notification: the panel goes too (now for a
  // normal one, which the modal already closed; after "Got it" for a
  // critical, which stays over the view until acknowledged).
  const openView = (view: NotifyView): void => {
    onOpenView(view);
    if (open?.priority === "critical") navigated.current = true;
    else onClose();
  };

  let body;
  if (status === "loading") {
    body = (
      <p role="status" className="notify-history-note">
        {t.notify.historyLoading}
      </p>
    );
  } else if (status === "failed") {
    body = (
      <div role="alert" className="notify-history-note">
        <p>{t.notify.historyFailed}</p>
        <button type="button" className="notify-cta-link" onClick={loadFirst}>
          {t.notify.retry}
        </button>
      </div>
    );
  } else if (rows.length === 0) {
    body = <p className="notify-history-note">{t.notify.historyEmpty}</p>;
  } else {
    body = (
      <>
        <ul className="notify-history-list">
          {rows.map((r) => {
            const unseen = !r.seen_at;
            const date = formatNotifyDate(r.published_at, locale);
            return (
              <li key={r.id}>
                <button
                  type="button"
                  className="notify-history-row"
                  aria-busy={loadingId === r.id || undefined}
                  onClick={() => reopen(r.id)}
                >
                  <span
                    aria-hidden="true"
                    className={unseen ? "notify-dot" : "notify-dot notify-dot-off"}
                    {...(unseen ? { "data-unseen-dot": "" } : {})}
                  />
                  <span className="notify-history-text">
                    <span className={unseen ? "notify-history-title notify-history-unseen" : "notify-history-title"}>
                      {r.title}
                      {r.extra > 0 && <span className="notify-history-extra">+{r.extra}</span>}
                    </span>
                    <span className="notify-history-meta">
                      {kindLabel(t, r.kind)}
                      {date && ` · ${date}`}
                      {loadingId === r.id && ` · ${t.notify.opening}`}
                    </span>
                  </span>
                  {unseen && <span className="visually-hidden"> · {t.notify.unseen}</span>}
                </button>
                {failedId === r.id && (
                  <div role="alert" className="notify-history-row-note">
                    <p>{t.notify.openFailed}</p>
                    <button type="button" className="notify-cta-link" onClick={() => reopen(r.id)}>
                      {t.notify.retry}
                    </button>
                  </div>
                )}
              </li>
            );
          })}
        </ul>
        {moreFailed && (
          <div role="alert" className="notify-history-note">
            <p>{t.notify.moreFailed}</p>
            <button type="button" className="notify-cta-link" onClick={loadMore}>
              {t.notify.retry}
            </button>
          </div>
        )}
        {cursor && !moreFailed && (
          <div className="notify-history-more">
            <button type="button" className="btn btn-ghost" onClick={loadMore} disabled={loadingMore}>
              {loadingMore ? t.notify.loadingMore : t.notify.loadMore}
            </button>
          </div>
        )}
      </>
    );
  }

  return (
    <>
      <div
        className="notify-backdrop notify-history-backdrop"
        onMouseDown={(e) => {
          if (e.target === e.currentTarget) onClose();
        }}
      >
        <div
          ref={panelRef}
          role="dialog"
          aria-modal="true"
          aria-labelledby={titleId}
          tabIndex={-1}
          className="notify-card notify-history"
        >
          <header className="notify-history-header">
            <h2 id={titleId} className="notify-eyebrow">
              {t.notify.historyTitle}
            </h2>
            <button type="button" className="notify-close" aria-label={t.notify.historyClose} onClick={onClose}>
              <IconX size={16} />
            </button>
          </header>
          <div className="notify-history-body">
            {goneNote && status === "ready" && (
              <p role="status" className="notify-history-note">
                {t.notify.gone}
              </p>
            )}
            {body}
          </div>
        </div>
      </div>
      {open && <NotifyModal key={open.id} profile={profile} notification={open} onClose={closeModal} onOpenView={openView} />}
    </>
  );
}
