import { useI18n } from "../i18n";

const en = {
  title: "Projects", all: "All projects", add: "New project", create: "Create", name: "Project name",
  duplicate: "You already have a project with that name.", save: "Save", cancel: "Cancel",
  remove: "Delete project", confirm: "Delete", question: "Delete this project? Its original items will stay where they are.",
  empty: "Group related chats, images, videos and other projects on this computer.",
  hint: "Links keep the originals in place. If you delete an original, its link will stop working.",
  link: { project: "Link project", chat: "Link chat", image: "Link image", video: "Link video" },
  type: { project: "Project", chat: "Chat", image: "Image", video: "Video" },
  unavailable: { project: "Unavailable project", chat: "Unavailable chat", image: "Unavailable image", video: "Unavailable video" },
  unlink: (name: string) => `Unlink ${name}`,
  count: (n: number) => n === 1 ? "1 item" : `${n} items`,
  source: "Images from", loading: "Loading…",
  none: { project: "Create another project to link it here.", chat: "No other chats to link.",
    image: "No other images in this chat.", video: "No other videos to link." },
  orgError: "We couldn’t verify your organization. Check your connection and try again.",
  readError: "Projects couldn’t be loaded on this computer. Try reopening the app.",
  saveError: "Changes couldn’t be saved on this computer. Check the available space and try again.",
  loadError: "Some items couldn’t be loaded. Reopen this project to try again.",
};

const es: typeof en = {
  title: "Proyectos", all: "Todos los proyectos", add: "Nuevo proyecto", create: "Crear", name: "Nombre del proyecto",
  duplicate: "Ya tienes un proyecto con ese nombre.", save: "Guardar", cancel: "Cancelar",
  remove: "Eliminar proyecto", confirm: "Eliminar", question: "¿Eliminar este proyecto? Conservarás los elementos originales.",
  empty: "Agrupa conversaciones, imágenes, vídeos y otros proyectos en este equipo.",
  hint: "Los elementos siguen en su sitio. Si eliminas el original, el enlace dejará de funcionar.",
  link: { project: "Vincular proyecto", chat: "Vincular conversación", image: "Vincular imagen", video: "Vincular vídeo" },
  type: { project: "Proyecto", chat: "Conversación", image: "Imagen", video: "Vídeo" },
  unavailable: { project: "Proyecto no disponible", chat: "Conversación no disponible", image: "Imagen no disponible", video: "Vídeo no disponible" },
  unlink: (name) => `Desvincular ${name}`,
  count: (n) => n === 1 ? "1 elemento" : `${n} elementos`,
  source: "Imágenes de", loading: "Cargando…",
  none: { project: "Crea otro proyecto para vincularlo aquí.", chat: "No hay más conversaciones para vincular.",
    image: "No hay más imágenes en esta conversación.", video: "No hay más vídeos para vincular." },
  orgError: "No hemos podido verificar tu organización. Comprueba tu conexión e inténtalo de nuevo.",
  readError: "No se pudieron cargar los proyectos en este equipo. Vuelve a abrir la aplicación.",
  saveError: "No se pudieron guardar los cambios en este equipo. Comprueba el espacio disponible y vuelve a intentarlo.",
  loadError: "No se pudieron cargar algunos elementos. Vuelve a abrir el proyecto para intentarlo de nuevo.",
};

export function useProjectStrings() {
  return useI18n().locale === "es" ? es : en;
}
