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
Texts of the form `@@fp_ca_diesel@@` are filled in by the running game (fuel prices) and are
not drawn.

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
- `bench/sign-spots.json`: seven truck poses at Barstow that put one sign each in the clear
  upper left of the chase camera. Stock and ours:
  `ots parity --spots bench/sign-spots.json --out DIR ...` (docs/parity-set.md).
