---
name: skill-creator
description: "Create, update or evaluate a reusable skill. Use when someone asks to turn a chat or workflow into a skill, compare results with and without a skill, or improve when it activates."
metadata:
  title: "Skill Creator"
---

# Skill Creator

Follow the section the user requests. Creation ends at review. Run evaluations only on request, even when improving an existing skill. Use the user's language for drafts and reports.

## Creation

1. Extract the repeatable procedure from the conversation, including corrections that made it work. Identify a realistic request, required inputs, expected output and checks for success. Ask only about gaps that would change the result. Remove credentials, private examples, machine paths and temporary decisions.
2. Write a focused description with the task and likely triggers. Write instructions for the assistant that will use the skill. Explain choices that matter, including how to handle missing inputs and where to stop before irreversible actions. Keep examples separate from rules. Use only tools available to that assistant.
3. For a simple workflow distilled from this chat, call `save_chat_as_skill` once with a short human `name`, a one-line `description` and Markdown `instructions` beginning with a purpose and numbered steps. The app supplies the heading. Tell the user the draft is ready to review.
4. For a standalone draft or one with resources, use a fresh folder in the permitted workspace. Keep it separate from installed skills and test outputs. Create the draft folder and resource subfolders with an authorized command when available. If commands are unavailable, use an existing empty folder with the required subfolders or offer a text-only draft. Write only the resources needed, then write `SKILL.md` last. Use a short lowercase folder name with hyphens, matching the front matter. Example:

   ```markdown
   ---
   name: review-proposal
   description: "Check client proposals for missing deliverables, owners and deadlines before sending."
   ---
   Read references/checklist.md. Report each missing item with a quote and one concrete question for the author. Do not send the proposal.
   ```

   Use `references/` for supporting text, `assets/` for templates or images and `scripts/` only for necessary, tested utilities. Link to resources by relative path. Keep each file at most three path segments deep. Preserve `disable-model-invocation: true` on a manual-only skill. When editing, carry forward the resources and changes the user wants to keep. Never overwrite the installed folder.
5. Present the finished draft's `SKILL.md` through its file card. If the card is missing, call `show_files` with its absolute path in `paths`. The app validates the files and lets the user review, choose Global or a project, and decide whether to use the skill in chat. Project files may enter version control. A draft or card alone does not confirm installation. Package a skill only when the user asks to export it.

## Evaluation

Use an installed skill available in this chat. Read `references/evaluation.md` with `load_skill` for the evaluation procedure and task arguments. For a side-by-side report, load `assets/eval_review.html` the same way. Keep evidence and results outside the skill folder. Review findings in chat before changing the skill.

Adapted by Helmcode for desktop use. See references/NOTICE.md and references/LICENSE.txt.
