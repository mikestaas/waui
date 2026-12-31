// The component desktop (the site's index page, ?demo=desktop): the
// `demo-desktop` component on the windowing side of the `app` world, with
// the windowing host. Each window's content is a demo *component* running in
// its own sandbox, its tree seated in the window's content slot (the
// container whose id is the host handle).
//
// The grid is the component's tree: nine tiles (the cursor-pointer nodes,
// ids 100 and up), each an icon, a label, and a caption. The window count is
// the component's menu-bar node (id 4, under the menu bar, id 2).
//
// The window's chrome is the component's own tree, addressed by the handle
// scheme (crates/demo-desktop): window h+100000, title bar h+200000, close
// h+400000, grip h+500000, content slot h. Handles start at 10000 and grow
// monotonically per page, so a fresh page's first window is 10000.
//
// The suite runs against the component in all three source languages (the
// Rust page, the AssemblyScript one, the WAT one): the host and the demo
// windows are the same on all three, so the whole contract must hold on each.

import { expect, test } from '@playwright/test';

// The desktop page per producer (helpers' desktopPages).
const PAGES = [
  ['/index.html?demo=desktop&producer=rust', 'Rust'],
  ['/index.html?demo=desktop&producer=as', 'AssemblyScript'],
  ['/index.html?demo=desktop&producer=wat', 'WAT'],
];

