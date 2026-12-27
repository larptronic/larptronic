import { execFileSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { expect, test, type Page } from '@playwright/test';

/** The view starts centred on world (330,140) at zoom 1.2. */
async function toScreen(page: Page, wx: number, wy: number): Promise<[number, number]> {
  const box = (await page.getByTestId('circuit').boundingBox())!;
  return [box.x + box.width / 2 + (wx - 330) * 1.2, box.y + box.height / 2 + (wy - 140) * 1.2];
}

async function open(page: Page, example: string) {
  await page.goto('/');
  await page.getByLabel('Project').selectOption(`example:${example}`);
  await expect(page.locator('.app')).toHaveAttribute('data-source', `example:${example}`);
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

test('a sketch edited in the browser is compiled in-browser and runs', async ({ page }) => {
  test.setTimeout(180_000);
  // A Mega sketch: Serial1 and A8 exist only with the board's defines.
  await open(page, 'nano-mega-uart');
  await page.getByRole('button', { name: 'Sketch', exact: true }).click();
  await page.getByLabel('Sketch board').selectOption('mega');
  const editor = page.getByLabel('Sketch source');
  await editor.fill((await editor.inputValue()).replace('"nano "', '"hello from the browser compiler "'));
  await page.getByRole('button', { name: 'Build & run' }).click();
  // On success the UI switches back to the serial monitor.
  await expect(page.getByTestId('serial')).toBeVisible({ timeout: 150_000 });
  await expect(page.getByRole('alert')).toHaveCount(0);
  await page.getByRole('button', { name: 'Run', exact: true }).click();
  await page.getByLabel('Serial monitor board').selectOption('mega');
  await expect(page.getByTestId('serial')).toContainText('hello from the browser compiler 256 A8 511');
});

test('compile errors are shown to the user', async ({ page }) => {
  test.setTimeout(180_000);
  await open(page, 'blink');
  await page.getByRole('button', { name: 'Sketch', exact: true }).click();
  await page.getByLabel('Sketch source').fill('void setup() { nope(); }\nvoid loop() {}\n');
  await page.getByRole('button', { name: 'Build & run' }).click();
  await expect(page.getByRole('alert')).toContainText("use of undeclared identifier 'nope'", { timeout: 150_000 });
});

test('projects persist in browser storage and round-trip through .ltp files', async ({ page }) => {
  await open(page, 'led-no-resistor');
  await page.getByRole('button', { name: 'Run' }).click();
  await expect(page.getByTestId('diagnostics')).toContainText('LED_OVERCURRENT'); // loaded
  await page.mouse.click(...(await toScreen(page, 416, 38))); // led1
  await page.getByLabel('Max current (A)').fill('0.2');
  await page.getByLabel('Max current (A)').blur();
  await page.getByRole('button', { name: 'Sketch', exact: true }).click();
  const editor = page.getByLabel('Sketch source');
  await editor.fill('// saved marker\n' + (await editor.inputValue()));
  page.once('dialog', (d) => d.accept('my-led'));
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(page.getByLabel('Project')).toHaveValue('saved:my-led');
  const download = page.waitForEvent('download');
  await page.getByRole('button', { name: 'Export .ltp' }).click();
  const ltp = (await (await download).path())!;

  for (const how of ['browser storage', '.ltp import']) {
    await page.goto('/');
    await expect(page.getByTestId('diagnostics')).toBeAttached();
    // The backend starts asynchronously: an import or a Run click before it is up is silently dropped.
    await expect(page.locator('.app')).toHaveAttribute('data-loaded', 'true');
    if (how === '.ltp import') {
      await page.locator('input[type=file]').setInputFiles({ name: 'my-led.ltp', mimeType: 'application/zip', buffer: (await import('node:fs')).readFileSync(ltp) });
      await expect(page.getByLabel('Project'), how).toHaveValue('folder:my-led.ltp');
    } else await page.getByLabel('Project').selectOption('saved:my-led');
    await page.getByRole('button', { name: 'Run' }).click();
    await expect(page.getByTestId('diagnostics'), how).toContainText('PIN_OVERCURRENT'); // firmware came back from .build/
    await expect(page.getByTestId('diagnostics'), how).not.toContainText('LED_OVERCURRENT'); // the edit was saved
    await page.getByRole('button', { name: 'Sketch', exact: true }).click();
    await expect(page.getByLabel('Sketch source'), how).toHaveValue(/^\/\/ saved marker/);
  }
});

test('an ESP32 runs MicroPython: button, serial and script edits', async ({ page }) => {
  await open(page, 'esp32-micropython');
  await page.getByRole('button', { name: 'Run' }).click();
  await expect(page.getByTestId('serial')).toContainText('esp32 ready\nreleased');
  // Button "btn" centre is world (402,62), as in the Uno example.
  await page.mouse.move(...(await toScreen(page, 402, 62)));
  await page.mouse.down();
  await expect(page.getByTestId('serial')).toContainText('pressed');
  await page.mouse.up();
  await expect(page.getByTestId('serial')).toContainText(/pressed\s+released/);
  await expect(page.getByTestId('diagnostics')).not.toContainText('_');

  await page.getByRole('button', { name: 'Sketch', exact: true }).click();
  const editor = page.getByLabel('Sketch source');
  await expect(editor).toHaveValue(/from machine import Pin/);
  await editor.fill((await editor.inputValue()).replace("print('esp32 ready')", "print('edited', 6 * 7)"));
  await page.getByRole('button', { name: 'Run script' }).click();
  await expect(page.getByTestId('serial')).toContainText('edited 42');
});

test('analysis shows supplies and the operating point, and probes are undoable', async ({ page }) => {
  await open(page, 'night-light');
  await page.getByRole('button', { name: 'Analysis' }).click();
  const panel = page.getByTestId('analysis');
  await expect(panel).toContainText('uno.5V');
  await expect(panel.getByRole('row', { name: /^q1 \d/ })).toBeVisible();
  // Probe the LDR divider: 5 V × 10 kΩ / (10 kΩ + ~3 kΩ at 100 lux) ≈ 3.85 V.
  await panel.getByRole('row').filter({ hasText: 'ldr.2' }).getByTitle('Add probe').click();
  await expect(panel.getByRole('row', { name: /^v1 / })).toContainText(/3\.8\d\d V/);
  const download = page.waitForEvent('download');
  await panel.getByRole('button', { name: 'Export CSV' }).click();
  expect((await download).suggestedFilename()).toBe('night-light-operating-point.csv');
  await page.getByTitle('Undo (Ctrl+Z)').click();
  await expect(panel.getByRole('row', { name: /^v1 / })).toHaveCount(0);
  // Junction temperatures follow the project's ambient.
  await panel.getByLabel('Ambient °C').fill('100');
  await panel.getByLabel('Ambient °C').blur();
  await expect(panel.getByRole('row', { name: /^q1 / }).getByRole('cell').last()).toHaveText('100');
  await page.getByTitle('Undo (Ctrl+Z)').click();
  await expect(panel.getByRole('row', { name: /^q1 / }).getByRole('cell').last()).toHaveText('25');
});

test('clicking a switch on the canvas while running toggles it', async ({ page }) => {
  await open(page, 'battery-led');
  await page.getByRole('button', { name: 'Run' }).click();
  // Switch "sw" body centre is world (146,52).
  const at = await toScreen(page, 146, 52);
  const box = page.getByLabel('Switch on (live)');
  await page.mouse.click(...at);
  const first = await box.isChecked();
  await page.mouse.click(...at);
  await expect(box).toBeChecked({ checked: !first });
});

test('two boards talk over UART and the serial monitor sends input', async ({ page }) => {
  await open(page, 'uno-esp32-uart');
  await page.getByRole('button', { name: 'Run' }).click();
  await page.getByLabel('Speed').selectOption('10');
  await expect(page.getByTestId('serial')).toContainText('256'); // Uno's monitor: readings it sends
  await page.getByLabel('Serial monitor board').selectOption('esp32');
  await expect(page.getByTestId('serial')).toContainText('pot 256 led off');
  await page.getByLabel('Serial input').fill('100');
  await page.getByLabel('Serial input').press('Enter');
  await expect(page.getByTestId('serial')).toContainText('threshold 100');
  await expect(page.getByTestId('serial')).toContainText('pot 256 led on');
});

test('two ESP32 talk over ESP-NOW without wires', async ({ page }) => {
  await open(page, 'espnow-remote');
  await page.getByRole('button', { name: 'Run' }).click();
  await page.getByLabel('Serial monitor board').selectOption('light');
  await expect(page.getByTestId('serial')).toContainText('light 24:0a:c4:');
  // Button "btn" centre is world (402,62).
  await page.mouse.move(...(await toScreen(page, 402, 62)));
  await page.mouse.down();
  await expect(page.getByTestId('serial')).toContainText("got b'on'");
  await page.mouse.up();
  await expect(page.getByTestId('serial')).toContainText("got b'off'");
  await page.getByLabel('Serial monitor board').selectOption('remote');
  await expect(page.getByTestId('serial')).toContainText("reply b'ack off'");
});

test('a project component runs its Rhai behavior and is edited in the app', async ({ page }) => {
  await open(page, 'user-component');
  await page.getByRole('button', { name: 'Run' }).click();
  await page.getByLabel('Speed').selectOption('10');
  await expect(page.getByTestId('serial')).toContainText('3'); // Uno counts the blinker's edges
  await page.getByLabel('Serial monitor board').selectOption('blink');
  await expect(page.getByTestId('serial')).toContainText('enabled');

  await page.getByRole('button', { name: '+ New component…' }).click();
  await page.getByLabel('Component id').fill('inverter');
  await page.getByLabel('Component source').fill('fn init( {');
  await page.getByRole('button', { name: 'Save component' }).click();
  await expect(page.getByRole('alert')).toBeVisible(); // syntax errors are refused when saving
  await page.getByLabel('Component source').fill('fn on_pin_change(pin, high) { drive("OUT", if high { 0.0 } else { 5.0 }); }');
  await page.getByRole('button', { name: 'Save component' }).click();
  await expect(page.getByRole('alert')).toHaveCount(0);
  await page.getByRole('navigation', { name: 'Parts' }).getByRole('button', { name: 'inverter' }).click();
  await expect(page.getByRole('alert')).toHaveCount(0);
});

test('an Uno runs HEX firmware in accurate mode, from an example or a loaded file', async ({ page }) => {
  await open(page, 'uno-accurate');
  await page.getByRole('button', { name: 'Run' }).click();
  await expect(page.getByTestId('serial')).toContainText('accurate mode, ATmega328P');
  await expect(page.getByTestId('serial')).toContainText('t=250 a0=256');
  await page.mouse.click(...(await toScreen(page, 100, 100))); // the Uno
  await expect(page.getByTestId('mode')).toBeVisible();

  await open(page, 'blink');
  await page.mouse.click(...(await toScreen(page, 100, 100)));
  await expect(page.getByTestId('mode')).toHaveCount(0);
  await page.getByLabel('Load HEX firmware').setInputFiles(new URL('../../examples/uno-accurate/firmware/uno/firmware.hex', import.meta.url).pathname);
  await expect(page.getByTestId('mode')).toBeVisible();
  await page.getByRole('button', { name: 'Run' }).click();
  await expect(page.getByTestId('serial')).toContainText('accurate mode, ATmega328P');

  // A sketch for accurate mode needs avr-gcc, which only the desktop app has.
  await page.getByLabel('Accurate mode').check();
  await page.getByRole('button', { name: 'Sketch', exact: true }).click();
  await page.getByRole('button', { name: 'Build & run' }).click();
  await expect(page.getByRole('alert')).toContainText('Accurate-mode builds need avr-gcc');
});

test('the timeline rewinds the run and replays it to the same state', async ({ page }) => {
  await open(page, 'blink');
  await page.getByRole('button', { name: 'Run' }).click();
  await page.getByRole('combobox').nth(1).selectOption('10');
  await expect(page.getByTestId('serial')).toContainText('t=2000', { timeout: 5000 });
  await page.getByRole('button', { name: 'Pause' }).click();
  const timeline = page.getByLabel('Timeline');
  const end = (await timeline.getAttribute('max'))!;
  const trace = (await page.locator('footer').textContent())!.match(/trace (\w+)/)![1];
  await timeline.fill('500');
  await expect(page.locator('footer')).toContainText('t = 0.500');
  await expect(page.getByTestId('serial')).not.toContainText('t=1000');
  await timeline.fill(end);
  await expect(page.locator('footer')).toContainText(`trace ${trace}`);
  await expect(page.getByTestId('serial')).toContainText('t=2000');
});

test('boards are added from the palette and each board has its own sketch', async ({ page }) => {
  await open(page, 'blink');
  await page.getByLabel('Search parts').fill('esp32');
  await page.getByRole('navigation', { name: 'Parts' }).getByRole('button', { name: /ESP32/ }).click();
  await expect(page.getByRole('heading', { name: /^esp32/ })).toBeVisible(); // added and selected

  await page.getByRole('button', { name: 'Sketch', exact: true }).click();
  const editor = page.getByLabel('Sketch source');
  await expect(page.getByLabel('Sketch board')).toHaveValue('esp32'); // the selected board's sketch
  await expect(editor).toHaveValue(/from machine import Pin/); // MicroPython template
  await editor.fill("print('esp32 says hi')\n");
  await page.getByLabel('Sketch board').selectOption('uno');
  await expect(editor).toHaveValue(/blink start/); // the Uno keeps its own sketch
  await page.getByLabel('Sketch board').selectOption('esp32');
  await expect(editor).toHaveValue("print('esp32 says hi')\n");
  await page.getByRole('button', { name: 'Run script' }).click();
  await page.getByRole('button', { name: 'Run', exact: true }).click();
  await page.getByLabel('Serial monitor board').selectOption('esp32');
  await expect(page.getByTestId('serial')).toContainText('esp32 says hi');
});

test('I2C displays show the sketch output on the canvas and in the inspector', async ({ page }) => {
  await open(page, 'i2c-displays');
  await page.getByRole('button', { name: 'Run' }).click();
  await expect(page.getByTestId('serial')).toContainText('23.5');
  // LCD "lcd" spans world (400,0)–(600,82): click its lower edge, away from the header pins.
  await page.mouse.click(...(await toScreen(page, 500, 76)));
  await expect(page.getByLabel('lcd shows')).toHaveText('Temperature:    \n23.5°C          ');
});

test('actuators show angle, speed and tone on the canvas and in the inspector', async ({ page }) => {
  await open(page, 'actuators');
  await page.getByRole('button', { name: 'Run' }).click();
  await expect(page.getByTestId('serial')).toContainText('45 rev 456');
  // Servo "arm" spans world (520,0)–(600,80): click its lower edge.
  await page.mouse.click(...(await toScreen(page, 560, 76)));
  await expect(page.getByLabel('arm state')).toHaveText('Angle 45°');
});

test('an SPI LED matrix lights up and a button interrupt counts presses', async ({ page }) => {
  await open(page, 'spi-matrix');
  await page.getByRole('button', { name: 'Run' }).click();
  await expect(page.getByTestId('serial')).toContainText('frame 2');
  await open(page, 'interrupts');
  await page.getByRole('button', { name: 'Run' }).click();
  await expect(page.getByTestId('serial')).toContainText('presses 0');
  // Button "btn" centre is world (402,62), as in the button example.
  await page.mouse.move(...(await toScreen(page, 402, 62)));
  await page.mouse.down();
  await page.mouse.up();
  await expect(page.getByTestId('serial')).toContainText('presses 1');
});

test('an ESP32 runs an Arduino C++ sketch with FreeRTOS tasks', async ({ page }) => {
  await open(page, 'esp32-freertos');
  await page.getByRole('button', { name: 'Run' }).click();
  await expect(page.getByTestId('serial')).toContainText('sample 1\nsample 2', { timeout: 10000 });
  // The board's flag picks C++ over MicroPython.
  await page.getByRole('button', { name: 'Sketch', exact: true }).click();
  await expect(page.getByLabel('Sketch source')).toHaveValue(/xTaskCreatePinnedToCore/);
  await expect(page.getByRole('button', { name: 'Build & run' })).toBeVisible();
});

test('parts v2: sonar digit on a 7-segment display, PIR relay', async ({ page }) => {
  await open(page, 'shift-7seg');
  await page.getByRole('button', { name: 'Run' }).click();
  await expect(page.getByTestId('serial')).toContainText('digit 4');
  await open(page, 'relay-pir');
  await page.getByRole('button', { name: 'Run' }).click();
  await expect(page.getByTestId('serial')).toContainText('idle: lamp off');
});

test('parts v3: DHT22 on an LCD, stepper, I2C sensors', async ({ page }) => {
  await open(page, 'dht-lcd');
  await page.getByRole('button', { name: 'Run' }).click();
  await expect(page.getByTestId('serial')).toContainText('T 22.5 C  RH 45.0 %');
  await open(page, 'stepper');
  await page.getByRole('button', { name: 'Run' }).click();
  await expect(page.getByTestId('serial')).toContainText('at 90 deg', { timeout: 10000 });
  await open(page, 'i2c-sensors');
  await page.getByRole('button', { name: 'Run' }).click();
  await expect(page.getByTestId('serial')).toContainText('P 1002.3 hPa');
});

test('parts v4: DS3231 clock on a TM1637, input modules', async ({ page }) => {
  await open(page, 'rtc-clock');
  await page.getByRole('button', { name: 'Run' }).click();
  await expect(page.getByTestId('serial')).toContainText('2026-01-01 12:00:00 Thu');
  // TM1637 "disp" spans world (380,-150)–(490,-88): click its lower edge, away from the header pins.
  await page.mouse.click(...(await toScreen(page, 435, -94)));
  await expect(page.getByLabel('disp shows')).toHaveText(/^12:?00$/);
  await open(page, 'analog-inputs');
  await page.getByRole('button', { name: 'Run' }).click();
  await expect(page.getByTestId('serial')).toContainText('soil 808 dry');
});

test('3D bench: two servos move a two-joint arm', async ({ page }) => {
  await open(page, 'servo-arm');
  await page.getByRole('button', { name: '3D bench' }).click();
  await expect(page.getByTestId('bench')).toBeVisible();
  await page.getByRole('button', { name: 'Run' }).click();
  await expect(page.getByTestId('serial')).toContainText('89 89');
  await expect(page.getByTestId('bench-joints')).toHaveText('elbow -1.2° · shoulder -1.6°');
  await page.getByRole('button', { name: 'Circuit' }).click();
  await expect(page.getByTestId('bench')).toHaveCount(0);
});

test('3D bench: an L298N drives a two-wheel car', async ({ page }) => {
  await open(page, 'robot-car');
  await page.getByRole('button', { name: '3D bench' }).click();
  await page.getByRole('button', { name: 'Run' }).click();
  await expect(page.getByTestId('serial')).toContainText('stop');
  await expect(page.getByTestId('bench-joints')).toContainText('left');
  await expect(page.getByTestId('bench-joints')).toContainText('ground↔wheel_l');
});

test('3D bench: a servo turns a geared arm half as far', async ({ page }) => {
  await open(page, 'gear-arm');
  await page.getByRole('button', { name: '3D bench' }).click();
  await page.getByRole('button', { name: 'Run' }).click();
  await expect(page.getByTestId('serial')).toContainText('150');
  await expect(page.getByTestId('bench-joints')).toContainText('output -3');
});

test('3D bench: a two-stage gearbox reports its output speed and torque', async ({ page }) => {
  await open(page, 'gearbox');
  await page.getByRole('button', { name: '3D bench' }).click();
  await page.getByRole('button', { name: 'Run' }).click();
  await expect(page.getByTestId('bench-joints')).toContainText('output 12.1 rpm');
  await expect(page.getByTestId('bench-joints')).toContainText('output 1.268 N·m');
});

test('3D bench: a URDF arm is imported, driven by a servo and undone', async ({ page }) => {
  await open(page, 'servo-arm');
  await page.getByRole('button', { name: '3D bench', exact: true }).click();
  await page.getByRole('button', { name: 'Edit bench…' }).click();
  const json = page.getByLabel('Bench JSON');
  const arm = '../tests/urdf/demo_arm';
  // Without its mesh the robot is refused and the bench text stays.
  await page.getByLabel('Import URDF').setInputFiles(`${arm}/urdf/arm.urdf`);
  await expect(page.getByRole('alert')).toContainText('missing mesh files: package://demo_arm/meshes/upper.stl');
  await expect(json).toHaveValue(/"servo": "s1"/);
  // As a zip of the package: its folders are matched to the package:// path.
  const zip = test.info().outputPath('demo_arm.zip');
  execFileSync('python3', ['-m', 'zipfile', '-c', zip, arm]);
  await page.getByLabel('Import URDF').setInputFiles(zip);
  await expect(page.getByText('Robot imported.')).toBeVisible();
  const mech = JSON.parse(await json.inputValue());
  mech.joints[0].servo = 's1';
  mech.joints[1].servo = 's2';
  await json.fill(JSON.stringify(mech));
  await page.getByRole('button', { name: 'Save bench' }).click();
  await page.getByRole('button', { name: 'Run' }).click();
  // Both pots start mid-way: the servos hold the arm out near 90° (undriven, it would drop to its limits).
  await expect(page.getByTestId('bench-joints')).toContainText(/elbow -1\.\d° · shoulder -1\.\d°/);
  await page.getByRole('button', { name: 'Undo' }).click();
  await page.getByRole('button', { name: 'Edit bench…' }).click();
  await expect(json).not.toHaveValue(/cover/);
});

test('3D bench: the arm is exported as a URDF that imports again', async ({ page }) => {
  await open(page, 'servo-arm');
  await page.getByRole('button', { name: '3D bench', exact: true }).click();
  await page.getByRole('button', { name: 'Edit bench…' }).click();
  const json = page.getByLabel('Bench JSON');
  const before = JSON.parse(await json.inputValue());
  const saved = page.waitForEvent('download');
  await page.getByRole('button', { name: 'Export URDF' }).click();
  const zip = test.info().outputPath('arm.zip');
  const download = await saved;
  expect(download.suggestedFilename()).toBe('servo-arm-urdf.zip');
  await download.saveAs(zip);
  await expect(page.getByText('Robot exported.')).toBeVisible();
  await page.getByLabel('Import URDF').setInputFiles(zip);
  await expect(page.getByText('Robot imported.')).toBeVisible();
  const after = JSON.parse(await json.inputValue());
  expect(after.joints.map((j: { id: string }) => j.id)).toEqual(before.joints.map((j: { id: string }) => j.id));
  expect(after.joints[0].limits_deg).toEqual(before.joints[0].limits_deg);
});

test('3D bench: the collision check names the bodies that meet, until the bench changes', async ({ page }) => {
  await open(page, 'servo-arm');
  await page.getByRole('button', { name: '3D bench', exact: true }).click();
  await page.getByRole('button', { name: 'Check collisions' }).click();
  // The upper arm rides 2.5 mm over a base that reaches 30 mm out: they meet at atan(2.5/30).
  await expect(page.getByTestId('collisions')).toContainText('shoulder at -4.9°: base meets upper');
  await page.getByRole('button', { name: 'Edit bench…' }).click();
  const json = page.getByLabel('Bench JSON');
  const mech = JSON.parse(await json.inputValue());
  mech.joints[0].limits_deg = [-4, 90];
  await json.fill(JSON.stringify(mech));
  await page.getByRole('button', { name: 'Save bench' }).click();
  await expect(page.getByTestId('collisions')).toBeHidden();
  await page.getByRole('button', { name: 'Check collisions' }).click();
  await expect(page.getByTestId('collisions')).toContainText('No collisions.');
});

test('3D bench: the drone check reports the quad, and an edit drops the report', async ({ page }) => {
  await open(page, 'quad');
  await page.getByRole('button', { name: '3D bench', exact: true }).click();
  await page.getByRole('button', { name: 'Check drone' }).click();
  const report = page.getByTestId('drone');
  await expect(report).toContainText('4.96 times the weight');
  await expect(report).toContainText('Hover: 39% throttle, 10744 rpm, 6.2 A at 12.5 V, 10.8 min');
  await page.getByRole('button', { name: 'Edit bench…' }).click();
  const json = page.getByLabel('Bench JSON');
  const mech = JSON.parse(await json.inputValue());
  mech.bodies.find((b: { id: string }) => b.id === 'pack').mass_kg = 1;
  await json.fill(JSON.stringify(mech));
  await page.getByRole('button', { name: 'Save bench' }).click();
  await expect(report).toBeHidden();
  await page.getByRole('button', { name: 'Check drone' }).click();
  await expect(report).toContainText('below 2 it climbs and corrects poorly');
});

test('3D bench: the quad flies to its points when run', async ({ page }) => {
  await open(page, 'quad');
  await page.getByRole('button', { name: '3D bench', exact: true }).click();
  await page.getByRole('button', { name: 'Run', exact: true }).click();
  const status = page.getByTestId('bench-joints');
  await expect(status).toContainText(/step 1: settled in 1\.\d\d s, overshoot 1%/, { timeout: 15_000 });
  await expect(status).toContainText('39% throttle, 6.2 A at 12.5 V');
});

test('3D bench top view: dragging places a body with its joints, shift+click measures', async ({ page }) => {
  await open(page, 'gearbox');
  await page.getByRole('button', { name: '3D bench' }).click();
  await page.getByRole('button', { name: 'Top view' }).click();
  await expect(page.getByRole('button', { name: 'Top view' })).toHaveAttribute('aria-pressed', 'true');
  const box = (await page.getByTestId('bench').boundingBox())!;
  const [cx, cy] = [box.x + box.width / 2, box.y + box.height / 2];
  // The view frames the gearbox: its middle is on the frame, which every wheel is joined to.
  await page.mouse.move(cx, cy);
  await page.mouse.down();
  await page.mouse.move(cx + 30, cy, { steps: 3 });
  await page.mouse.move(cx + 60, cy, { steps: 3 });
  await expect(page.getByTestId('layout-info')).toContainText(/: x -?\d+\.\d, z -?\d+\.\d mm/);
  await page.mouse.up();
  await page.getByRole('button', { name: 'Edit bench…' }).click();
  const mech = JSON.parse(await page.getByLabel('Bench JSON').inputValue());
  const before = { frame: [0.02, 0.01, 0.0], wheel: [0.045, 0.06, 0.008] } as const;
  const at = (id: 'frame' | 'wheel') => mech.bodies.find((b: { id: string }) => b.id === id).pos as number[];
  const dx = at('frame')[0] - before.frame[0];
  expect(dx).toBeGreaterThan(0.005);
  expect(Math.abs(Math.round(dx * 1000) - dx * 1000)).toBeLessThan(1e-6); // snapped to 1 mm
  // The whole joined group moved by the same step, anchors too; heights stayed.
  expect(at('wheel')[0] - before.wheel[0]).toBeCloseTo(dx, 9);
  expect(at('wheel')[1]).toBe(0.06);
  expect(mech.joints.find((j: { id: string }) => j.id === 'output').anchor[0] - 0.045).toBeCloseTo(dx, 9);
  await page.getByRole('button', { name: 'Close' }).click();
  await page.keyboard.down('Shift');
  await page.mouse.click(box.x + 40, cy);
  await expect(page.getByTestId('layout-info')).toContainText('shift+click the second point');
  await page.mouse.click(box.x + 40, cy + 80);
  await page.keyboard.up('Shift');
  await expect(page.getByTestId('layout-info')).toContainText(/\d+\.\d mm \(Δx -?0\.0, Δz \d+\.\d\)/);
});

test('3D bench: an HC-SR04 ranges the wall and the car brakes', async ({ page }) => {
  await open(page, 'sonar-car');
  await page.getByRole('button', { name: '3D bench' }).click();
  await page.getByRole('button', { name: 'Run' }).click();
  await expect(page.getByTestId('serial')).toContainText('50.5 cm');
  await expect(page.getByTestId('serial')).toContainText('brake at');
});

test('3D bench: a bumper microswitch stops the car at a wall', async ({ page }) => {
  await open(page, 'bumper-car');
  await page.getByRole('button', { name: '3D bench' }).click();
  await page.getByRole('button', { name: 'Run' }).click();
  await expect(page.getByTestId('serial')).toContainText('bump at');
  await expect(page.getByTestId('serial')).toContainText('clear turn');
});

test('3D bench: two TCRT5000 boards steer a car along a tape line', async ({ page }) => {
  await open(page, 'line-follower');
  await page.getByRole('button', { name: '3D bench' }).click();
  await page.getByRole('button', { name: 'Run' }).click();
  await expect(page.getByTestId('serial')).toContainText(/turns L 1 R [1-9]/);
});

test('3D bench editor: add a bench and a body, refuse a joint that does not build, undo', async ({ page }) => {
  await open(page, 'button');
  await expect(page.getByTestId('bench')).toHaveCount(0);
  await page.getByRole('button', { name: '+ 3D bench…' }).click();
  await page.getByRole('button', { name: '+ Body' }).click();
  await expect(page.getByLabel('Bench JSON')).toHaveValue(/"id": "body"/);
  await page.getByRole('button', { name: 'Save bench' }).click();
  await expect(page.getByTestId('bench')).toBeVisible();
  await page.getByRole('button', { name: 'Edit bench…' }).click();
  await page.getByRole('button', { name: '+ Joint' }).click();
  const json = page.getByLabel('Bench JSON');
  await json.fill((await json.inputValue()).replace('"axis": [', '"servo": "nope",\n"axis": ['));
  await page.getByRole('button', { name: 'Save bench' }).click();
  await expect(page.getByRole('alert')).toContainText('`nope` is not a servo');
  await page.getByRole('button', { name: 'Undo' }).click();
  await expect(page.getByTestId('bench')).toHaveCount(0);
});

test('3D bench: an IR obstacle module turns the car away from a wall', async ({ page }) => {
  await open(page, 'obstacle-car');
  await page.getByRole('button', { name: '3D bench' }).click();
  await page.getByRole('button', { name: 'Run' }).click();
  await expect(page.getByTestId('serial')).toContainText('obstacle at');
  await expect(page.getByTestId('serial')).toContainText('clear');
});

test('3D bench: picking a body shows it and opens the editor at its entry', async ({ page }) => {
  await open(page, 'sonar-car');
  await page.getByRole('button', { name: '3D bench' }).click();
  const bench = page.getByTestId('bench');
  await expect(bench).toBeVisible();
  const box = (await bench.boundingBox())!;
  // The view frames the bodies, so its centre lands on the floor.
  await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
  const info = page.getByTestId('body-info');
  await expect(info).toContainText('ground');
  await expect(info).toContainText('box · fixed');
  await page.getByRole('button', { name: 'Run' }).click();
  await expect(info).toContainText('Touching wheel_l');
  await info.getByRole('button', { name: 'Edit…' }).click();
  const selected = await page.getByLabel('Bench JSON').evaluate((t: HTMLTextAreaElement) => t.value.slice(t.selectionStart, t.selectionEnd));
  expect(selected).toBe('"id": "ground",');
  // Empty space clears the pick.
  await page.mouse.click(box.x + 5, box.y + 5);
  await expect(info).toHaveCount(0);
});

test('deleting a servo frees its bench joint, and undo binds it again', async ({ page }) => {
  await open(page, 'servo-arm');
  await page.mouse.click(...(await toScreen(page, 575, 15))); // s2
  await page.getByTitle('Delete (Del)').click();
  await expect(page.getByRole('status')).toHaveText('s2 removed: joint elbow now turns freely. Undo puts it back.');
  await page.getByRole('button', { name: 'Edit bench…' }).click();
  await expect(page.getByLabel('Bench JSON')).not.toHaveValue(/"servo": "s2"/);
  await page.getByRole('button', { name: 'Close' }).click();
  await page.getByRole('button', { name: '3D bench' }).click();
  await page.getByRole('button', { name: 'Run' }).click();
  await expect(page.getByTestId('bench-joints')).toContainText('elbow');
  await expect(page.getByRole('alert')).toHaveCount(0);
  await page.getByTitle('Undo (Ctrl+Z)').click();
  await page.getByRole('button', { name: 'Edit bench…' }).click();
  await expect(page.getByLabel('Bench JSON')).toHaveValue(/"servo": "s2"/);
});

test('3D bench: a PD loop on two TCRT5000 AO outputs holds the car on the tape', async ({ page }) => {
  await open(page, 'line-follower-pid');
  await page.getByRole('button', { name: '3D bench' }).click();
  await page.getByRole('button', { name: 'Run' }).click();
  await expect(page.getByTestId('serial')).toContainText('err 783');
  await expect(page.getByTestId('serial')).toContainText('err 98');
});

test('drag a part to the bench, resize panels, switch and upload themes, follow system dark mode', async ({ page }) => {
  await open(page, 'button');
  await expect(page).toHaveTitle('larptronic');
  await expect(page.locator('meta[name=color-scheme]')).toHaveAttribute('content', 'dark light');
  await expect(page.locator('meta[name=darkreader-lock]')).toHaveCount(1);

  // Drag a part from the palette onto the bench: dropped at the pointer and selected.
  await page.getByLabel('Search parts').fill('Resistor, axial, 1/4');
  const part = page.getByRole('navigation', { name: 'Parts' }).getByRole('button', { name: 'Resistor, axial, 1/4 W' });
  await part.dragTo(page.getByTestId('circuit'), { targetPosition: { x: 500, y: 360 } });
  await expect(page.getByRole('heading', { name: /^resistor1/ })).toBeVisible();

  // The panel separators resize with the keyboard and keep the grid in sync.
  const sep = page.getByRole('separator', { name: 'Resize parts panel' });
  const before = Number(await sep.getAttribute('aria-valuenow'));
  await sep.focus();
  await page.keyboard.press('ArrowRight');
  await expect(sep).toHaveAttribute('aria-valuenow', String(before + 16));

  // Built-in theme, accent override, uploaded theme and system auto dark mode.
  await page.getByRole('button', { name: 'Theme' }).click();
  await page.getByRole('button', { name: /^Dracula/ }).click();
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dracula');
  await page.getByRole('button', { name: 'Accent Teal' }).click();
  expect(await page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue('--accent').trim())).toBe('#14a3a3');
  const upload = page.locator('.theme-popover input[type=file]');
  await upload.setInputFiles({ name: 'custom.json', mimeType: 'application/json', buffer: Buffer.from('{"name":"Test","mode":"light","colors":{"accent":"#123456"},"fonts":{"ui":"Georgia, serif"}}') });
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'custom');
  await upload.setInputFiles({ name: 'bad.json', mimeType: 'application/json', buffer: Buffer.from('{"name":"Bad","colors":{"bg":"red; background:url(x)"}}') });
  await expect(page.locator('.theme-error')).toContainText('colors.bg');
  await page.emulateMedia({ colorScheme: 'dark' });
  await page.getByRole('button', { name: /Auto \(system\)/ }).click();
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'default-dark');
  await page.emulateMedia({ colorScheme: 'light' });
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'default');
});

