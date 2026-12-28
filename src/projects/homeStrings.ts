import { useI18n } from "../i18n";

const es = {
  intelligence: "Inteligencia", placeholder: "¿En qué podemos trabajar?", history: "Conversaciones", search: "Buscar conversaciones",
  empty: "Las conversaciones de este proyecto comparten las mismas instrucciones y archivos.",
  actions: "Opciones del proyecto", rename: "Cambiar nombre", add: "Añadir", edit: "Editar",
  change: "Cambiar", folder: "Carpeta", instructions: "Instrucciones", files: "Archivos", plugins: "Plugins",
  attach: "Adjuntar a este mensaje", plus: "Adjuntar o usar un plugin", projectFiles: "Archivos del proyecto",
  projectPlugins: "Plugins del proyecto", choose: "Elige un proyecto para esta conversación",
  none: "No hay conversaciones que coincidan.", resources: "Recursos del proyecto",
};
const en: typeof es = {
  intelligence: "Intelligence", placeholder: "What can we work on?", history: "Conversations", search: "Search conversations",
  empty: "Conversations in this project share the same instructions and files.",
  actions: "Project options", rename: "Rename", add: "Add", edit: "Edit",
  change: "Change", folder: "Folder", instructions: "Instructions", files: "Files", plugins: "Plugins",
  attach: "Attach to this message", plus: "Attach or use a plugin", projectFiles: "Project files",
  projectPlugins: "Project plugins", choose: "Choose a project for this conversation",
  none: "No matching conversations.", resources: "Project resources",
};
export function useHomeStrings() { return useI18n().locale === "es" ? es : en; }
