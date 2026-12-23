// A plugin that somebody put in the folder of a project, or changed there:
// everything it has, or what changed since it was approved. Nothing of it
// is drawn other than as plain text, and it does not work until approved.

import { useT } from "../i18n";
import { pluginErrorText } from "./errors";
import { ChangesToReview, WholePlugin } from "./ReviewParts";
import { usePluginStrings } from "./strings";
import type { PluginView } from "./types";
import { useReview } from "./useReview";

export function ReviewPlugin({
  project,
  dir,
  onNotNow,
  onApproved,
}: {
  project: string;
  dir: string;
  onNotNow: () => void;
  onApproved: (plugin: PluginView) => void;
}) {
  const t = useT();
  const p = usePluginStrings();
  const s = p.review;
  const { review, error, busy, approve } = useReview(project, dir);
  const refusal = error !== null && (
    <p className="inline-error" role="alert">
      {pluginErrorText(t, p, error, "project")}
    </p>
  );
  if (!review) return refusal || <p role="status">{p.loading}</p>;

  const submit = async (): Promise<void> => {
    const plugin = await approve();
    if (plugin) onApproved(plugin);
  };
  return (
    <>
      <h1>{s.title(review.name)}</h1>
      {review.description && <p>{review.description}</p>}
      <p className="plugin-notice">{review.status === "changed" ? s.changed : s.firstTime}</p>
      {review.changes ? <ChangesToReview review={review} changes={review.changes} /> : <WholePlugin review={review} />}
      <p>{s.footer}</p>
      {refusal}
      <div className="plugin-actions plugin-form-actions">
        <button type="button" className="btn btn-ghost" disabled={busy} onClick={onNotNow}>
          {s.notNow}
        </button>
        <button type="button" className="btn btn-primary" disabled={busy} onClick={() => void submit()}>
          {review.changes ? s.approveChanges : s.approve}
        </button>
      </div>
    </>
  );
}
