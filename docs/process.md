# Process lessons

One line per lesson: date, what was slow, wrong or wasted, and the fix. Newest at the bottom.
Lessons that change how everyone works also go into `AGENTS.md` as rules.

- 2026-12-04: The global git identity on this PC is the owner's real name. Fix: this repo has
  a repo-local `finalpantasy` noreply identity. Check `git log -1 --format='%an %ae'` before
  every push.
- 2026-12-04: New sessions in another folder can't be started over Remote Control. Fix: start
  them from the desktop app.
- 2026-12-04: Python Ghidra bridges (pyghidra, LaurieWired GhidraMCP) are slow and against the
  owner's rule. Fix: use Java GhidraScripts headless, a Java-native MCP and Rust bulk tools.
