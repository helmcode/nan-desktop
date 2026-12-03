// The "Updates" bell next to the account chip (nan-desktop#54), the same
// entry the web shows next to the dashboard's referral pill: an icon-only
// button that opens the notify history, with a dot while something is
// unseen. NaN only; the shell renders it while the module is available.

import { useRef } from "react";
import { useI18n } from "../i18n";
import { IconBell } from "../icons";

export function NotifyBell({ unseen, onOpen }: { unseen: boolean; onOpen: () => void }) {
  const { t } = useI18n();
  const ref = useRef<HTMLButtonElement | null>(null);
  const label = unseen ? `${t.notify.bell} (${t.notify.bellUnseen})` : t.notify.bell;
  return (
    <button
      ref={ref}
      type="button"
      className="icon-btn notify-bell"
      aria-haspopup="dialog"
      aria-label={label}
      title={t.notify.bell}
      onClick={() => {
        // WebKit does not focus a clicked button: focus it first, so closing
        // the history (which restores the previously focused element) comes
        // back here.
        ref.current?.focus();
        onOpen();
      }}
    >
      <IconBell size={17} />
      {unseen && <span className="notify-bell-dot" aria-hidden="true" data-unseen-dot="" />}
    </button>
  );
}
