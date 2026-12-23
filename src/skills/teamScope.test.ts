import { expect, it } from "vitest";
import { meta } from "../test/teamMock";
import { EMPTY_VIEW, pickableTeamSkills, scopedTeamView, usableTeamSkills } from "./team";

const report = meta("monthly", { title: "Report" });
const available = { ...EMPTY_VIEW, skills: [report] };
const cached = { ...available, adopted: [report.id], cached: { monthly: report.updated_at } };
const assigned = { ...cached, project_ids: { monthly: ["one"] } };

it("offers a chat only the skills that are on", () => {
  const view = { ...assigned, project_ids: {}, adopted: [report.id] };
  expect(pickableTeamSkills(view).map(({ title }) => title)).toEqual([report.title]);
  expect(pickableTeamSkills({ ...view, disconnected: [report.id] })).toEqual([]);
});

it("scopes adopted IDs for the composer without hiding library entries or promoting invalid assignments", () => {
  const view = {
    ...assigned, skills: [report, meta("global"), meta("empty"), meta("unused")],
    adopted: [report.id, "global", "empty"], project_ids: { monthly: ["one", "two"], empty: [] },
  };
  for (const id of ["one", "two"]) {
    expect(scopedTeamView(view, id).adopted).toEqual(["monthly", "global"]);
  }
  for (const id of ["three", null]) {
    expect(scopedTeamView(view, id).adopted).toEqual(["global"]);
    expect(usableTeamSkills(scopedTeamView(view, id))).toEqual([]);
  }
  expect(view.adopted).toEqual(["monthly", "global", "empty"]);
  expect(scopedTeamView(view, null).skills).toBe(view.skills);
  expect(scopedTeamView(cached, null).adopted).toEqual(["monthly"]);
});
