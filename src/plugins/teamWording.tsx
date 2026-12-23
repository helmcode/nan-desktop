// The texts of the team library, whose functions and dialogs call "skill"
// what is shared, for the screens where it is a plugin.

import { useMemo, type ReactNode } from "react";
import { useI18n, WithStrings, type Locale, type Strings } from "../i18n";

type Skills = Strings["skills"];
interface Wording {
  team: Partial<Skills["team"]>;
  errors: Partial<Skills["errors"]>;
}

const en: Wording = {
  team: {
    intro: "Plugins that your organization approved for everyone and plugins shared with you.",
    notLive: "Your team can't use this plugin yet.",
    unavailable: "This plugin is not available in the team library.",
    empty: "Your team hasn't shared any plugins yet.",
    disabled: "Your organization doesn't have shared plugins turned on",
    shareFailed: "The plugin could not be shared. Try again.",
    stale:
      "This plugin changed in the meantime, here or in the team library (an administrator may have hidden or reviewed it). Close this window and try again.",
    nameTaken: "Your team already has a plugin with this name. Rename it and share it again.",
    libraryFull: "Your team's library is full. Ask an administrator to free up space by deleting plugins.",
    limitReached: "Your team has too many plugins waiting for review. Ask an administrator to review them.",
    nameMismatch: "The plugin's name in the library no longer matches. Remove it from the queue and share it again.",
    shareSecretDetected: (name) => `${name} seems to contain credentials. Remove them and share the plugin again.`,
    titleEmpty: "Give the plugin a name before sharing it.",
    forbidden: "You don't have access to your organization's plugins.",
    invalid: "This plugin has a file that the app can't accept.",
    generic: "Your team's plugins could not be loaded. Try again.",
    recipientIsAuthor: "You can't share a plugin with yourself. Remove yourself from the list of people.",
  },
  errors: {
    bundleTooLarge: "The plugin is too large with its files (256 KB at most).",
    tooManyFiles: "A shared plugin can have up to 5 reference files.",
    descriptionEmpty: "Say in one line what the plugin is for.",
    notFound: "That plugin no longer exists.",
    notShareable: "Only plugins whose files are text references can be shared with your team. Remove the other files first.",
  },
};

const es: Wording = {
  team: {
    intro: "Plugins que tu organización ha aprobado para todos y plugins compartidos contigo.",
    pendingHint: "Un administrador debe aprobarlo antes de que lo vea tu equipo.",
    notLive: "Tu equipo aún no puede usar este plugin.",
    unavailable: "Este plugin no está disponible en la biblioteca del equipo.",
    warning: "Tu nombre aparecerá como autor. Un administrador lo revisará antes de que el equipo lo vea.",
    warningPeople:
      "Tu nombre aparecerá como autor. Solo lo verán las personas que elijas, desde ahora y sin revisión de un administrador.",
    empty: "Tu equipo todavía no ha compartido plugins.",
    disabled: "Tu organización no tiene plugins compartidos activados",
    shareFailed: "No se ha podido compartir el plugin. Vuelve a intentarlo.",
    stale:
      "Este plugin ha cambiado mientras tanto, aquí o en la biblioteca del equipo (puede que un administrador lo haya ocultado o revisado). Cierra esta ventana y vuelve a intentarlo.",
    nameTaken: "Tu equipo ya tiene un plugin con este nombre. Cámbiale el nombre y vuelve a compartirlo.",
    libraryFull: "La biblioteca de tu equipo está llena. Pide a un administrador que libere espacio eliminando plugins.",
    limitReached: "Tu equipo tiene demasiados plugins pendientes de revisión. Pide a un administrador que los revise.",
    nameMismatch:
      "El nombre del plugin en la biblioteca ya no coincide; elimínalo de la cola y vuelve a compartirlo.",
    shareSecretDetected: (name) => `${name} parece contener credenciales. Quítalas y vuelve a compartir el plugin.`,
    titleTooLong: (max) => `Para compartirlo, el nombre debe tener como máximo ${max} caracteres.`,
    titleEmpty: "Ponle un nombre al plugin antes de compartirlo.",
    forbidden: "No tienes acceso a los plugins de tu organización.",
    invalid: "Este plugin tiene un archivo que la app no puede aceptar.",
    generic: "No se han podido cargar los plugins de tu equipo. Inténtalo de nuevo.",
    featured: "Destacado",
    audienceLegend: "Quién puede verlo",
    peopleUnavailable: "No se ha podido cargar tu equipo. Vuelve a intentarlo o compártelo con todo el equipo.",
    peopleMax: (max) => `Puedes compartirlo con ${max} personas como máximo.`,
    dialogPeopleTitle: "Cambiar quién puede verlo",
    recipientIsAuthor: "No puedes compartir un plugin contigo. Quítate de la lista de personas.",
    audienceInvalid: "No se ha podido guardar quién puede verlo. Cierra esta ventana y vuelve a intentarlo.",
    pendingOrgFromPeople: (n) =>
      `Pendiente de que un administrador apruebe compartirlo con todo el equipo; sigue compartido con ${
        n === 1 ? "1 persona" : `${n} personas`
      }.`,
  },
  errors: {
    bundleTooLarge: "El plugin es demasiado grande con sus archivos (256 KB como máximo).",
    tooManyFiles: "Un plugin compartido puede tener hasta 5 archivos de referencia.",
    descriptionEmpty: "Di en una línea para qué sirve el plugin.",
    notFound: "Ese plugin ya no existe.",
    notShareable:
      "Solo se pueden compartir con tu equipo los plugins cuyos archivos son referencias de texto. Quita antes los otros archivos.",
  },
};

const WORDING: Record<Locale, Wording> = { en, es };

export function teamWording(t: Strings, locale: Locale): Strings {
  const { team, errors } = WORDING[locale];
  const { skills } = t;
  return {
    ...t,
    skills: { ...skills, team: { ...skills.team, ...team }, errors: { ...skills.errors, ...errors } },
  };
}

export function TeamWording({ children }: { children: ReactNode }) {
  const { t, locale } = useI18n();
  return <WithStrings t={useMemo(() => teamWording(t, locale), [t, locale])}>{children}</WithStrings>;
}
