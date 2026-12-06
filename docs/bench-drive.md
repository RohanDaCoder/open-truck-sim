# Driving baseline: stock ATS and our truck on the same input scripts

Recorded 2026-12-05 from American Truck Simulator 1.62 (telemetry game version 65544) and from
`wts-drive` after the matching pass of the same day (section "Matching pass" below). The tables report stock next to ours and the
difference. They do not say which side is more realistic.

## What was run

Truck on both sides: Kenworth W900, 6x4 chassis, ISX15 550 engine, 18-speed gearbox with
retarder, no trailer. Stock reports 18 forward gears, differential ratio 3.25 and an rpm limit
of 2000 for it.

Stock road: the longest level straight lane run in the ATS map, found by
`wts-baseline straights` in the `wts-nav` graph. It is 2,156 m long at height 3.80 m, with a
113 km/h limit. The truck starts 30 m into it at `22143.0, 3.80, 484.0`, in the right lane, and
the scripts use 1,900 m. Traffic is off (`g_traffic 0`). Our side uses a level strip of its own
with no map.

Scripts (`crates/wts-baseline/src/script.rs`, one copy compiled into both sides):

| script | inputs |
|---|---|
| `accel` | no pedals for 3 s; throttle 1 to the end of the strip; brake 1 to a stop |
| `brake_full` | no pedals for 3 s; throttle 1 to 60 mph; brake 1 to a stop |
| `brake_half` | no pedals for 3 s; throttle 1 to 60 mph; brake 0.5 to a stop |
| `coast_gear` | no pedals for 3 s; throttle 1 to 60 mph; no pedals to the end of the strip or 2 m/s; brake 1 to a stop |
| `turn` | no pedals for 3 s; throttle 0.3 x (20 mph - speed in m/s), clamped 0 to 1, for 25 s; the same with steering 0.05 to the right for 4 s; brake 1 to a stop |

The scripts depend only on simulated time, speed and distance along the strip. Each step of a
script is decided from the latest tick of its own simulation.

## How the stock game is driven and read

- Launch: Roadwright's `rw-run launch --bridge --preview usa --home <own folder under run/>`,
  through `wts-baseline drive`, at BelowNormal priority, at most two games at once. The game is muted and uses its own home folder. No profile
  in Documents is touched.
- Truck: `wts-baseline drive-mod` writes a start mod at run time from the player's install. It
  holds the preview save's `vehicle.sui` with the chassis, engine and gearbox lines pointed at
  the parts above, plus the map header. The mod is generated under `run/` and is not in the repo.
- Telemetry: the `rw_bridge` SCS telemetry plugin, read over its named pipe once per telemetry
  frame. The game runs with `t_locked_fps 60`, so one telemetry frame is one 1/60 s simulation
  step at any frame rate. Each frame gives speed, local acceleration, gear, rpm, position,
  heading and the pedals the game used.
- Inputs: the bridge's SCS input device (`steering`, `throttle`, `brake` axes), set once per
  telemetry frame with the script's values. Pedal and steering values are the same in every
  run. The curve's phases start at the frame where the game reports the new pedal values as
  its input, so the pipe's delay is not in the numbers.
- Lane keeping: on the straight scripts the stock side adds a small steering correction
  (0.01 per metre off the line plus 0.5 per radian of heading error, at most 0.15). Our strip
  needs none and gets steering 0. During the 4 s of `turn` both sides get exactly 0.05. The `default` and `default-r2` launches steered left by mistake (the axis sign was wrong in the first build of the driver) and the later ones right; the `turn` rows are magnitudes.
- Settings: typed into the game's console over the bridge after the truck is placed
  (`g_brake_intensity 2.0`), then read back from `game.log.txt`. The echo is in each curve
  file's header.
- Scripts after the first in a launch start with `cheat teleport` back to the start point and
  6 s of rest. The driver checks position, heading and speed before each run.

Our side: `cargo run --release -p wts-drive --example drive_scripts`. It makes the truck with
`Tuning::default()`, applies the named settings that our tuning has, runs at 120 Hz and writes
every second tick. Steering is in absolute mode on both sides (the command is the steering
value).

## Raw curves

`bench/drive/stock/<label>/<script>.csv.gz` and `bench/drive/ours/<label>/<script>.csv.gz`.
Gzip of a text table: `# key: value` header lines, then one line of integers per 1/60 s with
the columns `t_us, phase, speed_mm_s, along_mm, side_mm, gear, rpm_x10, throttle_pm, brake_pm,
steer_right_pm, accel_mm_s2, yaw_urad, pitch_urad`. Phase 0 is the 3 s of rest, 1 the run-up,
2 the manoeuvre, 9 the stop after it. `accel_mm_s2` is the game's own forward acceleration
channel on the stock side and the speed difference between ticks on ours.

<!-- tables:begin -->

## Default settings: stock and ours

Difference is (ours - stock) / stock.

| script | number | stock | ours | difference, % |
|---|---|---:|---:|---:|
| accel | 0 to 30 mph, s | 8.82 | 8.67 | -1.7 |
| accel | 0 to 60 mph, s | 21.95 | 21.77 | -0.8 |
| accel | 0 to 60 mph distance, ft | 1101 | 1100 | -0.1 |
| accel | speed at 10 s, mph | 34.85 | 35.05 | +0.6 |
| accel | speed at 20 s, mph | 55.53 | 55.91 | +0.7 |
| accel | speed at 30 s, mph | 71.52 | 71.74 | +0.3 |
| accel | speed at 45 s, mph | 90.61 | 90.80 | +0.2 |
| accel | speed at 500 m, mph | 67.66 | 67.60 | -0.1 |
| accel | speed at 1000 m, mph | 87.64 | 87.68 | +0.0 |
| accel | speed at 1500 m, mph | 97.47 | 97.30 | -0.2 |
| accel | speed at the end of the strip, mph | 99.08 | 99.12 | +0.0 |
| accel | time to the end of the strip, s | 63.03 | 62.92 | -0.2 |
| accel | gear changes to 60 mph | 5 | 5 | +0.0 |
| brake_full | 0 to 60 mph, s | 21.95 | 21.80 | -0.7 |
| brake_full | speed when the brake goes on, mph | 60.09 | 60.10 | +0.0 |
| brake_full | stopping distance, ft | 107.9 | 109.7 | +1.7 |
| brake_full | stopping time, s | 2.43 | 2.29 | -5.9 |
| brake_full | mean deceleration (v2 / 2d), g | 1.119 | 1.101 | -1.6 |
| brake_full | peak deceleration over 0.25 s, g | 1.325 | 1.545 | +16.6 |
| brake_full | time from brake on to 0.5 g, s | 0.05 | 0.12 | +133.3 |
| brake_half | 0 to 60 mph, s | 21.95 | 21.80 | -0.7 |
| brake_half | speed when the brake goes on, mph | 60.09 | 60.10 | +0.0 |
| brake_half | stopping distance, ft | 155.1 | 153.1 | -1.3 |
| brake_half | stopping time, s | 3.43 | 3.14 | -8.4 |
| brake_half | mean deceleration (v2 / 2d), g | 0.778 | 0.789 | +1.4 |
| brake_half | peak deceleration over 0.25 s, g | 0.998 | 1.038 | +4.0 |
| brake_half | time from brake on to 0.5 g, s | 0.17 | 0.25 | +50.0 |
| coast_gear | speed when the pedals are let go, mph | 60.09 | 60.10 | +0.0 |
| coast_gear | speed 5 s later, mph | 56.75 | 56.57 | -0.3 |
| coast_gear | speed 10 s later, mph | 52.52 | 52.39 | -0.2 |
| coast_gear | speed 20 s later, mph | 45.26 | 44.99 | -0.6 |
| coast_gear | speed 30 s later, mph | 37.69 | 37.36 | -0.9 |
| coast_gear | speed 45 s later, mph | 27.19 | 26.58 | -2.2 |
| coast_gear | mean deceleration, first 10 s, m/s2 | 0.339 | 0.345 | +1.7 |
| coast_gear | mean deceleration, first 30 s, m/s2 | 0.334 | 0.339 | +1.5 |
| coast_gear | gear 10 s later | 17 | 17 | +0.0 |
| turn | speed before the steering input, mph | 19.36 | 19.36 | +0.0 |
| turn | speed, last 2 s of steering, mph | 19.37 | 19.36 | -0.0 |
| turn | steering as the simulation used it | 0.019 | 0.050 | +163.9 |
| turn | yaw rate, last 2 s, deg/s | 0.91 | 2.42 | +164.5 |
| turn | yaw rate per unit of steering used, deg/s | 48.2 | 48.3 | +0.3 |
| turn | turn radius (speed / yaw rate), m | 543.0 | 205.2 | -62.2 |
| turn | lateral acceleration (speed x yaw rate), g | 0.014 | 0.037 | +164.5 |
| turn | sideways move over the 4 s, m | 0.90 | 3.43 | +281.3 |

