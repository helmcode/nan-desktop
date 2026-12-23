import { useI18n } from "../i18n";

const en = {
  title: "Plugins",
  back: "Back",
  create: "Create plugin",
  loading: "Loading…",
  loadFailed: "Could not load your plugins. Try again in a moment.",
  gone: "This plugin can't be opened. It may have been deleted.",
  tryAgain: "Try again",
  everywhere: "In the whole app",
  empty: "You have no plugins yet",
  emptyHint: "Connect a service you already use or create a plugin with your own instructions.",
  created: (name: string) => `“${name}” is ready to use in your chats.`,
  pieces: (connectors: number, skills: number) =>
    [
      connectors > 0 && (connectors === 1 ? "1 connector" : `${connectors} connectors`),
      skills > 0 && (skills === 1 ? "1 skill" : `${skills} skills`),
    ]
      .filter(Boolean)
      .join(" · "),
  use: (name: string) => `Use ${name}`,
  authorize: "Authorize",
  authorizeOne: (name: string) => `Authorize ${name}`,
  status: {
    unreadable: "Can't be read",
    off: "Off",
    authorize: (names: readonly string[]) =>
      names.length === 1 ? `${names[0]} needs authorization` : `${names.length} connectors need authorization`,
    failed: (names: readonly string[]) =>
      names.length === 1 ? `Can't connect to ${names[0]}` : `Can't connect to ${names.length} connectors`,
    connecting: "Connecting…",
    connected: "Connected",
  },
  unreadable: {
    unnamed: "Plugin without a folder",
    reveal: "Show in folder",
    delete: "Delete",
    confirm: (name: string) => `Delete “${name}”?`,
    body: "Its files and saved credentials will be deleted. This can't be undone.",
  },
  form: {
    name: "Name",
    description: "Description (optional)",
    filled: "Taken from the piece you added. You can change it.",
    pieces: "Pieces",
    piecesHint: "Add at least one connector or one skill.",
    cancel: "Cancel",
    save: "Save",
    leave: "Leave without creating the plugin?",
    leaveBody: "The pieces you added will be lost.",
    leaveConfirm: "Leave",
  },
  detail: {
    edit: "Edit",
    connectors: "Connectors",
    skills: "Skills",
    delete: "Delete plugin",
    confirm: (name: string) => `Delete “${name}”?`,
    /** What goes with the plugin. */
    body: (connectors: number, skills: number) => {
      const parts = [
        connectors > 0 &&
          (connectors === 1 ? "its connector, with its saved credentials" : `its ${connectors} connectors, with their saved credentials`),
        skills > 0 && (skills === 1 ? "its skill" : `its ${skills} skills`),
      ].filter(Boolean);
      return `This deletes ${parts.join(", and ")}. It can't be undone.`;
    },
    confirmLabel: "Delete",
  },
  piece: {
    connector: "Connector",
    skill: (files: number) => (files === 0 ? "Skill" : files === 1 ? "Skill · 1 file" : `Skill · ${files} files`),
    edit: (name: string) => `Edit ${name}`,
    remove: (name: string) => `Remove ${name}`,
    removeTitle: (name: string) => `Remove “${name}” from the plugin?`,
    removeConnector: "Its saved credentials will be deleted. This can't be undone.",
    removeSkill: "Its instructions and files will be deleted. This can't be undone.",
    removeConfirm: "Remove",
  },
  connector: {
    add: "Add connector",
    addTitle: "Add connector to the plugin",
    editTitle: "Edit connector",
    catalog: "Catalog",
    custom: "Custom",
    submit: "Add",
    addOne: (name: string) => `Add ${name}`,
    adding: "Adding…",
    save: "Save",
    addAnyway: "Add anyway",
    saveAnyway: "Save anyway",
    repeated: (plugin: string) =>
      `You already use this address in the plugin “${plugin}”. You can add it, but you will have to authorize it again.`,
  },
  skill: {
    add: "Add skill",
    addTitle: "Add skill to the plugin",
    editTitle: "Edit skill",
    write: "Write",
    import: "Import file",
    name: "Name",
    when: "When to use it",
    whenHint: "The assistant reads this to decide when to load the skill.",
    instructions: "Instructions",
    files: "Files",
    addFiles: "Add files",
    removeFile: (name: string) => `Remove ${name}`,
    save: "Save",
    importHint: "A SKILL.md, a folder or a zip with one skill.",
    pickFile: "Choose file",
    pickFolder: "Choose folder",
    importing: "Importing…",
  },
  errors: {
    generic: "That did not work. Try again in a moment.",
    stale: "The plugin has changed. Check it again.",
    vault: "The system keychain can't be opened, so credentials can't be read or saved.",
    notFound: "This plugin no longer exists.",
    wholePlugin: "This is a complete plugin. Import it from Plugins.",
    nameRequired: "Give the plugin a name.",
    nameLong: "The name can have at most 120 characters.",
    descriptionLong: "The description can have at most 1024 characters.",
    piecesRequired: "A plugin needs at least one connector or one skill.",
    tooManyConnectors: "A plugin can have at most 10 connectors.",
    tooManySkills: "A plugin can have at most 20 skills.",
    tooLarge: "The plugin is too large. It can take up to 16 MB.",
    secret: (path: string) => `“${path}” seems to contain a password or a key. Remove it and try again.`,
    newer: "It was made with a newer version of the app. Update the app to use it.",
    readOnly: "The app does not have permission to write in the plugin's folder.",
    missing: "Its folder is missing.",
    damaged: "Some of its files are damaged.",
  },
};

