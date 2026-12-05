# Driving baseline: stock ATS and our truck on the same input scripts

Recorded 2026-12-05 from American Truck Simulator 1.62 (telemetry game version 65544) and from
`wts-drive` at commit `c6f75a3` plus this branch. The tables report stock next to ours and the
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
| accel | 0 to 30 mph, s | 8.82 | 7.20 | -18.4 |
| accel | 0 to 60 mph, s | 21.95 | 18.44 | -16.0 |
| accel | 0 to 60 mph distance, ft | 1101 | 909 | -17.5 |
| accel | speed at 10 s, mph | 34.85 | 39.78 | +14.1 |
| accel | speed at 20 s, mph | 55.53 | 63.46 | +14.3 |
| accel | speed at 30 s, mph | 71.52 | 78.71 | +10.1 |
| accel | speed at 45 s, mph | 90.61 | 94.40 | +4.2 |
| accel | speed at 500 m, mph | 67.66 | 72.51 | +7.2 |
| accel | speed at 1000 m, mph | 87.64 | 89.89 | +2.6 |
| accel | speed at 1500 m, mph | 97.47 | 98.45 | +1.0 |
| accel | speed at the end of the strip, mph | 99.08 | 100.20 | +1.1 |
| accel | time to the end of the strip, s | 63.03 | 60.40 | -4.2 |
| accel | gear changes to 60 mph | 5 | 8 | +60.0 |
| brake_full | 0 to 60 mph, s | 21.95 | 18.47 | -15.9 |
| brake_full | speed when the brake goes on, mph | 60.09 | 60.06 | -0.0 |
| brake_full | stopping distance, ft | 107.9 | 92.5 | -14.3 |
| brake_full | stopping time, s | 2.43 | 2.06 | -15.4 |
| brake_full | mean deceleration (v2 / 2d), g | 1.119 | 1.304 | +16.6 |
| brake_full | peak deceleration over 0.25 s, g | 1.325 | 1.674 | +26.4 |
| brake_full | time from brake on to 0.5 g, s | 0.05 | 0.02 | -66.7 |
| brake_half | 0 to 60 mph, s | 21.95 | 18.47 | -15.9 |
| brake_half | speed when the brake goes on, mph | 60.09 | 60.08 | -0.0 |
| brake_half | stopping distance, ft | 155.1 | 125.5 | -19.1 |
| brake_half | stopping time, s | 3.43 | 2.60 | -24.1 |
| brake_half | mean deceleration (v2 / 2d), g | 0.778 | 0.962 | +23.6 |
| brake_half | peak deceleration over 0.25 s, g | 0.998 | 1.219 | +22.2 |
| brake_half | time from brake on to 0.5 g, s | 0.17 | 0.12 | -30.0 |
| coast_gear | speed when the pedals are let go, mph | 60.09 | 60.10 | +0.0 |
| coast_gear | speed 5 s later, mph | 56.75 | 56.52 | -0.4 |
| coast_gear | speed 10 s later, mph | 52.52 | 52.37 | -0.3 |
| coast_gear | speed 20 s later, mph | 45.26 | 44.92 | -0.8 |
| coast_gear | speed 30 s later, mph | 37.69 | 37.34 | -0.9 |
| coast_gear | speed 45 s later, mph | 27.19 | 26.54 | -2.4 |
| coast_gear | mean deceleration, first 10 s, m/s2 | 0.339 | 0.346 | +2.1 |
| coast_gear | mean deceleration, first 30 s, m/s2 | 0.334 | 0.339 | +1.6 |
| coast_gear | gear 10 s later | 17 | 17 | +0.0 |
| turn | speed before the steering input, mph | 19.36 | 19.25 | -0.6 |
| turn | speed, last 2 s of steering, mph | 19.37 | 19.25 | -0.6 |
| turn | steering as the simulation used it | 0.019 | 0.050 | +163.9 |
| turn | yaw rate, last 2 s, deg/s | 0.91 | 2.40 | +163.0 |
| turn | yaw rate per unit of steering used, deg/s | 48.2 | 48.1 | -0.3 |
| turn | turn radius (speed / yaw rate), m | 543.0 | 205.2 | -62.2 |
| turn | lateral acceleration (speed x yaw rate), g | 0.014 | 0.037 | +161.4 |
| turn | sideways move over the 4 s, m | 0.90 | 3.40 | +277.2 |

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
- Ours: 1>4 at 7.1 mph, 2037 rpm (2.0 s); 4>6 at 7.5 mph, 2037 rpm (2.6 s); 6>9 at 15.2 mph, 2037 rpm (3.8 s); 9>10 at 15.6 mph, 2037 rpm (4.3 s); 10>12 at 23.5 mph, 2037 rpm (5.8 s); 12>14 at 30.9 mph, 2037 rpm (7.6 s); 14>16 at 41.8 mph, 2037 rpm (10.8 s); 16>17 at 56.4 mph, 2037 rpm (16.5 s); 17>18 at 65.1 mph, 2037 rpm (21.1 s).

