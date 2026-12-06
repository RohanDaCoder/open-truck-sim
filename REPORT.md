# Free-lane clearance & long Barstow traffic runs (`gemini/traffic-lane`)

merged main at 708f19f

## Visible defects (listed by position first)

1. `parked-traffic-queue-1280.jpg`, left foreground (`~25%` of frame width): a grey utility pole sits directly in front of the queue camera.
2. `parked-traffic-queue-side-1280.jpg`, foreground left-center: dark pixel-aliased desert scrub silhouettes obscure the lower road edge; a guide sign partially overlaps the queued red SUV.
3. `parked-traffic-queue-top-1280.jpg`, center-left shoulder & `run570s-chase-1280.jpg`, center-right shoulder: narrow blue sky slivers along road-edge seams (pre-existing world geometry).
4. `run570s-chase-1280.jpg` & `run10m-chase-1280.jpg`, top-left help strip: lines 2-4 have low contrast against bright sky.
5. `run570s-traffic-red-1280.jpg` & `run10m-traffic-red-1280.jpg`, center-upper: distant red signal lenses lack bloom (1-3 px); near signal heads read black from behind; AI Jeeps have flat grey spare-tire covers and AI tractors have flat black rear windows.
6. `parked-traffic-queue-top-1280.jpg`, center: the 53 ft trailer sits squarely in `lane 0` (`9.0 deg` articulation), 2 vehicles queue cleanly behind it in `lane 0`, and the adjacent free `lane 1` is unobstructed. `run10m-chase-1280.jpg` and `run570s-chase-1280.jpg` show AI cars cleanly overtaking/passing in the adjacent free lane on I-15.

## Root cause

1. **Curved-start trailer encroachment**: at `-95835.5, 22.2, 12294.6`, `lane_pose` snaps the tractor onto curved ramp `edge 227159` (`lane 0`, `-0.862, -0.507`), while straight approach `edge 227026` (`lane 0`) behind it runs `-0.789, -0.614` (`~7.5 deg` difference). `Hitch::start` previously attached the 18.3 m trailer strictly inline with the tractor's heading, swinging its rear centerline to within `2.336 m` of `lane 1`'s centerline (`edge 227027`), leaving negative clearance against `1.30 m` trailer half-width plus `1.03..1.08 m` car mesh half-width (`1.40 m` trucks).
2. **Coarse swept margin & centerline override**: `crates/wts-traffic/src/sim.rs` used `SIDE_ROOM = 0.3` m on both `part.enters` and a `1.5 m` stepped `sweep` (`+0.2` m) and took `enters.min(swept)`, allowing the coarser centerline check to override the oriented-box check on gentle curves.

## Changes

- `crates/wts-app/src/trailer_model.rs` (`lane_start_orientation`, `Hitch::with_initial_orientation`, 1-line hook in `crates/wts-app/src/play.rs`): walks backward along the tractor's lane and predecessor `CONTINUE` edges (`fifth_wheel_z + 10.5 m`) at road starts and attaches the trailer aligned with its lane (clamped to `25 deg`; yard starts keep `None`).
- `crates/wts-app/src/traffic.rs`: computes `trailer_ends` relative to the fifth-wheel vector for articulated starts.
- `crates/wts-traffic/src/sim.rs`: tightened `SIDE_ROOM = 0.05` m, `SWEEP_STEP = 0.5` m up to `SWEEP = 35.0` m (`sweep_part`, `player_along`), trusting the oriented-box sweep within `SWEEP` and using `enters` only beyond `SWEEP - 2.0` m; added `diagnose_near_player` and 3 unit tests.
- `crates/wts-traffic/src/main.rs`: added `--snap`, `--real`, `--queued`, and curved-start trailer alignment for headless checks.

## Verification

- `cargo test --release -p wts-traffic`: `11 passed; 0 failed`.
- `cargo test --release -p wts-app trailer_model`: `1 passed; 0 failed`.
- `cargo check --workspace --all-targets`: clean.
- Headless `-95835.5,22.2,12294.6 --snap --real --queued` (`45 s`): `spawned 44`, `stuck 0`, `min_gap 2.25 m`, `drove_into_player 0`, `touches 0`; `slot 19` (`hw=1.40` truck on free `lane 1`) passed at `8.74 m/s` while `lane 0` queued `2`.
- Parked Barstow GPU (`150 s`, `--vsync`, `--traffic --trailer --traffic-park 0`): `PLAY PASS`, `0` missing models/textures/materials, `spawned 86`, `far 62`, `end 0`, `stuck 0`, `min_gap 2.25 m`, `most behind 2`, `smallest room 2.50 m`, `touches 0`, `drove_into_player 0`.
- Long Barstow `--vsync` drive with `--traffic --trailer` (`570 s`, `6,756 m`, capped under `spira-tool`'s `600 s` ceiling): `spawned 372`, `far 343`, `end 5`, `stuck 0`, `min_gap 2.25 m`, `most behind 3`, `touches 1` (moving), `drove_into_player 0`, `4` signal reloads; `PLAY FAIL` only from an unrelated autopilot ramp kerb bump at `t 48.2 s` (`kingpin 0.168 m`).
- Long Barstow `--vsync` drive with `--traffic` (`570 s`, `6,769 m`): `PLAY PASS`, `0` models/textures missing (`2` materials in outer desert sectors), `spawned 372`, `far 342`, `end 6`, `stuck 0`, `min_gap 0.26 m`, `most behind 2`, `smallest room 2.50 m`, `touches 1` (moving), `drove_into_player 0`, `4` signal reloads.
- **Not yet completed (paused by user)**: `just drive-check "--vsync"` was cancelled at GPU queue depth 29 to pause cleanly.

## Pictures (outside repo)

- `A:/dev/wts-parity/gemini-traffic-lane/parked-traffic-queue-1280.jpg`
- `A:/dev/wts-parity/gemini-traffic-lane/parked-traffic-queue-side-1280.jpg`
- `A:/dev/wts-parity/gemini-traffic-lane/parked-traffic-queue-top-1280.jpg`
- `A:/dev/wts-parity/gemini-traffic-lane/run10m-chase-1280.jpg`
- `A:/dev/wts-parity/gemini-traffic-lane/run10m-traffic-red-1280.jpg`
- `A:/dev/wts-parity/gemini-traffic-lane/run10m-traffic-green-1280.jpg`
- `A:/dev/wts-parity/gemini-traffic-lane/run570s-chase-1280.jpg`
- `A:/dev/wts-parity/gemini-traffic-lane/run570s-chase-brake-1280.jpg`
- `A:/dev/wts-parity/gemini-traffic-lane/run570s-traffic-red-1280.jpg`
