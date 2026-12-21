---
name: part-artwork
description: Redraw a circuit part (or a family of look-alike parts) as pack SVG artwork in the larptronic paper-pop style, replacing its Canvas2D layout. Use when asked to migrate, redraw, restyle or add the 2D artwork of a component on the circuit canvas.
---

# Part artwork: migrate a part to SVG

Read `docs/PART_STYLE.md` first; it is the contract, and this skill is the procedure. The finished examples are `packs/core/svg/uno.svg`, `resistor.svg` and `led.svg`, so open the one closest to your part.

The breadboard SVGs (`breadboard-*.svg`) and their parts are generated: change `scripts/gen-breadboards.py` and rerun it from the repository root, never edit the output by hand.

## 0. Scope the job

- Work one Canvas2D layout at a time. One layout usually serves several parts (all LEDs use `led`). Find them all:
  ```bash
  grep -n '"layout": "<name>"' packs/core/parts/*.json
  ```
- **Do not migrate yet** a layout that has a `screen` (live display: OLED, LCD, TM1637, MAX7219, multimeter…). The SVG loader does not read screens; say so and stop.
- The same applies to a layout whose `draw` prints live parameters (e.g. `KY-040 ${position}`), unless you also add the token (see step 3). Otherwise the value moves to the inspector only, which is a visible change: state it.
- Never trace vendor artwork, logos or another simulator's assets. Draw from the generic part's public shape (datasheet outline, dimensions).
- Parts can be turned and mirrored on the canvas (`rot`, `flip`): the whole texture is transformed, text included. Draw the part upright in its own frame; do not bake in a direction-dependent effect such as a drop shadow or a light source.

## 1. Keep the pins exactly where they are

Pin positions are part of saved projects: moving one moves the wires of every project that uses the part. Copy the coordinates from the old layout in `web/src/parts.ts`:

- **Literal layouts** (`resistor`, `led`, …): the `pins: { ... }` object.
- **`axial(ids, …)`**: 80×28, pins at (8, 14) and (72, 14).
- **`module(w, h, color, names, title)`**: pin *i* is at x = `w/2 − (n−1)·8 + i·16`, y = 6 (16-unit pitch).
- **`headerBoard(w, h, …, headers)`**: for each header, pin *i* is at `at + i·step`; `''` names leave a gap.
- **Helper functions** (`unoPins`, `esp32Pins`): evaluate them by hand.

Keep `w × h` as well, unless you have a reason to change the footprint; say why if you do.

Parts that go into a breadboard have their leads on the 16-unit pitch (0.1"), on whole units, so that every lead lands on a hole. If an old layout is off that pitch (RGB LED, seven-segment, battery), say so and ask before moving its pins.

## 2. Draw the SVG

Create `packs/core/svg/<slug>.svg` with `viewBox="0 0 W H" width="W" height="H"`, following the rules in `PART_STYLE.md`:

1. **Body:** flat material fill, `stroke="{ink}" stroke-width="1.5"`, round joins. No drop shadow: it would cover what the part sits on (a breadboard) and would not follow a turn or mirror.
2. **Details** that make the part recognizable, with thin `{ink}` strokes (0.6–1).
3. **Pins:** `<circle id="pin-<pin id>" cx cy r="2.5–3.6" fill="{pin}" stroke="{ink}" stroke-width="1"/>`, one per pin, ids exactly as in the part JSON.
4. **Labels:** pins and silkscreen use `{font-ui}` 6.5; the name or logo uses `{font-display}` bold, uppercase; markings use `{font-mono}`. Use `{silk}` on a PCB and `{text}` on the bench.
5. **Identity:** `{id}` shown once, on a `{paper}` sticker (boards) or above the body (small parts).
6. **Glow anchors:** `<circle id="led" …>` or `id="led-<suffix>"`, `fill="none"`, last.

Only use tokens from the table in `PART_STYLE.md`; no hex colours. For a new token:

- **A material:** add it to both `light` and `dark` in `MATERIALS` (`web/src/svgParts.ts`).
- **A per-part value:** add it to `values` in `paint()` there.
- **Either way:** add it to the token table in `PART_STYLE.md` in the same change.

## 3. Point the parts at it

Add `"svg": "<slug>.svg"` next to `"layout"` in every part that uses the layout. Insert the line as text: do **not** rewrite the file with `json.dumps`, which reflows the hand-formatted objects. For example:

```bash
python3 - <<'EOF'
import re
f, lay, svg = 'packs/core/parts/<file>.json', '<layout>', '<slug>.svg'
s = open(f).read()
def sub(m):
    if m.group(2) == ',':
        return f'{m.group(1)},\n{m.group(4)}"svg": "{svg}",\n{m.group(4)}'
    return f'{m.group(1)},\n{" " * (len(m.group(4)) + 2)}"svg": "{svg}"\n{m.group(4)}'
s, n = re.compile(r'("layout": "%s")(,?)(\n)(\s*)' % lay).subn(sub, s)
print(n); open(f, 'w').write(s)
EOF
git diff --stat packs/   # only the inserted lines should change
```

Keep the Canvas2D layout in `parts.ts`: it is the fallback. Bump the `core` pack's minor version in `packs/core/pack.json`, once per change.

## 4. Check

```bash
cargo build -q --release -p lt-cli && target/release/lt pack validate packs/core   # every pin named in the SVG
cargo test -q -p part-library
bash scripts/build-web.sh          # the core embeds the pack: rebuild the wasm
cd web && npx tsc --noEmit && npx vite build
PW_CHROMIUM_PATH=/opt/pw-browsers/chromium npx playwright test --trace off
```

Then **look at it** in both themes, at normal and 2× zoom. Use a throwaway spec in `web/e2e/` and delete it afterwards; never commit screenshots. Use an example that contains the part, or add the part from the palette:

```ts
import { test } from '@playwright/test';
for (const scheme of ['light', 'dark'] as const)
  test(`shot ${scheme}`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: scheme });
    await page.goto('/');
    await page.getByLabel('Search parts').fill('<part name>');
    await page.getByRole('navigation', { name: 'Parts' }).getByRole('button', { name: /<part name>/ }).first().click();
    await page.waitForTimeout(800);
    await page.getByTestId('circuit').screenshot({ path: `<scratchpad>/part-${scheme}.png` });
    // The added part is selected: check it turned and mirrored too.
    await page.getByRole('button', { name: 'Rotate 90°' }).click();
    await page.getByRole('button', { name: 'Mirror' }).click();
    await page.waitForTimeout(500);
    await page.getByTestId('circuit').screenshot({ path: `<scratchpad>/part-${scheme}-turned.png` });
  });
```

Check that:
- No magenta shows anywhere (an unknown token).
- Pin dots sit at the ends of existing wires.
- The outline is not clipped by the viewBox, and nothing is drawn outside the body (no shadow).
- Text is readable and does not collide.
- An LED glow lands on the drawn lens, also once turned and mirrored.
- For a breadboard part: dropped on a breadboard, every lead lands on a hole (the inspector lists the seated holes).
- The part still reads as itself next to the reference parts.

## 5. Record it

- In `docs/ARCHITECTURE.md`, update the "SVG part artwork" paragraph: which parts are now drawn from SVG, and any deviation, such as a value that is no longer printed on the part.
- Commit per layout family, with a message naming the parts and the pack version.
- In the reply, show the screenshots and list what changed visibly for users.
