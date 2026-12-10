// The desktop on a touch screen (the site's index page, ?demo=desktop): the
// tiles are pressable. A tap selects a tile (its ring); two taps open its
// entry (the host synthesizes the double-click from the pointer model). A
// press shows the host's affordance, dropped on release; a cancelled press
// (a scroll the browser takes over) ends the press without an activation.
//
// The host's touch handling is producer-independent (web/app.js), so the
// contract holds on each producer's page. The context is mobile-emulated and
// touch-enabled: the viewport meta (web/index.html) is honored, so the layout
// viewport is the device width.

import { expect, test } from '@playwright/test';

// A phone-like viewport, touch-enabled, mobile-emulated.
const MOBILE = { viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true };

const PAGES = [
  ['/index.html?demo=desktop&producer=rust', 'Rust'],
  ['/index.html?demo=desktop&producer=as', 'AssemblyScript'],
  ['/index.html?demo=desktop&producer=wat', 'WAT'],
];

function defineMobileTests(url) {
  test.use(MOBILE);

  test.beforeEach(async ({ page }) => {
    await page.goto(url);
    // The boot is async (the demos are pre-compiled, then the component
    // runs); wait for the grid to populate.
    await expect(page.locator('#app [data-id="6"] .waui-cursor-pointer')).toHaveCount(9);
  });

  // The window count (the component's menu-bar node, id 4, under the menu
  // bar, id 2: a panel's tree can carry the same id, so scope to the bar).
  const windowCount = (page) => page.locator('[data-id="2"] [data-id="4"]');
  // The tile's center, in the page's coordinate space.
  const center = async (page, tile) => {
    const b = await tile.boundingBox();
    return { x: b.x + b.width / 2, y: b.y + b.height / 2 };
  };

  test('a tap selects a tile', async ({ page }) => {
    const tile = page.locator('#app [data-id="6"] .waui-cursor-pointer').nth(0);
    await tile.tap();
    await expect(tile).toHaveClass(/waui-border-ring/);
    await expect(windowCount(page)).toHaveText('0 windows');
  });

  test('two taps open a window', async ({ page }) => {
    const tile = page.locator('#app [data-id="6"] .waui-cursor-pointer').nth(0);
    await tile.tap();
    await tile.tap();
    await expect(windowCount(page)).toHaveText('1 window');
  });

  // The host's press affordance: a pointer node fills while pressed and
  // clears on release. Dispatched directly, so the press is in progress when
  // asserted (a real tap would release too fast to catch).
  test('a press shows the affordance and a release drops it', async ({ page }) => {
    const tile = page.locator('#app [data-id="6"] .waui-cursor-pointer').nth(0);
    const { x, y } = await center(page, tile);
    const fire = (type) =>
      page.evaluate(
        ([x, y, type]) => {
          const el = document.elementFromPoint(x, y)?.closest('[data-id].waui-cursor-pointer');
          if (!el) throw new Error('no tile at the point');
          el.dispatchEvent(
            new PointerEvent(type, { bubbles: true, clientX: x, clientY: y, button: 0 }),
          );
        },
        [x, y, type],
      );
    await fire('pointerdown');
    await expect(tile).toHaveClass(/waui-pressed/);
    await fire('pointerup');
    await expect(tile).not.toHaveClass(/waui-pressed/);
  });

  // A gesture the browser takes over (a scroll) fires pointercancel: the host
  // ends the press but synthesizes no click, so no selection and no window.
  test('a cancelled press ends the press without an activation', async ({ page }) => {
    const tile = page.locator('#app [data-id="6"] .waui-cursor-pointer').nth(0);
    const { x, y } = await center(page, tile);
    await page.evaluate(
      ([x, y]) => {
        const el = document.elementFromPoint(x, y)?.closest('[data-id].waui-cursor-pointer');
        if (!el) throw new Error('no tile at the point');
        el.dispatchEvent(
          new PointerEvent('pointerdown', { bubbles: true, clientX: x, clientY: y, button: 0 }),
        );
        el.dispatchEvent(
          new PointerEvent('pointercancel', { bubbles: true, clientX: x, clientY: y }),
        );
      },
      [x, y],
    );
    await expect(windowCount(page)).toHaveText('0 windows');
    await expect(page.locator('#app .waui-border-ring')).toHaveCount(0);
  });
}

for (const [url, producer] of PAGES) {
  test.describe(`component desktop, touch (${producer})`, () => defineMobileTests(url));
}