test('a HEX file is flashed to a real Uno over Web Serial (STK500)', async ({ page }) => {
  // A stand-in serial port with an STK500v1 bootloader behind it.
  await page.addInitScript(() => {
    const flash = new Uint8Array(32 * 1024).fill(0xff);
    const w = window as unknown as { __flash: Uint8Array; __resets: number };
    w.__flash = flash;
    w.__resets = 0;
    let addr = 0;
    let rx: number[] = [];
    let push: (b: Uint8Array) => void = () => {};
    const frameLen = () => ({ 0x55: 3, 0x74: 4 })[rx[0]] ?? (rx[0] === 0x64 ? (rx.length > 2 ? 4 + ((rx[1] << 8) | rx[2]) : Infinity) : 1);
    const serve = (cmd: number[]) => {
      let reply: number[] = [];
      if (cmd[0] === 0x55) addr = 2 * (cmd[1] | (cmd[2] << 8));
      if (cmd[0] === 0x64) flash.set(cmd.slice(4), addr);
      if (cmd[0] === 0x74) reply = [...flash.subarray(addr, addr + ((cmd[1] << 8) | cmd[2]))];
      push(new Uint8Array([0x14, ...reply, 0x10]));
    };
    const port = {
      readable: null as ReadableStream<Uint8Array> | null,
      writable: null as WritableStream<Uint8Array> | null,
      async open() {
        port.readable = new ReadableStream({ start: (c) => void (push = (b) => c.enqueue(b)) });
        port.writable = new WritableStream({
          write(chunk) {
            rx.push(...chunk);
            while (rx.length > frameLen()) serve(rx.splice(0, frameLen() + 1).slice(0, -1));
          },
        });
      },
      async close() {},
      async setSignals(s: { dataTerminalReady?: boolean }) {
        if (s.dataTerminalReady === false) w.__resets++;
      },
    };
    Object.defineProperty(navigator, 'serial', { value: { requestPort: async () => port } });
  });
  await open(page, 'blink');
  await page.mouse.click(...(await toScreen(page, 100, 100))); // the Uno
  const hex = new URL('../../examples/uno-accurate/firmware/uno/firmware.hex', import.meta.url).pathname;
  await page.getByLabel('Flash firmware to a real board').setInputFiles(hex);
  await expect(page.getByRole('status')).toHaveText('Flashed firmware.hex');
  const [resets, head] = await page.evaluate(() => {
    const w = window as unknown as { __flash: Uint8Array; __resets: number };
    return [w.__resets, [...w.__flash.subarray(0, 4)]];
  });
  expect(resets).toBe(1);
  // The image starts with the reset vector: a JMP (0x0C94) at 0x0000.
  expect(head.slice(0, 2)).toEqual([0x0c, 0x94]);
});

