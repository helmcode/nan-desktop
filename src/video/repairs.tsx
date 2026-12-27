// The export panel, editor and preview share the same requests. Only
// user-readable prompts go in chat; diagnostics stay in the video context.
import { useMemo, useSyncExternalStore } from "react";
import { useT } from "../i18n";
import { IconSparkles } from "../icons";
import type { Aspect, VideoAskContext, VideoProject } from "./api";
import { exportFixFor } from "./exportFix";
import { layoutProblems, type LayoutReport } from "./layoutCheck";
import { problemsForAssistant, type LintProblem } from "./lint";
import { changeRequest } from "./logic";

type Send = (text: string, context: VideoAskContext) => void;

export function sceneErrors(errors: LintProblem[], id: string) {
  return errors.filter((error) => error.file === `compositions/${id}.html`);
}

export function FixVideoButton({ project, problems, sceneIndex, onFix }: {
  project: VideoProject;
  problems: LintProblem[];
  sceneIndex?: number;
  onFix: Send;
}) {
  const t = useT();
  const video = { id: project.id, title: project.meta.title };
  const scene = sceneIndex === undefined ? null : changeRequest(t, video, project.meta.scenes, sceneIndex, null);
  const fix = () => {
    onFix(scene ? t.video.sceneFixText : t.video.askFixText, {
      ...(scene?.context ?? { project_id: video.id, title: video.title }),
      problems: problemsForAssistant(problems)
        .split("\n")
        .map((line) => line.replace(/^- /, ""))
        .filter(Boolean),
    });
  };
  return (
    <button type="button" className="btn btn-secondary btn-sm" onClick={fix}>
      <IconSparkles size={13} />
      {scene ? t.video.sceneFix(scene.context.scene_title!) : t.video.askFix}
    </button>
  );
}

// Manual repair only becomes available when the automatic flow has
// stopped. A format can affect several scenes; preserve its entire report.
export function useLayoutRepairs(profileId: string, projectId: string, title: string, onFix?: Send) {
  const t = useT();
  const flow = useMemo(() => exportFixFor(profileId, projectId), [profileId, projectId]);
  const fix = useSyncExternalStore(flow.subscribe, flow.getSnapshot);
  const phrase = (aspects: Aspect[]) => t.video.formatsPhrase(...aspects.map((aspect) => t.video.aspectInline[aspect]));
  const repair = (aspects: Aspect[], report: LayoutReport, own: boolean) => {
    const formats = phrase(aspects);
    return {
      formats,
      clipped: (id: string) => aspects.filter((aspect) => report[aspect]?.some((issue) => issue.scene === id)),
      run: () => {
        if (!onFix) return;
        if (own) flow.dismissOwn();
        else flow.dismiss();
        onFix(own ? t.video.layoutOwnFixText(formats) : t.video.layoutFixText(formats, phrase([fix.own])), {
          project_id: projectId,
          title,
          problems: layoutProblems(report, aspects),
        });
      },
    };
  };
  const extraRepair = fix.status.kind === "stuck" ? repair(fix.status.aspects, fix.status.report, false) : null;
  const ownRepair = fix.ownBroken ? repair([fix.own], { [fix.own]: fix.ownBroken }, true) : null;
  return { flow, fix, phrase, extraRepair, ownRepair };
}
