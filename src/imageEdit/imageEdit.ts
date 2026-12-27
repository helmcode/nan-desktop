// The chat's image edit mode: the rules of an edit, as pure helpers so
// they are unit-tested apart from the components. The core re-validates
// every edit (count, size, format, ownership); these only keep the UI
// honest.
//
// An edit has one BASE image (the one being changed) and up to
// `maxEditImages(model) - 1` REFERENCE images, kept as one ordered list
// whose first entry is the base. Any image of the list can become the base
// before sending. The region tools (see `annotate.ts`) mark an area on an
// overlay; an annotated edit sends the base, then the marked copy, then the
// references: the marked copy rides in the one wire slot above the user's
// cap (`maxRequestImages`), so it never costs a reference.

/// Most images the user sends per edit on the desktop image model: the base
/// plus 4 references. Mirrors `image_edit::MAX_USER_EDIT_IMAGES`.
export const MAX_EDIT_IMAGES = 5;

/// Most images one edit request carries: the user's 5 plus the marked
/// copy. Mirrors `image_edit::MAX_EDIT_REQUEST_IMAGES` (bridge
/// `MAX_EDIT_IMAGES`).
export const MAX_EDIT_REQUEST_IMAGES = MAX_EDIT_IMAGES + 1;

/// Images per request the platforms took before the 6-image deploy. A 400
/// on a request with more than this is most likely that older cap, so the
/// edit panel suggests fewer images instead of another instruction.
export const LEGACY_SERVER_MAX_IMAGES = 3;

/// Longest instruction the platform accepts, in characters.
export const MAX_EDIT_INSTRUCTION = 2000;

/// The bridge model both tenants' desktop image routes run (edits and
/// generation). Mirrors `profile::DESKTOP_IMAGE_MODEL` in the core.
export const DESKTOP_IMAGE_MODEL = "gemini-nano-banana-2.1";

/// The model each tenant's edit route runs (the server picks it; the app
/// never sends it); "" for an unknown profile. Mirrors
/// `profile::image_edit_model` in the core.
export function editModelFor(profileId: string): string {
  return profileId === "nan" || profileId === "helmcode" ? DESKTOP_IMAGE_MODEL : "";
}

/// Most user images (base + references) one edit on `model` accepts.
/// Unknown models get the strictest cap (the base alone). Mirrors
/// `image_edit::edit_caps_for(model).user`.
export function maxEditImages(model: string): number {
  return model === DESKTOP_IMAGE_MODEL ? MAX_EDIT_IMAGES : 1;
}

/// Most images one edit request on `model` carries (the user's images plus
/// the marked copy). Mirrors `image_edit::edit_caps_for(model).request`.
export function maxRequestImages(model: string): number {
  return model === DESKTOP_IMAGE_MODEL ? MAX_EDIT_REQUEST_IMAGES : 1;
}

/// The region tools (brush, rectangle) send the marked copy as a SECOND
/// image next to the base, so they need a model that takes at least two
/// images per request.
export function regionToolsAvailable(model: string): boolean {
  return maxRequestImages(model) >= 2;
}

export interface EditImage {
  /// Absolute path of an app-owned image: a chat image under the images
  /// folder, a sent attachment, or a staged copy of a user file.
  path: string;
  /// Alt text / tooltip (the prompt, the instruction or the file name).
  label: string;
  /// Staged copies of local files are not eligible for native Save as.
  localCopy?: boolean;
  /// The chat message holding this image, if any.
  messageId: number | null;
}

/// Add images after the ones already there (the first image of an empty
/// list becomes the base). Duplicates are skipped; images past `max` are
/// returned as `overflow` so the UI can say they were left out.
export function addImages(
  images: readonly EditImage[],
  incoming: readonly EditImage[],
  max: number,
): { images: EditImage[]; overflow: EditImage[] } {
  const next = [...images];
  const overflow: EditImage[] = [];
  for (const image of incoming) {
    if (next.some((have) => have.path === image.path)) continue;
    if (next.length >= max) overflow.push(image);
    else next.push(image);
  }
  return { images: next, overflow };
}

/// Make `path` the base (first); the old base becomes a reference in its
/// place. Unknown paths change nothing.
export function setBase(images: readonly EditImage[], path: string): EditImage[] {
  const at = images.findIndex((image) => image.path === path);
  if (at <= 0) return [...images];
  const next = [...images];
  [next[0], next[at]] = [next[at], next[0]];
  return next;
}

/// Remove an image; removing the base promotes the first reference.
export function removeImage(images: readonly EditImage[], path: string): EditImage[] {
  return images.filter((image) => image.path !== path);
}

/// Submit needs a base, a non-blank instruction within the cap (minus the
/// `reserved` characters an annotated edit appends), and no edit running.
export function canSubmit(images: readonly EditImage[], instruction: string, running: boolean, reserved = 0): boolean {
  const text = instruction.trim();
  return !running && images.length > 0 && text.length > 0 && [...text].length <= MAX_EDIT_INSTRUCTION - reserved;
}

/// The paths an edit sends, base first, never more than `max` user images
/// (extra images are a 400 server-side).
export function editSources(images: readonly EditImage[], max: number): string[] {
  return images.slice(0, Math.max(1, max)).map((image) => image.path);
}

/// After a successful edit the result becomes the base for the next
/// iteration; the references stay (each staged copy is reusable).
export function afterEdit(images: readonly EditImage[], result: EditImage): EditImage[] {
  return [result, ...images.slice(1).filter((image) => image.path !== result.path)];
}

/// The edit error that a folder grant fixes: the UI pairs it with an
/// "Open Settings" action on the folders section. Only a file the chat
/// shows from a working folder can hit it (picked and dropped files need no
/// grant).
export function needsFolderGrant(kind: string): boolean {
  return kind === "source_not_allowed";
}

/// Instruction length as the platform counts it (code points).
export function instructionLength(text: string): number {
  return [...text].length;
}

/// The core only accepts PNG, JPEG and WebP sources.
export function isEditableImagePath(path: string): boolean {
  return /\.(png|jpe?g|webp)$/i.test(path);
}

/// One file the core staged from a pick or a drop.
export interface StagedEditSource {
  path: string;
  name: string;
}

/// The core's answer to a multi-select pick or a drop.
export interface StageOutcome {
  staged: StagedEditSource[];
  rejected: { name: string; kind: string }[];
}

export function stagedImage(staged: StagedEditSource): EditImage {
  return { path: staged.path, label: staged.name, messageId: null, localCopy: true };
}
