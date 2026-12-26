// The notify modal (design.md §8), one notification at a time, in one of
// three layouts:
//   single:   one item; optional image; CTA as a button.
//   featured: a main item (optional image, CTA as a button) and 1-4 compact
//             secondaries (never an image; CTA as a link).
//   flat:     2-5 equal items (never an image; CTA as a link).
// A critical notification is never dismissible: no close button, Escape and
// the backdrop do nothing, only "Got it" acknowledges it. Bodies go through
// NotifyMarkdown, never raw HTML. CTAs are buttons (never a link the webview
// could follow): an app view opens in place, anything else opens in the
// system browser through the core's validated open_external.

import { invoke } from "@tauri-apps/api/core";
import { useEffect, useId, useLayoutEffect, useRef } from "react";
import { BrandMark } from "../brand";
import { isTopLayer, useEscapeLayer } from "../escapeLayers";
import { useI18n } from "../i18n";
import { IconExternal, IconX } from "../icons";
import { recordClick, type Notification, type NotifyItem, type NotifyProfile } from "./api";
import { formatNotifyDate, kindLabel } from "./format";
import { NotifyMarkdown } from "./NotifyMarkdown";
import { imageSrc, resolveCta, type NotifyView } from "./safety";
import "./notify.css";

const FOCUSABLE =
  'button:not([disabled]), a[href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