## Speed over time, default settings

Read from the curve files; time counts from the start of the named part of the script.

`accel`: from throttle on.

| time, s | stock, mph | ours, mph | difference, mph |
|---:|---:|---:|---:|
| 0.0 | 0.0 | 0.0 | +0.0 |
| 5.0 | 19.4 | 19.3 | -0.1 |
| 10.0 | 34.9 | 39.8 | +4.9 |
| 15.0 | 47.4 | 53.1 | +5.7 |
| 20.0 | 55.6 | 63.5 | +7.9 |
| 25.0 | 63.7 | 71.0 | +7.3 |
| 30.0 | 71.5 | 78.7 | +7.2 |
| 35.0 | 79.3 | 85.1 | +5.8 |
| 40.0 | 85.5 | 90.3 | +4.7 |
| 45.0 | 90.6 | 94.4 | +3.8 |
| 50.0 | 95.0 | 97.7 | +2.7 |
| 55.0 | 98.0 | 99.8 | +1.8 |
| 60.0 | 99.0 | 100.2 | +1.2 |

`brake_full`: from brake on.

| time, s | stock, mph | ours, mph | difference, mph |
|---:|---:|---:|---:|
| 0.0 | 60.1 | 60.1 | -0.0 |
| 0.5 | 49.8 | 47.7 | -2.0 |
| 1.0 | 35.7 | 32.0 | -3.7 |
| 1.5 | 22.7 | 16.2 | -6.4 |
| 2.0 | 10.2 | 0.3 | -9.9 |

`brake_half`: from brake on.

| time, s | stock, mph | ours, mph | difference, mph |
|---:|---:|---:|---:|
| 0.0 | 60.1 | 60.1 | -0.0 |
| 0.5 | 54.1 | 53.2 | -0.9 |
| 1.0 | 44.2 | 41.2 | -3.1 |
| 1.5 | 34.9 | 28.5 | -6.4 |
| 2.0 | 25.7 | 15.8 | -9.9 |
| 2.5 | 16.6 | 2.7 | -13.9 |
| 3.0 | 7.3 | - | - |

`coast_gear`: from pedals off.

| time, s | stock, mph | ours, mph | difference, mph |
|---:|---:|---:|---:|
| 0.0 | 60.1 | 60.1 | +0.0 |
| 5.0 | 56.7 | 56.5 | -0.2 |
| 10.0 | 52.5 | 52.4 | -0.1 |
| 15.0 | 48.7 | 48.5 | -0.1 |
| 20.0 | 45.3 | 44.9 | -0.3 |
| 25.0 | 41.4 | 41.0 | -0.4 |
| 30.0 | 37.7 | 37.3 | -0.3 |
| 35.0 | 34.2 | 33.9 | -0.3 |
| 40.0 | 31.0 | 30.4 | -0.7 |
| 45.0 | 27.2 | 26.5 | -0.6 |
| 50.0 | 23.5 | 22.9 | -0.6 |
| 55.0 | 19.9 | 18.8 | -1.1 |
| 60.0 | 15.6 | 14.8 | -0.8 |

