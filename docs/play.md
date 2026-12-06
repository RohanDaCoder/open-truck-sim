# ots play

Notes on `ots play` that the code cannot tell you. `ots play --help` lists the arguments and keys.

## Dashboard and overlay (2026-12-05)

`ots play` draws a 2D dashboard over the picture. The speed, gear and rpm used to be in the
window title only (the title still shows them).

### What is on screen

| Where | What | Key |
|---|---|---|
| Bottom right | Range and gear (`R`, `N`, `D7`; grey while a shift is in progress). Speed in mph, km/h when the game folder is ETS2. An rpm bar with a mark every 500 rpm; the part past the engine's `rpm_limit` from the truck data is red. `P BRAKE` lamp (red when set). `FUEL n/a` as a placeholder: nothing simulates fuel yet. | always on |
| Top centre | The notice line: one line for 3.5 s (1.5 s when more are waiting), fading out over the last 0.4 s. It moves under the frame-time readout when the two would touch. | posted by code |
| Top left | Frame time and frames per second (mean of the last quarter second), the worst frame of that quarter second, the scene's GPU time, the overlay's GPU time. | F3 |
| Bottom left | The keys. One line when it fits beside the dashboard, two lines when it does not. On at start. | F1 |

Cruise control and the retarder are not shown: `wts_drive::TruckState` does not report either.
When it does, they belong on the lamp row next to `P BRAKE`.

Everything is sized from the window's height (the unit is 1/900 of it), so the layout is the same
at 1600x900 and 2560x1440. All text sits on dark panels (92% opaque), so it does not depend on
what is behind it.

`OTS_HUD=0` turns the overlay off. `OTS_HUD=all` starts with the frame-time readout on and keeps a
test notice up, for pictures.

### Posting a notice

```rust
crate::hud::notice("wheel connected");
crate::hud::notice_fmt(format_args!("teleported to {city}"));
```

Any thread. The queue holds 8 lines of at most 96 bytes in a static array; nothing is allocated.
A full queue drops its oldest line. `crates/wts-app/src/hud.rs`.

### The overlay pass

`crates/wts-render/src/overlay.rs`, shaders `overlay.vert` and `overlay.frag`. The module's doc
comment is the API description. In short:

```rust
let mut overlay = Overlay::new(&mut renderer, &system_font()?, &[17.0, 24.0, 52.0])?; // text sizes, px
// each frame
overlay.begin(window_width, window_height);          // window pixels, y down
overlay.rect(x, y, w, h, [8, 10, 14, 235]);          // sRGB bytes, straight alpha
overlay.text(0, x, y, [240, 242, 245, 255], "D7");   // face 0 = the first size
overlay.image(atlas, x, y, w, h, [u0, v0, u1, v1], [255; 4]); // from add_atlas()
presenter.present_with(&renderer, Some(&mut overlay))?;
// for a picture
overlay.draw_on_frame(&mut renderer)?;               // then renderer.read_rgba()
```

- It draws in the present pass, onto the swapchain image after the frame has been copied to it.
  The overlay is therefore at the window's resolution even though `ots play` renders the scene at
  1920x1080 and scales it to the window. There is no extra submit and no extra wait.
- Pictures (`F12`, `--script`, with or without `--hidden`) read the renderer's frame, not the
  window. `draw_on_frame` draws the same quads onto the frame first. The text in a picture is
  pixel-exact only when the window is 1920x1080; at other window sizes it is scaled.
- A frame's quads go into a fixed array and one fixed vertex buffer: 4 atlases, 2,048 quads per
  atlas. Nothing is allocated per frame. Extra quads are dropped and counted.
- One draw call per atlas that has quads. Solid quads sample a white block in the font atlas, so
  the whole dashboard (about 150 quads, 230 with every readout on) is one draw call.
- Text: printable ASCII at up to 4 pixel sizes, rasterized with `fontdue` (MIT) into one 8-bit
  atlas at start-up, and again when the window changes height. Glyphs are placed on whole pixels
  and drawn one texel per pixel.
- The font is a system font read at run time: Bahnschrift, then Segoe UI, Consolas, Arial. No font
  file is in the repository, so there is no font license to carry in a public repo, and the
  program is Windows-only today. On a machine with none of them the dashboard is skipped with a
  message and the game runs without it. `Overlay::new` takes any TrueType bytes, so an embedded
  OFL font is a small change if another platform needs one.

The hook in `play.rs` is five lines marked `HUD hook`.

### Cost, under load

Measured 12-05 on the RTX 4090 with other sessions using the GPU the whole time, so every
whole-frame number is "under load". Scripted run: `ots play --spot barstow --script --hidden`,
60 s, window 1600x900, runs back to back in this order.

| Run | Overlay | Frame mean ms | Median ms | 99th pct ms | Scene GPU mean ms | Present mean ms | Result |
|---|---|---|---|---|---|---|---|
| 1 | on | 83.31 | 99.83 | 180.74 | 76.40 | 0.325 | PLAY PASS |
| 2 | off | 19.77 | 10.23 | 143.85 | 15.24 | 0.312 | PLAY PASS |
| 3 | on | 26.18 | 13.25 | 153.37 | 21.62 | 0.805 | PLAY PASS |
| 4 | off | 77.95 | 76.63 | 119.22 | 70.44 | 0.286 | PLAY PASS |

The whole-frame numbers cannot show the overlay: the same setting swings from 20 to 83 ms with
the other load, and each setting has one fast and one slow run. The overlay's own timers can:

| What | Value |
|---|---|
| Overlay GPU time (timestamps around its pass), mean of a run | 0.007 to 0.065 ms across seven runs; 0.022 and 0.024 ms in runs 1 and 3 |
| Overlay CPU time to build a frame's quads, mean of a run | 10 to 22 microseconds |
| Draw calls | 1 |
| Quads | 150 (default), 231 (every readout on) |

The GPU figure includes waiting for other programs' work when the GPU switches between them
(one frame showed 4.14 ms), so the low end is closer to the pass itself. A quiet-PC on/off pair
is still owed.

### Picture review (window 1920x1080, every readout on)

Checked on a chase and an interior picture from the scripted run. Defects, most serious first:

1. Interior, bottom right (x 1435 to 1890, y 878 to 1050): the dashboard panel covers the truck's
   own gauge cluster and GPS screen. The truck's gauges do not work yet, so the panel is the only
   readout, but it hides part of the cab.
2. Interior, bottom (x 30 to 1385, y 1018 to 1050): the key help crosses the lower rim of the
   steering wheel and the bottom of the truck's dashboard. F1 hides it.
3. Top centre: while a notice fades out (its last 0.4 s) its text is hard to read over bright
   cloud.
4. Dashboard, rpm line: the rpm number is right-aligned in a four-digit field, so a three-digit
   value starts about 10 px right of the bar's left edge.
5. Dashboard, lamp row: the unlit `P BRAKE` label is low contrast on purpose; it is readable but
   faint.
6. Dashboard, top right: `mph` sits about 2 px below the baseline of the speed digits.
7. Pictures at other window sizes (checked 1600x900 and 2560x1440): the layout is the same, but
   the overlay text in the picture is scaled from the window's size and is softer than on screen.

Chase view: nothing overlaps the truck (truck x 835 to 1125, y 425 to 875; the nearest panel is
the help line at y 1018). Readout and notice over bright sky and cloud read clearly on their
panels. Text at 1:1 is sharp.

Not seen in a picture: the lit parking-brake lamp, `R` and `N`, the red part of the rpm bar
filling, and km/h. The scripted run never produces them at the two picture times.
