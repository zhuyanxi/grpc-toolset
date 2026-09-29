import { expect, test } from '@playwright/test';
import { gzipSync } from 'node:zlib';

const VIEWPORTS = [1440, 1018, 390];

async function expectNoHorizontalOverflow(page, width) {
  await page.setViewportSize({ width, height: 900 });
  await expect.poll(async () => page.evaluate(() => (
    document.body.scrollWidth <= document.documentElement.clientWidth
  ))).toBe(true);
}

async function submitWithShortcut(locator) {
  await locator.press('ControlOrMeta+Enter');
}

function grpcFrame(payload, compressed) {
  const header = Buffer.alloc(5);
  header[0] = compressed ? 1 : 0;
  header.writeUInt32BE(payload.length, 1);
  return Buffer.concat([header, payload]);
}

function toHex(bytes) {
  return [...bytes].map((byte) => byte.toString(16).padStart(2, '0')).join(' ');
}

test.describe('GTS-301 core browser regressions', () => {
  test('keeps navigation discoverable and pages within target viewports', async ({ page }) => {
    await page.goto('/?lang=en');
    await expect(page.locator('.task-card')).toHaveCount(2);

    for (const width of VIEWPORTS) {
      await expectNoHorizontalOverflow(page, width);
      if (width === 390) {
        const menu = page.locator('.nav-menu-toggle');
        await expect(menu).toBeVisible();
        await expect(menu).toHaveAttribute('aria-expanded', 'false');
        await page.keyboard.press('Tab');
        await expect(menu).toBeFocused();
        await expect.poll(async () => menu.evaluate((element) => (
          getComputedStyle(element).outlineStyle
        ))).not.toBe('none');
        await menu.click();
        await expect(menu).toHaveAttribute('aria-expanded', 'true');
        await expect(page.locator('#primary-nav')).toHaveClass(/is-open/);
        await menu.press('Escape');
        await expect(menu).toHaveAttribute('aria-expanded', 'false');
        await expect(page.locator('#primary-nav')).not.toHaveClass(/is-open/);
      } else {
        await expect(page.locator('.nav')).toBeVisible();
        await expect(page.locator('.nav-menu-toggle')).toBeHidden();
      }
    }
  });

  test('covers wire success, errors, copy feedback, and keyboard submission', async ({
    context,
    page,
  }) => {
    await context.grantPermissions(['clipboard-read', 'clipboard-write'], {
      origin: 'http://127.0.0.1:1234',
    });
    await page.goto('/wire?lang=en&example=1');
    await expect(page.locator('#wire-result-content .result-state')).toContainText('Decode complete');
    await expect(page.locator('#wire-result-content')).toHaveAttribute('aria-live', 'polite');
    await expect(page.locator('#wire-input')).toHaveAttribute(
      'aria-describedby',
      /wire-result-content/,
    );

    await page.locator('#wire-input').fill('zz');
    await page.getByRole('button', { name: 'Decode payload' }).click();
    await expect(page.locator('#wire-result-content [role="alert"]')).toBeVisible();
    await expect(page.getByText('Submitting…')).toHaveCount(0);

    await page.locator('#wire-input').fill('0a 05 68 65 6c 6c 6f');
    await submitWithShortcut(page.locator('#wire-input'));
    await expect(page.locator('#wire-result-content .result-state')).toContainText('Decode complete');
    await expect(page.getByText('Submitting…')).toHaveCount(0);

    const base64 = page.locator('#wire-base64');
    await page.locator('[data-copy-target="wire-base64"]').click();
    await expect(page.locator('#wire-base64-copy-status')).toHaveText('Copied');
    await expect.poll(async () => page.evaluate(() => navigator.clipboard.readText()))
      .toBe(await base64.textContent());

    await page.evaluate(() => {
      Object.defineProperty(navigator, 'clipboard', {
        configurable: true,
        value: { writeText: async () => { throw new Error('permission denied'); } },
      });
    });
    await page.locator('[data-copy-target="wire-raw-bytes"]').click();
    await expect(page.locator('#wire-raw-bytes-copy-status')).toHaveText('Copy failed');

    const resultState = await page.locator('#wire-result-content .result-state').textContent();
    await page.locator('#wire-input').press('Enter');
    await expect(page.locator('#wire-input')).toHaveValue(/\n/);
    await expect(page.locator('#wire-result-content .result-state')).toHaveText(resultState);

    await page.goto('/wire?lang=zh&example=1');
    await page.locator('#wire-input').fill('0a 05 68 65 6c 6c 6f');
    await page.getByRole('button', { name: '解析载荷' }).click();
    await expect(page.locator('#wire-result-content .result-state')).toContainText('解析完成');
    await expect(page.getByText('正在提交…')).toHaveCount(0);
  });

  test('decompresses gzip frames only after explicit selection', async ({ page }) => {
    const message = Buffer.from([0x0a, 0x05, 0x68, 0x65, 0x6c, 0x6c, 0x6f]);
    const compressedFrame = grpcFrame(gzipSync(message), true);
    const identityFrame = grpcFrame(message, false);
    const input = toHex(Buffer.concat([compressedFrame, identityFrame]));

    await page.goto('/wire?lang=en');
    await page.locator('#wire-frame').selectOption('framed');
    await page.locator('#wire-input').fill(input);
    await page.getByRole('button', { name: 'Decode payload' }).click();

    const frames = page.locator('#wire-result-content .frame-block');
    await expect(frames).toHaveCount(2);
    await expect(frames.nth(0).getByRole('alert')).toContainText('select gzip');
    await expect(frames.nth(0)).not.toContainText('hello');
    await expect(frames.nth(1)).toContainText('hello');

    await page.locator('#wire-compression').selectOption('gzip');
    await expect(frames.nth(0)).toContainText('gzip decompressed');
    await expect(frames.nth(0)).toContainText('hello');
    await expect(frames.nth(1)).toContainText('hello');

    await page.goto('/wire?lang=zh');
    await page.locator('#wire-compression').selectOption('gzip');
    await page.locator('#wire-input').fill(toHex(compressedFrame));
    await page.getByRole('button', { name: '解析载荷' }).click();
    await expect(page.locator('#wire-result-content')).toContainText('gzip 解压完成');
    await expect(page.locator('#wire-result-content')).toContainText('hello');

    await expectNoHorizontalOverflow(page, 390);
  });

  test('covers schema apply, decode, encode, ARIA errors, and copy outputs', async ({
    context,
    page,
  }) => {
    await context.grantPermissions(['clipboard-read', 'clipboard-write'], {
      origin: 'http://127.0.0.1:1234',
    });
    await page.goto('/schema?lang=en');
    await expect(page.locator('#schema-apply-result')).toContainText('Schema applied');
    await expect(page.locator('#schema-apply-result')).toHaveAttribute('aria-live', 'polite');
    await expect(page.locator('#schema-decode-result .result-state')).toContainText('Deserialization complete');
    await expect(page.locator('#schema-src')).toHaveAttribute(
      'aria-describedby',
      /schema-apply-result/,
    );

    const originalProto = await page.locator('#schema-src').inputValue();
    await page.locator('#schema-src').fill('syntax = "proto3"; message Broken {');
    await submitWithShortcut(page.locator('#schema-src'));
    await expect(page.locator('#schema-src')).toHaveAttribute('aria-invalid', 'true');
    await expect(page.locator('#schema-apply-result [role="alert"]')).toBeVisible();

    await page.locator('#schema-src').fill(originalProto);
    await submitWithShortcut(page.locator('#schema-src'));
    await expect(page.locator('#schema-apply-result')).toContainText('Schema applied');

    await page.locator('#schema-payload').fill('0a 05 68 65 6c 6c 6f');
    await submitWithShortcut(page.locator('#schema-payload'));
    await expect(page.locator('#schema-decode-result .result-state')).toContainText('Deserialization complete');
    await expect(page.locator('#schema-decode-json')).toContainText('hello');
    await expect(page.getByText('Deserializing…')).toHaveCount(0);

    await page.locator('#schema-json').fill('{"message":"encoded"}');
    await submitWithShortcut(page.locator('#schema-json'));
    await expect(page.locator('#schema-encode-result .result-state')).toContainText('Serialization complete');
    await expect(page.locator('#schema-encode-hex')).not.toBeEmpty();
    await expect(page.locator('#schema-encode-base64')).not.toBeEmpty();
    await expect(page.getByText('Serializing…')).toHaveCount(0);

    await page.locator('[data-copy-target="schema-decode-json"]').click();
    await expect(page.locator('#schema-decode-json-copy-status')).toHaveText('Copied');
    await expect.poll(async () => page.evaluate(() => navigator.clipboard.readText()))
      .toBe(await page.locator('#schema-decode-json').textContent());

    for (const width of VIEWPORTS) {
      await expectNoHorizontalOverflow(page, width);
    }

    await page.goto('/schema?lang=zh');
    await page.getByRole('button', { name: '反序列化' }).click();
    await expect(page.locator('#schema-decode-result .result-state')).toContainText('反序列化完成');
    await expect(page.getByText('正在反序列化…')).toHaveCount(0);

    await page.getByRole('button', { name: '序列化', exact: true }).click();
    await expect(page.locator('#schema-encode-result .result-state')).toContainText('序列化完成');
    await expect(page.getByText('正在序列化…')).toHaveCount(0);
  });

  test('preserves field access across mobile and desktop result views', async ({ page }) => {
    await page.goto('/wire?lang=en&example=1');
    await page.setViewportSize({ width: 390, height: 900 });
    await expect(page.locator('.desktop-fields')).toBeHidden();
    await expect(page.locator('.mobile-fields')).toBeVisible();
    await expect(page.locator('.mobile-fields details')).toHaveCount(5);
    await page.locator('.mobile-fields details').first().locator('summary').click();
    await expect(page.locator('.mobile-fields details').first()).toHaveAttribute('open', '');
    await expectNoHorizontalOverflow(page, 390);

    await page.setViewportSize({ width: 1440, height: 900 });
    await expect(page.locator('.desktop-fields')).toBeVisible();
    await expect(page.locator('.mobile-fields')).toBeHidden();
    await expectNoHorizontalOverflow(page, 1440);

    await page.goto('/schema?lang=zh');
    await expect(page.locator('html')).toHaveAttribute('lang', 'zh-CN');
    await page.setViewportSize({ width: 390, height: 900 });
    await expect(page.locator('.mobile-fields details').first()).toBeVisible();
    await expect(page.locator('.mobile-fields details')).toHaveCount(6);
    await expectNoHorizontalOverflow(page, 390);
    await expect(page.locator('a[href*="lang=en"]')).toBeVisible();
  });
});