test('code editors highlight sketches, components and bench JSON', async ({ page }) => {
  await open(page, 'blink');
  await page.getByRole('button', { name: 'Sketch', exact: true }).click();
  await page.getByLabel('Sketch source').fill('// note\nvoid setup() { Serial.begin(9600); }\n');
  const highlight = page.locator('.code-highlight');
  await expect(highlight.locator('.tok-comment')).toHaveText('// note');
  await expect(highlight.locator('.tok-type').first()).toHaveText('void');
  await expect(highlight.locator('.tok-function').first()).toHaveText('setup');
  await expect(highlight.locator('.tok-number')).toHaveText('9600');
  await page.getByRole('button', { name: '+ New component…' }).click();
  await expect(page.locator('.code-editor .tok-keyword').first()).toHaveText('fn');
  await expect(page.locator('.code-editor .tok-string').first()).toContainText('"OUT"');
  await page.getByRole('button', { name: '+ 3D bench…' }).click();
  await expect(page.locator('.code-editor .tok-property').first()).toContainText('"bodies"');
  await expect(page.locator('.code-editor .tok-keyword').first()).toHaveText('true');
});

test('wires are selected, recoloured, rerouted, reconnected and deleted on the canvas', async ({ page }) => {
  await open(page, 'button');
  // w4 runs from r1.2 (456,142) right to (500,142), then down to led1.A (500,162).
  await page.mouse.click(...(await toScreen(page, 478, 142)));
  const panel = page.getByTestId('wire-inspector');
  await expect(panel).toContainText('r1.2 → led1.A');
  await expect(page.getByTestId('wire-net')).toHaveText('Signal net: r1.2, led1.A');
  await panel.getByRole('button', { name: 'Blue' }).click();
  await expect(panel.getByRole('button', { name: 'Blue' })).toHaveAttribute('aria-pressed', 'true');
  // Drag the led1.A end onto led1.K (512,162): the wire joins the ground net.
  await page.mouse.move(...(await toScreen(page, 500, 162)));
  await page.mouse.down();
  await page.mouse.move(...(await toScreen(page, 506, 162)));
  await page.mouse.move(...(await toScreen(page, 512, 162)));
  await page.mouse.up();
  await expect(panel).toContainText('r1.2 → led1.K');
  await expect(page.getByTestId('wire-net')).toContainText('Ground net:');
  await expect(page.getByTestId('wire-net')).toContainText('uno.GND');
  // Now r1.2 (456,142) → elbow (512,142) → led1.K (512,162). The automatic elbow is a bend
  // like any other: dragging the first leg's midpoint (484,142) adds one next to it.
  await page.mouse.move(...(await toScreen(page, 484, 142)));
  await page.mouse.down();
  await page.mouse.move(...(await toScreen(page, 484, 130)));
  await page.mouse.move(...(await toScreen(page, 484, 120)));
  await page.mouse.up();
  await expect(panel.getByRole('button', { name: 'Straighten (2 bends)' })).toBeVisible();
  await page.keyboard.press('Control+z');
  await expect(panel.getByRole('button', { name: /Straighten/ })).toHaveCount(0);
  await expect(panel).toContainText('r1.2 → led1.K');
  // Double-clicking the automatic elbow removes it: one slanted segment from pin to pin.
  await page.mouse.dblclick(...(await toScreen(page, 512, 142)));
  await expect(panel.getByRole('button', { name: 'Straighten', exact: true })).toBeVisible();
  await page.mouse.click(...(await toScreen(page, 300, 260))); // deselect…
  await expect(panel).toHaveCount(0);
  await page.mouse.click(...(await toScreen(page, 470, 147))); // …and pick it on the slant
  await expect(panel).toContainText('r1.2 → led1.K');
  await panel.getByRole('button', { name: 'Straighten', exact: true }).click();
  await expect(panel.getByRole('button', { name: /Straighten/ })).toHaveCount(0);
  // Bends go anywhere: drag from any point on the wire pulls one out there…
  await page.mouse.move(...(await toScreen(page, 470, 142)));
  await page.mouse.down();
  await page.mouse.move(...(await toScreen(page, 470, 136)));
  await page.mouse.move(...(await toScreen(page, 470, 130)));
  await page.mouse.up();
  await expect(panel.getByRole('button', { name: 'Straighten (2 bends)' })).toBeVisible();
  // …and a double-click on a segment (the slant from r1.2 up to it) adds one right where it was clicked.
  await page.mouse.dblclick(...(await toScreen(page, 463, 136)));
  await expect(panel.getByRole('button', { name: 'Straighten (3 bends)' })).toBeVisible();
  await panel.getByRole('button', { name: 'Straighten (3 bends)' }).click();
  await expect(panel.getByRole('button', { name: /Straighten/ })).toHaveCount(0);
  await page.keyboard.press('Delete');
  await expect(panel).toHaveCount(0);
  await page.mouse.click(...(await toScreen(page, 478, 142)));
  await expect(panel).toHaveCount(0); // nothing left to select there
});

