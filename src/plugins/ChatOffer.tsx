// A skill made in a chat, which can be installed as a plugin. Nothing is
// installed until the user finishes the screen that it opens.

import { usePluginStrings } from "./strings";

export function ChatOffer({
  name,
  description,
  hint,
  onInstall,
  onDismiss,
}: {
  name: string;
  description?: string;
  hint?: string;
  onInstall: () => void;
  onDismiss?: () => void;
}) {
  const s = usePluginStrings().chat;
  return (
    <section className="chat-skill-offer">
      {hint && <p className="skill-hint">{hint}</p>}
      <strong>{name}</strong>
      {description && <p>{description}</p>}
      <div className="plugin-actions">
        <button type="button" className="btn btn-primary btn-sm" aria-label={s.installOne(name)} onClick={onInstall}>
          {s.install}
        </button>
        {onDismiss && (
          <button type="button" className="btn btn-ghost btn-sm" onClick={onDismiss}>
            {s.dismiss}
          </button>
        )}
      </div>
    </section>
  );
}
