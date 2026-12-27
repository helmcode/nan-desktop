// The chat card for a Chrome extension that cannot act: what is wrong, the
// Chrome Web Store link when installing or updating it helps, and a
// shortcut to Settings > Browser.

import { useT, type Strings } from "../i18n";
import { IconExternal, IconX } from "../icons";
import { openExternal } from "../Markdown";
import type { MissingCard, MissingStatus } from "./extensionMissing";
import { useExtensionStoreUrl } from "./useExtensionStoreUrl";
import "./browserExtension.css";

type CardStrings = Strings["extensionMissing"];

function cardText(s: CardStrings, status: MissingStatus): string {
  switch (status.state) {
    case "not_installed":
      return s.notInstalled;
    case "disconnected":
      return s.disconnected;
    case "incompatible":
      return status.update === "app" ? s.updateApp : s.updateExtension;
  }
}

/// The store button's label, or null when the store cannot help.
function storeLabel(s: CardStrings, status: MissingStatus): string | null {
  if (status.state === "not_installed") return s.install;
  if (status.state === "incompatible" && status.update === "extension") return s.update;
  return null;
}

type CardsProps = {
  cards: MissingCard[];
  onOpenSettings: () => void;
  onDismiss: (conversationId: number) => void;
};

/// Renders nothing, and asks the core for nothing, while there is no card.
export function ExtensionMissingCards(props: CardsProps) {
  return props.cards.length > 0 ? <Cards {...props} /> : null;
}

function Cards({ cards, onOpenSettings, onDismiss }: CardsProps) {
  const t = useT();
  const s = t.extensionMissing;
  const storeUrl = useExtensionStoreUrl();
  return cards.map((card) => {
    const store = storeUrl ? storeLabel(s, card.status) : null;
    return (
      <div key={card.conversationId} className="extension-card" role="group" aria-label={s.region}>
        <p className="extension-card-text">{cardText(s, card.status)}</p>
        <div className="extension-card-actions">
          {store && (
            <button type="button" className="btn btn-primary btn-sm" onClick={() => storeUrl && openExternal(storeUrl)}>
              <IconExternal size={13} /> {store}
            </button>
          )}
          <button type="button" className="btn btn-secondary btn-sm" onClick={onOpenSettings}>
            {s.openSettings}
          </button>
          <button
            type="button"
            className="icon-btn"
            aria-label={s.dismiss}
            title={s.dismiss}
            onClick={() => onDismiss(card.conversationId)}
          >
            <IconX size={15} />
          </button>
        </div>
      </div>
    );
  });
}
