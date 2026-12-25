# 006 — Your own pet

**Status** Proposed

The user can bring a pet made elsewhere, such as one from ChatGPT or Codex. It appears inside Claude Code and in `buddy watch` instead of a species. Buddy reads its files and never makes, changes or shares them. It ships no artwork it does not own.

## Reading it

- **One known layout.** Frames of 192×208 pixels in 8 columns, one row for each action, 9 to 17 rows. Any other size is refused. That also bounds the memory before anything is unpacked.
- **Frames are detected.** The number per row differs between sheets, so a row ends at its first empty frame. Newer sheets keep a single pose behind such a gap in the idle row.
- **The common margin is cut off.** The pet gets as large as its space allows, and all frames stay aligned.
- **A pet folder is untrusted.** Its ID is no path, its files must be inside its folder also after following links, and their size is limited. Nothing in it becomes a command or an argument. A pet that cannot be read costs one line of text, never the stream.

## Dependencies

| Crate | Why |
| --- | --- |
| `png` | Decodes PNG, which ChatGPT offers for download |
| `image-webp` | Decodes WebP, which Codex writes. Lossy and animated files are refused. |

Both are written in Rust and need no C compiler. The `image` crate would bring its own types and more formats around the same two decoders.

## Sending it

The stream stays at version 1 and gains three types of messages: `picture`, `show` and `notice`. A picture has up to 213,000 characters, so it crosses the pipe once and is then named by its ID.

- An older mod never asks for a pet, so it gets the stream it knows.
- An older binary refuses `--pet` and exits, which the mod reports as "is buddy up to date?".
- A reader that does not know the new types skips them.

## Drawing it

**A mosaic of block characters** is what most terminals get. For every cell the mod tries 22 characters, the quarter blocks and the wider eighth blocks, with two colors or one color on the terminal's background. It takes the one closest to the pixels under the cell.

- Half blocks, as the species use, make a painted pet a blob at this size.
- Sextants and octants would be finer, but a `Raster` accepts only characters up to U+FFFF, and both lie beyond that. Many fonts lack them too.
- All characters used are from Block Elements (U+2580 to U+259F), like the half blocks before.
- Colors are moved a little away from their surroundings, or small eyes fade.
- The mosaic is made in the mod, because the size depends on the room there, and once per picture and size.

**An image** replaces it where Claude Code can draw one. Nothing says so in advance. Where it cannot, it draws the `alt` text and refuses repaints of the image. So the mod starts with the mosaic, draws one transparent image of a single cell in the gap next to it, and repaints that. Once a repaint is taken, the picture replaces the mosaic. After eight refused repaints in a row the mosaic returns. Nobody sees the `alt` text on the way.

**Ten rows** above the prompt instead of eight, where there is room. The face is hard to read at eight. In the pane it takes up to twenty. Both together have fewer than 1,024 cells, so they cannot exceed the pairs of colors that Claude Code paints at once.

## Limits

- Reading a sheet leaves the process at about 25 MB of memory instead of 3 MB.
- Where images are shown, Claude Code sends every frame to the terminal again, about 0.7 MB per second for each moving picture. That can matter over SSH.
- An image needs a pet that moves. Without a second frame the mod never asks the terminal, and the mosaic stays.
- `buddy watch` draws about 13 by 16 pixels of a pet in a strip. The shape and the colors are recognizable, a face hardly is.

## Later changes

**`buddy watch` and the strip draw it too.** At first they showed the species, so two different pets were on one screen.

- **One rule for every view.** What was asked for comes first, then the only readable pet, then the species. Hooks start the strip without options, so it needs a rule that works without a choice. Two pets have no natural order, so neither is taken.
- **`buddy frames` follows the rule too,** without a new version of the stream. Every mod that does not know `picture` always asks for a species, and that still wins.
- **Half blocks here, not the mosaic.** The pet stands in a scene of half blocks, whose pixels are square. The mosaic is made in the mod and has only two colors for a cell, which the beach behind the pet would need as well.
- **Shrunk by averaging, enlarged by whole factors.** Averaging keeps thin lines from flickering between frames. Whole factors keep the pixels of small pixel art equal.
- **`buddy status` tells the reason.** A view that nobody asked for a pet does not complain about one, and the desktop app has no room for the reason.
