import { expect, test, type Page } from '@playwright/test';

/** The view starts centred on world (330,140) at zoom 1.2. */
async function toScreen(page: Page, wx: number, wy: number): Promise<[number, number]> {
  const box = (await page.getByTestId('circuit').boundingBox())!;
  return [box.x + box.width / 2 + (wx - 330) * 1.2, box.y + box.height / 2 + (wy - 140) * 1.2];
}

async function open(page: Page, example: string) {
  await page.goto('/');
  await page.getByLabel('Example').selectOption(example);
  await expect(page.getByTestId('diagnostics')).toBeAttached();
}

test('blink runs in the web worker and prints to the serial monitor', async ({ page }) => {
  await open(page, 'blink');
  await page.getByRole('button', { name: 'Run' }).click();
  await page.getByRole('combobox').nth(1).selectOption('10');
  await expect(page.getByTestId('serial')).toContainText('blink start');
  await expect(page.getByTestId('serial')).toContainText('t=1000', { timeout: 5000 });
});

test('wiring mistakes are diagnosed live', async ({ page }) => {
  await open(page, 'led-no-resistor');
  await page.getByRole('button', { name: 'Run' }).click();
  const diags = page.getByTestId('diagnostics');
  await expect(diags).toContainText('LED_OVERCURRENT');
  await expect(diags).toContainText('PIN_OVERCURRENT');
});

test('pressing the button on the canvas reaches the sketch', async ({ page }) => {
  await open(page, 'button');
  await page.getByRole('button', { name: 'Run' }).click();
  await expect(page.getByTestId('serial')).toContainText('released');
  // Button "btn" centre is world (402,62).
  await page.mouse.move(...(await toScreen(page, 402, 62)));
  await page.mouse.down();
  await expect(page.getByTestId('serial')).toContainText('pressed');
  await page.mouse.up();
  await expect(page.getByTestId('serial')).toContainText(/pressed\s+released/);
});

test('edits go through commands and undo restores the circuit', async ({ page }) => {
  await open(page, 'led-no-resistor');
  await page.getByRole('button', { name: 'Run' }).click();
  await expect(page.getByTestId('diagnostics')).toContainText('LED_OVERCURRENT');
  // Raising the LED rating via the inspector removes the LED error; undo brings it back.
  await page.mouse.click(...(await toScreen(page, 416, 38))); // led1
  const field = page.getByLabel('Max current (A)');
  await field.fill('0.2');
  await field.blur();
  await expect(page.getByTestId('diagnostics')).not.toContainText('LED_OVERCURRENT');
  await page.getByTitle('Undo (Ctrl+Z)').click();
  await expect(page.getByTestId('diagnostics')).toContainText('LED_OVERCURRENT');
});
