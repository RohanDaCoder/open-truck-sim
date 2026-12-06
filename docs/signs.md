# Road signs: boards, text, shields

What a Sign map item draws, how the boards are built, how sure each part is, and what is left.
Code: `crates/wts-world/src/signs.rs` (boards), `crates/wts-world/src/items.rs` (the hook),
`crates/wts-render/shaders/draw.frag` (`FX_SIGN`, `FX_MSDF`). First run 2026-12-06 at Barstow.

## How the game describes a sign

All of this is in plain text definition files of the player's install; nothing was decompiled.

| Piece | Where | What it holds |
|---|---|---|
| Sign item | map sector (`Sign`, docs/formats/map-sectors.md) | model token, node, template name (`sign_templ.0o1j8`), board swaps, attribute overrides |
| Sign model | `def/world/sign*.sii` (`sign_model`) | the `.pmd`; its locators are the areas a board can lie on (`board1`, `sb0`, `ml3`) |
| Area size | `unit/hookup/sign_area.sii` (`sign_editable_area`), named by the locator's hookup (`sign.390x150.reflective`) | width and height in metres |
| Template | `def/sign/templates*.sii` gives the file; unit `sign_template` | `model_name`, `stand_model_name`, board bindings (area to board), items put straight on an area |
| Board | `def/sign/boards*.sii` gives the file; unit `sign_board_template` | `width`, `height` (metres), `model_name` (its own panel, or empty), items |
| Item | `sign_template_text`, `sign_template_image`, `sign_template_frame` | `id`, `coords_l/r/t/b` in metres from the sheet's bottom left, `z_order`, and the fields below |
| Atlas | `def/sign/atlas/*.sii` (`image_atlas`) | a material and one pixel box per image (left, right, bottom, top; top is the smaller number) |
| Frame | `def/sign/frame/*.sii` (`sign_frame_template`) | a material, a border size in metres and four pixel tiles (corner, horizontal, vertical, centre) |
| Font | `/font/sign/*.font` | pages (material, size, scale, padding) and a glyph table; the file's own comment header explains the columns |
| Stand | `def/world/sign_stand*.sii` (`sign_stand_model`) | the posts: model, look, variant |
| Board panel | `def/world/sign_board_model*.sii` (`sign_board_model`) | the panel a board brings (overhead boards): model, look, variant |

Numbers are decimal or `&` plus the eight hex digits of the float's bits (`&3fc00000` is 1.5).
Colours are one integer, blue in the high byte (`52479` is yellow `ffcc00`); `nil` is white.

## What we build

For each Sign item with a template:

1. The stand, at the sign's node. The template names one; the map item can name another or none (below).
2. Per board binding: the board's panel model on the area's locator, if the board has one. The
   sheet then lies on the panel's own area (the locator whose size equals the board's, else `board1`).
3. Per item of the board, and per item the template puts straight on an area: flat quads.
   - Image: one quad, UVs from the atlas box, mirrored by `hflip`/`vflip`.
   - Frame: nine quads (four corners from the one corner tile mirrored, four edges, centre).
   - Text: one quad per glyph. The line box (`vert_span`) is `font_size` metres tall, so a
     glyph pixel is `font_size * page scale / vert_span` metres. Lines are placed by the two
     align fields inside the item's box; `letter_spacing` (metres) is added after each glyph.
   - Items with opacity under one half are left out. Boards carry spare shields and arrows
     at opacity 0 that a map item switches on.
4. The sheet's centre is the locator. The reader's right is the locator's -X, up is +Y, and the
   reader stands on the -Z side. Layers (`z_order`) are 1 mm apart toward the reader.

The quads go into one generated mesh per sign with a batch per material, so a far sign is
dropped by the size cut like any small model.

### Text tags