test('a multimeter from the palette shows its reading and switches between volts and amps', async ({ page }) => {
  await open(page, 'blink');
  await page.getByLabel('Search parts').fill('multimeter');
  await page.getByRole('navigation', { name: 'Parts' }).getByRole('button', { name: /multimeter/ }).click();
  const heading = page.getByRole('heading', { name: /Digital multimeter/ });
  await expect(heading).toBeVisible(); // added and selected
  const id = (await heading.textContent())!.split(' ')[0];
  const screen = page.getByLabel(`${id} shows`);
  await expect(screen).toHaveText('0.000 V'); // nothing wired to it yet
  await page.getByLabel('Measure (live)').selectOption('1');
  await expect(screen).toHaveText('0.000 A');
});

test('parts seat in a breadboard, ride along with it, turn, mirror, copy, paste and delete as a selection', async ({ page }) => {
  const drag = async (a: [number, number], b: [number, number], shift = false) => {
    if (shift) await page.keyboard.down('Shift');
    await page.mouse.move(...(await toScreen(page, ...a)));
    await page.mouse.down();
    await page.mouse.move(...(await toScreen(page, a[0] + 5, a[1] + 5)));
    await page.mouse.move(...(await toScreen(page, ...b)));
    await page.mouse.up();
    if (shift) await page.keyboard.up('Shift');
  };
  await open(page, 'blink');
  const palette = page.getByRole('navigation', { name: 'Parts' });
  await palette.getByLabel('Search parts').fill('breadboard');
  await palette.getByRole('button', { name: /mini/ }).click(); // breadboard1 at (190,40)
  await expect(page.getByRole('heading', { name: /^breadboard1/ })).toBeVisible(); // added: the canvas has it
  await drag([450, 250], [650, 390]); // now at (390,180): hole a1 at (414,204), pitch 16
  await palette.getByLabel('Search parts').fill('resistor');
  await palette.getByRole('button', { name: 'Resistor, axial, 1/4 W' }).click(); // resistor1 at (314,152), pins 64 apart
  await expect(page.getByRole('heading', { name: /^resistor1/ })).toBeVisible();
  // Dropped 3 units off: its pins are pulled into a3 and a7.
  await drag([354, 164], [481, 206]);
  const seated = page.getByTestId('seated');
  await expect(seated).toHaveText('In breadboard1: a3, a7');
  // The breadboard carries what is seated in it.
  await drag([600, 300], [620, 320]);
  await expect(async () => {
    // The move lands once the worker answers; until then the resistor is still drawn where it was.
    await page.mouse.click(...(await toScreen(page, 498, 224)));
    await expect(seated).toHaveText('In breadboard1: a3, a7', { timeout: 500 });
  }).toPass({ timeout: 5000 });
  // A quarter turn about its centre leaves one lead in c5; a mirror keeps it there.
  await page.getByRole('button', { name: 'Rotate 90°' }).click();
  await expect(seated).toHaveText('In breadboard1: c5');
  await page.getByRole('button', { name: 'Mirror' }).click();
  await expect(seated).toHaveText('In breadboard1: c5');
  // Shift+click adds the Uno; a copy pastes both with fresh ids, selected.
  await page.keyboard.down('Shift');
  await page.mouse.click(...(await toScreen(page, 160, 100)));
  await page.keyboard.up('Shift');
  await expect(page.getByRole('heading', { name: '2 parts selected' })).toBeVisible();
  await page.getByRole('button', { name: 'Copy' }).click();
  await page.getByRole('button', { name: 'Paste' }).click();
  await expect(page.getByText('uno_2, resistor2')).toBeVisible();
  await page.getByRole('button', { name: 'Delete selection' }).click();
  await expect(page.getByRole('heading', { name: '2 parts selected' })).toHaveCount(0);
  // Shift+drag a rectangle over empty bench and the breadboard: it and its resistor are picked.
  await drag([380, 170], [800, 280], true);
  await expect(page.getByText('breadboard1, resistor1')).toBeVisible();
  await page.keyboard.press('Delete');
  await page.keyboard.press('Control+z');
  await expect(page.getByText('breadboard1, resistor1')).toHaveCount(0);
  // Side panels fold away and come back.
  await page.getByRole('button', { name: 'Hide parts panel' }).click();
  await expect(palette).toBeHidden();
  await page.getByRole('button', { name: 'Hide inspector panel' }).click();
  await expect(page.getByRole('heading', { name: 'Diagnostics' })).toBeHidden();
  await page.getByRole('button', { name: 'Show parts panel' }).click();
  await page.getByRole('button', { name: 'Show inspector panel' }).click();
  await expect(palette).toBeVisible();
  await expect(page.getByRole('heading', { name: 'Diagnostics' })).toBeVisible();
});

