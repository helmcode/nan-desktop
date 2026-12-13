// @vitest-environment jsdom
import { afterEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { I18nProvider } from "../i18n";
import { SkillPicker } from "./SkillPicker";
import { SkillsView, type SkillsViewProps, type TeamProps } from "./SkillsView";
import { type Skill } from "./skills";
import { EMPTY_VIEW, type TeamMeta } from "./team";

const skill: Skill = {
  id: "local", name: "notes", title: "Notas", description: "Resumen de notas",
  references: [], instructions: "Resume las notas.", created_at: 1, updated_at: 2,
};

function team(data?: Partial<TeamMeta>): TeamProps {
  const row: TeamMeta = {
    id: "team", title: skill.title, name: skill.name, description: skill.description, mine: true,
    status: "pending", featured: false, author_name: "Ana", updated_at: "", bundle_bytes: 50, ...data,
  };
  return {
    profileId: "helmcode", sharing: true, onUse: vi.fn(), onState: vi.fn(), onSignIn: vi.fn(), onRetry: vi.fn(),
    state: {
      problem: null,
      view: data ? { ...EMPTY_VIEW, skills: [row], links: { local: { remote_id: row.id, sha: "s", local_updated_at: 2 } } } : EMPTY_VIEW,
    },
  };
}

function show(props: Partial<SkillsViewProps>) {
  render(<I18nProvider initial="es">
    <SkillsView skills={[skill]} form={null} loadError={false} onFormChange={vi.fn()} onSaved={vi.fn()}
      onDeleted={vi.fn()} onBack={vi.fn()} onUse={vi.fn()} {...props} />
  </I18nProvider>);
}

afterEach(cleanup);

it("opens a reusable weekly report example as an editable draft without saving or sharing", () => {
  const change = vi.fn(), save = vi.fn();
  show({ skills: [], onFormChange: change, onSaved: save });
  expect(screen.getByText(/informe semanal a partir de tus notas/i)).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Probar el ejemplo del informe semanal" }));
  expect(change).toHaveBeenCalledWith(expect.objectContaining({
    id: null, title: "Informe semanal", description: expect.stringContaining("notas"),
    instructions: expect.stringContaining("próximos pasos"), references: [],
  }));
  expect(save).not.toHaveBeenCalled();
});

it("explains the same task from the empty chat picker", () => {
  render(<I18nProvider initial="es">
    <SkillPicker items={[]} activeIndex={0} hasSkills={false} onPick={vi.fn()} onCreate={vi.fn()} />
  </I18nProvider>);
  expect(screen.getByText(/informe semanal a partir de tus notas/i)).toBeTruthy();
});

it("marks a private draft and explains how saving works", () => {
  show({ team: team() });
  expect(screen.getByText("Solo tú puedes usar esta copia.")).toBeTruthy();
  cleanup();
  show({ form: { ...skill, fromChat: false }, team: team({ status: "approved" }) });
  expect(screen.getByText("Guardar solo actualiza tu copia privada. Puedes compartir los cambios después.")).toBeTruthy();
});

it("distinguishes a first submission from a revision with an approved version still in use", () => {
  show({ team: team({ status: "pending" }) });
  expect(screen.getByText("Tu equipo aún no puede usar esta skill.")).toBeTruthy();
  cleanup();
  show({ team: team({ status: "pending", approved_sha256: "old" }) });
  expect(screen.getByText("Tu equipo sigue usando la versión aprobada.")).toBeTruthy();
  expect(screen.getByText("Pendiente de aprobación").getAttribute("title")).toBe(
    "La nueva versión necesita aprobación antes de que tu equipo pueda usarla.",
  );
});

it("distinguishes the live team version from newer private changes", () => {
  show({ team: team({ status: "approved" }) });
  expect(screen.getByText("Todo tu equipo puede usar esta versión.")).toBeTruthy();
  cleanup();
  show({ team: team({ status: "approved" }), skills: [{ ...skill, updated_at: 3 }] });
  expect(screen.getByText("Tu equipo sigue usando la versión aprobada.")).toBeTruthy();
  expect(screen.getByText("Cambios privados")).toBeTruthy();
  expect(screen.getByText(/Tus últimos cambios son privados/)).toBeTruthy();
});

it("never presents a people-only or hidden version as available to the team", () => {
  show({ team: team({ status: "pending", audience: "people", pending_audience: "org", approved_sha256: "old",
    recipients: [{ user_id: "1", name: "Luis" }] }) });
  expect(screen.queryByText("Tu equipo sigue usando la versión aprobada.")).toBeNull();
  expect(screen.getByText(/1 persona/)).toBeTruthy();
  cleanup();
  show({ team: team({ status: "hidden", approved_sha256: "old", audience: "people", recipients: [{ user_id: "1", name: "Luis" }] }) });
  expect(screen.queryByText(/Luis/)).toBeNull();
  expect(screen.getByText("Esta skill no está disponible en la biblioteca del equipo.")).toBeTruthy();
});

it("does not claim the cached audience is up to date offline", () => {
  const offline = team({ status: "approved" });
  offline.state.problem = "offline";
  show({ team: offline });
  expect(screen.getByText(/No se ha podido comprobar quién tiene acceso/)).toBeTruthy();
  expect(screen.queryByText("Todo tu equipo puede usar esta versión.")).toBeNull();
});
