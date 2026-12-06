# Report: `gemini/saves2`

- Branch: `gemini/saves2` (branched from `gemini/saves` `953ba3e`, merged `gemini/weather` `7dedcaa` and `main` `7e43e64`)
- Worktree: `A:/dev/worktree/world-truck-sim/gemini-saves2`
- Doc: `docs/saves.md`

## Defects observed by position (in `A:/dev/wts-parity/gemini-saves2/loaded-chase-1280.jpg`)

1. Top-left HUD help strip (`x ~ 12..25`, `y ~ 65..95`): a bright diagonal cab/sun-visor highlight passes behind the leftmost characters of lines 3-4 (`T/G clock`, `F1 this help`), though `F6 save` (`x ~ 210..265`, `y ~ 95..112`) reads sharply on the dark cab headliner.
2. Bottom-left route-advisor dial (`x ~ 5..140`, `y ~ 590..715`) and roadside apartment hedges (`x ~ 120..220` and `x ~ 760..1280`, `y ~ 360..460`): pre-existing defects from `main` / `weather` (`advisor` dial scale parity is handled on `gemini/advisor`).
3. Framing note: `job-start.png` (`loaded-chase-1280.jpg`) was captured from interior cab view (`t = 3.0 s`), so the coupled flatbed trailer itself is verified via startup logs (`ch_48_3a.scs.flatbed.chassis`, `26311 triangles`, `0` missing models/textures/materials) rather than shown externally in that screenshot.

## What works

- `SAVE_VERSION = 2` (with backwards-compatible v1 loading via `serde(default)`).
- Resumes mid-drive velocity, angular velocity, wheel spin (tractor and coupled trailer), `gear`, `range` (`D`/`N`/`R`), `rpm`, `engine_running` (`!stalled`), `brake_temp`, `steer`, and `parking_brake` without speed drop or clutch shock (`t 0.1 s` matched saved `14.5 mph`, `gear 9`, `1283 rpm` verbatim and accelerated smoothly to `23.6 mph`, `gear 11`, `1474 rpm`).
- Saves and restores `weather` (`"clear"` | `"rain"`), active freight `job` (`city`, `seed`, `offer`, `stage`, `driven_m`, re-routed from the saved truck position), and `destination` (`name`, `city`, `company`, `position`) without needing `--job`, `--weather`, or `--trailer` on `--load`.
- `F6 save` hint displayed cleanly on line 4 of the top-left HUD help strip (`crates/wts-app/src/hud.rs`).

## What was not checked

- Moving resume with an uncoupled trailer.
- Live GUI verification of a saved stalled engine (`engine_running: false`, covered by unit test `resume_keeps_speed_gear_and_engine_state`).
- ETS2 map save/load round-trip.
- Interactive `F6` quick-save keypress inside a live visible desktop window (headless `--save` and detached thread verified).

## Verification

- `cargo test --release -p wts-drive`: `5 passed; 0 failed` (`truck::tests::resume_keeps_speed_gear_and_engine_state` + 4 contact tests).
- `cargo test --release -p wts-app save`: `4 passed; 0 failed` (v2 coupled/uncoupled + job + weather round-trip, `loads_v1_save_with_defaults`, `heading_matches_yaw_convention`, `rejects_missing_or_wrong_version_save`).
- `cargo check --workspace --all-targets`: clean (0 warnings in touched crates).
- `just drive-check "--vsync"`: `PLAY PASS` (`60.0 s, 8624 frames`, `0` missing sectors, `0` missing models, `0` missing textures, `0` missing materials).
- Two-run live round-trip:
  - Save (`ots.exe play --job 9 --weather rain --script --seconds 25 --save run/saves2-mid.json --hidden --mute --vsync`): wrote `run/saves2-mid.json` (`14.5 mph`, `gear 9`, `1283 rpm`, `engine_running: true`, `weather: "rain"`, `job 9`, `American Lines`, `driven_m: 104.16`).
  - Load (`ots.exe play --load run/saves2-mid.json --script --seconds 5 --shots run/saves2-loaded --hidden --mute --vsync`): restored `weather: rain`, `job 9`, resumed at `t 0.1 s` at `14.5 mph`, `gear 9`, `1283 rpm`, reached `23.6 mph`, `gear 11`, `1474 rpm`, `driven 41 m` (`145 m` total), `0` body contacts, `0` missing assets.

## Pictures (outside repo)

- `A:/dev/wts-parity/gemini-saves2/loaded-chase-1280.jpg`
