# Upstream Sync: rebuild `main` and `bsn-map-898` onto upstream fa3fd2c — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Bring the fork (main + PR #2 branch `bsn-map-898`) up to date with the 877 new commits on `finalpantasy/open-truck-sim` main (`fa3fd2c`), keeping every fork feature (mod mounting, HashFS v1, ZIP packs, CI, skills, version) and the whole BSN map-898 PR work, with CI green on both branches.

**Decision — rebuild, not merge (evidence):**
- A merge dry-run of `upstream/main` into fork `main` conflicts in **95 files / ~300 hunks**, and the hunks are almost all rustfmt restyle noise: the fork's repo-wide rustfmt commits (`b3373616`, `5cc71b0f`) reflowed the tree, so every region upstream later touched conflicts on line layout, not semantics (spot-checked `cpu_ui.rs`: token-identical, only reflowed). `-X ignore-all-space` does not help (line joins/splits are not whitespace).
- Fork-only files (besides `.agents/`): `crates/wts-formats/src/hashfs1.rs`, `crates/wts-formats/src/zipmod.rs`, `.github/workflows/ci.yml`, `.github/workflows/release.yml`, `.github/scripts/install-glslc-linux.sh`, `.github/scripts/tag-release.sh`, `skills-lock.json`.
- Upstream has **no workflows, no `OTS_MOD_SCS`, no HashFS v1** (`rw-hashfs` is v2-only) — no feature collisions with the fork's stack.
- The `bsn-port` line merged into fork main (`ef06890f` → `9d51fce2`) is 100% upstream content (`git rev-list 9d51fce2 --not upstream/main` = 0 commits).
- Fork-main's tree diff vs upstream is dominated by restyle; the fork's semantic surface beyond upstream is enumerable (list in Task 1).

**Dropped commits (superseded or restyle noise):** `81f97801` (old upstream merge), `79543c82` + `5cc71b0f` (old-merge cleanup and repo-wide restyle), `6c450d1a` / `b3373616` (warning-clear + rustfmt churn; their semantic bits re-enter via the feature picks and the PR branch).

**Spec / task brief:** "Upstream repo has new commits. View current branches on fork and then somehow merge them, rebuilding branch MIGHT be the optimal choice." Backup branches already exist: `backup/main-before-upstream-sync` (994b415), `backup/bsn-map-898-before-upstream-sync` (to be updated to the pre-rebuild tip).

## Global Constraints

- Never force-push without the backup branch pointing at the exact tip being replaced (user rule: push instantly; backup first).
- Never commit game data, mods, caches, or generated binaries; no secrets in the tree.
- English only; Conventional Commits; small steps (git-commit skill).
- Fork style policy: the tree is rustfmt-clean (the fmt CI job checks `cargo fmt --all -- --check`), so the rebuild carries one repo-wide rustfmt commit on top of upstream.
- The sandbox builds and tests but never produces release binaries; the Windows artifact stays a CI artifact (Windows build workflow is on the PR branch).

## Task 1: Phase 0 — plan + backups

- [x] This plan file committed on `bsn-map-898` and pushed.
- [x] `backup/bsn-map-898-before-upstream-sync` updated to the branch tip `4ff64c7` (it was stale at `26d25ce`).

## Task 2: Rebuild fork `main` from upstream

**Target tree** = `upstream/main` (fa3fd2c) +, in order:

1. `177173c9` — HashFS v1 reader (`hashfs1.rs`), ZIP mod packs (`zipmod.rs`), mod mounting above the stock game (`vfs.rs`), `--mod-scs` / `OTS_MOD_SCS` (wts-app `main.rs`); cherry-pick, resolve against upstream's drifted `vfs.rs` (+93/-6 since 2fee1bfd) and `main.rs` (+227/-4).
2. `18c5fc0b` — the game-folder scan mounts HashFS v1 archives beside v2 (vfs.rs).
3. `656402e4` — `cube()` reads its entry through the `AnyArchive` find (vfs.rs).
4. CI: `17869b3c` + `31eb4a66` + `a7dee0dd` + `ada9662e` + `1f008e93` (workflows + scripts + cache tweaks; **fix the corrupted `branches: ain]` trigger** to `[main]`; keep the windows-build workflow out — it stays on the PR branch).
5. `978fb2c9` — the `HasWindowHandle` cfg_attr fix, only if upstream's current code still needs it.
6. `708f8356` — workspace version 0.0.2 (Cargo.toml by hand; Cargo.lock resolved by taking upstream's and bumping the workspace member versions to match).
7. Skills: `e104034e` + `ce9b2665` (`.agents/**`, `skills-lock.json`; additive).
8. Docs: README "Mod loading" status row; `docs/process.md` fork lines (union merge attribute exists); upstream's docs win everywhere else.
9. One commit: `cargo fmt --all` over the tree (fork style policy; keeps the fmt CI job green).
10. `994b415a` — process notes for the cache series + this sync.

- [x] Each step commits separately; push to the rebuild branch after every commit.
- [x] `cargo build` + `cargo test --workspace` + clippy (fork CI settings: `-D warnings -A clippy::style -A clippy::complexity`) + `cargo fmt --all -- --check` all green locally.
- [x] Audit: diff rebuilt main vs old main (`994b415`) — every remaining difference is upstream evolution or an enumerated dropped commit; the fork feature markers (`OTS_MOD_SCS`, `hashfs1`, `zipmod`, `--mod-scs`, workflows, skills) are all present.
- [x] Force-push `main` (`backup/main-before-upstream-sync` = 994b415 already exists).

## Task 3: Rebuild `bsn-map-898` on the new main

- [x] Rebase the PR commits (`994b415..4ff64c7`, the `42d14fb0` merge drops out) onto rebuilt main.
- [x] Resolve the semantic overlaps in `wts-nav` (upstream's format-12 mmap cache and gps-complete graph vs our per-map build/cache key — keep upstream's format-12 in-place load AND our map-aware key/guard), `wts-app/play.rs` (start poses, city areas), `wts-formats` (model 0x12-0x15, texture, locator), `rw-catalog/ppd.rs`, `census.rs`, `Cargo.lock` (conflict resolutions collected in the follow-up commit `fix: adapt the BSN branch to the rebuilt main`).
- [x] `cargo fmt --all` once at the end of the rebase if any pick lost formatting.
- [x] Push (force) to `bsn-map-898`; PR #2 retargets automatically (2026-12-11, backup `backup/bsn-map-898-before-upstream-sync` = 783aee3).

## Task 4: CI and verification

- [x] All four checks green on `bsn-map-898`: rustfmt, clippy, test and build, Windows binaries (ots-windows artifact intact) (2026-12-11, runs 48720599217 + 48720399192).
- [x] PR #2 diff vs the new main shows only the BSN feature commits (24 commits, 49 files, +2608/-315).
- [ ] Report: what was rebased, what conflicted and how it was resolved, CI links.

## Review Focus

1. `OTS_MOD_SCS` / `--mod-scs` mounting must still stack mods above the stock game (feature from `177173c9`), with the v1 game-folder scan (`18c5fc0b`) intact.
2. No `.agents/` or skills regression; `skills-lock.json` consistent.
3. No fork file silently dropped: `hashfs1.rs`, `zipmod.rs`, workflows, scripts, version, README row, process notes.
4. The nav cache: per-map key + mod-archive stamps (PR fix) must survive upstream's format-12 cache change; a stale `europe` graph must never serve an `amitbsn` run.
5. The five BSN bug fixes (map selection, cache key, PPD 0x17/0x18, PMG 0x13/0x14 + DDS 24/8-bit, road_pose sanity) still present and tested after the rebase.