Three tags occur in the stock texts: `<br>` (new line), `<sub scale=S>` (shrunk, kept on the
baseline: the small capitals of `N<sub scale=0.8>ORTH</sub>`), `<sup scale=S>` (shrunk, capital
tops kept level). They nest (`<sub scale=0.9><sup scale=0.75>EXIT</sup></sub>`). `\r` is dropped.
Texts of the form `@@fp_ca_diesel@@` are fuel prices (`fp`, state, grade). Regular is the
state's `petrol_price` and diesel its `fuel_price` in `def/country.sii`, times 3.7854118 litres a
gallon, cut to whole cents. No definition gives plus or premium, so those two lines are left
empty.

### Drawing

| Material | Effect | Kind | Pass |
|---|---|---|---|
| atlas, frame | `ui.rfx` | `FX_SIGN`: texture times colour, lit like the panel, cut at alpha 0.5 | cut-out (writes depth) |
| font page | `ui.font.msdf.rfx` | `FX_MSDF`: median of the three channels against 0.5, scaled by the screen size of the field's range (twice the padding in `aux[0]`) | blend |

Neither kind casts a sun shadow. Images are cut out and not blended because blended draws have
no fixed order in the GPU-culled list and a frame behind a shield would flicker; text is blended
for smooth edges and nothing blended lies over it.

## Override attribute numbers

A map item overrides `{item id, area name, [{number, typed value}]}`. No public source lists the
numbers. They were read off the stock map: for every number, which value kinds occur (88,391 sign
items within 40 km of Barstow), matched to the item kinds they are applied to.

| Item | Number: field | Sure? |
|---|---|---|
| text | 0 text, 1 font path, 2 size, 3 colour, 4 opacity, 7 line spacing, 8 letter spacing | yes: value kinds fit only these, and the pictures match stock |
| text | 5 horizontal align, 6 vertical align (1 left or top, 2 centre, 3 right or bottom) | the fields yes; the numbering of the three values is a guess (see open points) |
| image | 0 atlas path, 1 image number, 3 opacity, 4 mirrored | yes, seen in pictures (logos, shields, arrows) |
| image | 2 colour, 5 upside down | by position between the others |
| frame | 0 frame path, 1 colour, 2 opacity | by the order of the unit's fields; not seen in a picture |
| none (id 4294967295) | 1: stand token (0 is no stand); 0: a traffic rule name | stand: decoded tokens are stand names and stock shows those posts |
| none (id 4294967295) | 100, 102, 104 | unknown, ignored |

## Tools

- `ots probe signs X Z R [-v]`: every sign item within R of X Z as fully, partly or not drawn,
  before and after boards, with each failure counted. `-v` lists each sign and a camera for `ots shot`.
- `ots probe near X Z R`: now prints each sign's model, template, board swaps and overrides.
- `bench/sign-spots.json`: eight truck poses at Barstow that put one sign each in the clear
  upper left of the chase camera. Stock and ours:
  `ots parity --spots bench/sign-spots.json --out DIR ...` (docs/parity-set.md).
  `south_shield` ends under a bridge and `totem` and `green320` inside vegetation: move them
  before using them again.

## Result at Barstow (2026-12-06)

Counted with `ots probe signs`: a sign is drawn fully when its model and every item of its
template are drawn, partly when the model is drawn and at least one item is not.

| Area | Sign items | With a template | Before: fully / partly / not at all | After: fully / partly / not at all |
|---|---|---|---|---|
| 300 m around the start (-95851, 12555) | 170 | 34 | 136 / 34 / 0 | 169 / 1 / 0 |
| 4000 m around the start (the scripted route lies inside) | 1612 | 472 | 1146 / 466 / 0 | 1599 / 13 / 0 |

The 4000 m "after" was counted before fuel prices were added, so it is a lower bound. The signs
still partly drawn are price totems (plus and premium lines) and
`us_gas_station_totem_aron.pmd`, whose template names areas `ml7` to `ml10` that the model lacks.
The count says an item produced quads; it does not say the quads look like stock.