## Stock braking at default settings, by what ran before it in the launch

| stock run | script | place in the launch | stopping distance, ft | mean deceleration, g |
|---|---|---|---:|---:|
| default | brake_full | 2 of 5 | 136.2 | 0.886 |
| default | brake_half | 3 of 5 | 192.6 | 0.627 |
| default-cold-a | brake_full | 1 of 2 | 107.9 | 1.119 |
| default-cold-a | brake_half | 2 of 2 | 182.6 | 0.662 |
| default-cold-b | brake_full | 3 of 3 | 127.2 | 0.949 |
| default-cold-b | brake_half | 2 of 3 | 155.1 | 0.778 |
| default-r2 | brake_full | 2 of 5 | 135.0 | 0.894 |
| default-r2 | brake_half | 3 of 5 | 192.7 | 0.627 |

## Gear changes in the `accel` run, default settings

- Stock: 5>9 at 11.9 mph, 1469 rpm (2.3 s); 9>11 at 19.3 mph, 1299 rpm (4.6 s); 11>13 at 25.7 mph, 1258 rpm (6.9 s); 13>15 at 35.1 mph, 1280 rpm (10.4 s); 15>17 at 47.5 mph, 1226 rpm (15.4 s); 17>18 at 64.0 mph, 1278 rpm (24.3 s).
- Ours: 5>9 at 11.5 mph, 1428 rpm (2.0 s); 9>11 at 19.3 mph, 1318 rpm (4.4 s); 11>13 at 25.7 mph, 1280 rpm (6.8 s); 13>15 at 35.1 mph, 1262 rpm (10.1 s); 15>17 at 47.6 mph, 1248 rpm (15.3 s); 17>18 at 64.0 mph, 1242 rpm (24.1 s).

## Speed over time, default settings

Read from the curve files; time counts from the start of the named part of the script.

`accel`: from throttle on.

| time, s | stock, mph | ours, mph | difference, mph |
|---:|---:|---:|---:|
| 0.0 | 0.0 | 0.0 | +0.0 |
| 5.0 | 19.4 | 19.3 | -0.1 |
| 10.0 | 34.9 | 35.0 | +0.2 |
| 15.0 | 47.4 | 47.5 | +0.2 |
| 20.0 | 55.6 | 55.9 | +0.3 |
| 25.0 | 63.7 | 63.6 | -0.1 |
| 30.0 | 71.5 | 71.7 | +0.2 |
| 35.0 | 79.3 | 79.4 | +0.2 |
| 40.0 | 85.5 | 85.7 | +0.2 |
| 45.0 | 90.6 | 90.8 | +0.2 |
| 50.0 | 95.0 | 94.8 | -0.2 |
| 55.0 | 98.0 | 98.0 | -0.1 |
| 60.0 | 99.0 | 99.0 | +0.0 |

`brake_full`: from brake on.

| time, s | stock, mph | ours, mph | difference, mph |
|---:|---:|---:|---:|
| 0.0 | 60.1 | 60.1 | +0.0 |
| 0.5 | 49.8 | 51.7 | +1.9 |
| 1.0 | 35.7 | 38.0 | +2.3 |
| 1.5 | 22.7 | 22.5 | -0.2 |
| 2.0 | 10.2 | 8.6 | -1.6 |

`brake_half`: from brake on.

| time, s | stock, mph | ours, mph | difference, mph |
|---:|---:|---:|---:|
| 0.0 | 60.1 | 60.1 | +0.0 |
| 0.5 | 54.1 | 56.0 | +1.9 |
| 1.0 | 44.2 | 46.2 | +2.0 |
| 1.5 | 34.9 | 35.5 | +0.5 |
| 2.0 | 25.7 | 24.7 | -1.0 |
| 2.5 | 16.6 | 13.9 | -2.8 |
| 3.0 | 7.3 | 2.8 | -4.5 |

`coast_gear`: from pedals off.

| time, s | stock, mph | ours, mph | difference, mph |
|---:|---:|---:|---:|
| 0.0 | 60.1 | 60.1 | +0.0 |
| 5.0 | 56.7 | 56.6 | -0.2 |
| 10.0 | 52.5 | 52.4 | -0.1 |
| 15.0 | 48.7 | 48.5 | -0.1 |
| 20.0 | 45.3 | 45.0 | -0.3 |
| 25.0 | 41.4 | 41.1 | -0.3 |
| 30.0 | 37.7 | 37.4 | -0.3 |
| 35.0 | 34.2 | 33.9 | -0.3 |
| 40.0 | 31.0 | 30.4 | -0.6 |
| 45.0 | 27.2 | 26.6 | -0.6 |
| 50.0 | 23.5 | 22.9 | -0.6 |
| 55.0 | 19.9 | 18.9 | -1.0 |
| 60.0 | 15.6 | 14.9 | -0.7 |

## One setting changed at a time

"Stock change" and "ours change" compare the run with its own side's default run from the same place in a launch (same brake heat at the start). "Ours has it" says whether our tuning has that setting; where it says no, our column is our default run.

