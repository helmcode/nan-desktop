import { useI18n } from "../i18n";

const en = {
  title: "Projects", move: "Move to project", all: "All projects", add: "New project", create: "Create project", advanced: "Advanced options", auto: "Create automatically", name: "Project name",
  edit: "Edit project", folder: "Working folder", noFolder: "No folder", choose: "Choose folder…",
  unavailableFolder: "Folder unavailable", folderError: "Couldn’t open the folder. Try again.",
  forgetError: "The project was deleted. Some team skills may still reference it. Review their scope in Settings.",
  bindError: "Couldn’t save the working folder. Check access and try again.",
  folderHint: "Chats opened from this project will select this folder by default.",
  duplicate: "You already have a project with that name.", save: "Save", cancel: "Cancel",
  remove: "Delete project", confirm: "Delete", question: "Delete this project? Its original items will stay where they are.",
  copyError: "Could not copy the files. Check access and disk space, then try again.",
  fileCount: (n: number) => n === 1 ? "1 file" : n + " files",
  pluginError: "Could not apply the plugin changes. Check the selection and try again.",
  project: "Project", empty: "Start a project to organize conversations on this computer.",
  hint: "Start a new chat in this project.", loading: "Loading…",
  count: (n: number) => n === 1 ? "1 conversation" : `${n} conversations`,
  orgError: "We couldn’t verify your organization. Check your connection and try again.",
  readError: "Projects couldn’t be loaded on this computer. Try reopening the app.",
  saveError: "Changes couldn’t be saved on this computer. Check the available space and try again.",
};

const es: typeof en = {
  title: "Proyectos", move: "Mover a proyecto", all: "Todos los proyectos", add: "Nuevo proyecto", create: "Crear proyecto", advanced: "Opciones avanzadas", auto: "Crear automáticamente", name: "Nombre del proyecto",
  edit: "Editar proyecto", folder: "Carpeta de trabajo", noFolder: "Sin carpeta", choose: "Elegir carpeta…",
  unavailableFolder: "Carpeta no disponible", folderError: "No se pudo abrir la carpeta. Inténtalo de nuevo.",
  forgetError: "Se eliminó el proyecto. Algunas skills del equipo podrían seguir vinculadas a él. Revisa su ámbito en Ajustes.",
  bindError: "No se pudo guardar la carpeta de trabajo. Comprueba el acceso e inténtalo de nuevo.",
  folderHint: "Las conversaciones que abras desde este proyecto usarán esta carpeta por defecto.",
  duplicate: "Ya tienes un proyecto con ese nombre.", save: "Guardar", cancel: "Cancelar",
  remove: "Eliminar proyecto", confirm: "Eliminar", question: "¿Eliminar este proyecto? Conservarás los elementos originales.",
  copyError: "No se pudieron copiar los archivos. Revisa el acceso y el espacio disponible e inténtalo de nuevo.",
  fileCount: n => n === 1 ? "1 archivo" : n + " archivos",
  pluginError: "No se pudieron aplicar los cambios. Revisa la selección e inténtalo de nuevo.",
  project: "Proyecto", empty: "Crea un proyecto para organizar tus conversaciones en este equipo.",
  hint: "Inicia una conversación en este proyecto.", loading: "Cargando…",
  count: n => n === 1 ? "1 conversación" : `${n} conversaciones`,
  orgError: "No hemos podido verificar tu organización. Comprueba tu conexión e inténtalo de nuevo.",
  readError: "No se pudieron cargar los proyectos en este equipo. Vuelve a abrir la aplicación.",
  saveError: "No se pudieron guardar los cambios en este equipo. Comprueba el espacio disponible y vuelve a intentarlo.",
};

export function useProjectStrings() {
  return useI18n().locale === "es" ? es : en;
}