const es: typeof en = {
  title: "Plugins",
  back: "Volver",
  create: "Crear plugin",
  loading: "Cargando…",
  loadFailed: "No se han podido cargar tus plugins. Inténtalo de nuevo en un momento.",
  gone: "No se puede abrir este plugin. Puede que se haya eliminado.",
  tryAgain: "Reintentar",
  everywhere: "En toda la app",
  empty: "Aún no tienes plugins",
  emptyHint: "Conecta un servicio que ya uses o crea un plugin con tus propias instrucciones.",
  created: (name) => `«${name}» ya se puede usar en tus chats.`,
  pieces: (connectors, skills) =>
    [
      connectors > 0 && (connectors === 1 ? "1 conector" : `${connectors} conectores`),
      skills > 0 && (skills === 1 ? "1 skill" : `${skills} skills`),
    ]
      .filter(Boolean)
      .join(" · "),
  use: (name) => `Usar ${name}`,
  authorize: "Autorizar",
  authorizeOne: (name) => `Autorizar ${name}`,
  status: {
    unreadable: "No se puede leer",
    off: "Desactivado",
    authorize: (names) =>
      names.length === 1 ? `Falta autorizar ${names[0]}` : `Falta autorizar ${names.length} conectores`,
    failed: (names) =>
      names.length === 1 ? `Sin conexión con ${names[0]}` : `Sin conexión con ${names.length} conectores`,
    connecting: "Conectando…",
    connected: "Conectado",
  },
  unreadable: {
    unnamed: "Plugin sin carpeta",
    reveal: "Mostrar en la carpeta",
    delete: "Eliminar",
    confirm: (name) => `¿Eliminar «${name}»?`,
    body: "Se eliminarán sus archivos y las credenciales guardadas. No se puede deshacer.",
  },
  form: {
    name: "Nombre",
    description: "Descripción (opcional)",
    filled: "Lo hemos tomado de la pieza que has añadido. Puedes cambiarlo.",
    pieces: "Piezas",
    piecesHint: "Añade al menos un conector o una skill.",
    cancel: "Cancelar",
    save: "Guardar",
    leave: "¿Salir sin crear el plugin?",
    leaveBody: "Se perderán las piezas que has añadido.",
    leaveConfirm: "Salir",
  },
  detail: {
    edit: "Editar",
    connectors: "Conectores",
    skills: "Skills",
    delete: "Eliminar plugin",
    confirm: (name) => `¿Eliminar «${name}»?`,
    body: (connectors, skills) => {
      const parts = [
        connectors > 0 &&
          (connectors === 1 ? "su conector, con las credenciales guardadas" : `sus ${connectors} conectores, con las credenciales guardadas`),
        skills > 0 && (skills === 1 ? "su skill" : `sus ${skills} skills`),
      ].filter(Boolean);
      const verb = connectors + skills === 1 ? "Se eliminará" : "Se eliminarán";
      return `${verb} ${parts.join(", y ")}. No se puede deshacer.`;
    },
    confirmLabel: "Eliminar",
  },
  piece: {
    connector: "Conector",
    skill: (files) => (files === 0 ? "Skill" : files === 1 ? "Skill · 1 archivo" : `Skill · ${files} archivos`),
    edit: (name) => `Editar ${name}`,
    remove: (name) => `Quitar ${name}`,
    removeTitle: (name) => `¿Quitar «${name}» del plugin?`,
    removeConnector: "Se eliminarán las credenciales guardadas. No se puede deshacer.",
    removeSkill: "Se eliminarán sus instrucciones y sus archivos. No se puede deshacer.",
    removeConfirm: "Quitar",
  },
  connector: {
    add: "Añadir conector",
    addTitle: "Añadir conector al plugin",
    editTitle: "Editar conector",
    catalog: "Catálogo",
    custom: "Personalizado",
    submit: "Añadir",
    addOne: (name) => `Añadir ${name}`,
    adding: "Añadiendo…",
    save: "Guardar",
    addAnyway: "Añadir igualmente",
    saveAnyway: "Guardar igualmente",
    repeated: (plugin) =>
      `Ya usas esta dirección en el plugin «${plugin}». Puedes añadirla, pero tendrás que autorizarla otra vez.`,
  },
  skill: {
    add: "Añadir skill",
    addTitle: "Añadir skill al plugin",
    editTitle: "Editar skill",
    write: "Escribir",
    import: "Importar archivo",
    name: "Nombre",
    when: "Cuándo usarla",
    whenHint: "El asistente lo lee para decidir cuándo cargar la skill.",
    instructions: "Instrucciones",
    files: "Archivos",
    addFiles: "Añadir archivos",
    removeFile: (name) => `Quitar ${name}`,
    save: "Guardar",
    importHint: "Un SKILL.md, una carpeta o un zip con una skill.",
    pickFile: "Elegir archivo",
    pickFolder: "Elegir carpeta",
    importing: "Importando…",
  },
  errors: {
    generic: "No ha funcionado. Inténtalo de nuevo en un momento.",
    stale: "El plugin ha cambiado. Revísalo otra vez.",
    vault: "No se puede abrir el llavero del sistema, así que las credenciales no se pueden leer ni guardar.",
    notFound: "Este plugin ya no existe.",
    wholePlugin: "Esto es un plugin completo. Impórtalo desde Plugins.",
    nameRequired: "Ponle un nombre al plugin.",
    nameLong: "El nombre puede tener como máximo 120 caracteres.",
    descriptionLong: "La descripción puede tener como máximo 1024 caracteres.",
    piecesRequired: "Un plugin necesita al menos un conector o una skill.",
    tooManyConnectors: "Un plugin puede tener como máximo 10 conectores.",
    tooManySkills: "Un plugin puede tener como máximo 20 skills.",
    tooLarge: "El plugin es demasiado grande. Puede ocupar hasta 16 MB.",
    secret: (path) => `Parece que «${path}» contiene una contraseña o una clave. Quítala e inténtalo de nuevo.`,
    newer: "Se hizo con una versión más nueva de la app. Actualiza la app para usarlo.",
    readOnly: "La app no tiene permiso para escribir en la carpeta del plugin.",
    missing: "Falta su carpeta.",
    damaged: "Algunos de sus archivos están dañados.",
  },
};

export type PluginStrings = typeof en;

export function usePluginStrings(): PluginStrings {
  return useI18n().locale === "es" ? es : en;
}