| setting | script | number | stock | stock change, % | ours | ours change, % | ours vs stock, % |
|---|---|---|---:|---:|---:|---:|---:|
| g_abs=0 | brake_full | stopping distance, ft | 90.4 | -16.2 | 95.3 | -13.1 | +5.4 |
| g_abs=0 | brake_full | stopping time, s | 2.10 | -13.5 | 2.01 | -12.0 | -4.2 |
| g_abs=0 | brake_full | mean deceleration (v2 / 2d), g | 1.336 | +19.4 | 1.267 | +15.1 | -5.2 |
| g_abs=0 | brake_full | peak deceleration over 0.25 s, g | 1.769 | +33.5 | 1.878 | +21.5 | +6.1 |
| g_abs=0 | brake_half | stopping distance, ft | 169.9 | -7.0 | 171.6 | -7.2 | +1.0 |
| g_abs=0 | brake_half | stopping time, s | 3.73 | -6.2 | 3.57 | -8.7 | -4.3 |
| g_abs=0 | brake_half | mean deceleration (v2 / 2d), g | 0.711 | +7.4 | 0.704 | +7.7 | -1.0 |
| g_abs=0 | brake_half | peak deceleration over 0.25 s, g | 0.889 | +12.8 | 0.876 | +10.4 | -1.5 |
| g_adaptive_shift=1 | accel | 0 to 30 mph, s | 8.47 | -4.0 | 6.87 | -20.8 | -18.9 |
| g_adaptive_shift=1 | accel | 0 to 60 mph, s | 18.73 | -14.7 | 16.76 | -23.0 | -10.5 |
| g_adaptive_shift=1 | accel | 0 to 60 mph distance, ft | 910 | -17.3 | 831 | -24.5 | -8.8 |
| g_adaptive_shift=1 | accel | speed at 1000 m, mph | 89.45 | +2.1 | 88.20 | +0.6 | -1.4 |
| g_adaptive_shift=1 | accel | speed at the end of the strip, mph | 99.10 | +0.0 | 99.13 | +0.0 | +0.0 |
| g_adaptive_shift=1 | accel | gear changes to 60 mph | 4 | -20.0 | 3 | -40.0 | -25.0 |
| g_adaptive_shift=1 | coast_gear | speed 10 s later, mph | 52.13 | -0.7 | 52.14 | -0.5 | +0.0 |
| g_adaptive_shift=1 | coast_gear | speed 30 s later, mph | 37.48 | -0.6 | 37.08 | -0.8 | -1.1 |
| g_adaptive_shift=1 | coast_gear | mean deceleration, first 30 s, m/s2 | 0.337 | +1.0 | 0.343 | +1.3 | +1.8 |
| g_adaptive_shift=1 | coast_gear | gear 10 s later | 16 | -5.9 | 16 | -5.9 | +0.0 |
| g_brake_intensity=0.5 | brake_full | stopping distance, ft | 166.6 | +54.4 | 169.6 | +54.6 | +1.8 |
| g_brake_intensity=0.5 | brake_full | stopping time, s | 3.70 | +52.1 | 3.67 | +60.2 | -0.9 |
| g_brake_intensity=0.5 | brake_full | mean deceleration (v2 / 2d), g | 0.724 | -35.2 | 0.712 | -35.3 | -1.7 |
| g_brake_intensity=0.5 | brake_full | peak deceleration over 0.25 s, g | 0.962 | -27.4 | 0.888 | -42.5 | -7.7 |
| g_brake_intensity=0.5 | brake_half | stopping distance, ft | 352.3 | +93.0 | 369.1 | +99.6 | +4.8 |
| g_brake_intensity=0.5 | brake_half | stopping time, s | 7.58 | +90.7 | 7.86 | +101.1 | +3.6 |
| g_brake_intensity=0.5 | brake_half | mean deceleration (v2 / 2d), g | 0.343 | -48.2 | 0.327 | -49.9 | -4.5 |
| g_brake_intensity=0.5 | brake_half | peak deceleration over 0.25 s, g | 0.422 | -46.4 | 0.406 | -48.8 | -3.8 |
| g_brake_intensity=2.0 | brake_full | stopping distance, ft | 91.3 | -15.4 | 103.7 | -5.4 | +13.6 |
| g_brake_intensity=2.0 | brake_full | stopping time, s | 2.18 | -10.4 | 2.31 | +1.2 | +6.3 |
| g_brake_intensity=2.0 | brake_full | mean deceleration (v2 / 2d), g | 1.322 | +18.2 | 1.164 | +5.7 | -11.9 |
| g_brake_intensity=2.0 | brake_full | peak deceleration over 0.25 s, g | 1.629 | +23.0 | 1.706 | +10.4 | +4.7 |
| g_brake_intensity=2.0 | brake_half | stopping distance, ft | 121.3 | -33.6 | 113.5 | -38.6 | -6.4 |
| g_brake_intensity=2.0 | brake_half | stopping time, s | 2.69 | -32.4 | 2.36 | -39.6 | -12.2 |
| g_brake_intensity=2.0 | brake_half | mean deceleration (v2 / 2d), g | 0.995 | +50.3 | 1.064 | +62.9 | +6.9 |
| g_brake_intensity=2.0 | brake_half | peak deceleration over 0.25 s, g | 1.172 | +48.7 | 1.553 | +95.7 | +32.5 |
| g_brake_intensity=3.0 | brake_full | stopping distance, ft | 73.5 | -31.8 | 95.2 | -13.2 | +29.4 |
| g_brake_intensity=3.0 | brake_full | stopping time, s | 1.67 | -31.2 | 2.20 | -4.0 | +31.4 |
| g_brake_intensity=3.0 | brake_full | mean deceleration (v2 / 2d), g | 1.643 | +46.8 | 1.268 | +15.2 | -22.8 |
| g_brake_intensity=3.0 | brake_full | peak deceleration over 0.25 s, g | 2.160 | +63.0 | 1.677 | +8.5 | -22.4 |
| g_brake_intensity=3.0 | brake_half | stopping distance, ft | 104.5 | -42.8 | 104.0 | -43.7 | -0.5 |
| g_brake_intensity=3.0 | brake_half | stopping time, s | 2.45 | -38.3 | 2.30 | -41.2 | -6.4 |
| g_brake_intensity=3.0 | brake_half | mean deceleration (v2 / 2d), g | 1.156 | +74.7 | 1.161 | +77.7 | +0.4 |
| g_brake_intensity=3.0 | brake_half | peak deceleration over 0.25 s, g | 1.514 | +92.1 | 1.748 | +120.3 | +15.4 |
| g_hardcore_simulation=1 | accel | 0 to 30 mph, s | 8.81 | -0.1 | 8.67 | +0.0 | -1.6 |
| g_hardcore_simulation=1 | accel | 0 to 60 mph, s | 21.95 | +0.0 | 21.77 | +0.0 | -0.8 |
| g_hardcore_simulation=1 | accel | 0 to 60 mph distance, ft | 1102 | +0.1 | 1100 | +0.0 | -0.2 |
| g_hardcore_simulation=1 | accel | speed at 1000 m, mph | 87.62 | -0.0 | 87.68 | +0.0 | +0.1 |
| g_hardcore_simulation=1 | accel | speed at the end of the strip, mph | 99.07 | -0.0 | 99.12 | +0.0 | +0.1 |
| g_hardcore_simulation=1 | accel | gear changes to 60 mph | 5 | +0.0 | 5 | +0.0 | +0.0 |
| g_hardcore_simulation=1 | brake_full | stopping distance, ft | 135.3 | -0.7 | 121.6 | +10.9 | -10.1 |
| g_hardcore_simulation=1 | brake_full | stopping time, s | 2.95 | -0.4 | 2.54 | +10.9 | -14.0 |
| g_hardcore_simulation=1 | brake_full | mean deceleration (v2 / 2d), g | 0.893 | +0.7 | 0.993 | -9.8 | +11.2 |
| g_hardcore_simulation=1 | brake_full | peak deceleration over 0.25 s, g | 1.078 | +2.6 | 1.442 | -6.7 | +33.7 |
| g_hardcore_simulation=1 | coast_gear | speed 10 s later, mph | 52.57 | +0.1 | 52.39 | +0.0 | -0.3 |
| g_hardcore_simulation=1 | coast_gear | speed 30 s later, mph | 37.78 | +0.2 | 37.36 | +0.0 | -1.1 |
| g_hardcore_simulation=1 | coast_gear | mean deceleration, first 30 s, m/s2 | 0.333 | -0.4 | 0.339 | +0.0 | +1.9 |
| g_hardcore_simulation=1 | coast_gear | gear 10 s later | 17 | +0.0 | 17 | +0.0 | +0.0 |
| g_intelligent_transmission=1 | accel | 0 to 30 mph, s | 8.82 | -0.0 | 8.67 | +0.0 | -1.7 |
| g_intelligent_transmission=1 | accel | 0 to 60 mph, s | 21.93 | -0.1 | 21.77 | +0.0 | -0.7 |
| g_intelligent_transmission=1 | accel | 0 to 60 mph distance, ft | 1100 | -0.1 | 1100 | +0.0 | -0.0 |
| g_intelligent_transmission=1 | accel | speed at 1000 m, mph | 87.63 | -0.0 | 87.68 | +0.0 | +0.1 |
| g_intelligent_transmission=1 | accel | speed at the end of the strip, mph | 99.08 | +0.0 | 99.12 | +0.0 | +0.0 |
| g_intelligent_transmission=1 | accel | gear changes to 60 mph | 5 | +0.0 | 5 | +0.0 | +0.0 |
| g_intelligent_transmission=1 | coast_gear | speed 10 s later, mph | 52.49 | -0.0 | 52.39 | +0.0 | -0.2 |
| g_intelligent_transmission=1 | coast_gear | speed 30 s later, mph | 37.71 | +0.1 | 37.36 | +0.0 | -0.9 |
| g_intelligent_transmission=1 | coast_gear | mean deceleration, first 30 s, m/s2 | 0.334 | -0.0 | 0.339 | +0.0 | +1.5 |
| g_intelligent_transmission=1 | coast_gear | gear 10 s later | 17 | +0.0 | 17 | +0.0 | +0.0 |
| g_motor_brake_auto=1 | brake_half | stopping distance, ft | 150.8 | -2.8 | 153.4 | +0.0 | +1.7 |
| g_motor_brake_auto=1 | brake_half | stopping time, s | 3.33 | -2.8 | 3.14 | +0.0 | -5.8 |
| g_motor_brake_auto=1 | brake_half | mean deceleration (v2 / 2d), g | 0.800 | +2.9 | 0.787 | +0.0 | -1.6 |
| g_motor_brake_auto=1 | brake_half | peak deceleration over 0.25 s, g | 1.033 | +3.5 | 1.035 | +0.0 | +0.2 |
| g_motor_brake_auto=1 | coast_gear | speed 10 s later, mph | 52.60 | +0.2 | 52.39 | +0.0 | -0.4 |
| g_motor_brake_auto=1 | coast_gear | speed 30 s later, mph | 37.75 | +0.2 | 37.36 | +0.0 | -1.0 |
| g_motor_brake_auto=1 | coast_gear | mean deceleration, first 30 s, m/s2 | 0.333 | -0.1 | 0.339 | +0.0 | +1.6 |
| g_motor_brake_auto=1 | coast_gear | gear 10 s later | 17 | +0.0 | 17 | +0.0 | +0.0 |
| g_retarder_auto=1 | brake_full | stopping distance, ft | 122.7 | -3.6 | 116.2 | +0.0 | -5.3 |
| g_retarder_auto=1 | brake_full | stopping time, s | 2.80 | -2.1 | 2.45 | +0.0 | -12.4 |
| g_retarder_auto=1 | brake_full | mean deceleration (v2 / 2d), g | 0.983 | +3.6 | 1.039 | +0.0 | +5.7 |
| g_retarder_auto=1 | brake_full | peak deceleration over 0.25 s, g | 1.169 | +5.3 | 1.479 | +0.0 | +26.6 |
| g_retarder_auto=1 | brake_half | stopping distance, ft | 151.4 | -2.4 | 153.4 | +0.0 | +1.3 |
| g_retarder_auto=1 | brake_half | stopping time, s | 3.36 | -1.9 | 3.14 | +0.0 | -6.6 |
| g_retarder_auto=1 | brake_half | mean deceleration (v2 / 2d), g | 0.798 | +2.6 | 0.787 | +0.0 | -1.4 |
| g_retarder_auto=1 | brake_half | peak deceleration over 0.25 s, g | 1.030 | +3.3 | 1.035 | +0.0 | +0.4 |
| g_retarder_auto=1 | coast_gear | speed 10 s later, mph | 52.59 | +0.1 | 52.39 | +0.0 | -0.4 |
| g_retarder_auto=1 | coast_gear | speed 30 s later, mph | 37.78 | +0.2 | 37.36 | +0.0 | -1.1 |
| g_retarder_auto=1 | coast_gear | mean deceleration, first 30 s, m/s2 | 0.333 | -0.4 | 0.339 | +0.0 | +1.9 |
| g_retarder_auto=1 | coast_gear | gear 10 s later | 17 | +0.0 | 17 | +0.0 | +0.0 |
| g_suspension_stiffness=0 | brake_full | stopping distance, ft | 111.6 | +3.4 | 110.3 | +0.5 | -1.2 |
| g_suspension_stiffness=0 | brake_full | stopping time, s | 2.51 | +3.4 | 2.32 | +1.4 | -7.7 |
| g_suspension_stiffness=0 | brake_full | mean deceleration (v2 / 2d), g | 1.082 | -3.3 | 1.095 | -0.5 | +1.2 |
| g_suspension_stiffness=0 | brake_full | peak deceleration over 0.25 s, g | 1.283 | -3.1 | 1.522 | -1.5 | +18.6 |
| g_suspension_stiffness=0 | turn | speed, last 2 s of steering, mph | 19.37 | -0.0 | 19.36 | +0.0 | -0.0 |
| g_suspension_stiffness=0 | turn | steering as the simulation used it | 0.019 | +0.0 | 0.050 | +0.0 | +163.8 |
| g_suspension_stiffness=0 | turn | yaw rate, last 2 s, deg/s | 0.91 | +0.0 | 2.42 | +0.0 | +164.5 |
| g_suspension_stiffness=0 | turn | yaw rate per unit of steering used, deg/s | 48.2 | +0.0 | 48.3 | +0.0 | +0.3 |
| g_suspension_stiffness=0 | turn | turn radius (speed / yaw rate), m | 543.0 | -0.0 | 205.2 | +0.0 | -62.2 |
| g_suspension_stiffness=0.5 | brake_full | stopping distance, ft | 112.2 | +4.0 | 108.0 | -1.5 | -3.7 |
| g_suspension_stiffness=0.5 | brake_full | stopping time, s | 2.54 | +4.5 | 2.25 | -1.5 | -11.3 |
| g_suspension_stiffness=0.5 | brake_full | mean deceleration (v2 / 2d), g | 1.076 | -3.8 | 1.118 | +1.5 | +3.9 |
| g_suspension_stiffness=0.5 | brake_full | peak deceleration over 0.25 s, g | 1.267 | -4.4 | 1.603 | +3.7 | +26.5 |
| g_suspension_stiffness=0.5 | turn | speed, last 2 s of steering, mph | 19.37 | -0.0 | 19.36 | +0.0 | -0.0 |
| g_suspension_stiffness=0.5 | turn | steering as the simulation used it | 0.019 | +0.0 | 0.050 | +0.0 | +163.8 |
| g_suspension_stiffness=0.5 | turn | yaw rate, last 2 s, deg/s | 0.91 | -0.0 | 2.42 | +0.0 | +164.6 |
| g_suspension_stiffness=0.5 | turn | yaw rate per unit of steering used, deg/s | 48.2 | -0.0 | 48.3 | +0.0 | +0.3 |
| g_suspension_stiffness=0.5 | turn | turn radius (speed / yaw rate), m | 543.1 | +0.0 | 205.2 | +0.0 | -62.2 |
| g_trailer_stability=0 | brake_full | stopping distance, ft | 111.8 | +3.7 | 111.5 | +1.6 | -0.3 |
| g_trailer_stability=0 | brake_full | stopping time, s | 2.53 | +3.9 | 2.37 | +3.6 | -6.2 |
| g_trailer_stability=0 | brake_full | mean deceleration (v2 / 2d), g | 1.079 | -3.5 | 1.083 | -1.6 | +0.4 |
| g_trailer_stability=0 | brake_full | peak deceleration over 0.25 s, g | 1.270 | -4.2 | 1.559 | +0.9 | +22.8 |
| g_trailer_stability=0 | turn | speed, last 2 s of steering, mph | 19.36 | -0.0 | 19.36 | +0.0 | -0.0 |
| g_trailer_stability=0 | turn | steering as the simulation used it | 0.019 | +0.0 | 0.050 | +0.0 | +163.7 |
| g_trailer_stability=0 | turn | yaw rate, last 2 s, deg/s | 0.91 | -0.0 | 2.42 | +0.0 | +164.6 |
| g_trailer_stability=0 | turn | yaw rate per unit of steering used, deg/s | 48.2 | -0.1 | 48.3 | +0.0 | +0.3 |
| g_trailer_stability=0 | turn | turn radius (speed / yaw rate), m | 543.0 | +0.0 | 205.2 | +0.0 | -62.2 |
| g_trailer_stability=1 | brake_full | stopping distance, ft | 112.4 | +4.2 | 111.5 | +1.6 | -0.9 |
| g_trailer_stability=1 | brake_full | stopping time, s | 2.54 | +4.6 | 2.37 | +3.6 | -6.8 |
| g_trailer_stability=1 | brake_full | mean deceleration (v2 / 2d), g | 1.074 | -4.0 | 1.083 | -1.6 | +0.8 |
| g_trailer_stability=1 | brake_full | peak deceleration over 0.25 s, g | 1.302 | -1.7 | 1.559 | +0.9 | +19.7 |
| g_trailer_stability=1 | turn | speed, last 2 s of steering, mph | 19.37 | -0.0 | 19.36 | +0.0 | -0.0 |
| g_trailer_stability=1 | turn | steering as the simulation used it | 0.019 | +0.0 | 0.050 | +0.0 | +163.8 |
| g_trailer_stability=1 | turn | yaw rate, last 2 s, deg/s | 0.91 | +0.0 | 2.42 | +0.0 | +164.5 |
| g_trailer_stability=1 | turn | yaw rate per unit of steering used, deg/s | 48.2 | -0.0 | 48.3 | +0.0 | +0.3 |
| g_trailer_stability=1 | turn | turn radius (speed / yaw rate), m | 543.0 | -0.0 | 205.2 | +0.0 | -62.2 |
| g_truck_stability=0 | brake_full | stopping distance, ft | 112.8 | +4.6 | 118.2 | +7.7 | +4.7 |
| g_truck_stability=0 | brake_full | stopping time, s | 2.56 | +5.2 | 2.55 | +11.5 | -0.3 |
| g_truck_stability=0 | brake_full | mean deceleration (v2 / 2d), g | 1.071 | -4.3 | 1.021 | -7.2 | -4.7 |
| g_truck_stability=0 | brake_full | peak deceleration over 0.25 s, g | 1.254 | -5.4 | 1.435 | -7.2 | +14.5 |
| g_truck_stability=0 | brake_half | stopping distance, ft | 192.5 | +5.4 | 190.2 | +2.9 | -1.2 |
| g_truck_stability=0 | brake_half | stopping time, s | 4.17 | +4.8 | 4.00 | +2.4 | -3.9 |
| g_truck_stability=0 | brake_half | mean deceleration (v2 / 2d), g | 0.627 | -5.2 | 0.634 | -2.9 | +1.1 |
| g_truck_stability=0 | brake_half | peak deceleration over 0.25 s, g | 0.759 | -3.6 | 0.786 | -1.0 | +3.4 |
| g_truck_stability=0 | turn | speed, last 2 s of steering, mph | 19.36 | -0.0 | 19.36 | +0.0 | -0.0 |
| g_truck_stability=0 | turn | steering as the simulation used it | 0.019 | +0.0 | 0.050 | +0.0 | +163.8 |
| g_truck_stability=0 | turn | yaw rate, last 2 s, deg/s | 0.91 | -0.2 | 2.42 | -0.0 | +165.0 |
| g_truck_stability=0 | turn | yaw rate per unit of steering used, deg/s | 48.1 | -0.2 | 48.3 | -0.0 | +0.4 |
| g_truck_stability=0 | turn | turn radius (speed / yaw rate), m | 543.8 | +0.1 | 205.2 | +0.0 | -62.3 |
| g_truck_stability=1 | brake_full | stopping distance, ft | 115.4 | +7.0 | 107.8 | -1.7 | -6.6 |
| g_truck_stability=1 | brake_full | stopping time, s | 2.62 | +7.6 | 2.32 | +1.2 | -11.5 |
| g_truck_stability=1 | brake_full | mean deceleration (v2 / 2d), g | 1.047 | -6.4 | 1.120 | +1.7 | +7.0 |
| g_truck_stability=1 | brake_full | peak deceleration over 0.25 s, g | 1.325 | -0.0 | 1.750 | +13.2 | +32.1 |
| g_truck_stability=1 | brake_half | stopping distance, ft | 188.4 | +3.2 | 189.8 | +2.6 | +0.7 |
| g_truck_stability=1 | brake_half | stopping time, s | 3.98 | +0.1 | 4.00 | +2.3 | +0.4 |
| g_truck_stability=1 | brake_half | mean deceleration (v2 / 2d), g | 0.641 | -3.1 | 0.636 | -2.5 | -0.7 |
| g_truck_stability=1 | brake_half | peak deceleration over 0.25 s, g | 0.810 | +2.7 | 0.785 | -1.0 | -3.0 |
| g_truck_stability=1 | turn | speed, last 2 s of steering, mph | 19.37 | -0.0 | 19.24 | -0.6 | -0.7 |
| g_truck_stability=1 | turn | steering as the simulation used it | 0.019 | -0.0 | 0.050 | +0.0 | +164.0 |
| g_truck_stability=1 | turn | yaw rate, last 2 s, deg/s | 0.91 | -0.0 | 2.40 | -0.6 | +163.0 |
| g_truck_stability=1 | turn | yaw rate per unit of steering used, deg/s | 48.2 | +0.0 | 48.0 | -0.6 | -0.4 |
| g_truck_stability=1 | turn | turn radius (speed / yaw rate), m | 543.2 | +0.0 | 205.2 | +0.0 | -62.2 |