test('zooming past the sharpness threshold keeps parts drawn until the sharper artwork swaps in', async ({ page }) => {
  await page.emulateMedia({ colorScheme: 'light' });
  await open(page, 'blink');
  const box = (await page.getByTestId('circuit').boundingBox())!;
  const [cx, cy] = [box.x + box.width / 2, box.y + box.height / 2];
  // Slow SVG decoding down, so a frame without artwork would last long enough to be seen.
  await page.evaluate(() => {
    const decode = HTMLImageElement.prototype.decode;
    HTMLImageElement.prototype.decode = function () {
      return new Promise((r) => setTimeout(r, 1500)).then(() => decode.call(this));
    };
  });
  const pixel = async (x: number, y: number) => {
    const png = (await page.screenshot({ clip: { x, y, width: 1, height: 1 } })).toString('base64');
    return page.evaluate(async (src) => {
      const img = new Image();
      img.src = `data:image/png;base64,${src}`;
      await img.decode();
      const c = document.createElement('canvas');
      c.width = c.height = 1;
      const ctx = c.getContext('2d')!;
      ctx.drawImage(img, 0, 0);
      return [...ctx.getImageData(0, 0, 1, 1).data.slice(0, 3)];
    }, png);
  };
  await page.mouse.move(cx, cy);
  for (let i = 0; i < 12; i++) {
    await page.mouse.wheel(0, -120);
    await page.waitForTimeout(15);
  }
  // Zoom is about the view centre, world (330,140); the UNO spans x 0…320, so x 290 is on the board and x 350 off it.
  const zoom = Math.min(6, 1.2 * Math.exp(1.44));
  const board: [number, number] = [cx - 40 * zoom, cy];
  const canvas = page.getByTestId('circuit');
  const bg = await pixel(cx + 20 * zoom, cy);
  const far = (a: number[]) => Math.max(...a.map((v, i) => Math.abs(v - bg[i]))) > 24;
  // Sample the board through the 250 ms settle and the slowed decode, then wait for the swap.
  const until = Date.now() + 2000;
  while (Date.now() < until)
    expect(far(await pixel(...board)), 'the board stays drawn while the sharper texture is prepared').toBe(true);
  await expect(canvas).toHaveAttribute('data-raster', '6');
  expect(far(await pixel(...board))).toBe(true);
});

