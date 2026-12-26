import { useI18n } from "../i18n";

const en = {
  title: "Projects", all: "All projects", add: "New project", create: "Create", name: "Project name",
  edit: "Edit project", folder: "Working folder", noFolder: "No folder", choose: "Choose folder…",
  unavailableFolder: "Folder unavailable", folderError: "Couldn’t open the folder. Try again.",
  forgetError: "The project was deleted. Some team skills may still reference it. Review their scope in Settings.",
  bindError: "Couldn’t save the working folder. Check access and try again.",
  folderHint: "Chats opened from this project will select this folder by default.",
  addTo: "Add to project", createAndAdd: "Create and add", manage: "Manage projects",
  recent: "Recent projects", selected: "Select a checked project to remove this item.",
  duplicate: "You already have a project with that name.", save: "Save", cancel: "Cancel",
  remove: "Delete project", confirm: "Delete", question: "Delete this project? Its original items will stay where they are.",
  empty: "Group related chats, files, images, videos and other projects on this computer.",
  hint: "Links keep the originals in place. If you delete an original, its link will stop working.",
  link: { file: "Link file", project: "Link project", chat: "Link chat", image: "Link image", video: "Link video" },
  type: { file: "File", project: "Project", chat: "Chat", image: "Image", video: "Video" },
  unavailable: { file: "Unavailable file", project: "Unavailable project", chat: "Unavailable chat", image: "Unavailable image", video: "Unavailable video" },
  unlink: (name: string) => `Unlink ${name}`,
  count: (n: number) => n === 1 ? "1 item" : `${n} items`,
  fileSource: "Files from", source: "Images from", loading: "Loading…",
  none: { file: "No other files in this chat.", project: "Create another project to link it here.", chat: "No other chats to link.",
    image: "No other images in this chat.", video: "No other videos to link." },
  orgError: "We couldn’t verify your organization. Check your connection and try again.",
  readError: "Projects couldn’t be loaded on this computer. Try reopening the app.",
  saveError: "Changes couldn’t be saved on this computer. Check the available space and try again.",
  loadError: "Some items couldn’t be loaded. Reopen this project to try again.",
};

const es: typeof en = {
  title: "Proyectos", all: "Todos los proyectos", add: "Nuevo proyecto", create: "Crear", name: "Nombre del proyecto",
  edit: "Editar proyecto", folder: "Carpeta de trabajo", noFolder: "Sin carpeta", choose: "Elegir carpeta…",
  unavailableFolder: "Carpeta no disponible", folderError: "No se pudo abrir la carpeta. Inténtalo de nuevo.",
  forgetError: "Se eliminó el proyecto. Algunas skills del equipo podrían seguir vinculadas a él. Revisa su ámbito en Ajustes.",
  bindError: "No se pudo guardar la carpeta de trabajo. Comprueba el acceso e inténtalo de nuevo.",
  folderHint: "Las conversaciones que abras desde este proyecto usarán esta carpeta por defecto.",
  addTo: "Añadir a proyecto", createAndAdd: "Crear y añadir", manage: "Gestionar proyectos",
  recent: "Proyectos recientes", selected: "Pulsa en un proyecto marcado para quitar este elemento.",
  duplicate: "Ya tienes un proyecto con ese nombre.", save: "Guardar", cancel: "Cancelar",
  remove: "Eliminar proyecto", confirm: "Eliminar", question: "¿Eliminar este proyecto? Conservarás los elementos originales.",
  empty: "Agrupa conversaciones, archivos, imágenes, vídeos y otros proyectos en este equipo.",
  hint: "Los elementos siguen en su sitio. Si eliminas el original, el enlace dejará de funcionar.",
  link: { file: "Vincular archivo", project: "Vincular proyecto", chat: "Vincular conversación", image: "Vincular imagen", video: "Vincular vídeo" },
  type: { file: "Archivo", project: "Proyecto", chat: "Conversación", image: "Imagen", video: "Vídeo" },
  unavailable: { file: "Archivo no disponible", project: "Proyecto no disponible", chat: "Conversación no disponible", image: "Imagen no disponible", video: "Vídeo no disponible" },
  unlink: (name) => `Desvincular ${name}`,
  count: (n) => n === 1 ? "1 elemento" : `${n} elementos`,
  fileSource: "Archivos de", source: "Imágenes de", loading: "Cargando…",
  none: { file: "No hay más archivos en esta conversación.", project: "Crea otro proyecto para vincularlo aquí.", chat: "No hay más conversaciones para vincular.",
    image: "No hay más imágenes en esta conversación.", video: "No hay más vídeos para vincular." },
  orgError: "No hemos podido verificar tu organización. Comprueba tu conexión e inténtalo de nuevo.",
  readError: "No se pudieron cargar los proyectos en este equipo. Vuelve a abrir la aplicación.",
  saveError: "No se pudieron guardar los cambios en este equipo. Comprueba el espacio disponible y vuelve a intentarlo.",
  loadError: "No se pudieron cargar algunos elementos. Vuelve a abrir el proyecto para intentarlo de nuevo.",
};

export function useProjectStrings() {
  return useI18n().locale === "es" ? es : en;
}