export function NotifyModal({
  profile,
  notification: n,
  onClose,
  onOpenView,
  pending = 0,
  onShowAll,
}: {
  profile: NotifyProfile;
  notification: Notification;
  /** Close (normal) or acknowledge (critical). Marking seen is the caller's. */
  onClose: () => void;
  /** A CTA asks for an app view. A normal notification closes first. */
  onOpenView: (view: NotifyView) => void;
  /** Other unseen notifications, for "See all (n)" (normal ones only). */
  pending?: number;
  onShowAll?: () => void;
}) {
  const { t, locale } = useI18n();
  const titleId = useId();
  const bodyId = useId();
  const cardRef = useRef<HTMLDivElement | null>(null);
  const ackRef = useRef<HTMLButtonElement | null>(null);
  const critical = n.priority === "critical";
  const dismissible = !critical && n.dismissible;
  const layer = useEscapeLayer(true);

  // Latest handlers for the window listener below.
  const closeRef = useRef(onClose);
  useLayoutEffect(() => {
    closeRef.current = onClose;
  });

  // Keyboard, only while this is the innermost surface: Escape closes a
  // dismissible one and is swallowed by a critical one (nothing behind it
  // closes either); Tab cycles inside the card.
  useLayoutEffect(() => {
    const onKey = (e: KeyboardEvent): void => {
      if (!isTopLayer(layer)) return;
      const card = cardRef.current;
      if (e.key === "Escape" && !e.isComposing) {
        e.preventDefault();
        e.stopPropagation();
        if (dismissible) closeRef.current();
        return;
      }
      if (e.key !== "Tab" || !card) return;
      const focusables = Array.from(card.querySelectorAll<HTMLElement>(FOCUSABLE));
      if (focusables.length === 0) {
        e.preventDefault();
        card.focus();
        return;
      }
      const first = focusables[0];
      const last = focusables[focusables.length - 1];
      const active = document.activeElement;
      if (!card.contains(active)) {
        e.preventDefault();
        (e.shiftKey ? last : first).focus();
      } else if (e.shiftKey && (active === first || active === card)) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && (active === last || active === card)) {
        e.preventDefault();
        first.focus();
      }
    };
    window.addEventListener("keydown", onKey, { capture: true });
    return () => window.removeEventListener("keydown", onKey, { capture: true });
  }, [layer, dismissible]);

  // Focus in on open ("Entendido" when not dismissible, else the card), back
  // to where it was on close. Once per notification (callers key by id).
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    if (!dismissible && ackRef.current) ackRef.current.focus();
    else cardRef.current?.focus();
    return () => {
      if (previous && previous !== document.body && document.contains(previous)) previous.focus();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const activate = (index: number, item: NotifyItem): void => {
    const target = item.cta ? resolveCta(profile, item.cta) : null;
    if (!target) return;
    recordClick(profile, n.id, index).catch(() => {});
    if (target.kind === "external") {
      void invoke("open_external", { url: target.url }).catch(() => {});
      return;
    }
    // A critical is only acknowledged with "Got it": it stays over the view.
    if (!critical) onClose();
    onOpenView(target.view);
  };

  const ctaFor = (item: NotifyItem, index: number, style: "button" | "link") => {
    if (!item.cta) return null;
    const target = resolveCta(profile, item.cta);
    if (!target) return null;
    const external = target.kind === "external";
    return (
      <button
        type="button"
        data-cta-style={style}
        className={style === "button" ? "btn btn-primary notify-cta" : "notify-cta-link"}
        onClick={() => activate(index, item)}
      >
        {item.cta.label}
        {external ? <IconExternal size={13} aria-hidden="true" /> : <span aria-hidden="true">→</span>}
        {/* Visible, not only for screen readers: an icon alone does not say
            the browser opens. */}
        {external && <span className="notify-cta-browser"> {t.notify.opensInBrowser}</span>}
      </button>
    );
  };

  const imageFor = (item: NotifyItem) => {
    const src = imageSrc(item.image);
    if (!src || !item.image) return null;
    return (
      <img
        className="notify-image"
        src={src}
        alt={item.image.alt}
        width={item.image.width}
        height={item.image.height}
      />
    );
  };

  const main = (item: NotifyItem) => (
    <div className="notify-main">
      {imageFor(item)}
      <h3 className="notify-item-title">{item.title}</h3>
      <div className="notify-body">
        <NotifyMarkdown source={item.body_md} />
      </div>
      {ctaFor(item, 0, "button")}
    </div>
  );

  const listItem = (item: NotifyItem, index: number, compact: boolean) => (
    <li key={index} className="notify-item">
      <h3 className="notify-item-title">{item.title}</h3>
      <div className={compact ? "notify-body notify-body-clamp" : "notify-body"}>
        <NotifyMarkdown source={item.body_md} />
      </div>
      {ctaFor(item, index, "link")}
    </li>
  );

  let content;
  if (n.layout === "flat") {
    content = <ul className="notify-list">{n.items.map((it, i) => listItem(it, i, false))}</ul>;
  } else if (n.layout === "featured" && n.items.length > 1) {
    content = (
      <>
        {main(n.items[0])}
        <ul className="notify-list notify-list-secondary">
          {n.items.slice(1).map((it, i) => listItem(it, i + 1, true))}
        </ul>
      </>
    );
  } else {
    content = n.items[0] ? main(n.items[0]) : null;
  }

  const date = formatNotifyDate(n.published_at, locale);

  return (
    <div
      className="notify-backdrop"
      data-testid="notify-backdrop"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget && dismissible) onClose();
      }}
    >
      <div
        ref={cardRef}
        role={critical ? "alertdialog" : "dialog"}
        aria-modal="true"
        aria-labelledby={titleId}
        aria-describedby={bodyId}
        tabIndex={-1}
        className={critical ? "notify-card notify-card-critical" : "notify-card"}
      >
        {dismissible && (
          <button type="button" className="notify-close" aria-label={t.notify.close} onClick={onClose}>
            <IconX size={16} />
          </button>
        )}
        <header className="notify-header">
          <BrandMark size="lg" />
          <h2 id={titleId} className={critical ? "notify-eyebrow notify-eyebrow-critical" : "notify-eyebrow"}>
            {critical ? t.notify.headingCritical : t.notify.heading}
          </h2>
          <p className="notify-meta">
            {kindLabel(t, n.kind)}
            {date && ` · ${date}`}
          </p>
        </header>

        {/* The description: a screen reader announces the message, not only
            the heading, even with focus moved straight to a button. */}
        <div id={bodyId}>
          {content}
        </div>

        {onShowAll && pending > 0 && !critical && (
          <div className="notify-footer">
            <button type="button" className="notify-cta-link" onClick={onShowAll}>
              {t.notify.showAll(pending)}
            </button>
          </div>
        )}

        {/* Any notification without ✕/Esc/backdrop needs a way out: today only
            a critical, but never trap the member on a payload that says not
            dismissible (same as the portal modal). */}
        {!dismissible && (
          <div className="notify-actions">
            <button ref={ackRef} type="button" className="btn btn-primary" onClick={onClose}>
              {t.notify.acknowledge}
            </button>
          </div>
        )}
      </div>
    </div>
  );
}
