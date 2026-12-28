// What a plugin under review has and what changed in it, as plain text.

import { useMemo, useState, type ReactNode } from "react";
import { ConnectorMark } from "../connectors/ConnectorMark";
import { IconBook } from "../icons";
import { formatBytes } from "../skills/skills";
import {
  diffLines,
  filesOf,
  type Change,
  type Changes,
  type ConnectorSpec,
  type FileChange,
  type PieceChange,
  type Review,
  type ReviewedFile,
  type ReviewedSkill,
} from "./review";
import { usePluginStrings } from "./strings";

export function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="plugin-section" aria-label={title}>
      <h2>{title}</h2>
      {children}
    </section>
  );
}

function Badge({ change }: { change: Change }) {
  const s = usePluginStrings().review;
  return change === "unchanged" ? null : (
    <span className="plugin-badge" data-change={change}>
      {s.change[change]}
    </span>
  );
}

/** Things to know about a piece. */
function Notes({ notes }: { notes: readonly string[] }) {
  return notes.map((note) => (
    <p key={note} className="skill-hint">
      {note}
    </p>
  ));
}

export function ConnectorToReview({
  spec,
  change = "unchanged",
  notes = [],
}: {
  spec: ConnectorSpec;
  change?: Change;
  notes?: readonly string[];
}) {
  const s = usePluginStrings().review;
  return (
    <li className="plugin-piece">
      <div className="plugin-piece-head">
        <ConnectorMark name={spec.name} url={spec.url} />
        <div className="plugin-text">
          <strong>{spec.name}</strong>
          <code className="plugin-url">{spec.url}</code>
          {spec.auth !== "none" && change !== "removed" && <span className="skill-hint">{s.authorize}</span>}
        </div>
        <Badge change={change} />
      </div>
      <Notes notes={notes} />
    </li>
  );
}

export function FileToRead({ file }: { file: ReviewedFile }) {
  const s = usePluginStrings().review;
  return (
    <details className="plugin-file">
      <summary>
        <bdi>{file.path}</bdi>
      </summary>
      {file.text === null ? <p className="skill-hint">{s.size(formatBytes(file.bytes))}</p> : <pre>{file.text}</pre>}
    </details>
  );
}

export function SkillToReview({
  review,
  skill,
  notes = [],
}: {
  review: Pick<Review, "files">;
  skill: ReviewedSkill;
  notes?: readonly string[];
}) {
  const p = usePluginStrings();
  const files = filesOf(review, skill.name);
  return (
    <li className="plugin-piece">
      <div className="plugin-piece-head">
        <IconBook size={20} />
        <div className="plugin-text">
          <strong>{skill.title}</strong>
          <span className="skill-hint">{p.piece.skill(files.length)}</span>
          <span className="skill-hint">{skill.description}</span>
        </div>
      </div>
      <Notes notes={notes} />
      <details className="plugin-file">
        <summary>{p.skill.instructions}</summary>
        <pre>{skill.instructions}</pre>
      </details>
      {files.map((file) => (
        <FileToRead key={file.path} file={file} />
      ))}
    </li>
  );
}

function Scripts({ review }: { review: Review }) {
  const s = usePluginStrings().review;
  const scripts = review.files.filter((file) => file.role === "script");
  if (scripts.length === 0) return null;
  return (
    <Section title={s.scripts(scripts.length)}>
      <ul className="plugin-paths">
        {scripts.map(({ path }) => (
          <li key={path}>
            <bdi>{path}</bdi>
          </li>
        ))}
      </ul>
    </Section>
  );
}

export function Pieces({ children }: { children: ReactNode }) {
  return <ul className="plugin-pieces">{children}</ul>;
}

/** Everything the plugin has. */
export function WholePlugin({ review }: { review: Review }) {
  const s = usePluginStrings().review;
  const connectors = Object.entries(review.connectors);
  const others = review.files.filter((file) => file.role === "other" || file.role === "manifest");
  return (
    <>
      {connectors.length > 0 && (
        <Section title={s.connects}>
          <Pieces>
            {connectors.map(([slug, spec]) => (
              <ConnectorToReview key={slug} spec={spec} />
            ))}
          </Pieces>
        </Section>
      )}
      {review.skills.length > 0 && (
        <Section title={s.instructions}>
          <Pieces>
            {review.skills.map((skill) => (
              <SkillToReview key={skill.name} review={review} skill={skill} />
            ))}
          </Pieces>
        </Section>
      )}
      <Scripts review={review} />
      {others.length > 0 && (
        <Section title={s.others}>
          {others.map((file) => (
            <FileToRead key={file.path} file={file} />
          ))}
        </Section>
      )}
    </>
  );
}