| setting | ours has it |
|---|---|
| g_abs=0 | yes |
| g_adaptive_shift=1 | yes |
| g_brake_intensity=0.5 | yes |
| g_brake_intensity=2.0 | yes |
| g_brake_intensity=3.0 | yes |
| g_hardcore_simulation=1 | no |
| g_intelligent_transmission=1 | no |
| g_motor_brake_auto=1 | no |
| g_retarder_auto=1 | no |
| g_suspension_stiffness=0 | yes |
| g_suspension_stiffness=0.5 | yes |
| g_trailer_stability=0 | no |
| g_trailer_stability=1 | no |
| g_truck_stability=0 | yes |
| g_truck_stability=1 | yes |

## Repeat check: the same stock scripts run twice

| runs | script | number | first | second | difference | difference, % |
|---|---|---|---:|---:|---:|---:|
| default, default-r2 | accel | 0 to 30 mph, s | 8.82 | 8.81 | -0.00 | -0.1 |
| default, default-r2 | accel | 0 to 60 mph, s | 21.95 | 21.93 | -0.01 | -0.1 |
| default, default-r2 | accel | 0 to 60 mph distance, ft | 1101 | 1100 | -1.02 | -0.1 |
| default, default-r2 | accel | speed at 10 s, mph | 34.85 | 34.82 | -0.04 | -0.1 |
| default, default-r2 | accel | speed at 20 s, mph | 55.53 | 55.54 | +0.02 | +0.0 |
| default, default-r2 | accel | speed at 30 s, mph | 71.52 | 71.55 | +0.03 | +0.0 |
| default, default-r2 | accel | speed at 45 s, mph | 90.61 | 90.61 | +0.00 | +0.0 |
| default, default-r2 | accel | speed at 500 m, mph | 67.66 | 67.67 | +0.01 | +0.0 |
| default, default-r2 | accel | speed at 1000 m, mph | 87.64 | 87.66 | +0.02 | +0.0 |
| default, default-r2 | accel | speed at 1500 m, mph | 97.47 | 97.25 | -0.22 | -0.2 |
| default, default-r2 | accel | speed at the end of the strip, mph | 99.08 | 99.07 | -0.01 | -0.0 |
| default, default-r2 | accel | time to the end of the strip, s | 63.03 | 63.06 | +0.03 | +0.1 |
| default, default-r2 | accel | gear changes to 60 mph | 5 | 5 | +0.00 | +0.0 |
| default, default-r2 | brake_full | 0 to 60 mph, s | 21.93 | 21.95 | +0.02 | +0.1 |
| default, default-r2 | brake_full | speed when the brake goes on, mph | 60.10 | 60.11 | +0.01 | +0.0 |
| default, default-r2 | brake_full | stopping distance, ft | 136.2 | 135.0 | -1.21 | -0.9 |
| default, default-r2 | brake_full | stopping time, s | 2.96 | 2.94 | -0.02 | -0.7 |
| default, default-r2 | brake_full | mean deceleration (v2 / 2d), g | 0.886 | 0.894 | +0.008 | +0.9 |
| default, default-r2 | brake_full | peak deceleration over 0.25 s, g | 1.051 | 1.075 | +0.024 | +2.3 |
| default, default-r2 | brake_full | time from brake on to 0.5 g, s | 0.12 | 0.10 | -0.02 | -14.3 |
| default, default-r2 | brake_half | 0 to 60 mph, s | 21.93 | 21.95 | +0.02 | +0.1 |
| default, default-r2 | brake_half | speed when the brake goes on, mph | 60.09 | 60.12 | +0.03 | +0.0 |
| default, default-r2 | brake_half | stopping distance, ft | 192.6 | 192.7 | +0.12 | +0.1 |
| default, default-r2 | brake_half | stopping time, s | 4.13 | 4.06 | -0.06 | -1.5 |
| default, default-r2 | brake_half | mean deceleration (v2 / 2d), g | 0.627 | 0.627 | +0.000 | +0.0 |
| default, default-r2 | brake_half | peak deceleration over 0.25 s, g | 0.789 | 0.799 | +0.010 | +1.3 |
| default, default-r2 | brake_half | time from brake on to 0.5 g, s | 0.30 | 0.32 | +0.02 | +5.6 |
| default, default-r2 | coast_gear | speed when the pedals are let go, mph | 60.09 | 60.10 | +0.00 | +0.0 |
| default, default-r2 | coast_gear | speed 5 s later, mph | 56.75 | 56.75 | +0.00 | +0.0 |
| default, default-r2 | coast_gear | speed 10 s later, mph | 52.52 | 52.59 | +0.07 | +0.1 |
| default, default-r2 | coast_gear | speed 20 s later, mph | 45.26 | 45.33 | +0.07 | +0.2 |
| default, default-r2 | coast_gear | speed 30 s later, mph | 37.69 | 37.74 | +0.06 | +0.1 |
| default, default-r2 | coast_gear | speed 45 s later, mph | 27.19 | 27.13 | -0.05 | -0.2 |
| default, default-r2 | coast_gear | mean deceleration, first 10 s, m/s2 | 0.339 | 0.336 | -0.003 | -0.9 |
| default, default-r2 | coast_gear | mean deceleration, first 30 s, m/s2 | 0.334 | 0.333 | -0.001 | -0.2 |
| default, default-r2 | coast_gear | gear 10 s later | 17 | 17 | +0.00 | +0.0 |
| default, default-r2 | turn | speed before the steering input, mph | 19.36 | 19.37 | +0.00 | +0.0 |
| default, default-r2 | turn | speed, last 2 s of steering, mph | 19.37 | 19.37 | -0.00 | -0.0 |
| default, default-r2 | turn | steering as the simulation used it | 0.019 | 0.019 | +0.000 | +0.0 |
| default, default-r2 | turn | yaw rate, last 2 s, deg/s | 0.91 | 0.91 | -0.00 | -0.0 |
| default, default-r2 | turn | yaw rate per unit of steering used, deg/s | 48.2 | 48.2 | -0.01 | -0.0 |
| default, default-r2 | turn | turn radius (speed / yaw rate), m | 543.0 | 543.0 | +0.05 | +0.0 |
| default, default-r2 | turn | lateral acceleration (speed x yaw rate), g | 0.014 | 0.014 | -0.000 | -0.0 |
| default, default-r2 | turn | sideways move over the 4 s, m | 0.90 | 0.90 | +0.00 | +0.2 |

