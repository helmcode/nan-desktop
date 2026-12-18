import { useState, type ReactNode } from "react";
import { ExportSkillButton } from "./ExportSkillButton";
import { ConnectedSwitch } from "./ConnectedSwitch";
import { useProjectSkillStrings } from "./projectStrings";
import type { Skill } from "./skills";
import type { ProjectSkill, useProjectSkills } from "./useProjectSkills";

type Props = ReturnType<typeof useProjectSkills>;

export function ProjectSkillReview({ hasFolder, project, pending, skills, error, approve, refresh }: Props) {
  const s = useProjectSkillStrings();
  if (!hasFolder) return <p className="skill-hint">{s.folder}</p>;
  return <section className="project-skills" aria-label={s.heading}>
    <div className="skills-toolbar">
      <h2>{s.heading}</h2>
      <button type="button" className="btn btn-ghost btn-sm" onClick={refresh}>{s.refresh}</button>
    </div>
    {error && <p role="alert" className="inline-error">{s.loadError}</p>}
    {!error && !pending.length && !skills.length && <p className="skill-hint">{s.empty}</p>}
    {pending.map(skill => <Pending key={skill.id} skill={skill} approve={approve} />)}
    {skills.map(skill => <div key={skill.id} className="project-skill">
      <SkillContent skill={skill} />
      <div className="skills-toolbar">
        <ConnectedSwitch id={skill.id} title={skill.title} connected={skill.connected === true}
          persist={approve} />
        {project && <ExportSkillButton skill={skill} project={project} />}
      </div>
    </div>)}
  </section>;
}

function SkillContent({ skill, children }: { skill: Skill; children?: ReactNode }) {
  const s = useProjectSkillStrings();
  return <details>
    <summary>
      <strong>{skill.title}</strong>
      {children && <span className="skill-badge skill-badge-pending">{s.pending}</span>}
    </summary>
    <p className="skill-hint">.nan/skills/{skill.name}/SKILL.md</p>
    <p>{skill.description}</p>
    <pre>{skill.instructions}</pre>
    <ul>
      {skill.references.map(ref => <li key={ref.name}>references/{ref.name}</li>)}
      {skill.files?.map(file => <li key={file.path}>{file.path}</li>)}
    </ul>
    {children}
  </details>;
}

function Pending({ skill, approve }: { skill: ProjectSkill; approve: Props["approve"] }) {
  const s = useProjectSkillStrings();
  const [auto, setAuto] = useState(false);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);

  async function accept() {
    if (busy) return;
    setBusy(true);
    setFailed(false);
    try {
      await approve(skill.id, auto);
    } catch {
      setFailed(true);
    } finally {
      setBusy(false);
    }
  }

  return <div className="project-skill">
    <SkillContent skill={skill}>
      <p className="skill-hint">{s.review}</p>
      <div className="skills-toolbar">
        {skill.connected === false ? <span className="skill-hint">{s.manual}</span> : <label>
          <input type="checkbox" checked={auto} disabled={busy} onChange={e => setAuto(e.target.checked)} />
          {" "}{s.auto}
        </label>}
        <button type="button" className="btn btn-primary btn-sm" disabled={busy} onClick={accept}>{s.approve}</button>
      </div>
      {failed && <p role="alert" className="inline-error">{s.approveError}</p>}
    </SkillContent>
  </div>;
}