test('the parts palette shows a thumbnail per part and a larger card on hover or focus', async ({ page }) => {
  await open(page, 'blink');
  const uno = page.getByRole('navigation', { name: 'Parts' }).getByRole('button', { name: /UNO R3/ });
  await expect(uno.locator('img.part-thumb')).toHaveAttribute('src', /^data:image\/svg\+xml/);
  await uno.hover();
  const card = page.getByRole('tooltip');
  await expect(card).toContainText('UNO R3');
  await expect(card).toContainText(/\d+ pins/);
  await expect(uno).toHaveAttribute('aria-describedby', 'part-peek');
  await page.mouse.move(600, 400);
  await expect(card).toHaveCount(0);
  await uno.focus();
  await expect(card).toBeVisible();
});

test('the CAD view regenerates a timeline with the web OpenCascade module', async ({ page }) => {
  // CI builds the module (.github/actions/cad-wasm); a local web build may not have it.
  test.skip(!existsSync('dist/cad/cad.wasm'), 'no CAD module in this build (scripts/build-cad-wasm.sh)');
  await page.goto('/');
  await page.getByRole('button', { name: 'CAD', exact: true }).click();
  await page.getByLabel('Open CAD timeline').setInputFiles('../tests/cad-corpus/20-fillet-split-edge.json');
  await expect(page.getByTestId('cad-panel')).toContainText('pad: 7744.5 mm³', { timeout: 30_000 });
  await expect(page.getByRole('alert')).toHaveCount(0);
});

