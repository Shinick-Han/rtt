# RTT repository instructions

This repository is built by several workers in parallel, each in its own git worktree and branch.

- Binding spec and contracts: `docs/implementation-plan.md` (sections 5, 6, 7 and 12).
- Rules every worker follows: `docs/tasks/COMMON.md`.
- Your own assignment: `docs/tasks/W<n>.md`.

Stay inside your worktree and your owned paths. Never commit to `main`. Do not stop or reconfigure programs the user is running (`rtt_helper.py`, `LiveCaptionsTranslator.exe`, a `LiveCaptions.exe` you did not start). Never print or store `OPENAI_API_KEY`.