Largest speed gap between the two runs, at the same time since the start of each part of the script:

| runs | script | largest gap, mph |
|---|---|---:|
| default, default-r2 | accel | 0.327 |
| default, default-r2 | brake_full | 0.738 |
| default, default-r2 | brake_half | 0.705 |
| default, default-r2 | coast_gear | 0.089 |
| default, default-r2 | turn | 0.060 |

Largest difference in any number: 14.29 %. Largest speed gap at any time: 0.738 mph.
<!-- tables:end -->

## Matching pass, 2026-12-05: before and after

Our truck was changed to follow the stock curves. Stock numbers are the cold runs.

| number | stock | ours before | ours after |
|---|---:|---:|---:|
| 0 to 60 mph, s | 21.95 | 18.44 | 21.77 |
| gear changes to 60 mph | 5 | 8 | 5 |
| full-brake stop from 60 mph, ft | 107.9 | 92.5 | 109.7 |
| mean deceleration of that stop, g | 1.119 | 1.30 | 1.101 |
| peak deceleration over 0.25 s, g | 1.325 | 1.67 | 1.545 |
| time from brake on to 0.5 g, s | 0.05 | 0.02 | 0.12 |

`wts-baseline drive-compare` prints the error of every script (`--all` adds the settings).

### Read from the game's files

