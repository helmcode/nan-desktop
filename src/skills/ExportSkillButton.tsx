import { useState } from "react";
import { useI18n } from "../i18n";
import { exportSkill, type ExportProject } from "./api";
import type { Skill } from "./skills";

type Props = {
  skill: Skill;
  project: ExportProject | null;
};

export function ExportSkillButton({ skill, project }: Props) {
  const { locale } = useI18n();
  const [status, setStatus] = useState<"idle" | "saving" | "saved" | "failed">("idle");
  const es = locale === "es";
  const label = es ? `Exportar «${skill.title}» como .skill` : `Export "${skill.title}" as .skill`;
  const busy = status === "saving";

  async function save() {
    if (busy) return;
    setStatus("saving");
    try {
      const saved = await exportSkill(skill.id, project);
      setStatus(saved ? "saved" : "idle");
    } catch {
      setStatus("failed");
    }
  }

  return <div className="skill-export">
    <button type="button" className="btn btn-ghost btn-sm" aria-label={label} title={label}
      aria-busy={busy} disabled={busy} onClick={save}>
      {busy ? (es ? "Exportando…" : "Exporting…") : (es ? "Exportar .skill" : "Export .skill")}
    </button>
    {status === "saved" && <span role="status" className="skill-hint">
      {es ? "Skill exportada." : "Skill exported."}
    </span>}
    {status === "failed" && <span role="alert" className="inline-error">
      {es ? "No se pudo exportar la skill. Revisa los archivos y los permisos e inténtalo de nuevo."
        : "Could not export the skill. Check the files and permissions and try again."}
    </span>}
  </div>;
}
