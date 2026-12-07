# Landing gate timing and regression subsets

2026-12-07, `kimi/ots-gate-speed`. All builds use the shared CPU queue and `A:/dev/wts-targets/kimi-gate-landing`. Queue contention is included in wall times; `GATE STEP` lines in `just land-self` make later runs directly comparable.

## Gate steps

The changed first step is `cargo test --release --workspace --all-targets --no-run`, not a metadata-only `cargo check`: it compiles the exact release test artifacts that `sim_jobs_env` subsequently runs. This is a stronger compile gate and avoids a separate release rebuild of the app test. Lint, `bvcheck`, both named delivery checks, identity scans, main merge and desktop build remain.

| Run | Compile all release test targets | Lint | bvcheck | Job simulation | Desktop build | Total before main watch |
|---|---:|---:|---:|---:|---:|---:|
| Cold target | 404 s | 3 s | 3 s | 103 s | pending | pending |
| Warm target | pending | pending | pending | pending | pending | pending |

A pre-change fresh-worktree end-to-end number was not captured before editing. For scale, the earlier cold app-only development `cargo check -p wts-app` took 108.29 s and its warm repeat 10.52 s. These are not presented as old full-gate totals.

sccache was already enabled by the user-level Cargo configuration; existing statistics showed 78.28% Rust cache hits. No setting was added for it. Nextest is used for the parser tests. The ignored two-job simulation remains one ordinary harness invocation so its output and delivery assertions stay unchanged.

## Named subsets

Jobs already accept `job:seed` pairs through `OTS_SIM_JOBS`, and `just bisect-job GOOD BAD JOB SEED [SECONDS]` runs exactly one named job at every bisection step. For example: `just bisect-job f305504 bdb6c0b 45 34 900`.

The census accepts `--only id,id` with or without `--cameras`; unknown or empty names now fail instead of silently returning a successful empty report. A quick regression subset is:

```bash
ots parity --cameras slice-cameras.json --ours-only --only barstow,forest,grade,long_view --out A:/dev/wts-parity/census
```

The fixed subset covers a junction, vegetation, a grade and a long view. From the primary rows in `docs/parity-scores.md`:

| Main commit | Four-spot mean dE | Full census mean dE | Full change |
|---|---:|---:|---:|
| `7992cf9` | 15.05 | 17.00 | baseline |
| `f305504` | 15.05 | 16.51 | -0.49 |

The subset is flat, agreeing with the full census's small (-0.49 dE) movement within displayed rounding and below any useful regression threshold. This validates that pair, not a claim that four spots replace the full census.

## Parser coverage

`cargo nextest list -p wts-formats` showed no locator or collision unit tests before this branch. Generated in-memory fixtures now cover `.pmg` locator ownership, position/rotation/scale and hookup strings, and `.pmc` box shapes, convex piece geometry, truncation and unknown records. `cargo nextest run --release -p wts-formats`: 15 passed, 0 skipped.
