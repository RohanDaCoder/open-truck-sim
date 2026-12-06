# The first playable slice (owner 2026-12-06)

The owner's finish line for "playable": **do the starter job by hand with minimal bugs.** Start `ots`, pick a
job from a list on screen, drive to the trailer, couple, drive to the destination, back in, uncouple, see it
delivered. Daylight, American Truck Simulator, yards around Barstow (where the job code is tested).

A defect on this path outranks every defect off it. Work off the path (rain look, night cost, Europe beyond
"it drives", timing runs) waits until the checklist below passes.

## Checklist

| Step | State on 2026-12-06 |
|---|---|
| Start without typing a command line | no: the job is picked with `--job N` |
| Job list on screen, pick one | no: `ots jobs --city barstow` prints text |
| Trailer stands at the pick-up, couples | yes in scripted runs (gap 0.000 m) |
| Route shown on the GPS and map | yes |
| Drive by hand to the destination | never tested by a person |
| Back in and deliver at every Barstow yard | 1 of 6 yard pairs delivers in scripted runs |
| "Delivered" shown, next job can be picked | banner stays after uncoupling; no next job |
| Looks like stock on the way (`barstow`, `yard` spots) | fence across the lane, green placeholder ground, missing yard objects, no cargo on the deck |
| No hitch over 50 ms, nothing missing from the store | drive check passes; a 4.5 s frame was seen once on a shared GPU, not explained |

## How it is checked

The owner drives it. Before that: a scripted run of each Barstow yard pair must end Delivered with PLAY PASS,
and the side-by-side pictures at `barstow` and `yard` must have an empty defect list.