// The window management and grid contract, for one producer's page.
function defineDesktopTests(url) {
  // This page's producer, as the switcher's producer-picker index.
  const producerIdx = ['rust', 'as', 'wat'].indexOf(
    new URL(url, 'http://localhost').searchParams.get('producer'),
  );
  test.beforeEach(async ({ page }) => {
    await page.goto(url);
    // The boot is async (the demos are pre-compiled, then the component
    // runs); wait for the grid to populate.
    await expect(page.locator('#app [data-id="6"] .waui-cursor-pointer')).toHaveCount(9);
  });

  // The window nodes of handle `h` (the host assigns 10000 to the first
  // window a fresh page opens, then 10001, ...).
  const win = (page, h) => page.locator(`[data-id="${h + 100000}"]`);
  const z = (el) => el.evaluate((el) => Number(el.dataset.z));

  test('renders the nine demo tiles', async ({ page }) => {
    const tiles = page.locator('#app [data-id="6"] .waui-cursor-pointer');
    await expect(tiles).toHaveCount(9);
    // The tile's label and caption are its text children (the icon, when
    // the registry has one, is an img, not a div).
    await expect(tiles.nth(0).locator('div').nth(0)).toHaveText('Counter');
    await expect(tiles.nth(0).locator('div').nth(1)).toHaveText('Rust');
    await expect(tiles.nth(1).locator('div').nth(1)).toHaveText('AssemblyScript');
    await expect(tiles.nth(2).locator('div').nth(1)).toHaveText('WAT');
    await expect(tiles.nth(3).locator('div').nth(0)).toHaveText('Stopwatch');
    await expect(tiles.nth(5).locator('div').nth(1)).toHaveText('WAT');
    await expect(tiles.nth(6).locator('div').nth(0)).toHaveText('Todo');
    await expect(tiles.nth(8).locator('div').nth(1)).toHaveText('WAT');
    await expect(page.locator('[data-id="2"] [data-id="4"]')).toHaveText('0 windows');
  });

  // The menu bar's repo link (id 5: the hosts' handle for it — a keyboard
  // stop). The host owns the opening (a new tab); the component is never
  // told (the WIT), so the link is out of the component's pointer model.
  test('the menu bar carries the repo link', async ({ page }) => {
    const link = page.locator('#app a.waui-link');
    await expect(link).toHaveCount(1);
    await expect(link).toHaveText('GitHub');
    await expect(link).toHaveAttribute('href', 'https://github.com/mikestaas/waui');
    await expect(link).toHaveAttribute('target', '_blank');
    await expect(link).toHaveAttribute('rel', 'noopener');
  });

  // Enter on the focused link opens its URL: a new tab (the host owns the
  // opening), and the component is never told.
  test('enter on the menu bar link opens its URL', async ({ page }) => {
    await page.keyboard.press('Tab'); // the first stop: the menu bar's switcher trigger
    await page.keyboard.press('Tab'); // the help trigger
    await page.keyboard.press('Tab'); // the menu bar's link
    await expect(page.locator('#app a.waui-link')).toBeFocused();
    const [popup] = await Promise.all([page.waitForEvent('popup'), page.keyboard.press('Enter')]);
    expect(popup.url()).toContain('github.com/mikestaas/waui');
  });

  // The switcher trigger (id 8): a clickable container in the menu bar.
  // Clicking it opens the switcher dialog (id 30): a title, three pickers
  // (the host, the producer, and the demo, each under its label), and an
  // apply button. The host draws its own close mark in the panel's top-right
  // corner.
  test('the switcher trigger opens the dialog; the host close mark closes it', async ({ page }) => {
    await expect(page.locator('#app [data-id="8"]')).toHaveText('switch demo');
    await page.locator('#app [data-id="8"]').click();
    const dialog = page.locator('#app .waui-dialog');
    await expect(dialog).toHaveCount(1);
    // The title (accent, large) and the three picker labels (dim, small), in
    // the dialog's child order.
    const labels = dialog.locator('.waui-text');
    await expect(labels).toHaveCount(4);
    await expect(labels.nth(0)).toHaveText('switch demo');
    await expect(labels.nth(1)).toHaveText('host');
    await expect(labels.nth(2)).toHaveText('producer');
    await expect(labels.nth(3)).toHaveText('demo');
    // The pickers' initial values: the current host (web, 0), this producer,
    // and the current demo (desktop, 3).
    await expect(dialog.locator('select[data-id="31"]')).toHaveValue('0');
    await expect(dialog.locator('select[data-id="32"]')).toHaveValue(String(producerIdx));
    await expect(dialog.locator('select[data-id="33"]')).toHaveValue('3');
    // The host's close mark (a ✕, host chrome): it carries the dialog's id,
    // so pressing it delivers on-click on the dialog, which closes it.
    await expect(dialog.locator('.waui-dialog-close')).toHaveText('\u2715');
    await dialog.locator('.waui-dialog-close').click();
    await expect(page.locator('#app .waui-dialog')).toHaveCount(0);
  });

  // Selecting a picker updates that picker only; the apply button (34) calls
  // navigate with the three current values (the WIT's host, demo, producer
  // order), and the web host reloads the page to the chosen demo and producer.
  test('a switcher apply click navigates the page', async ({ page }) => {
    await page.locator('#app [data-id="8"]').click();
    const demo = page.locator('#app .waui-dialog select[data-id="33"]');
    await demo.selectOption({ index: 0 }); // counter
    // The selection updates the picker; the dialog stays open. The apply
    // button performs the navigation.
    await page.locator('#app [data-id="34"]').click();
    await page.waitForURL(/demo=counter&producer=/);
    // The reloaded page is the counter demo (its readout, at zero).
    await expect(page.locator('[data-id="3"]')).toHaveText('0');
  });

  test('double-click opens a window with the embedded demo', async ({ page }) => {
    await page.locator('#app [data-id="6"] .waui-cursor-pointer').nth(0).dblclick(); // Counter, Rust
    const w = win(page, 10000);
    await expect(w).toHaveCount(1);
    // The title bar's label (the entry's label, an id-less text node; the
    // leading spacer is the first div).
    await expect(w.locator('[data-id="210000"] div').nth(1)).toHaveText('Counter');
    // The demo runs in place: the counter's readout (id 3) reads "0".
    await expect(w.locator('[data-id="10000"] [data-id="3"]')).toHaveText('0');
    await expect(page.locator('[data-id="2"] [data-id="4"]')).toHaveText('1 window');
  });

  test('the embedded demo is interactive', async ({ page }) => {
    await page.locator('#app [data-id="6"] .waui-cursor-pointer').nth(0).dblclick(); // Counter, Rust
    const w = win(page, 10000);
    const display = w.locator('[data-id="10000"] [data-id="3"]');
    await expect(display).toHaveText('0');
    // The "+" button (id 2) in the content slot (id 10000).
    const plus = w.locator('[data-id="10000"] button[data-id="2"]');
    await plus.click();
    await expect(display).toHaveText('1');
    await plus.click();
    await expect(display).toHaveText('2');
  });

  test('typing in the embedded todo keeps the input focused', async ({ page }) => {
    await page.locator('#app [data-id="6"] .waui-cursor-pointer').nth(6).dblclick(); // Todo, Rust
    const w = win(page, 10000);
    const input = w.locator('[data-id="10000"] input[data-id="13"]');
    await input.click();
    await input.type('buy coffee');
    // A content-only change restyles in place: the element is not replaced, so
    // focus and caret survive every keystroke.
    await expect(input).toBeFocused();
    await expect(input).toHaveValue('buy coffee');
  });

  test('windows raise on click', async ({ page }) => {
    const tiles = page.locator('#app [data-id="6"] .waui-cursor-pointer');
    await tiles.nth(0).dblclick(); // counter
    await tiles.nth(3).dblclick(); // stopwatch
    await expect(page.locator('[data-id="2"] [data-id="4"]')).toHaveText('2 windows');
    const counter = win(page, 10000);
    const stop = win(page, 10001);
    expect(await z(stop)).toBeGreaterThan(await z(counter));
    // A click on the counter's title bar raises it above the stopwatch.
    await counter.locator('[data-id="210000"]').click();
    expect(await z(counter)).toBeGreaterThan(await z(stop));
  });

  // A press on a node inside the window's content (not its chrome) also
  // raises it: the host reports the press to the main app with the slot's id
  // (the handle), and the component raises its window.
  test('windows raise on a press in their content', async ({ page }) => {
    const tiles = page.locator('#app [data-id="6"] .waui-cursor-pointer');
    await tiles.nth(0).dblclick(); // counter
    await tiles.nth(3).dblclick(); // stopwatch
    await expect(page.locator('[data-id="2"] [data-id="4"]')).toHaveText('2 windows');
    const counter = win(page, 10000);
    const stop = win(page, 10001);
    // The stopwatch cascades over the counter, so the counter's content is
    // occluded (a click there would land on the stopwatch). Drag the
    // stopwatch clear; its title-bar press keeps it in front, and the counter
    // is behind with its content exposed.
    const bar = await stop.locator('[data-id="210001"]').boundingBox();
    await page.mouse.move(bar.x + bar.width / 2, bar.y + bar.height / 2);
    await page.mouse.down();
    await page.mouse.move(bar.x + bar.width / 2 + 360, bar.y + bar.height / 2 + 40, {
      steps: 8,
    });
    await page.mouse.up();
    expect(await z(stop)).toBeGreaterThan(await z(counter));
    // A press on the counter's content (its "+" button, a node inside the
    // window) raises it above the stopwatch.
    await counter.locator('[data-id="10000"] button[data-id="2"]').click();
    expect(await z(counter)).toBeGreaterThan(await z(stop));
  });

  // The window-switching chords: control+alt+tab drops the frontmost below
  // the rest, control+alt+shift+tab raises the backmost to the front, so the
  // two cycle the windows. A key on the wallpaper (not a window's content)
  // reaches the component.
  test('control+alt+tab cycles the windows', async ({ page }) => {
    const tiles = page.locator('#app [data-id="6"] .waui-cursor-pointer');
    await tiles.nth(0).dblclick(); // counter
    await tiles.nth(3).dblclick(); // stopwatch
    await expect(page.locator('[data-id="2"] [data-id="4"]')).toHaveText('2 windows');
    const counter = win(page, 10000);
    const stop = win(page, 10001);
    expect(await z(stop)).toBeGreaterThan(await z(counter));
    // Focus the wallpaper so the chord reaches the component, not a window.
    await page.locator('body').click({ position: { x: 1200, y: 650 } });
    // Forward: the frontmost (stopwatch) drops below the counter.
    await page.keyboard.press('Control+Alt+Tab');
    expect(await z(counter)).toBeGreaterThan(await z(stop));
    // Reverse: the backmost (stopwatch) rises back to the front.
    await page.keyboard.press('Control+Alt+Shift+Tab');
    expect(await z(stop)).toBeGreaterThan(await z(counter));
  });

  test('close marker and Escape close windows', async ({ page }) => {
    const tiles = page.locator('#app [data-id="6"] .waui-cursor-pointer');
    await tiles.nth(0).dblclick();
    await tiles.nth(3).dblclick();
    await expect(page.locator('[data-id="2"] [data-id="4"]')).toHaveText('2 windows');

    // The frontmost (last opened) closes by its marker.
    await win(page, 10001).locator('[data-id="410001"]').click();
    await expect(page.locator('[data-id="2"] [data-id="4"]')).toHaveText('1 window');

    // Escape closes the frontmost. Focus the wallpaper first (a key pressed
    // while a window's content has focus would go to the demo).
    await page.locator('body').click({ position: { x: 1200, y: 650 } });
    await page.keyboard.press('Escape');
    await expect(page.locator('[data-id="2"] [data-id="4"]')).toHaveText('0 windows');
  });

  // The help trigger (id 9) opens the dialog (id 10); the host's close mark
  // and the backdrop (10) both close it.
  test('the help trigger opens the dialog; the close mark and the backdrop close it', async ({
    page,
  }) => {
    await page.locator('#app [data-id="9"]').click();
    const dialog = page.locator('#app .waui-dialog');
    await expect(dialog).toHaveCount(1);
    await expect(dialog.locator('.waui-dialog-close')).toHaveText('\u2715');
    await dialog.locator('.waui-dialog-close').click();
    await expect(page.locator('#app .waui-dialog')).toHaveCount(0);
    // Reopen, then close by the backdrop (a click on the dimmed area).
    await page.locator('#app [data-id="9"]').click();
    await expect(page.locator('#app .waui-dialog')).toHaveCount(1);
    await page.locator('#app .waui-dialog').click({ position: { x: 5, y: 5 } });
    await expect(page.locator('#app .waui-dialog')).toHaveCount(0);
  });

  // Escape while the dialog is open closes the dialog, not the frontmost
  // window: the dialog eats the key.
  test('escape closes the help dialog, not the frontmost window', async ({ page }) => {
    await page.locator('#app [data-id="6"] .waui-cursor-pointer').nth(0).dblclick();
    await expect(page.locator('[data-id="2"] [data-id="4"]')).toHaveText('1 window');
    await page.locator('#app [data-id="9"]').click();
    await expect(page.locator('#app .waui-dialog')).toHaveCount(1);
    await page.keyboard.press('Escape');
    await expect(page.locator('#app .waui-dialog')).toHaveCount(0);
    // The window survives: the dialog took the Escape.
    await expect(page.locator('[data-id="2"] [data-id="4"]')).toHaveText('1 window');
    // With the dialog closed, Escape is the window manager's again.
    await page.locator('body').click({ position: { x: 1200, y: 650 } });
    await page.keyboard.press('Escape');
    await expect(page.locator('[data-id="2"] [data-id="4"]')).toHaveText('0 windows');
  });

  // The keyboard tab stops: the switcher trigger, the help trigger, the menu
  // bar's link, then the grid's tiles (the cursor-pointer nodes).
  test('tab focuses the tiles in order, and shift+tab goes back', async ({ page }) => {
    const tiles = page.locator('#app [data-id="6"] .waui-cursor-pointer');
    const trigger = page.locator('#app [data-id="8"]');
    const help = page.locator('#app [data-id="9"]');
    const link = page.locator('#app a.waui-link');
    await page.keyboard.press('Tab'); // the menu bar's switcher trigger
    await expect(trigger).toBeFocused();
    await page.keyboard.press('Tab'); // the help trigger
    await expect(help).toBeFocused();
    await page.keyboard.press('Tab'); // the menu bar's link
    await expect(link).toBeFocused();
    await page.keyboard.press('Tab'); // the first tile
    await expect(tiles.nth(0)).toBeFocused();
    await page.keyboard.press('Tab'); // the second
    await expect(tiles.nth(1)).toBeFocused();
    await page.keyboard.press('Shift+Tab'); // back to the first tile
    await expect(tiles.nth(0)).toBeFocused();
    await page.keyboard.press('Shift+Tab'); // back to the menu bar's link
    await expect(link).toBeFocused();
    await page.keyboard.press('Shift+Tab'); // back to the help trigger
    await expect(help).toBeFocused();
    await page.keyboard.press('Shift+Tab'); // back to the switcher trigger
    await expect(trigger).toBeFocused();
    // A tab is focus movement, not a window raise.
    await page.keyboard.press('Tab');
    await expect(page.locator('[data-id="2"] [data-id="4"]')).toHaveText('0 windows');
  });

  test('enter on a focused tile opens its window', async ({ page }) => {
    const tiles = page.locator('#app [data-id="6"] .waui-cursor-pointer');
    await page.keyboard.press('Tab'); // the menu bar's switcher trigger
    await expect(page.locator('#app [data-id="8"]')).toBeFocused();
    await page.keyboard.press('Tab'); // the help trigger
    await page.keyboard.press('Tab'); // the menu bar's link
    await page.keyboard.press('Tab'); // the first tile (counter)
    await expect(tiles.nth(0)).toBeFocused();
    await page.keyboard.press('Enter');
    const w = win(page, 10000);
    await expect(w).toHaveCount(1);
    await expect(page.locator('[data-id="2"] [data-id="4"]')).toHaveText('1 window');
    // Focus moved into the opened window's first focusable (the counter's
    // "+" button), so the keyboard user is inside it.
    await expect(w.locator('[data-id="10000"] button[data-id="2"]')).toBeFocused();
  });

  test('space on a focused tile opens its window', async ({ page }) => {
    const tiles = page.locator('#app [data-id="6"] .waui-cursor-pointer');
    await page.keyboard.press('Tab'); // the menu bar's switcher trigger
    await page.keyboard.press('Tab'); // the help trigger
    await page.keyboard.press('Tab'); // the menu bar's link
    await page.keyboard.press('Tab'); // the first tile (counter)
    await expect(tiles.nth(0)).toBeFocused();
    await page.keyboard.press('Space');
    await expect(win(page, 10000)).toHaveCount(1);
    await expect(page.locator('[data-id="2"] [data-id="4"]')).toHaveText('1 window');
  });

  // The window's close marker is a stop (a cursor-pointer node in a window):
  // enter/space on it is a single click (a close), not a tile's
  // double-activation.
  test('tab moves among the window stops; enter on the close marker closes it', async ({
    page,
  }) => {
    const tiles = page.locator('#app [data-id="6"] .waui-cursor-pointer');
    await page.keyboard.press('Tab'); // the menu bar's switcher trigger
    await page.keyboard.press('Tab'); // the help trigger
    await page.keyboard.press('Tab'); // the menu bar's link
    await page.keyboard.press('Tab'); // the first tile (counter)
    await expect(tiles.nth(0)).toBeFocused();
    await page.keyboard.press('Enter'); // open
    const w = win(page, 10000);
    await expect(w).toHaveCount(1);
    // Focus jumped into the window's first content stop (the counter's "+":
    // the shared title line is omitted in a window, so no link precedes it).
    await expect(w.locator('[data-id="10000"] button[data-id="2"]')).toBeFocused();
    // Shift+tab moves it to the close marker (window chrome); tab moves it
    // back into the content.
    await page.keyboard.press('Shift+Tab');
    await expect(w.locator('[data-id="410000"]')).toBeFocused();
    await page.keyboard.press('Tab');
    await expect(w.locator('[data-id="10000"] button[data-id="2"]')).toBeFocused();
    // Enter on the close marker closes the window.
    await page.keyboard.press('Shift+Tab');
    await page.keyboard.press('Enter');
    await expect(w).toHaveCount(0);
    await expect(page.locator('[data-id="2"] [data-id="4"]')).toHaveText('0 windows');
    // The ring re-seats on the opener (the tile focused when the window
    // opened), not the start of the main ring.
    await expect(tiles.nth(0)).toBeFocused();
  });

  // Closing a window re-seats the tab ring on the opener (the specific stop
  // focused when the window opened), not the start of the main ring.
  test('close re-seats the ring on the opener', async ({ page }) => {
    const tiles = page.locator('#app [data-id="6"] .waui-cursor-pointer');
    await page.keyboard.press('Tab'); // the menu bar's switcher trigger
    await page.keyboard.press('Tab'); // the help trigger
    await page.keyboard.press('Tab'); // the menu bar's link
    await expect(page.locator('#app a.waui-link')).toBeFocused();
    await page.keyboard.press('Tab'); // the first tile (counter)
    await expect(tiles.nth(0)).toBeFocused();
    await page.keyboard.press('Enter'); // open
    const w = win(page, 10000);
    await expect(w).toHaveCount(1);
    // Focus is inside the window.
    await expect(w.locator('[data-id="10000"] button[data-id="2"]')).toBeFocused();
    // Close via the close marker (a click).
    await w.locator('[data-id="410000"]').click();
    await expect(w).toHaveCount(0);
    // The ring re-seats on the opener (the tile), not the menu bar.
    await expect(tiles.nth(0)).toBeFocused();
  });

  // The tab ring is contained to a window: tabbing from its last stop wraps
  // to its first (and shift+tab the reverse), never falling through to the
  // main app. The counter's window stops, in DOM order: the title bar, the
  // close marker, the "+" button, the "-" button, the grip (the shared
  // title line is omitted in a window, so there is no link stop).
  test('the tab ring is contained to a window', async ({ page }) => {
    await page.keyboard.press('Tab'); // the menu bar's switcher trigger
    await page.keyboard.press('Tab'); // the help trigger
    await page.keyboard.press('Tab'); // the menu bar's link
    await page.keyboard.press('Tab'); // the first tile (counter)
    await page.keyboard.press('Enter'); // open; focus lands on the "+" button
    const w = win(page, 10000);
    await expect(w).toHaveCount(1);
    await expect(w.locator('[data-id="10000"] button[data-id="2"]')).toBeFocused();
    // Tab to the "-" button, then to the window's last stop (the grip).
    await page.keyboard.press('Tab');
    await expect(w.locator('[data-id="10000"] button[data-id="4"]')).toBeFocused();
    await page.keyboard.press('Tab');
    await expect(w.locator('[data-id="510000"]')).toBeFocused();
    // Tab wraps to the window's first stop (the title bar), not the main app:
    // the ring is contained to the window.
    await page.keyboard.press('Tab');
    await expect(w.locator('[data-id="210000"]')).toBeFocused();
    // Shift+tab wraps back to the window's last stop (the grip).
    await page.keyboard.press('Shift+Tab');
    await expect(w.locator('[data-id="510000"]')).toBeFocused();
    // The window is still open: the ring never left it.
    await expect(page.locator('[data-id="2"] [data-id="4"]')).toHaveText('1 window');
  });

  // A modal dialog's content contains the ring: with the dialog open, a tab
  // from a main-app stop jumps into it (the dialog traps the ring), and it
  // wraps in place (its single stop) rather than escaping to the main app.
  test('the tab ring is contained to the help dialog', async ({ page }) => {
    // Open the dialog from the help trigger (a main-app stop); focus stays on
    // the trigger.
    await page.locator('#app [data-id="9"]').click();
    await expect(page.locator('#app .waui-dialog')).toHaveCount(1);
    // A tab jumps into the dialog (the host's close mark), not to the next
    // main stop: the dialog is modal and traps the ring.
    await page.keyboard.press('Tab');
    await expect(page.locator('#app .waui-dialog .waui-dialog-close')).toBeFocused();
    // The dialog's single stop wraps to itself, forward and back: the ring
    // stays in the dialog.
    await page.keyboard.press('Tab');
    await expect(page.locator('#app .waui-dialog .waui-dialog-close')).toBeFocused();
    await page.keyboard.press('Shift+Tab');
    await expect(page.locator('#app .waui-dialog .waui-dialog-close')).toBeFocused();
  });

  // Selecting a tile (a click) seats the tab ring on it: with a window open
  // (a separate context), the click moves the ring to the tile (the main
  // context), and tabbing continues among the main stops, wrapping at the
  // ends rather than falling into the window.
  test('a click on a tile seats the ring; the main ring wraps among the main stops, not into an open window', async ({
    page,
  }) => {
    const tiles = page.locator('#app [data-id="6"] .waui-cursor-pointer');
    await tiles.nth(0).dblclick(); // counter
    await expect(page.locator('[data-id="2"] [data-id="4"]')).toHaveText('1 window');
    // Click the last tile (a main-app stop): the click seats the ring on it,
    // and the window is a separate context.
    await tiles.nth(8).click();
    await expect(tiles.nth(8)).toBeFocused();
    // Tab wraps to the first main stop (the menu bar's switcher trigger), not
    // into the window's close marker. Scoped to the menu bar: the open
    // window's title line reuses the main app's node ids, and strict mode
    // would refuse to say which is focused.
    await page.keyboard.press('Tab');
    await expect(page.locator('#app [data-id="2"] [data-id="8"]')).toBeFocused();
    // Shift+tab from the first main stop wraps to the last tile.
    await page.keyboard.press('Shift+Tab');
    await expect(tiles.nth(8)).toBeFocused();
  });

  test('escape from a tile closes the frontmost window', async ({ page }) => {
    const tiles = page.locator('#app [data-id="6"] .waui-cursor-pointer');
    await tiles.nth(0).dblclick();
    await tiles.nth(3).dblclick();
    await expect(page.locator('[data-id="2"] [data-id="4"]')).toHaveText('2 windows');
    // A focused tile is a tab stop; Escape is the component's key (a window
    // manager closes its frontmost), not the ring's, so it is forwarded.
    await tiles.nth(0).focus();
    await expect(tiles.nth(0)).toBeFocused();
    await page.keyboard.press('Escape');
    await expect(page.locator('[data-id="2"] [data-id="4"]')).toHaveText('1 window');
  });

  test('drag moves the window', async ({ page }) => {
    await page.locator('#app [data-id="6"] .waui-cursor-pointer').nth(0).dblclick();
    const w = win(page, 10000);
    const before = await w.boundingBox();
    const bar = await w.locator('[data-id="210000"]').boundingBox();
    await page.mouse.move(bar.x + bar.width / 2, bar.y + bar.height / 2);
    await page.mouse.down();
    await page.mouse.move(bar.x + bar.width / 2 + 80, bar.y + bar.height / 2 + 50, {
      steps: 8,
    });
    await page.mouse.up();
    const after = await w.boundingBox();
    expect(Math.abs(after.x - before.x - 80)).toBeLessThan(1);
    expect(Math.abs(after.y - before.y - 50)).toBeLessThan(1);
  });

  test('the grip resizes, clamped to a minimum', async ({ page }) => {
    await page.locator('#app [data-id="6"] .waui-cursor-pointer').nth(0).dblclick(); // 300x380
    const w = win(page, 10000);
    const size = () => w.evaluate((el) => [el.offsetWidth, el.offsetHeight]);

    // Grow.
    let grip = await w.locator('[data-id="510000"]').boundingBox();
    await page.mouse.move(grip.x + grip.width / 2, grip.y + grip.height / 2);
    await page.mouse.down();
    await page.mouse.move(grip.x + grip.width / 2 + 100, grip.y + grip.height / 2 + 80, {
      steps: 8,
    });
    await page.mouse.up();
    expect(await size()).toEqual([400, 460]);

    // Shrink past the minimum: clamps to 220x260.
    grip = await w.locator('[data-id="510000"]').boundingBox();
    await page.mouse.move(grip.x + grip.width / 2, grip.y + grip.height / 2);
    await page.mouse.down();
    await page.mouse.move(grip.x + grip.width / 2 - 1000, grip.y + grip.height / 2 - 1000, {
      steps: 8,
    });
    await page.mouse.up();
    expect(await size()).toEqual([220, 260]);
  });

  // Arrows move and resize a window from its chrome (a keyboard mirror of the
  // pointer drag): on the grip they resize it, on the title bar they move it.
  // The step is 8, 32 with shift. The window's geometry is the component's own
  // (its positioned container's dataset), so the assertion reads the contract,
  // not pixels.
  test('arrows move and resize a window from its chrome', async ({ page }) => {
    const tiles = page.locator('#app [data-id="6"] .waui-cursor-pointer');
    await page.keyboard.press('Tab'); // the menu bar's switcher trigger
    await page.keyboard.press('Tab'); // the help trigger
    await page.keyboard.press('Tab'); // the menu bar's link
    await page.keyboard.press('Tab'); // the first tile (counter)
    await page.keyboard.press('Enter'); // open; focus lands on the "+" button
    const w = win(page, 10000);
    await expect(w).toHaveCount(1);
    const geom = () =>
      w.evaluate((el) => [el.dataset.x, el.dataset.y, el.dataset.w, el.dataset.h].map(Number));
    const [x0, y0, w0, h0] = await geom();
    // Tab to the "-" button, then to the grip (the window's last stop).
    await page.keyboard.press('Tab');
    await expect(w.locator('[data-id="10000"] button[data-id="4"]')).toBeFocused();
    await page.keyboard.press('Tab'); // the grip
    await expect(w.locator('[data-id="510000"]')).toBeFocused();
    // Arrow-right grows the window by the fine step (8).
    await page.keyboard.press('ArrowRight');
    await expect.poll(geom).toEqual([x0, y0, w0 + 8, h0]);
    // Shift+arrow-right grows it by the coarse step (32).
    await page.keyboard.press('Shift+ArrowRight');
    await expect.poll(geom).toEqual([x0, y0, w0 + 40, h0]);
    // Tab wraps to the title bar (the window's first stop); arrow-left moves it.
    await page.keyboard.press('Tab');
    await expect(w.locator('[data-id="210000"]')).toBeFocused();
    await page.keyboard.press('ArrowLeft');
    await expect.poll(geom).toEqual([x0 - 8, y0, w0 + 40, h0]);
  });
}

for (const [url, producer] of PAGES) {
  test.describe(`component desktop (${producer})`, () => defineDesktopTests(url));
}
