# Notice

This skill is `skill-creator` from https://github.com/anthropics/skills
(folder `skills/skill-creator`, commit c82f95bc9d46711013adb11f692bcd915f559ce0),
licensed under the Apache License, Version 2.0. The license is in
`references/LICENSE.txt`.

Helmcode modified it so it fits the skill folder layout of the desktop app,
which only allows `references/`, `scripts/` and `assets/` next to `SKILL.md`:

- `agents/*.md` moved to `references/agents/`.
- `LICENSE.txt` moved to `references/LICENSE.txt`.
- `eval-viewer/generate_review.py` moved to `scripts/eval-viewer/`, and it
  reads its template from the new place.
- `eval-viewer/viewer.html` moved to `assets/eval-viewer/`.
- `scripts/__init__.py`, an empty file, was left out: the store does not
  take names that start with `_`, and Python 3 runs `python -m scripts.<name>`
  without it.
- `SKILL.md` names the new paths.
- This notice was added.
