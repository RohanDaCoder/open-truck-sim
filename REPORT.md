# Route Advisor Parity (`gemini/advisor`)

merged main at 7e43e64

## Visible defects (stock left vs ours right)

Comparison crops (`A:/dev/wts-parity/gemini-advisor/compare-tach.png` and `A:/dev/wts-parity/gemini-advisor/compare-gps.png`):

### Bottom-left tachometer (`compare-tach.png`)
1. Right outer dial (`15` and `20` labels): `"20"` sits ~2 px closer to the right arc than stock.
2. Dial center behind `0 mph / N`: inner circular speed/gear disc (`/material/ui/adviser/tachometer_speed_gear_bg.mat`) reads fainter over bright cab/pavement than stock's darker disc.
3. Bottom fuel bar: lights all 11/11 marks vs stock's 6/11 (no fuel level simulation).

### Bottom-right GPS panel (`compare-gps.png`)
1. Top above panel: money and truck damage bars are absent (separate HUD widgets not implemented).
2. Panel top right: red rest/fatigue bed icon and `P 0 min` countdown are absent (no fatigue simulation).
3. Mini-map center and bottom: top-down flat projection without stock's tilted perspective, yellow driven-road discovery fill, interstate `15` shield, or photo-spot camera icon; lane curves appear as extra grey loops/stubs beneath the main intersection.

## Stock tachometer verification

Stock screenshots (`A:/dev/wts-parity/trucklook3/stock-1300-chase.png` and `compare-tach.png` left) prove that the bottom-left circular gauge (`/ui/adviser_tachometer.sii`) IS an **x100 RPM tachometer** whose perimeter marks read `0, 5, 10, 15, 20` (`0..2000 RPM` on the W900 ISX15 550), surrounding the digital `mph` speed and gear readout. It is not a speed dial.

## What changed

Code: `crates/wts-app/src/ui/adviser_parity.rs` (plus wiring in `crates/wts-app/src/ui/adviser.rs`, `crates/wts-app/src/ui/mod.rs`, `crates/wts-app/src/hud.rs`, `crates/wts-app/src/daynight.rs`).

1. **`rpm_dial_scale` (`adviser_parity.rs`, `adviser.rs`, `hud.rs`)**: rounds non-500-multiple engine limits up to the next 500-RPM tick (`2000 -> 2000`, `2100..2500 -> 2500`), matching `id: 2180`'s `value: 25` dial layout.
2. **`DialTickSpec::from_script` (`adviser_parity.rs`, `adviser.rs`)**: reads tick mark material, `min`/`max` sweep angles (`70..291 deg`), and `xref_pos`/`yref_pos` (`3, -65`) directly from `id: 2110` in `/ui/adviser_tachometer.sii`.
3. **`dial_label_origin` (`adviser_parity.rs`, `adviser.rs`)**: centers dial numbers vertically with `font.ascent` instead of `vert_span` and renders them with the UI template's resolved `@@clr_txt@@` color instead of hardcoded `[236; 4]`.
4. **Live Route Advisor clock (`AdvisorClock`, `format_clock`, `daynight.rs`)**:
   - Advances at ATS/ETS2 map time scale (`20/3600` h/s ATS, `19/3600` h/s ETS2) even when world lighting is fixed without `--time` (seen advancing to `Mon 1:01 pm` in `compare-gps.png`).
   - Auto-starts `Clock` rate when `--time` is paired with explicit `--time-rate`.
   - Formats 12-hour `Mon 1:00 pm` in ATS and 24-hour `Mon 13:00` in ETS2 (`metric == true`), with a `1e-4` minute-rounding guard.
5. **Measured panel opacity and speed-box contrast (`MEASURED_PANEL_ALPHA`, `panel_color`)**:
   - Measured `FF1E1E1E` backdrop alpha from stock GPS PNGs (`0.635..0.667`, mean `0.651` -> `166 / 255`).
   - Preserves translucent box alpha from UI scripts (`9A595959` speed box keeps `154`) so the `0 mph` box stands out clearly over bright road/fence pixels.

## Verification

- `cargo test --release -p wts-app adviser`: `4 passed; 0 failed; 1 ignored` (`measure_stock_advisor_pixels`).
- `cargo check --workspace --all-targets`: clean.
- `just drive-check "--vsync"` (`SPIRA_GPU_SLOTS=1 SPIRA_GPU_MIN_VRAM_MB=14000`):
  - `play: 60.0 s, 8621 frames in 60.1 s of wall clock`
  - `needed sectors not drawn yet: 0 of 539 checked frames; streaming: 14 loads, 0 failed; models not in the store 0, textures not in the store 0, materials not in the store 0`
  - `PLAY PASS`

## Pictures (outside repo)

- `A:/dev/wts-parity/gemini-advisor/compare-tach.png`
- `A:/dev/wts-parity/gemini-advisor/compare-gps.png`
- `A:/dev/wts-parity/gemini-advisor/after-tach-chase.png`
- `A:/dev/wts-parity/gemini-advisor/after-gps-chase.png`
- `A:/dev/wts-parity/gemini-advisor/after-tach-int.png`
- `A:/dev/wts-parity/gemini-advisor/after-gps-end.png`