Engine torque curve, gear ratios, final drive, masses, wheel boxes, brake torque and balance,
brake warming and cooling rates, top brake temperature, shift time, and the road's rolling
resistance and grip. None of these changed in this pass.

### Where the stock curves and the spec disagree (for the spec owner)

The spec is `specs/truck-drivetrain.md` in the RE notes. The measurement won in each case.

1. **Throttle during an automatic gear change (spec 4.8, "no throttle cut", inferred).** Stock
   cuts the throttle to 0 from the shift decision until the clutch is closed again, about
   1.0 s. Engine torque then comes back at the turbo's pace. Seen in every shift of `accel`.
2. **Throttle input filter (not in the spec).** The stock throttle channel closes half of its
   gap to the pedal every 1/60 s. The brake channel has no filter.
3. **Pull-away gear (spec section 9, row 8, unread).** The bare W900 pulls away in 5th of 18,
   engaged on the tick the pedal goes down, with no wait in neutral. Ours picks the highest gear
   whose full-torque drive force gives the rig 8.7 m/s2 (`Tuning::start_accel`, fitted by
   `accel`). The game's own rule is still unknown, so another truck or a trailer may pick a
   different gear than stock does.
4. **Rolling radius.** Road speed per engine turn in 17th and 18th gives an effective radius
   of 0.5076 m. The wheel's model box is 0.5136 m (ratio 0.988, `Tuning::rolling_radius`, fitted
   by `coast_gear` and `accel`).
