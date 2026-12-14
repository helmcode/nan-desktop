// What the app knows about one chat model, as the `models_catalog` command
// returns it. `null` means unknown: the server has not answered or does not
// give the value.

export interface ModelInfo {
  id: string;
  display_name: string | null;
  /** What the model does: `chat`, `image_generation`... */
  mode: string | null;
  /** Position on the intelligence slider: lower is faster, higher smarter. */
  intelligence: number | null;
  /** Whether the model accepts images. */
  vision: boolean;
  audio_input: boolean | null;
  function_calling: boolean | null;
  tool_choice: boolean | null;
  reasoning: boolean | null;
  response_schema: boolean | null;
  reasoning_effort_levels: string[] | null;
  /** The whole window in tokens, input and output together. */
  context_window: number | null;
  max_output_tokens: number | null;
}
