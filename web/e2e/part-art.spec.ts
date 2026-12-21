import { expect, test } from '@playwright/test';
import { createServer, type ViteDevServer } from 'vite';

// SVG artwork and its Canvas2D fallback layout must agree on size, pins and glows:
// a project drawn either way keeps its wires. Needs the source modules, so it runs on a dev server.
let server: ViteDevServer;
test.beforeAll(async () => {
  server = await createServer({ server: { port: 5299, strictPort: true }, logLevel: 'error' });
  await server.listen();
});
test.afterAll(() => server?.close());

test('every SVG part matches its Canvas2D fallback layout', async ({ page }) => {
  await page.goto('http://localhost:5299/');
  const { n, bad } = await page.evaluate(async () => {
    // Served by the dev server, not resolved by the test's own compiler: hence the string paths.
    const load = (path: string) => import(/* @vite-ignore */ path);
    const parts: typeof import('../src/parts') = await load('/src/parts.ts');
    const svg: typeof import('../src/svgParts') = await load('/src/svgParts.ts');
    const lib: typeof import('../src/library') = await load('/src/library.ts');
    const bad: string[] = [];
    let n = 0;
    const at = (p: number[]) => p.map((v) => +v.toFixed(3)).join(',');
    for (const def of lib.PARTS) {
      // Breadboards have no Canvas2D layout; scripts/gen-breadboards.py generates both their SVG and their pins.
      if (!def.visual.svg || def.visual.svg.startsWith('breadboard')) continue;
      n++;
      const old = parts.LAYOUTS[def.visual.layout];
      const art = svg.svgLayout(def)!;
      if (!old) {
        bad.push(`${def.id}: no layout ${def.visual.layout}`);
        continue;
      }
      if (old.w !== art.w || old.h !== art.h) bad.push(`${def.id}: size ${old.w}×${old.h} vs ${art.w}×${art.h}`);
      const pins = (l: typeof old) => Object.entries(l.pins).map(([k, p]) => `${k}@${at(p)}`).sort().join(' ');
      if (pins(old) !== pins(art)) bad.push(`${def.id}: pins ${pins(old)} vs ${pins(art)}`);
      const glows = (l: typeof old) => (l.leds ?? []).map((g) => g.key({ id: 'x' } as never)).sort().join(' ');
      if (glows(old) !== glows(art)) bad.push(`${def.id}: glows ${glows(old)} vs ${glows(art)}`);
      if (!!old.screen !== !!art.screen) bad.push(`${def.id}: screen in only one of them`);
    }
    return { n, bad };
  });
  expect(n).toBeGreaterThan(100);
  expect(bad).toEqual([]);
});