5. **Brake torque (spec 5.7).** The cold stops need 0.82 of the spec's wheel brake torque
   (`Tuning::brake_torque`, fitted by `brake_full` and `brake_half`).
6. **Brake onset.** Stock deceleration builds over about 0.3 s. Ours gives each wheel's brake a
   0.1 s lag on the way up (`Tuning::brake_rise`), which also sets how hard a full stop under
   ABS is. See "Still outside tolerance".
7. **Brake heat (spec 5.6).** With warming by road speed times pedal, as the spec has it, a
   half-pedal stop after a full one came out 7 to 17 % long. Ours now warms the brakes by how
   fast the braked wheels turn, and the fade at top temperature is 0.42 of the torque where the
   spec has 0.5 (`Tuning::brake_fade`, fitted by `brake_half` in the stock run `default-cold-a`).
   The stock numbers the law has to reproduce are in "Brake heat" below.
8. **Launch.** The stock engine holds 1,150 to 1,200 rpm while the clutch slips at pull-away.
   Ours lets it rise, and reaches the first shift 0.3 s sooner (2.0 s and 2.3 s).
9. **Steering input shaping.** Of a 0.05 steering command, stock uses 0.019 after 4 s at
   20 mph. Ours uses all of it. Yaw rate per unit of steering used agrees (48.2 and 48.3 deg/s).

### Fitted constants (not in any data file)

`start_accel` 8.7 m/s2, `throttle_follow` 0.5 per tick, `rolling_radius` 0.988, `brake_torque`
0.82, `brake_rise` 0.1 s, `brake_fade` 0.42. Each has a comment in `crates/wts-drive/src/truck.rs`
naming the script that set it. All six come from one truck (W900, ISX15 550, 18-speed, no
trailer).

### Brake heat

Stopping distance from 60 mph, ft, with our truck run in the same order and its brake
temperature carried from script to script (6 s of rest between them):

| stock run | script | braking before it in the launch | stock | ours | difference, % |
|---|---|---|---:|---:|---:|
| default-cold-a | brake_full | none | 107.9 | 109.7 | +1.7 |
| default-cold-a | brake_half | one full stop | 182.6 | 184.9 | +1.3 |
| default-cold-b | brake_half | the stop that ends `coast_gear` | 155.1 | 153.4 | -1.1 |
| default-cold-b | brake_full | that and one half stop | 127.2 | 116.2 | -8.7 |
| default-r2 | brake_full | the stop from 99 mph that ends `accel` | 135.0 | 121.6 | -10.0 |
| default-r2 | brake_half | that and one full stop | 192.7 | 205.0 | +6.4 |

A stock full stop on warm brakes is 18 to 25 % longer than a cold one. Ours is 6 to 11 %
longer, because our full stop under ABS is limited by the tires and the ABS, and warm brakes
still lock the wheels. A stock half stop gets 18 % longer after one full stop and only 24 %
longer after a 99 mph stop and a full stop. Ours gets 21 % and 34 % longer. So stock's heat
either levels off sooner or cools faster at speed than a fixed cooling rate gives.

### Still outside tolerance (2.5 %)

- **Default table.** Acceleration, coast-down, gear changes and both stopping distances are
  inside. Outside:
  - peak deceleration of the full stop (+16.6 %) and time to 0.5 g (0.12 s and 0.05 s). Stock
    under ABS bites sooner and holds a flatter 1.1 to 1.3 g. Ours peaks higher and ends lower;
  - stopping time (-5.9 % full, -8.4 % half) with the distance inside. Stock takes longer over
    the last few mph;
  - every `turn` row except the yaw rate per unit of steering (item 9 above).
- **Warm full stops** are 9 to 10 % short (table above).
- **Braking intensity with ABS, full pedal.** Stock stops in 91.3 ft at 2.0 and 73.5 ft at 3.0.
  Ours stops in 103.7 and 95.2 ft, because its ABS and the 0.1 s brake lag cap the stop near
  1.2 g. With a 0.03 s lag ours stops in 67.7 ft at 3.0, and then the default stop is 6 % short.
  One lag does not fit both, so the game's ABS cycle needs a spec. Half-pedal rows follow stock
  (change -33.6 % and -38.6 % at 2.0, -42.8 % and -43.7 % at 3.0, +93.0 % and +99.6 % at 0.5).
