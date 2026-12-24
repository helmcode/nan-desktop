import { describe, expect, it } from "vitest";
import { teamRow, teamView } from "./testData";
import { withLinkOf, withShared, withUseOf } from "./teamState";

const link = (remote_id: string) => ({ remote_id, remote_name: "releases", sha: "sha", local_updated_at: 1 });

describe("the answer for one plugin of the team", () => {
  it("changes only the use of that one", () => {
    const rows = [teamRow(), teamRow({ id: "t2" })];
    const now = teamView(rows, { adopted: ["t2"], disconnected: ["t2"], project_ids: { t2: ["web"] } });
    const done = teamView(rows, { adopted: ["t1"], project_ids: { t1: ["loose"] } });
    const next = withUseOf(now, done, "t1");
    expect(next.adopted).toEqual(["t2", "t1"]);
    expect(next.disconnected).toEqual(["t2"]);
    expect(next.project_ids).toEqual({ t2: ["web"], t1: ["loose"] });
  });

  it("changes only the link of that skill", () => {
    const now = teamView([], { links: { s2: link("t2"), s1: link("gone") } });
    expect(withLinkOf(now, teamView([], { links: { s1: link("t1") } }), "s1").links).toEqual({ s2: link("t2"), s1: link("t1") });
    expect(withLinkOf(now, teamView([]), "s1").links).toEqual({ s2: link("t2") });
  });
});

it("puts a shared skill in the library with its link, instead of the one there was", () => {
  const [other, old] = [teamRow({ id: "t2" }), teamRow({ status: "approved" })];
  const sent = teamRow({ status: "pending" });
  const done = teamView([], { links: { s1: link("t1") } });
  const next = withShared(teamView([other, old]), done, "s1", sent);
  expect(next.skills).toHaveLength(2);
  expect(next.skills).toEqual(expect.arrayContaining([other, sent]));
  expect(next.links).toEqual({ s1: link("t1") });
});