test('the CAD view places an assembly picked with its timelines', async ({ page }) => {
  test.skip(!existsSync('dist/cad/cad.wasm'), 'no CAD module in this build (scripts/build-cad-wasm.sh)');
  await page.goto('/');
  await page.getByRole('button', { name: 'CAD', exact: true }).click();
  const dir = '../tests/cad-assembly/';
  await page.getByLabel('Open CAD timeline').setInputFiles([`${dir}post.json`, `${dir}bracket.json`, `${dir}plate.json`]);
  const panel = page.getByTestId('cad-panel');
  await expect(panel).toContainText('bracket.json');
  await expect(panel).toContainText('base/pad: 12000.0 mm³', { timeout: 30_000 });
  await expect(panel).toContainText('beam/pad: 3000.0 mm³');
});

test('an assembly with a hinge goes to the 3D bench, and undo takes it back', async ({ page }) => {
  test.skip(!existsSync('dist/cad/cad.wasm'), 'no CAD module in this build (scripts/build-cad-wasm.sh)');
  await page.goto('/');
  await page.getByRole('button', { name: 'CAD', exact: true }).click();
  await page.getByLabel('Open CAD timeline').setInputFiles(['../tests/cad-assembly/hinge.json', '../tests/cad-assembly/plate.json']);
  await expect(page.getByTestId('cad-panel')).toContainText('lid/pad: 12000.0 mm³', { timeout: 30_000 });
  await page.getByRole('button', { name: 'Send to 3D bench' }).click();
  const bench = page.getByRole('button', { name: '3D bench', exact: true });
  await expect(bench).toHaveClass(/on/);
  await expect(page.getByRole('alert')).toHaveCount(0);
  await page.getByRole('button', { name: 'Undo' }).click();
  await expect(bench).toHaveCount(0);
});

test('the CAD view asks for the timeline files an assembly names', async ({ page }) => {
  await page.goto('/');
  await page.getByRole('button', { name: 'CAD', exact: true }).click();
  await page.getByLabel('Open CAD timeline').setInputFiles(['../tests/cad-assembly/bracket.json', '../tests/cad-assembly/plate.json']);
  await expect(page.getByRole('alert')).toContainText('post-a: open post.json together with the assembly');
});

test('the CAD view says when the web build has no CAD module', async ({ page }) => {
  await page.route('**/cad/cad.mjs', (r) => r.fulfill({ status: 404 }));
  await page.goto('/');
  await page.getByRole('button', { name: 'CAD', exact: true }).click();
  await page.getByLabel('Open CAD timeline').setInputFiles('../tests/cad-corpus/01-block.json');
  await expect(page.getByTestId('cad-panel')).toContainText('01-block.json');
  await expect(page.getByRole('alert')).toContainText('desktop app runs OpenCascade');
  await expect(page.getByRole('toolbar', { name: 'Edit' })).toHaveCount(0);
  await page.getByRole('button', { name: 'Circuit', exact: true }).click();
  await expect(page.getByTestId('cad-panel')).toHaveCount(0);
});