- **ABS off, full pedal:** +5.4 % (95.3 and 90.4 ft). Half pedal is inside.
- **Adaptive shifting.** Stock at `g_adaptive_shift=1` shifts 5>6>10>13>16>18 and reaches
  60 mph in 18.73 s. Ours shifts 5>9>12>15>17>18 and takes 16.76 s. Both hold gears to about
  1,700 rpm. Stock's first change is still at 2.3 s and only goes to 6th, which our shift
  search does not do.
- **Truck stability 0 and 1, full stop:** +4.7 % and -6.6 %. Stock's two runs differ by 2.3 %,
  ours by 9 %. Our ABS cycling is that sensitive to small changes, and the setting itself
  moves little on either side.
- **Settings our tuning does not have** (hardcore simulation, intelligent transmission,
  automatic motor brake, automatic retarder, trailer stability): stock moves under 5 % on
  these scripts with no trailer. Hardcore's full stop (-10.1 %) is the warm-full-stop gap.

## Repeat tolerance

The stock game does not repeat a run bit for bit. Two launches of the same five scripts at
default settings (`default` and `default-r2`, table above) agree within 2.5 % on every number
except "time from brake on to 0.5 g", which moved by one 1/60 s tick (0.12 s and 0.10 s). The
speed curves of the two launches stay within 1 mph of each other at any time. A stock-versus-ours
difference under 2.5 % is inside that noise.

The pipe poll missed some telemetry frames in every launch (the header line `frames` of each
curve gives the count, up to 332 of 4,229 in one `accel` run). A missed frame leaves a gap in
the curve. The numbers are read by game time, so a gap does not shift them.

## Brake heat carries over inside a stock launch

A stock stop is longer when the same launch braked hard just before it. `brake_full` at
default settings stops in 107.9 ft as the first script of a launch, 111.6 to 115.4 ft after
`turn` (one stop from 20 mph), 127.2 ft after a half-brake stop from 60 mph, and 135 to
136 ft after the stop from 99 mph that ends `accel`. Teleporting back to the start and 6 s
of rest do not undo it. The telemetry the bridge passes on has no brake temperature, so the
cause is inferred from the order alone.

What the tables do about it:

- The default table and the speed-over-time tables take `brake_full` from `default-cold-a`
  (scripts: `brake_full`, `brake_half`) and `brake_half` from `default-cold-b` (scripts:
  `coast_gear`, `brake_half`, `brake_full`). In both, the script named is the first hard stop
  of its launch. Our `default` runs start each script with a new, cold truck. Our runs under
  every other label go in the stock launch's order with the brake temperature carried over.
- In the settings table, "stock change" compares each braking run with the default run that
  had the same hard stops before it. The match is exact for braking intensity, ABS, hardcore
  simulation, motor brake and retarder. For truck stability, trailer stability and suspension
  stiffness the setting's launch ran `turn` first and its reference did not, which alone
  adds about 4 % to the stopping distance. A stock braking change under 7 % for those three
  settings is inside the order effect.
- Scripts per launch: `default` and `default-r2` ran `accel`, `brake_full`, `brake_half`,
  `coast_gear`, `turn`; each setting ran the scripts its rows show, in the order the
  `order in the launch` header line of each curve file gives.

## What could not be matched

- **Coast-down in neutral.** The bridge's input device has no gear, neutral or clutch input,
  and Roadwright is outside this task's files. Only the in-gear coast-down was run. Roadwright
  needs `gearup`, `geardown`, `neutral` and `clutch` inputs for it.
- **Shifting modes other than the simple automatic.** `g_trans` 1 (real automatic) was
  tried: the truck sat in neutral at full throttle for the whole 400 s, because that mode
  waits for a gear input to select drive. `g_trans` 2 (sequential) and 3 (H-shifter) need
  gear inputs for every change. None of the three could be driven, for the same missing
  inputs. Every stock run here is `g_trans` 0, the default. Our truck has one automatic.
- **Top speed.** The longest level straight in the map is 2,156 m. The stock truck reaches
  99.1 mph at the end of the 1,900 m strip and is still gaining about 0.2 mph per second there. The
  table gives speed at fixed distances and at the end of the strip for both sides. Our own
  top speed from `drive_test` (100.2 mph) has no stock number next to it.
- **Steady turn on a known-radius curve.** No level curve of known radius was looked for.
  The `turn` script holds a fixed steering input of 0.05 for 4 s at 20 mph on the straight,
  and the radius is worked out from speed and yaw rate. The game also shapes the steering
  input: of the 0.05 sent, the simulation used 0.019 after 4 s, while ours used all 0.05. The
  row "yaw rate per unit of steering used" removes that difference. The other `turn` rows
  compare the two sides at the same input and include it.
- **Lane keeping.** The stock side's correction on the straights stayed below what the game
  registers (its effective steering read 0 in every straight run), and the truck drifted at
  most 0.12 m from the line in 1,900 m.
- **Stock longitudinal acceleration.** The stock curves hold the game's own acceleration
  channel. Ours hold the speed difference between written ticks. The table's deceleration
  numbers come from speed and distance on both sides and do not use that column.
- **Settings our tuning does not have:** see the "ours has it" table. For those, the stock
  change is real and our column is our default run.
- **Settings not run at all:** `g_cabin_suspension_stiffness` (camera only),
  `g_steer_autocenter` (the scripts feed a steering position), `g_pedal_clutch_range` and
  `g_clutch_brake` (no clutch input), `g_axle_drop_auto` (no lift axle on this chassis),
  `g_fuel_simulation`, `g_engine_start_auto`, `g_emergency_brake`, `g_trailer_advanced_coupling`
  (no trailer), `g_bad_weather_factor`, `g_fatigue`, `g_upshift_coef` and `g_downshift_coef`.
- **Trailer.** Every run is the tractor alone, like `drive_test`. Trailer stability was set
  to both ends to show it changes nothing without a trailer.

## Run it again

```text
wts-baseline drive-mod --out <run>/mod-w900
wts-baseline drive --runner <rw-run.exe> --repo <roadwright> --mod <run>/mod-w900 --run-dir <run> \
    --out bench/drive/stock --label <label> --start 22143.0,3.80,484.0,0.9995,-0.0314 \
    --scripts <a,b> [--set g_brake_intensity=2.0]
cargo run --release -p wts-drive --example drive_scripts -- --out bench/drive/ours --label <label> \
    --scripts <a,b> [--set g_brake_intensity=2.0] [--carry-heat]
wts-baseline drive-compare --all
wts-baseline drive-report --repeat default=default-r2 \
    --cold brake_full=default-cold-a --cold brake_half=default-cold-b \
    --ref brake-intensity-0.5:brake_half=default-cold-a --ref brake-intensity-2.0:brake_half=default-cold-a \
    --ref brake-intensity-3.0:brake_half=default-cold-a --ref abs-0:brake_half=default-cold-a \
    --ref truck-stability-0:brake_half=default-cold-a --ref truck-stability-1:brake_half=default-cold-a \
    --ref hardcore-simulation-1:brake_full=default --ref retarder-auto-1:brake_full=default-cold-b
```
