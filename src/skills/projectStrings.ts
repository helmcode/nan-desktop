import { useI18n } from "../i18n";

const en = {
  project: "Project", global: "Global", heading: "Project skills", refresh: "Refresh",
  folder: "Select the project folder in the chat to review its skills. You can set the folder when editing the project.",
  manual: "Starts with manual use only",
  empty: "This project has no skills in .nan/skills yet.",
  loadError: "Couldn’t load the skills in this project. Check your folder access and refresh.",
  pending: "Review required", auto: "Allow automatic use", approve: "Approve skill",
  approveError: "Couldn’t approve this version. Refresh and check the files again.",
  review: "Review these instructions and the listed files in the project folder. Approve only skills you trust.",
};
const es: typeof en = {
  project: "Proyecto", global: "Global", heading: "Skills del proyecto", refresh: "Actualizar",
  folder: "Selecciona la carpeta del proyecto en el chat para revisar sus skills. Puedes asignarla al editar el proyecto.",
  manual: "Al principio solo podrás usarla manualmente",
  empty: "Este proyecto aún no tiene skills en .nan/skills.",
  loadError: "No se pudieron cargar las skills del proyecto. Comprueba el acceso a la carpeta y actualiza la lista.",
  pending: "Pendiente de revisión", auto: "Permitir el uso automático", approve: "Aprobar skill",
  approveError: "No se pudo aprobar esta versión. Actualiza la lista y vuelve a revisar los archivos.",
  review: "Revisa las instrucciones y los archivos indicados en la carpeta del proyecto. Aprueba solo las skills en las que confíes.",
};

export function useProjectSkillStrings() {
  return useI18n().locale === "es" ? es : en;
}

export function isProjectSkill(skill: { id: string }) {
  return skill.id.startsWith("project:");
}
