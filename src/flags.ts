// Build-time UI flags.

/// S24: voice (dictation + read aloud) is hidden this round. The code paths
/// stay intact; flip to true to bring the controls back.
export const VOICE_UI: boolean = false;

/// The Plugins screens. Off unless the build sets VITE_PLUGINS_UI=1.
export const PLUGINS_UI: boolean = import.meta.env.VITE_PLUGINS_UI === "1";
