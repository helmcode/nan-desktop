import { useId, useState, type ReactNode } from "react";
import { useEscape } from "../escapeLayers";
import { useI18n, useT } from "../i18n";

export type SkillScope = string[] | null;
type Choice = { id: string; title: string };

export function useScopeStrings() {
  const { locale } = useI18n();
  return locale === "es" ? {
    global: "Global", saving: "Guardando ámbito…",
    elsewhere: "Esta skill no está disponible en este chat. Para usarla aquí, cambia su ámbito.",
    projectsUnavailable: "Los proyectos no están disponibles. Puedes instalar la skill en global o intentarlo más tarde.",
    projects: "Proyectos", save: "Guardar ámbito", choose: "¿Dónde quieres usar esta skill?",
    edit: "Cambiar ámbito", editLabel: (name: string) => `Cambiar ámbito de «${name}»`,
    unavailable: "Proyecto no disponible", noProjects: "No hay proyectos disponibles.",
  } : {
    global: "Global", saving: "Saving scope…",
    elsewhere: "This skill is unavailable in this chat. Change its scope to use it here.",
    projectsUnavailable: "Projects are unavailable. You can install globally or try again later.",
    projects: "Projects", save: "Save scope", choose: "Where do you want to use this skill?",
    edit: "Change scope", editLabel: (name: string) => `Change scope for "${name}"`,
    unavailable: "Project unavailable", noProjects: "No projects available.",
  };
}

export function ScopeLabel({ ids, projects }: { ids: SkillScope; projects: Choice[] }) {
  const s = useScopeStrings();
  const names = ids?.map(id => projects.find(project => project.id === id)?.title ?? s.unavailable);
  return <p className="skill-provenance">{ids ? [s.projects, ...(names ?? [])].join(" · ") : s.global}</p>;
}

type Props = {
  projects: Choice[];
  initial: SkillScope;
  multiple?: boolean;
  busy?: boolean;
  allowStop?: boolean;
  action?: { label: string; busyLabel: string; disabled?: boolean; destructive?: boolean };
  onScopeChange?: () => void;
  children?: ReactNode;
  extraAction?: (scope: SkillScope) => ReactNode;
  onCancel: () => void;
  onSave: (ids: SkillScope) => void;
};

/** A null selection represents Global. An empty project selection can only
 * be confirmed by an explicit Stop action on a previously scoped skill. */
export function ScopePicker({
  projects, initial, multiple, busy, allowStop, action, onScopeChange, children, extraAction, onCancel, onSave,
}: Props) {
  const s = useScopeStrings();
  const t = useT().skills;
  const group = useId();
  const [global, setGlobal] = useState(initial === null);
  const [selected, setSelected] = useState(initial ?? []);
  const ids = selected.filter(id => projects.some(project => project.id === id));
  const empty = !global && ids.length === 0;
  useEscape(true, e => {
    e.preventDefault();
    if (!busy) onCancel();
  });

  return <fieldset className="skill-scope" disabled={busy}>
    <legend>{s.choose}</legend>
    <div className="skill-scope-options">
      <label><input type="radio" name={group} checked={global} onChange={() => { setGlobal(true); onScopeChange?.(); }} autoFocus={initial === null} />{s.global}</label>
      <label><input type="radio" name={group} checked={!global} onChange={() => { setGlobal(false); onScopeChange?.(); }} autoFocus={initial !== null}
        disabled={!projects.length && initial === null} />{s.projects}</label>
    </div>
    {!global && <div className="skill-scope-projects">
      {!projects.length && <span>{s.noProjects}</span>}
      {projects.map(({ id, title }) => <label key={id}>
        <input type={multiple ? "checkbox" : "radio"} name={group + "-project"} checked={ids.includes(id)}
          onChange={event => {
            onScopeChange?.();
            if (!multiple) setSelected([id]);
            else setSelected(event.target.checked ? [...ids, id] : ids.filter(value => value !== id));
          }} />
        {title}
      </label>)}
    </div>}
    {children}
    <div className="skill-scope-options">
      <button type="button" className="btn btn-secondary btn-sm" onClick={onCancel}>{t.cancel}</button>
      <button type="button" className={(empty && allowStop) || action?.destructive ? "btn btn-danger btn-sm" : "btn btn-primary btn-sm"}
        disabled={(empty && !allowStop) || action?.disabled} onClick={() => onSave(global ? null : ids)}>
        {empty && allowStop ? t.team.stopUsing : busy ? action?.busyLabel ?? s.saving : action?.label ?? s.save}
      </button>
      {extraAction?.(global ? null : ids)}
    </div>
  </fieldset>;
}
