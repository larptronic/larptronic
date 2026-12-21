# Part artwork style (paper-pop)

Parts on the circuit canvas are stylized but recognizable drawings of the real thing, inked like the rest of the app. A part is flat colour on paper with a hard ink outline. Drop shadows, gradients, glows and photo detail are not used: a shadow would overlap the parts it sits on (a breadboard's holes) and would land on the wrong side once the part is turned or mirrored. The reference parts are `packs/core/svg/uno.svg`, `resistor.svg` and `led.svg`.

## Where artwork lives

- A part's JSON names its artwork in `visual.svg` (`"svg": "uno.svg"`), a file in the pack's `svg/` folder. `visual.layout` stays as the Canvas2D fallback and is the drawing for parts not yet migrated.
- One SVG serves every variant that looks alike. All 17 LEDs share `led.svg`, and all resistor ratings share `resistor.svg`.
- `lt pack validate` refuses an SVG that is missing, or that has no `id="pin-<id>"` element for one of the part's pins.

## SVG contract

- `viewBox="0 0 W H"`: one unit is one canvas unit, and `W × H` is the part's footprint and hit area. Keep the whole drawing inside it.
- **Pins:** one `<circle id="pin-<pin id>" cx cy>` per pin. Its centre is where wires attach and where clicks start a wire.
  - Changing a pin's position moves the wires of saved projects, so keep existing positions when redrawing a part, unless they are wrong against the real part (order, pitch, missing legs).
  - A leg the model does not name (a button's second pair, a second COM) is a pin joined to a model pin by the part's `buses`. A header pin with no use in the model is drawn without an id.
- **Glows:** `<circle id="led" r>` glows with the part's own LED current (key = part id). `<circle id="led-<suffix>">` glows with `<part id>.<suffix>`, for example `led-L` for a board's L LED.
  - These circles are anchors only: give them `fill="none"`, and draw the visible LED body separately.
  - The glow takes the part's `visual.color`; `data-glow="#rrggbb"` on the anchor overrides it (an RGB LED's dies, a board's L LED). This light colour is the one hex value allowed in artwork.
- **Live screen:** `<rect id="screen" x y width height>` is the window the app paints a display into (OLED pixels, LCD text, a servo horn). The contents come from the Canvas2D layout of the same name, so keep the rect where that layout's `screen` is (its pixel aspect ratio). The rect's own fill shows until the first paint.
- **Labels** are `<text>` elements with `x`/`y` attributes (no `<tspan>` placement): on a mirrored or upside-down part the app flips or turns each one back about its centre, so text always reads.
- **Colours and text** are `{token}` placeholders, filled when the part is drawn and again when the theme changes. A token the app does not know shows as magenta.

## Tokens

| Group | Tokens |
|---|---|
| Theme | `{ink}` outlines (theme border) · `{text}` labels on the bench · `{muted}` · `{paper}` stickers, highlights · `{canvas}` holes that show the bench · `{accent}` · `{accent-alt}` |
| Materials | `{pcb}` · `{pcb-green}` · `{pcb-purple}` · `{silk}` (silkscreen) · `{ic}` · `{header}` · `{metal}` · `{pin}` (gold contacts) · `{lead}` (wire legs) · `{resistor}` · `{gold}` · `{red}` · `{blue}` · `{led-off}` · `{breadboard}` (plastic) · `{hole}` · `{yellow}` (meter case) |
| Part | `{id}` (part id, escaped) · `{color}` (`visual.color`, e.g. an LED's) · `{band1}` `{band2}` `{band3}` (resistor colour code from `ohms`) · `{mpn}` (first part number) · `{p-<param>}` (a param's live value, e.g. `{p-temp_c}`) · `{on}` / `{off}` (`1`/`0` from param `on`, for `opacity`) · `{knob}` (pot angle in degrees from `pos`, for `rotate()`) · `{p-<param>=<n>}` (`1` when the param rounds to `n`, else `0`, for `opacity`: the keypad's pressed key) |
| Fonts | `{font-ui}` · `{font-display}` · `{font-mono}` |

Materials have a light and a dark set (`web/src/svgParts.ts`): flat print inks, darker and quieter on dark themes. Never write a hex colour in artwork; add a material instead.

## Rules

1. **Outline:** every body has a 1.5-unit `{ink}` stroke with round joins. Inner details use 0.6–1 unit.
2. **Fills:** flat. At most one translucent layer, such as an LED lens tinted by `{color}` over `{paper}`. Use one small `{paper}` highlight stroke for shine.
3. **Pins:** a `{pin}` circle with an `{ink}` ring, r ≈ 2.5–3.6. Header pins get a `{header}` hole dot. Pins sit on the 16-unit breadboard pitch (0.1"), on whole units: a part goes into a breadboard only when every lead lands on a hole. A breadboard's holes are pins too (`{hole}` squares, with `fill="none"` pin circles).
4. **Text:** three sizes.
   - Name and logo: `{font-display}`, bold, uppercase, letter-spaced.
   - Pin and silkscreen labels: `{font-ui}`, 6.5 units.
   - Markings: `{font-mono}`, 7–8 units.
   - Labels on a PCB use `{silk}`; labels on the bench use `{text}`.
5. **Identity:** the part id is shown once. On a board it goes on a `{paper}` sticker with an `{ink}` border; on a small part it goes above the body in `{text}`.
6. **Recognizable, not traced:** keep the features that name the part (a board's USB and power jacks, DIP package, headers, reset button; a resistor's dog-bone body and bands; an LED's dome and flat rim). Draw them from public dimensions and photos of the generic part. Never copy vendor artwork, logos or another simulator's assets.
7. **Order:** body → details → pins → labels → glow anchors.

## Rendering

The app reads geometry from the SVG once, fills the tokens and rasterizes it into the part's texture: at 3×, and at 6× once the view is zoomed in far enough (capped at 4096 px per texture). LED glows and live screens are drawn over the texture. A project component may carry its artwork inline, in `visual.art` (the component editor's Artwork field), under the same rules; the core checks that it names every pin. `web/e2e/part-art.spec.ts` fails when an SVG and its Canvas2D fallback disagree on size, pins, glows or screen.