`just drive-check` prints PLAY PASS with boards on (0 models and 0 textures missing). Its frame
mean was 48.45 ms on a GPU shared with other jobs (main: 36.06 ms earlier the same day under a
different load) and 7.02 ms after merging main, with `--vsync` and the GPU throttled for the
owner. None of these says what the boards cost; a quiet-GPU on/off timing is owed.

### Stock against ours, by sign

Pictures are outside the repository (they hold game pictures), stock left and ours right, taken
with `ots parity` at 1:00 pm, clear weather. The two cameras stand a few metres apart, so only
the boards themselves are compared.

| Sign | Matches stock | Differs from stock |
|---|---|---|
| Green 390x150 board, Needles / Las Vegas / San Bernardino (`green390`) | three text lines and their places, the up arrow at left, the Interstate 40 shield at right, the white border, two posts, the FREEWAY ENTRANCE plate and the 15 / SOUTH / arrow stack under it | all letters are thinner and a little smaller than stock |
| Blue 270 service board, FUEL (`blue270`) | FUEL heading, three brand logos, both arrows, white border, two posts | FUEL letters thinner than stock; posts thinner and darker |
| TO / Interstate 15 shield (`to15`) | TO plate, shield shape and colours, INTERSTATE, CALIFORNIA, 15 | letters and digits thinner than stock |
| Overhead board, Las Vegas / 15 NORTH (`overhead`; `totem2` top centre) | panel, left arrow, Las Vegas, shield, NORTH | compared only from about 60 m and from a frame that cuts the stock board; letter weight as above |
| Vortex price totem (`totem2`, upper left) | logo, brand name, four grade labels, Regular 6.01 | Plus (stock 6.57) and Premium (stock 7.30) are empty; Diesel reads 8.21, stock 8.20 |

In the cab picture of the drive check (`run/coord-shots/interior.png`):

- Right of centre, at the fence: the green board is still a plain green rectangle. It is the back
  of the 320x150 board, which faces the other road. Its model has a gray metal piece, so stock is
  probably gray there. Not compared with a stock picture, not fixed.
- Left of the palm trees: the stack now shows a yellow plate over a white TACO plate when the
  full-size frame is enlarged; in the 1280 px preview it is too small to read. No stock picture
  from the cab.

## Open points

1. Letter weight. Our text is thinner than stock on every board. The cut is at 0.5 of the field;
   stock may cut lower or widen with distance. Needs a close stock picture of one line.
2. The back of side boards draws green (above).
3. Plus and premium fuel prices: no definition holds them. Stock ratios to regular at Barstow
   were 1.093 and 1.215 in one picture; one picture is not enough to use them.
4. Diesel is one cent over stock: the rounding rule is a guess.
5. The numbering of the three align values (1, 2, 3) is a guess that fits the boards seen.
6. Not built: the older `boards` kind of sign (road and city names; none within 4 km of the
   start), board swap offsets, override numbers 100, 102 and 104, hiding areas by model variant,
   mipmaps for the atlases (they have one level, so far boards shimmer).
7. Not checked: night, rain, anywhere outside Barstow, ETS2, and the signs along the scripted
   route one by one (they are counted, not looked at).

## The cooked store must hold the sign materials (2026-12-06 fix)

`ots play` and `ots fly` take materials only from the cooked store. The store was cooked from
`def/world` alone, and no model names a board's atlas, frame or font page, so in a streamed run
every board material was hidden ("materials not in the store 160" at Barstow) and the boards'
text, shields, logos and frames were not drawn there. `ots shot` and `ots parity` read the
archives, which is why the comparison pictures above showed them.

`wts-cook all` now also scans `def/sign` and `font/sign` (a `.font` names its pages on unquoted
`image:` lines). On an existing store the run only adds what is new: 1985 materials and 1979
textures, 12 MiB, 2.5 s for ATS. With that store the drive check prints 0 for all three counts.
One name stays missing because the game does not ship it: `/material/sign/atlas/sign_t_offset_2.mat`.