/** The lines of a file that show at first, and that each "Show more" adds. */
const LINES_SHOWN = 200;
/** With more files than these, the ones of a piece start folded. */
const FILES_OPEN = 10;

function Diff({ diff }: { diff: string }) {
  const s = usePluginStrings().review;
  const lines = useMemo(() => diffLines(diff), [diff]);
  const [shown, setShown] = useState(LINES_SHOWN);
  const more = Math.min(lines.length - shown, LINES_SHOWN);
  const before = { added: s.added, removed: s.taken, same: null, skip: null };
  return (
    <>
      <ol className="plugin-diff">
        {lines.slice(0, shown).map((line, index) => (
          <li key={index} data-line={line.kind}>
            {before[line.kind] && <span className="visually-hidden">{before[line.kind]}</span>}
            {line.kind === "skip" ? s.skipped : line.text}
          </li>
        ))}
      </ol>
      {more > 0 && (
        <button type="button" className="btn btn-ghost btn-sm" onClick={() => setShown(shown + more)}>
          {s.more(more)}
        </button>
      )}
    </>
  );
}

function FileThatChanged({ file, unfolded }: { file: FileChange; unfolded: boolean }) {
  const [open, setOpen] = useState(unfolded);
  const s = usePluginStrings().review;
  const sized = (bytes: number | null): string => (bytes === null ? s.none : formatBytes(bytes));
  return (
    <details className="plugin-file" open={open} onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary>
        <bdi>{file.path}</bdi> <Badge change={file.change} />
      </summary>
      {file.body === "text" ? (
        open && <Diff diff={file.diff} />
      ) : (
        <p className="skill-hint">{s.sizes(sized(file.before), sized(file.after))}</p>
      )}
    </details>
  );
}

function PieceThatChanged({ piece }: { piece: PieceChange }) {
  if (piece.kind === "connector") {
    const spec = piece.after ?? piece.before;
    return spec && <ConnectorToReview spec={spec} change={piece.change} />;
  }
  return (
    <li className="plugin-piece">
      <div className="plugin-piece-head">
        <IconBook size={20} />
        <strong className="plugin-text">{piece.title}</strong>
        <Badge change={piece.change} />
      </div>
      {piece.files.map((file) => (
        <FileThatChanged key={file.path} file={file} unfolded={piece.files.length <= FILES_OPEN} />
      ))}
    </li>
  );
}

/** What changed since the plugin was approved, then what did not. */
export function ChangesToReview({ review, changes }: { review: Review; changes: Changes }) {
  const s = usePluginStrings().review;
  const changed = changes.pieces.filter((piece) => piece.change !== "unchanged");
  const same = changes.pieces.filter((piece) => piece.change === "unchanged");
  const touched = new Set(changes.files.map((file) => file.path));
  const others = review.files.filter((file) => file.role === "other" && !touched.has(file.path));
  return (
    <>
      {changes.urls.length > 0 && (
        <Section title={s.newAddress}>
          <Pieces>
            {changes.urls.map((url) => (
              <li key={url.connector} className="plugin-piece">
                <strong>{url.name}</strong>
                <span>
                  {s.before}: <code className="plugin-url">{url.before}</code>
                </span>
                <span>
                  {s.after}: <code className="plugin-url">{url.after}</code>
                </span>
              </li>
            ))}
          </Pieces>
        </Section>
      )}
      <Section title={s.whatChanged}>
        {changed.length > 0 && (
          <Pieces>
            {changed.map((piece) => (
              <PieceThatChanged key={`${piece.kind}/${piece.kind === "skill" ? piece.name : piece.slug}`} piece={piece} />
            ))}
          </Pieces>
        )}
        {changes.files.map((file) => (
          <FileThatChanged key={file.path} file={file} unfolded={changes.files.length <= FILES_OPEN} />
        ))}
      </Section>
      <Scripts review={review} />
      {same.length + others.length > 0 && (
        <Section title={s.unchanged}>
          {same.length > 0 && (
            <Pieces>
              {same.map((piece) => {
                if (piece.kind === "connector") {
                  return piece.after && <ConnectorToReview key={`connector/${piece.slug}`} spec={piece.after} />;
                }
                const skill = review.skills.find((one) => one.name === piece.name);
                return skill && <SkillToReview key={`skill/${piece.name}`} review={review} skill={skill} />;
              })}
            </Pieces>
          )}
          {others.map((file) => (
            <FileToRead key={file.path} file={file} />
          ))}
        </Section>
      )}
    </>
  );
}