## One setting changed at a time

"Stock change" and "ours change" compare the run with its own side's default run. "Ours has it" says whether our tuning has that setting; where it says no, our column is our default run.

| setting | script | number | stock | stock change, % | ours | ours change, % | ours vs stock, % |
|---|---|---|---:|---:|---:|---:|---:|
| g_abs=0 | brake_full | stopping distance, ft | 90.4 | -16.2 | 80.1 | -13.3 | -11.4 |
| g_abs=0 | brake_full | stopping time, s | 2.10 | -13.5 | 1.80 | -12.4 | -14.3 |
| g_abs=0 | brake_full | mean deceleration (v2 / 2d), g | 1.336 | +19.4 | 1.505 | +15.4 | +12.6 |
| g_abs=0 | brake_full | peak deceleration over 0.25 s, g | 1.769 | +33.5 | 1.988 | +18.8 | +12.4 |
| g_abs=0 | brake_half | stopping distance, ft | 169.9 | -7.0 | 125.5 | +0.0 | -26.1 |
| g_abs=0 | brake_half | stopping time, s | 3.73 | -6.2 | 2.60 | +0.0 | -30.3 |
| g_abs=0 | brake_half | mean deceleration (v2 / 2d), g | 0.711 | +7.4 | 0.962 | +0.0 | +35.3 |
| g_abs=0 | brake_half | peak deceleration over 0.25 s, g | 0.889 | +12.8 | 1.219 | +0.0 | +37.1 |
| g_adaptive_shift=1 | accel | 0 to 30 mph, s | 8.47 | -4.0 | 6.83 | -5.1 | -19.3 |
| g_adaptive_shift=1 | accel | 0 to 60 mph, s | 18.73 | -14.7 | 15.84 | -14.1 | -15.4 |
| g_adaptive_shift=1 | accel | 0 to 60 mph distance, ft | 910 | -17.3 | 746 | -17.9 | -18.0 |
| g_adaptive_shift=1 | accel | speed at 1000 m, mph | 89.45 | +2.1 | 90.62 | +0.8 | +1.3 |
| g_adaptive_shift=1 | accel | speed at the end of the strip, mph | 99.10 | +0.0 | 100.21 | +0.0 | +1.1 |
| g_adaptive_shift=1 | accel | gear changes to 60 mph | 4 | -20.0 | 4 | -50.0 | +0.0 |
| g_adaptive_shift=1 | coast_gear | speed 10 s later, mph | 52.13 | -0.7 | 52.13 | -0.5 | -0.0 |
| g_adaptive_shift=1 | coast_gear | speed 30 s later, mph | 37.48 | -0.6 | 37.02 | -0.8 | -1.2 |
| g_adaptive_shift=1 | coast_gear | mean deceleration, first 30 s, m/s2 | 0.337 | +1.0 | 0.344 | +1.4 | +2.1 |
| g_adaptive_shift=1 | coast_gear | gear 10 s later | 16 | -5.9 | 17 | +0.0 | +6.2 |
| g_brake_intensity=0.5 | brake_full | stopping distance, ft | 166.6 | +54.4 | 140.4 | +51.8 | -15.7 |
| g_brake_intensity=0.5 | brake_full | stopping time, s | 3.70 | +52.1 | 3.11 | +51.3 | -15.8 |
| g_brake_intensity=0.5 | brake_full | mean deceleration (v2 / 2d), g | 0.724 | -35.2 | 0.860 | -34.1 | +18.7 |
| g_brake_intensity=0.5 | brake_full | peak deceleration over 0.25 s, g | 0.962 | -27.4 | 1.028 | -38.6 | +6.9 |
| g_brake_intensity=0.5 | brake_half | stopping distance, ft | 352.3 | +93.0 | 245.1 | +95.3 | -30.4 |
| g_brake_intensity=0.5 | brake_half | stopping time, s | 7.58 | +90.7 | 5.54 | +112.9 | -27.0 |
| g_brake_intensity=0.5 | brake_half | mean deceleration (v2 / 2d), g | 0.343 | -48.2 | 0.493 | -48.8 | +43.8 |
| g_brake_intensity=0.5 | brake_half | peak deceleration over 0.25 s, g | 0.422 | -46.4 | 0.582 | -52.3 | +37.8 |
| g_brake_intensity=2.0 | brake_full | stopping distance, ft | 91.3 | -15.4 | 66.8 | -27.8 | -26.8 |
| g_brake_intensity=2.0 | brake_full | stopping time, s | 2.18 | -10.4 | 1.58 | -23.3 | -27.5 |
| g_brake_intensity=2.0 | brake_full | mean deceleration (v2 / 2d), g | 1.322 | +18.2 | 1.803 | +38.3 | +36.4 |
| g_brake_intensity=2.0 | brake_full | peak deceleration over 0.25 s, g | 1.629 | +23.0 | 2.228 | +33.1 | +36.7 |
| g_brake_intensity=2.0 | brake_half | stopping distance, ft | 121.3 | -33.6 | 91.1 | -27.4 | -24.9 |
| g_brake_intensity=2.0 | brake_half | stopping time, s | 2.69 | -32.4 | 2.05 | -21.2 | -23.8 |
| g_brake_intensity=2.0 | brake_half | mean deceleration (v2 / 2d), g | 0.995 | +50.3 | 1.324 | +37.6 | +33.1 |
| g_brake_intensity=2.0 | brake_half | peak deceleration over 0.25 s, g | 1.172 | +48.7 | 1.727 | +41.7 | +47.4 |
| g_brake_intensity=3.0 | brake_full | stopping distance, ft | 73.5 | -31.8 | 59.2 | -35.9 | -19.4 |
| g_brake_intensity=3.0 | brake_full | stopping time, s | 1.67 | -31.2 | 1.26 | -38.8 | -24.7 |
| g_brake_intensity=3.0 | brake_full | mean deceleration (v2 / 2d), g | 1.643 | +46.8 | 2.031 | +55.7 | +23.6 |
| g_brake_intensity=3.0 | brake_full | peak deceleration over 0.25 s, g | 2.160 | +63.0 | 3.303 | +97.3 | +52.9 |
| g_brake_intensity=3.0 | brake_half | stopping distance, ft | 104.5 | -42.8 | 81.8 | -34.8 | -21.7 |
| g_brake_intensity=3.0 | brake_half | stopping time, s | 2.45 | -38.3 | 1.89 | -27.3 | -22.9 |
| g_brake_intensity=3.0 | brake_half | mean deceleration (v2 / 2d), g | 1.156 | +74.7 | 1.473 | +53.1 | +27.4 |
| g_brake_intensity=3.0 | brake_half | peak deceleration over 0.25 s, g | 1.514 | +92.1 | 1.949 | +59.9 | +28.8 |
| g_hardcore_simulation=1 | accel | 0 to 30 mph, s | 8.81 | -0.1 | 7.20 | +0.0 | -18.3 |
| g_hardcore_simulation=1 | accel | 0 to 60 mph, s | 21.95 | +0.0 | 18.44 | +0.0 | -16.0 |
| g_hardcore_simulation=1 | accel | 0 to 60 mph distance, ft | 1102 | +0.1 | 909 | +0.0 | -17.5 |
| g_hardcore_simulation=1 | accel | speed at 1000 m, mph | 87.62 | -0.0 | 89.89 | +0.0 | +2.6 |
| g_hardcore_simulation=1 | accel | speed at the end of the strip, mph | 99.07 | -0.0 | 100.20 | +0.0 | +1.1 |
| g_hardcore_simulation=1 | accel | gear changes to 60 mph | 5 | +0.0 | 8 | +0.0 | +60.0 |
| g_hardcore_simulation=1 | brake_full | stopping distance, ft | 135.3 | -0.7 | 92.5 | +0.0 | -31.7 |
| g_hardcore_simulation=1 | brake_full | stopping time, s | 2.95 | -0.4 | 2.06 | +0.0 | -30.3 |
| g_hardcore_simulation=1 | brake_full | mean deceleration (v2 / 2d), g | 0.893 | +0.7 | 1.304 | +0.0 | +46.1 |
| g_hardcore_simulation=1 | brake_full | peak deceleration over 0.25 s, g | 1.078 | +2.6 | 1.674 | +0.0 | +55.3 |
| g_hardcore_simulation=1 | coast_gear | speed 10 s later, mph | 52.57 | +0.1 | 52.37 | +0.0 | -0.4 |
| g_hardcore_simulation=1 | coast_gear | speed 30 s later, mph | 37.78 | +0.2 | 37.34 | +0.0 | -1.2 |
| g_hardcore_simulation=1 | coast_gear | mean deceleration, first 30 s, m/s2 | 0.333 | -0.4 | 0.339 | +0.0 | +2.0 |
| g_hardcore_simulation=1 | coast_gear | gear 10 s later | 17 | +0.0 | 17 | +0.0 | +0.0 |
| g_intelligent_transmission=1 | accel | 0 to 30 mph, s | 8.82 | -0.0 | 7.20 | +0.0 | -18.3 |
| g_intelligent_transmission=1 | accel | 0 to 60 mph, s | 21.93 | -0.1 | 18.44 | +0.0 | -15.9 |
| g_intelligent_transmission=1 | accel | 0 to 60 mph distance, ft | 1100 | -0.1 | 909 | +0.0 | -17.4 |
| g_intelligent_transmission=1 | accel | speed at 1000 m, mph | 87.63 | -0.0 | 89.89 | +0.0 | +2.6 |
| g_intelligent_transmission=1 | accel | speed at the end of the strip, mph | 99.08 | +0.0 | 100.20 | +0.0 | +1.1 |
| g_intelligent_transmission=1 | accel | gear changes to 60 mph | 5 | +0.0 | 8 | +0.0 | +60.0 |
| g_intelligent_transmission=1 | coast_gear | speed 10 s later, mph | 52.49 | -0.0 | 52.37 | +0.0 | -0.2 |
| g_intelligent_transmission=1 | coast_gear | speed 30 s later, mph | 37.71 | +0.1 | 37.34 | +0.0 | -1.0 |
| g_intelligent_transmission=1 | coast_gear | mean deceleration, first 30 s, m/s2 | 0.334 | -0.0 | 0.339 | +0.0 | +1.6 |
| g_intelligent_transmission=1 | coast_gear | gear 10 s later | 17 | +0.0 | 17 | +0.0 | +0.0 |
| g_motor_brake_auto=1 | brake_half | stopping distance, ft | 150.8 | -2.8 | 125.5 | +0.0 | -16.8 |
| g_motor_brake_auto=1 | brake_half | stopping time, s | 3.33 | -2.8 | 2.60 | +0.0 | -21.9 |
| g_motor_brake_auto=1 | brake_half | mean deceleration (v2 / 2d), g | 0.800 | +2.9 | 0.962 | +0.0 | +20.2 |
| g_motor_brake_auto=1 | brake_half | peak deceleration over 0.25 s, g | 1.033 | +3.5 | 1.219 | +0.0 | +18.0 |
| g_motor_brake_auto=1 | coast_gear | speed 10 s later, mph | 52.60 | +0.2 | 52.37 | +0.0 | -0.4 |
| g_motor_brake_auto=1 | coast_gear | speed 30 s later, mph | 37.75 | +0.2 | 37.34 | +0.0 | -1.1 |
| g_motor_brake_auto=1 | coast_gear | mean deceleration, first 30 s, m/s2 | 0.333 | -0.1 | 0.339 | +0.0 | +1.7 |
| g_motor_brake_auto=1 | coast_gear | gear 10 s later | 17 | +0.0 | 17 | +0.0 | +0.0 |
| g_retarder_auto=1 | brake_full | stopping distance, ft | 122.7 | -3.6 | 92.5 | +0.0 | -24.6 |
| g_retarder_auto=1 | brake_full | stopping time, s | 2.80 | -2.1 | 2.06 | +0.0 | -26.4 |
| g_retarder_auto=1 | brake_full | mean deceleration (v2 / 2d), g | 0.983 | +3.6 | 1.304 | +0.0 | +32.6 |
| g_retarder_auto=1 | brake_full | peak deceleration over 0.25 s, g | 1.169 | +5.3 | 1.674 | +0.0 | +43.2 |
| g_retarder_auto=1 | brake_half | stopping distance, ft | 151.4 | -2.4 | 125.5 | +0.0 | -17.1 |
| g_retarder_auto=1 | brake_half | stopping time, s | 3.36 | -1.9 | 2.60 | +0.0 | -22.6 |
| g_retarder_auto=1 | brake_half | mean deceleration (v2 / 2d), g | 0.798 | +2.6 | 0.962 | +0.0 | +20.5 |
| g_retarder_auto=1 | brake_half | peak deceleration over 0.25 s, g | 1.030 | +3.3 | 1.219 | +0.0 | +18.3 |
| g_retarder_auto=1 | coast_gear | speed 10 s later, mph | 52.59 | +0.1 | 52.37 | +0.0 | -0.4 |
| g_retarder_auto=1 | coast_gear | speed 30 s later, mph | 37.78 | +0.2 | 37.34 | +0.0 | -1.2 |
| g_retarder_auto=1 | coast_gear | mean deceleration, first 30 s, m/s2 | 0.333 | -0.4 | 0.339 | +0.0 | +2.0 |
| g_retarder_auto=1 | coast_gear | gear 10 s later | 17 | +0.0 | 17 | +0.0 | +0.0 |
| g_suspension_stiffness=0 | brake_full | stopping distance, ft | 111.6 | +3.4 | 92.5 | +0.1 | -17.0 |
| g_suspension_stiffness=0 | brake_full | stopping time, s | 2.51 | +3.4 | 2.07 | +0.6 | -17.6 |
| g_suspension_stiffness=0 | brake_full | mean deceleration (v2 / 2d), g | 1.082 | -3.3 | 1.303 | -0.1 | +20.5 |
| g_suspension_stiffness=0 | brake_full | peak deceleration over 0.25 s, g | 1.283 | -3.1 | 1.614 | -3.6 | +25.8 |
| g_suspension_stiffness=0 | turn | speed, last 2 s of steering, mph | 19.37 | -0.0 | 19.25 | +0.0 | -0.6 |
| g_suspension_stiffness=0 | turn | steering as the simulation used it | 0.019 | +0.0 | 0.050 | +0.0 | +163.8 |
| g_suspension_stiffness=0 | turn | yaw rate, last 2 s, deg/s | 0.91 | +0.0 | 2.40 | +0.0 | +163.0 |
| g_suspension_stiffness=0 | turn | yaw rate per unit of steering used, deg/s | 48.2 | +0.0 | 48.1 | +0.0 | -0.3 |
| g_suspension_stiffness=0 | turn | turn radius (speed / yaw rate), m | 543.0 | -0.0 | 205.2 | +0.0 | -62.2 |
| g_suspension_stiffness=0.5 | brake_full | stopping distance, ft | 112.2 | +4.0 | 93.1 | +0.7 | -17.0 |
| g_suspension_stiffness=0.5 | brake_full | stopping time, s | 2.54 | +4.5 | 2.14 | +3.9 | -15.9 |
| g_suspension_stiffness=0.5 | brake_full | mean deceleration (v2 / 2d), g | 1.076 | -3.8 | 1.295 | -0.7 | +20.4 |
| g_suspension_stiffness=0.5 | brake_full | peak deceleration over 0.25 s, g | 1.267 | -4.4 | 1.694 | +1.2 | +33.7 |
| g_suspension_stiffness=0.5 | turn | speed, last 2 s of steering, mph | 19.37 | -0.0 | 19.25 | +0.0 | -0.6 |
| g_suspension_stiffness=0.5 | turn | steering as the simulation used it | 0.019 | +0.0 | 0.050 | +0.0 | +163.8 |
| g_suspension_stiffness=0.5 | turn | yaw rate, last 2 s, deg/s | 0.91 | -0.0 | 2.40 | +0.0 | +163.0 |
| g_suspension_stiffness=0.5 | turn | yaw rate per unit of steering used, deg/s | 48.2 | -0.0 | 48.1 | +0.0 | -0.3 |
| g_suspension_stiffness=0.5 | turn | turn radius (speed / yaw rate), m | 543.1 | +0.0 | 205.2 | +0.0 | -62.2 |
| g_trailer_stability=0 | brake_full | stopping distance, ft | 111.8 | +3.7 | 92.5 | +0.0 | -17.3 |
| g_trailer_stability=0 | brake_full | stopping time, s | 2.53 | +3.9 | 2.06 | +0.0 | -18.6 |
| g_trailer_stability=0 | brake_full | mean deceleration (v2 / 2d), g | 1.079 | -3.5 | 1.304 | +0.0 | +20.8 |
| g_trailer_stability=0 | brake_full | peak deceleration over 0.25 s, g | 1.270 | -4.2 | 1.674 | +0.0 | +31.8 |
| g_trailer_stability=0 | turn | speed, last 2 s of steering, mph | 19.36 | -0.0 | 19.25 | +0.0 | -0.6 |
| g_trailer_stability=0 | turn | steering as the simulation used it | 0.019 | +0.0 | 0.050 | +0.0 | +163.7 |
| g_trailer_stability=0 | turn | yaw rate, last 2 s, deg/s | 0.91 | -0.0 | 2.40 | +0.0 | +163.1 |
| g_trailer_stability=0 | turn | yaw rate per unit of steering used, deg/s | 48.2 | -0.1 | 48.1 | +0.0 | -0.2 |
| g_trailer_stability=0 | turn | turn radius (speed / yaw rate), m | 543.0 | +0.0 | 205.2 | +0.0 | -62.2 |
| g_trailer_stability=1 | brake_full | stopping distance, ft | 112.4 | +4.2 | 92.5 | +0.0 | -17.8 |
| g_trailer_stability=1 | brake_full | stopping time, s | 2.54 | +4.6 | 2.06 | +0.0 | -19.1 |
| g_trailer_stability=1 | brake_full | mean deceleration (v2 / 2d), g | 1.074 | -4.0 | 1.304 | +0.0 | +21.4 |
| g_trailer_stability=1 | brake_full | peak deceleration over 0.25 s, g | 1.302 | -1.7 | 1.674 | +0.0 | +28.6 |
| g_trailer_stability=1 | turn | speed, last 2 s of steering, mph | 19.37 | -0.0 | 19.25 | +0.0 | -0.6 |
| g_trailer_stability=1 | turn | steering as the simulation used it | 0.019 | +0.0 | 0.050 | +0.0 | +163.8 |
| g_trailer_stability=1 | turn | yaw rate, last 2 s, deg/s | 0.91 | +0.0 | 2.40 | +0.0 | +163.0 |
| g_trailer_stability=1 | turn | yaw rate per unit of steering used, deg/s | 48.2 | -0.0 | 48.1 | +0.0 | -0.3 |
| g_trailer_stability=1 | turn | turn radius (speed / yaw rate), m | 543.0 | -0.0 | 205.2 | +0.0 | -62.2 |
| g_truck_stability=0 | brake_full | stopping distance, ft | 112.8 | +4.6 | 97.0 | +4.9 | -14.0 |
| g_truck_stability=0 | brake_full | stopping time, s | 2.56 | +5.2 | 2.17 | +5.3 | -15.3 |
| g_truck_stability=0 | brake_full | mean deceleration (v2 / 2d), g | 1.071 | -4.3 | 1.242 | -4.8 | +15.9 |
| g_truck_stability=0 | brake_full | peak deceleration over 0.25 s, g | 1.254 | -5.4 | 1.501 | -10.3 | +19.8 |
| g_truck_stability=0 | brake_half | stopping distance, ft | 192.5 | +5.4 | 125.8 | +0.3 | -34.6 |
| g_truck_stability=0 | brake_half | stopping time, s | 4.17 | +4.8 | 2.64 | +1.4 | -36.7 |
| g_truck_stability=0 | brake_half | mean deceleration (v2 / 2d), g | 0.627 | -5.2 | 0.958 | -0.4 | +52.8 |
| g_truck_stability=0 | brake_half | peak deceleration over 0.25 s, g | 0.759 | -3.6 | 1.202 | -1.4 | +58.3 |
| g_truck_stability=0 | turn | speed, last 2 s of steering, mph | 19.36 | -0.0 | 19.25 | +0.0 | -0.6 |
| g_truck_stability=0 | turn | steering as the simulation used it | 0.019 | +0.0 | 0.050 | +0.0 | +163.8 |
| g_truck_stability=0 | turn | yaw rate, last 2 s, deg/s | 0.91 | -0.2 | 2.40 | -0.0 | +163.4 |
| g_truck_stability=0 | turn | yaw rate per unit of steering used, deg/s | 48.1 | -0.2 | 48.0 | -0.0 | -0.2 |
| g_truck_stability=0 | turn | turn radius (speed / yaw rate), m | 543.8 | +0.1 | 205.2 | +0.0 | -62.3 |
| g_truck_stability=1 | brake_full | stopping distance, ft | 115.4 | +7.0 | 90.9 | -1.7 | -21.2 |
| g_truck_stability=1 | brake_full | stopping time, s | 2.62 | +7.6 | 2.06 | +0.1 | -21.3 |
| g_truck_stability=1 | brake_full | mean deceleration (v2 / 2d), g | 1.047 | -6.4 | 1.327 | +1.8 | +26.8 |
| g_truck_stability=1 | brake_full | peak deceleration over 0.25 s, g | 1.325 | -0.0 | 1.781 | +6.4 | +34.5 |
| g_truck_stability=1 | brake_half | stopping distance, ft | 188.4 | +3.2 | 125.3 | -0.1 | -33.5 |
| g_truck_stability=1 | brake_half | stopping time, s | 3.98 | +0.1 | 2.60 | -0.1 | -34.8 |
| g_truck_stability=1 | brake_half | mean deceleration (v2 / 2d), g | 0.641 | -3.1 | 0.963 | +0.2 | +50.3 |
| g_truck_stability=1 | brake_half | peak deceleration over 0.25 s, g | 0.810 | +2.7 | 1.221 | +0.2 | +50.8 |
| g_truck_stability=1 | turn | speed, last 2 s of steering, mph | 19.37 | -0.0 | 19.25 | +0.0 | -0.6 |
| g_truck_stability=1 | turn | steering as the simulation used it | 0.019 | -0.0 | 0.050 | +0.0 | +164.0 |
| g_truck_stability=1 | turn | yaw rate, last 2 s, deg/s | 0.91 | -0.0 | 2.40 | +0.0 | +163.1 |
| g_truck_stability=1 | turn | yaw rate per unit of steering used, deg/s | 48.2 | +0.0 | 48.1 | +0.0 | -0.3 |
| g_truck_stability=1 | turn | turn radius (speed / yaw rate), m | 543.2 | +0.0 | 205.2 | -0.0 | -62.2 |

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
  of its launch. Every run on our side starts with a new truck.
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
- **Start of each run.** The stock simple automatic pulls away in gear 5 and ours in gear 1.
  Both follow from the same input, so the rows keep that difference.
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
    --scripts <a,b> [--set g_brake_intensity=2.0]
wts-baseline drive-report --repeat default=default-r2 \
    --cold brake_full=default-cold-a --cold brake_half=default-cold-b \
    --ref brake-intensity-0.5:brake_half=default-cold-a --ref brake-intensity-2.0:brake_half=default-cold-a \
    --ref brake-intensity-3.0:brake_half=default-cold-a --ref abs-0:brake_half=default-cold-a \
    --ref truck-stability-0:brake_half=default-cold-a --ref truck-stability-1:brake_half=default-cold-a \
    --ref hardcore-simulation-1:brake_full=default --ref retarder-auto-1:brake_full=default-cold-b
```
