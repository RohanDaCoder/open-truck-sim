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
  through `wts-baseline drive`. The game is muted and uses its own home folder. No profile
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
  needs none and gets steering 0. During the 4 s of `turn` both sides get exactly 0.05.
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
| brake_full | 0 to 60 mph, s | 21.93 | 18.47 | -15.8 |
| brake_full | speed when the brake goes on, mph | 60.10 | 60.06 | -0.1 |
| brake_full | stopping distance, ft | 136.2 | 92.5 | -32.1 |
| brake_full | stopping time, s | 2.96 | 2.06 | -30.6 |
| brake_full | mean deceleration (v2 / 2d), g | 0.886 | 1.304 | +47.1 |
| brake_full | peak deceleration over 0.25 s, g | 1.051 | 1.674 | +59.3 |
| brake_full | time from brake on to 0.5 g, s | 0.12 | 0.02 | -85.7 |
| brake_half | 0 to 60 mph, s | 21.93 | 18.47 | -15.8 |
| brake_half | speed when the brake goes on, mph | 60.09 | 60.08 | -0.0 |
| brake_half | stopping distance, ft | 192.6 | 125.5 | -34.9 |
| brake_half | stopping time, s | 4.13 | 2.60 | -37.0 |
| brake_half | mean deceleration (v2 / 2d), g | 0.627 | 0.962 | +53.5 |
| brake_half | peak deceleration over 0.25 s, g | 0.789 | 1.219 | +54.5 |
| brake_half | time from brake on to 0.5 g, s | 0.30 | 0.12 | -61.1 |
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
| 0.5 | 52.3 | 47.7 | -4.6 |
| 1.0 | 41.8 | 32.0 | -9.8 |
| 1.5 | 31.6 | 16.2 | -15.4 |
| 2.0 | 20.6 | 0.3 | -20.3 |
| 2.5 | 9.7 | - | - |

`brake_half`: from brake on.

| time, s | stock, mph | ours, mph | difference, mph |
|---:|---:|---:|---:|
| 0.0 | 60.1 | 60.1 | -0.0 |
| 0.5 | 56.3 | 53.2 | -3.1 |
| 1.0 | 49.1 | 41.2 | -7.9 |
| 1.5 | 41.6 | 28.5 | -13.1 |
| 2.0 | 33.6 | 15.8 | -17.8 |
| 2.5 | 25.4 | 2.7 | -22.7 |
| 3.0 | 17.3 | - | - |
| 3.5 | 9.1 | - | - |
| 4.0 | 1.2 | - | - |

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
| defaults | accel | 0 to 30 mph, s | 8.81 | -0.1 | 7.20 | +0.0 | -18.3 |
| defaults | accel | 0 to 60 mph, s | 21.93 | -0.1 | 18.44 | +0.0 | -15.9 |
| defaults | accel | 0 to 60 mph distance, ft | 1100 | -0.1 | 909 | +0.0 | -17.4 |
| defaults | accel | speed at 1000 m, mph | 87.66 | +0.0 | 89.89 | +0.0 | +2.5 |
| defaults | accel | speed at the end of the strip, mph | 99.07 | -0.0 | 100.20 | +0.0 | +1.1 |
| defaults | accel | gear changes to 60 mph | 5 | +0.0 | 8 | +0.0 | +60.0 |

| setting | ours has it |
|---|---|
| defaults | no (not run) |
<!-- tables:end -->

## What could not be matched

TODO
