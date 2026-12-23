// The members that a skill can be shared with: those of the organization,
// and what a search finds when they do not all come at once.

import { useEffect, useState } from "react";
import { fetchPeople, peopleComplete, type Person } from "../skills/team";

/** Pause after the last keystroke before searching the server's members. */
const SEARCH_DELAY_MS = 250;

/** The people picker's source: loading, the members, an older server
 *  without per-person sharing, or a failure. */
type PeopleSource =
  | { kind: "loading" }
  | { kind: "ready"; people: Person[]; complete: boolean }
  | { kind: "unsupported" }
  | { kind: "failed" };

export function useSharePeople(
  profileId: string,
  query: string,
): {
  source: PeopleSource;
  /** Everyone seen so far, so a chosen person keeps the name after a search. */
  known: Record<string, Person>;
  found: { query: string; people: Person[] } | null;
  /** The first page is not everyone: typing searches the server (an email
   *  substring) instead of only the page in hand. */
  searchServer: boolean;
  retry: () => void;
} {
  const [source, setSource] = useState<PeopleSource>({ kind: "loading" });
  const [found, setFound] = useState<{ query: string; people: Person[] } | null>(null);
  const [known, setKnown] = useState<Record<string, Person>>({});
  const [attempt, setAttempt] = useState(0);
  const searchServer = source.kind === "ready" && !source.complete;

  useEffect(() => {
    let alive = true;
    setSource({ kind: "loading" });
    void fetchPeople(profileId).then((result) => {
      if (!alive) return;
      if ("people" in result) {
        setSource({ kind: "ready", people: result.people, complete: peopleComplete(result) });
        setKnown((seen) => withPeople(seen, result.people));
      } else setSource({ kind: "unsupported" in result ? "unsupported" : "failed" });
    });
    return () => {
      alive = false;
    };
  }, [profileId, attempt]);

  useEffect(() => {
    if (!searchServer || !query) return;
    let alive = true;
    const timer = window.setTimeout(() => {
      void fetchPeople(profileId, query).then((result) => {
        if (!alive || !("people" in result)) return;
        setFound({ query, people: result.people });
        setKnown((seen) => withPeople(seen, result.people));
      });
    }, SEARCH_DELAY_MS);
    return () => {
      alive = false;
      window.clearTimeout(timer);
    };
  }, [searchServer, query, profileId]);

  return { source, known, found, searchServer, retry: () => setAttempt((n) => n + 1) };
}

function withPeople(seen: Record<string, Person>, people: Person[]): Record<string, Person> {
  return { ...seen, ...Object.fromEntries(people.map((person) => [person.user_id, person])) };
}

/** Focus what `target` finds once the change in progress is on screen. */
export function focusSoon(target: () => HTMLElement | null): void {
  window.setTimeout(() => target()?.focus(), 0);
}
