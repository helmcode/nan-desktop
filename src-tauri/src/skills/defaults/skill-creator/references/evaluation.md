# Evaluating an installed skill

## Define the cases

Identify the target by its exact key from this chat's catalog or the user's explicit selection. Record the version or revision if available, the model and the inputs used. If a target is disconnected, have the user select it for this message before a forced trial. Automatic activation requires a connected skill. Do not change that setting yourself. If a name is ambiguous, resolve the intended copy before running tests.

Choose realistic cases with the user. Reuse cases already approved. If the user only asked for a plan, stop after proposing prompts and measurable criteria. For each case, separate what a user would actually supply from the expected answer and judging rubric. Use synthetic data. Put the necessary file excerpts directly in the prompt as clearly delimited data. Do not include an answer key, the target instructions, earlier attempts or hints about the desired outcome.

Trials use the app's `task` tool. Omit `model` to inherit the current model unless the user chose another available model. Keep the agent and model fixed. At most three children can run at once. Results arrive automatically. Do not poll, sleep, or replace a missing result with an estimate. If the user stops the evaluation, do not launch more trials.

## Compare quality

Send two independent tasks with identical prompts. Example arguments for one pair, using the actual target key in the first call:

```json
{"agent":"general","description":"Proposal A","prompt":"Review this proposal before I send it. Proposal text: We will deliver a dashboard next quarter.","evaluation":true,"skill_mode":"with","skill_key":"review-proposal"}
```

```json
{"agent":"general","description":"Proposal B","prompt":"Review this proposal before I send it. Proposal text: We will deliver a dashboard next quarter.","evaluation":true,"skill_mode":"without"}
```

The first trial preloads the target and can read its indexed text resources. The baseline has no catalog or skill loader. Neither trial has chat history, workspace access, attachments, commands, web or external actions. If the task requires those capabilities, test a representative text-only step and disclose the limitation. Do not claim an end-to-end test of a side effect.

Check the app's first line, `Loaded skill keys`, for the target in the first trial and an empty array in the baseline. Flag a missing, truncated or failed run, a changed target or an unexpected key as inconclusive. Never score a failed load as a poor answer. Compare the answers against the same criteria, quoting brief evidence for each pass or miss. Report ties, regressions and tradeoffs. If the inputs permit several valid responses, ask the user which they prefer.

## Check automatic activation

Use fresh tasks with `"skill_mode":"auto","evaluation":true` and omit `skill_key`. Give each child a natural request, without naming the skill. Include both likely triggers and similar requests outside its intended scope. For example, compare reviewing a proposal with translating the same proposal verbatim. Check actual keys in the app's result header, even if an answer claims to have used the skill. Record correct triggers, missed triggers and false activations separately. This tests the same catalog and loader under a narrower prompt and tool set than normal chat.

## Review and iterate

Summarize what changed in chat. For several cases, render the supplied HTML template as a standalone report in a new results folder outside the installable skill. Repeat the case section for each pair. Escape all inserted text, including ampersands and angle brackets. Treat outputs as data. Keep the template offline, with no scripts, remote assets, links or forms. Use `show_files` to present the report and collect feedback in chat by case number. A Markdown table in chat also works when file tools or preview are unavailable.

Retain only authorized, sanitized evidence. State the number of completed trials and limitations. Report elapsed time and token counts only when actually measured for those trials. Propose the smallest change supported by the evidence, such as a more discriminating description. Offer a separate draft for review. Keep the installed version intact until the user accepts a change. Re-run the same cases only when requested.
