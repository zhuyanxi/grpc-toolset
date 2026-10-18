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

async function readDownloadText(download) {
  const stream = await download.createReadStream();
  const chunks = [];
  for await (const chunk of stream) chunks.push(chunk);
  return Buffer.concat(chunks).toString('utf8');
}

async function expectCopyAndDownloadAdjacent(page, copySelector, downloadSelector) {
  const gap = await page.evaluate(([copySelector, downloadSelector]) => {
    const copy = document.querySelector(copySelector)?.getBoundingClientRect();
    const download = document.querySelector(downloadSelector)?.getBoundingClientRect();
    return copy && download ? download.left - copy.right : Number.POSITIVE_INFINITY;
  }, [copySelector, downloadSelector]);
  expect(gap).toBeGreaterThanOrEqual(0);
  expect(gap).toBeLessThan(32);
}

function grpcFrame(payload, compressed) {
  const header = Buffer.alloc(5);
  header[0] = compressed ? 1 : 0;
  header.writeUInt32BE(payload.length, 1);
  return Buffer.concat([header, payload]);
}

function grpcWebFrame(flag, payload) {
  const header = Buffer.alloc(5);
  header[0] = flag;
  header.writeUInt32BE(payload.length, 1);
  return Buffer.concat([header, payload]);
}

function http2Frame(type, flags, streamId, payload) {
  const header = Buffer.alloc(9);
  header.writeUIntBE(payload.length, 0, 3);
  header[3] = type;
  header[4] = flags;
  header.writeUInt32BE(streamId, 5);
  return Buffer.concat([header, payload]);
}

function ethernetIpv4TcpPacket(sequence, flags, payload) {
  const ethernet = Buffer.alloc(14);
  ethernet.writeUInt16BE(0x0800, 12);

  const ipv4 = Buffer.alloc(20);
  ipv4[0] = 0x45;
  ipv4.writeUInt16BE(ipv4.length + 20 + payload.length, 2);
  ipv4.writeUInt16BE(1, 4);
  ipv4.writeUInt16BE(0x4000, 6);
  ipv4[8] = 64;
  ipv4[9] = 6;
  Buffer.from([10, 0, 0, 1]).copy(ipv4, 12);
  Buffer.from([10, 0, 0, 2]).copy(ipv4, 16);

  const tcp = Buffer.alloc(20);
  tcp.writeUInt16BE(40000, 0);
  tcp.writeUInt16BE(50051, 2);
  tcp.writeUInt32BE(sequence, 4);
  tcp[12] = 0x50;
  tcp[13] = flags;
  tcp.writeUInt16BE(65535, 14);
  return Buffer.concat([ethernet, ipv4, tcp, payload]);
}

function syntheticGrpcPcap() {
  const packets = [];
  let sequence = 1000;
  packets.push(ethernetIpv4TcpPacket(sequence, 0x02, Buffer.alloc(0)));
  sequence += 1;

  const headers = Buffer.concat([
    Buffer.from([0x83, 0x86, 0x84, 0x00, 0x0c]),
    Buffer.from('content-type'),
    Buffer.from([0x10]),
    Buffer.from('application/grpc'),
  ]);
  const setup = Buffer.concat([
    Buffer.from('PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n'),
    http2Frame(0x04, 0, 0, Buffer.alloc(0)),
    http2Frame(0x01, 0x04, 1, headers),
    http2Frame(0x01, 0x04, 3, headers),
  ]);
  packets.push(ethernetIpv4TcpPacket(sequence, 0x18, setup));
  sequence += setup.length;

  const grpcMessage = grpcFrame(Buffer.from([0x0a, 0x05, 0x68, 0x65, 0x6c, 0x6c, 0x6f]), false);
  const firstData = http2Frame(0x00, 0, 1, grpcMessage.subarray(0, 5));
  const split = 12;
  packets.push(ethernetIpv4TcpPacket(sequence, 0x18, firstData.subarray(0, split)));
  sequence += split;
  packets.push(ethernetIpv4TcpPacket(sequence, 0x18, firstData.subarray(split)));
  sequence += firstData.length - split;

  const interleavedMessage = grpcFrame(Buffer.from([0x10, 0x07]), false);
  const interleavedData = http2Frame(0x00, 0x01, 3, interleavedMessage);
  packets.push(ethernetIpv4TcpPacket(sequence, 0x18, interleavedData));
  sequence += interleavedData.length;

  const finalData = http2Frame(0x00, 0x01, 1, grpcMessage.subarray(5));
  packets.push(ethernetIpv4TcpPacket(sequence, 0x18, finalData));

  const globalHeader = Buffer.alloc(24);
  globalHeader.writeUInt32LE(0xa1b2c3d4, 0);
  globalHeader.writeUInt16LE(2, 4);
  globalHeader.writeUInt16LE(4, 6);
  globalHeader.writeUInt32LE(65535, 16);
  globalHeader.writeUInt32LE(1, 20);
  const records = packets.map((packet, index) => {
    const recordHeader = Buffer.alloc(16);
    recordHeader.writeUInt32LE(index + 1, 0);
    recordHeader.writeUInt32LE(packet.length, 8);
    recordHeader.writeUInt32LE(packet.length, 12);
    return Buffer.concat([recordHeader, packet]);
  });
  return Buffer.concat([globalHeader, ...records]);
}

function toHex(bytes) {
  return [...bytes].map((byte) => byte.toString(16).padStart(2, '0')).join(' ');
}

function descriptorSetWithStringField() {
  const field = Buffer.from([
    0x0a, 0x04, 0x6e, 0x61, 0x6d, 0x65,
    0x18, 0x01,
    0x20, 0x01,
    0x28, 0x09,
  ]);
  const message = Buffer.concat([
    Buffer.from([0x0a, 0x07]), Buffer.from('Message'),
    Buffer.from([0x12, field.length]), field,
  ]);
  const file = Buffer.concat([
    Buffer.from([0x0a, 0x0c]), Buffer.from('schema.proto'),
    Buffer.from([0x12, 0x07]), Buffer.from('fixture'),
    Buffer.from([0x22, message.length]), message,
    Buffer.from([0x62, 0x06]), Buffer.from('proto3'),
  ]);
  return Buffer.concat([Buffer.from([0x0a, file.length]), file]);
}

test.describe('GTS-301 core browser regressions', () => {
  test('keeps navigation discoverable and pages within target viewports', async ({ page }) => {
    await page.goto('/?lang=en');
    await expect(page.locator('.task-card')).toHaveCount(3);
    await expect(page.getByRole('link', { name: 'Status & Metadata' }))
      .toHaveAttribute('href', '/metadata?lang=en');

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

  test('inspects HTTP and gRPC status metadata with redaction and bounded errors', async ({ page }) => {
    await page.goto('/metadata?lang=en');
    const input = page.locator('#metadata-input');
    const result = page.locator('#metadata-result-content');
    const binarySecret = Buffer.from('trace-private').toString('base64');
    await input.fill([
      'HTTP/2 200 OK',
      'content-type: application/grpc',
      'grpc-status: 3',
      'authorization: Bearer hidden-auth-secret',
      'cookie: sid=hidden-cookie-secret',
      'x-api-token: hidden-token-secret',
      `x-trace-bin: ${binarySecret}`,
      '',
      'grpc-status: 14',
      'grpc-message: upstream%20unavailable',
    ].join('\n'));
    await expect(result).toContainText('Paste response headers / trailers');
    await page.getByRole('button', { name: 'Inspect metadata' }).click();
    await expect(result).toContainText('HTTP status');
    await expect(result).toContainText('200');
    await expect(result).toContainText('UNAVAILABLE (14)');
    await expect(result).toContainText('upstream unavailable');
    const statusRows = result.locator('.metadata-table tbody tr').filter({ hasText: 'grpc-status' });
    await expect(statusRows).toHaveCount(2);
    await expect(statusRows.nth(0)).toContainText('Headers');
    await expect(statusRows.nth(1)).toContainText('Trailers');
    await expect(result).toContainText('value hidden');
    await expect(result).not.toContainText('hidden-auth-secret');
    await expect(result).not.toContainText('hidden-cookie-secret');
    await expect(result).not.toContainText('hidden-token-secret');
    await expect(result).not.toContainText(binarySecret);

    await input.fill([
      'Response contents:',
      '{"message":"ignored response body"}',
      'Response headers received:',
      'content-type: application/grpc',
      'Response trailers received:',
      'grpc-status: OK',
    ].join('\n'));
    await page.getByRole('button', { name: 'Inspect metadata' }).click();
    await expect(result).toContainText('OK (0)');
    await expect(result).not.toContainText('ignored response body');

    await input.fill('HTTP status: 200\ncontent-type: application/grpc');
    await page.getByRole('button', { name: 'Inspect metadata' }).click();
    await expect(result).toContainText('Missing grpc-status');
    await expect(result).toContainText('200');
    await expect(result).not.toContainText('OK (0)');

    await input.fill('Trailers:\ngrpc-status: 99');
    await page.getByRole('button', { name: 'Inspect metadata' }).click();
    await expect(result).toContainText('Unknown grpc-status: 99');
    await expect(result).not.toContainText('OK (0)');

    await input.fill([
      'Trailers:',
      'grpc-status: 14',
      'grpc-status: 99',
      'grpc-message: bad%2',
      'x-data-bin: %%%',
    ].join('\n'));
    await page.getByRole('button', { name: 'Inspect metadata' }).click();
    await expect(result).toContainText('Multiple grpc-status values');
    await expect(
      result.locator('.metadata-table tbody tr').filter({ hasText: 'grpc-status' }).nth(1),
    ).toContainText('#2');
    await expect(result).toContainText('Invalid percent encoding');
    await expect(result).toContainText('Invalid Base64');
    await expect(result).not.toContainText('bad%2');
    await expect(result).not.toContainText('%%%');

    expect(page.url()).not.toContain('hidden');
    expect(await page.evaluate(() => ({
      local: localStorage.length,
      session: sessionStorage.length,
    }))).toEqual({ local: 0, session: 0 });
    for (const width of VIEWPORTS) {
      await expectNoHorizontalOverflow(page, width);
    }

    await page.goto('/metadata?lang=zh');
    await page.locator('#metadata-input').fill('HTTP status: 200\nTrailers:\ngrpc-status: 14');
    await page.getByRole('button', { name: '检查 Metadata' }).click();
    await expect(page.locator('#metadata-result-content'))
      .toContainText('检查完成');
    await expect(page.locator('#metadata-result-content'))
      .toContainText('UNAVAILABLE (14)');
  });

  test('covers wire success, errors, copy feedback, and keyboard submission', async ({
    context,
    page,
  }) => {
    await context.grantPermissions(['clipboard-read', 'clipboard-write'], {
      origin: `http://127.0.0.1:${process.env.GRPC_TOOLSET_TEST_PORT || '1234'}`,
    });
    await page.goto('/wire?lang=en&example=1');
    await expect(page.locator('#wire-result-content .result-state')).toContainText('Decode complete');
    await expect(page.locator('#wire-result-content')).toContainText('Downloads are generated locally in your browser');
    await expectCopyAndDownloadAdjacent(
      page,
      '[data-copy-target="wire-raw-bytes"]',
      '[data-export-target="wire-raw-bytes"]',
    );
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

  test('decodes in the browser without submitting the payload to the server', async ({ page }) => {
    const runtimePosts = [];
    const pageErrors = [];
    page.on('pageerror', (error) => pageErrors.push(error.message));
    page.on('request', (request) => {
      if (request.method() === 'POST' && request.url().includes('/_topcoat/runtime')) {
        runtimePosts.push(request.postData() || '');
      }
    });
    await page.goto('/wire?lang=en');

    const localOption = page.locator('#wire-processing-mode option[value="local"]');
    if (await localOption.isDisabled()) {
      await expect(localOption)
        .toContainText('Local parser is not included in this build');
      return;
    }

    const payload = '0a 05 68 65 6c 6c 6f';
    await page.locator('#wire-processing-mode').selectOption('local');
    expect(pageErrors).toEqual([]);
    await expect(page.locator('#wire-server-workflow')).toBeHidden();
    await expect(page.locator('#wire-local-workflow')).toBeVisible();
    await page.locator('#wire-local-input').fill(payload);
    await page.getByRole('button', { name: 'Decode locally' }).click();

    const localResult = page.locator('#wire-local-result-content');
    await expect(localResult).toContainText('Local decode complete');
    await expect(localResult).toContainText('hello');
    const localRow = localResult.locator('.ftable tbody tr').first();
    await expect(localRow.locator('td').first()).toHaveText('1');
    const localRawBytes = await localRow.locator('td').nth(4).textContent();
    await expect.poll(() => runtimePosts).toHaveLength(0);
    expect(page.url()).not.toContain('68656c6c6f');
    expect(await page.evaluate(() => [localStorage.length, sessionStorage.length]))
      .toEqual([0, 0]);

    for (const width of VIEWPORTS) {
      await expectNoHorizontalOverflow(page, width);
    }

    const framedPayload = toHex(Buffer.concat([
      grpcFrame(Buffer.from([0x0a, 0x01, 0x78]), false),
      grpcFrame(Buffer.from([0x10, 0x96, 0x01]), false),
    ]));
    await page.locator('#wire-local-framing').selectOption('framed');
    await page.locator('#wire-local-input').fill(framedPayload);
    await page.getByRole('button', { name: 'Decode locally' }).click();
    await expect(localResult).toContainText('Frame #1');
    await expect(localResult).toContainText('Offset 0x8');
    await expect(localResult.locator('.frame-block').nth(1).locator('.ftable tbody tr td').last())
      .toHaveText('0x0');
    const localFrameRows = await localResult.locator('.ftable tbody tr').evaluateAll((rows) => (
      rows.map((row) => {
        const cells = [...row.querySelectorAll('td')];
        return [0, 1, 2, 3, 4, 5].map((index) => cells[index]?.textContent?.trim() || '');
      })
    ));
    await expect.poll(() => runtimePosts).toHaveLength(0);

    const compressedFrame = toHex(grpcFrame(gzipSync(Buffer.from([0x0a, 0x01, 0x78])), true));
    await page.locator('#wire-local-input').fill(compressedFrame);
    await page.getByRole('button', { name: 'Decode locally' }).click();
    await expect(localResult).toContainText('Local mode does not support compressed frames');
    await expect.poll(() => runtimePosts).toHaveLength(0);

    await page.locator('#wire-processing-mode').selectOption('server');
    await expect(page.locator('#wire-server-workflow')).toBeVisible();
    await expect(page.locator('#wire-local-workflow')).toBeHidden();
    await expect.poll(() => runtimePosts).toHaveLength(0);
    await page.locator('#wire-input').fill(payload);
    await page.getByRole('button', { name: 'Decode payload' }).click();
    await expect(page.locator('#wire-result-content')).toContainText('hello');
    const serverRow = page.locator('#wire-result-content .desktop-fields tbody tr').first();
    await expect(serverRow.locator('td').first()).toHaveText('1');
    await expect(serverRow.locator('td').nth(4)).toHaveText(localRawBytes);
    await expect.poll(() => runtimePosts.some((post) => post.includes(payload))).toBe(true);

    await page.locator('#wire-frame').selectOption('framed');
    await page.locator('#wire-input').fill(framedPayload);
    await expect(page.locator('#wire-frame')).toHaveValue('framed');
    await expect(page.locator('#wire-input')).toHaveValue(framedPayload);
    await page.getByRole('button', { name: 'Decode payload' }).click();
    await expect(page.locator('#wire-result-content .frame-block')).toHaveCount(2);
    const serverFrameRows = await page.locator('#wire-result-content .desktop-fields tbody tr').evaluateAll((rows) => (
      rows.map((row) => {
        const cells = [...row.querySelectorAll('td')];
        return [0, 1, 2, 3, 4, 5].map((index) => cells[index]?.textContent?.trim() || '');
      })
    ));
    expect(serverFrameRows).toEqual(localFrameRows);
    expect(runtimePosts.some((post) => post.includes(framedPayload))).toBe(true);

    for (const width of VIEWPORTS) {
      await expectNoHorizontalOverflow(page, width);
    }
  });

  test('does not fall back to server mode when the local WASM asset is unavailable', async ({ page }) => {
    const runtimePosts = [];
    page.on('request', (request) => {
      if (request.method() === 'POST' && request.url().includes('/_topcoat/runtime')) {
        runtimePosts.push(request.postData() || '');
      }
    });
    await page.route('**/_grpc_toolset/local-wire.wasm', (route) => route.abort());
    await page.goto('/wire?lang=en');
    const localOption = page.locator('#wire-processing-mode option[value="local"]');
    test.skip(await localOption.isDisabled(), 'This build does not include the optional WASM target');

    await page.locator('#wire-processing-mode').selectOption('local');
    await page.locator('#wire-local-input').fill('0a 05 68 65 6c 6c 6f');
    await page.getByRole('button', { name: 'Decode locally' }).click();
    await expect(page.locator('#wire-local-result-content'))
      .toContainText('The local parser could not initialize');
    await expect.poll(() => runtimePosts).toHaveLength(0);
  });

  test('does not fall back to server mode when browser workers are unavailable', async ({ page }) => {
    const runtimePosts = [];
    page.on('request', (request) => {
      if (request.method() === 'POST' && request.url().includes('/_topcoat/runtime')) {
        runtimePosts.push(request.postData() || '');
      }
    });
    await page.addInitScript(() => {
      Object.defineProperty(window, 'Worker', { configurable: true, value: undefined });
    });
    await page.goto('/wire?lang=en');
    const localOption = page.locator('#wire-processing-mode option[value="local"]');
    test.skip(await localOption.isDisabled(), 'This build does not include the optional WASM target');

    await page.locator('#wire-processing-mode').selectOption('local');
    await page.locator('#wire-local-input').fill('0a 05 68 65 6c 6c 6f');
    await page.getByRole('button', { name: 'Decode locally' }).click();
    await expect(page.locator('#wire-local-result-content'))
      .toContainText('This browser cannot run local WASM parsing');
    await expect.poll(() => runtimePosts).toHaveLength(0);
  });

  test('imports cleartext h2c PCAP locally with interleaved streams and no upload', async ({ page }) => {
    const runtimePosts = [];
    await page.addInitScript(() => {
      const NativeWorker = window.Worker;
      window.__wireWorkerCreations = 0;
      window.Worker = new Proxy(NativeWorker, {
        construct(target, args) {
          window.__wireWorkerCreations += 1;
          return Reflect.construct(target, args);
        },
      });
    });
    page.on('request', (request) => {
      if (request.method() === 'POST' && request.url().includes('/_topcoat/runtime')) {
        runtimePosts.push(request.postData() || '');
      }
    });
    await page.goto('/wire?lang=en');
    const initialWorkerCreations = await page.evaluate(() => window.__wireWorkerCreations);
    const localOption = page.locator('#wire-processing-mode option[value="local"]');
    test.skip(await localOption.isDisabled(), 'This build does not include the optional WASM target');

    await page.locator('#wire-processing-mode').selectOption('local');
    await expect(page.locator('#wire-local-input')).toBeVisible();
    await page.locator('#wire-local-capture-file').setInputFiles({
      name: 'synthetic.pcap',
      mimeType: 'application/vnd.tcpdump.pcap',
      buffer: syntheticGrpcPcap(),
    });
    await expect(page.locator('#wire-local-pcap-submit')).toBeEnabled();
    await expect(page.locator('#wire-local-capture-status'))
      .toContainText('the worker reads it only after Analyze');
    expect(await page.evaluate(() => window.__wireWorkerCreations)).toBe(initialWorkerCreations);
    await page.getByRole('button', { name: 'Analyze capture' }).click();
    await expect.poll(() => page.evaluate(() => window.__wireWorkerCreations))
      .toBe(initialWorkerCreations + 1);

    const result = page.locator('#wire-local-result-content');
    await expect(result).toContainText('Local decode complete');
    await expect(result).toContainText('PCAP');
    await expect(result).toContainText('HTTP/2 DATA frames');
    await expect(result).toContainText('Capture byte offset');
    const messages = result.locator('.frame-block');
    await expect(messages).toHaveCount(2);
    const streamOne = messages.filter({ hasText: 'HTTP/2 stream #1' });
    const streamThree = messages.filter({ hasText: 'HTTP/2 stream #3' });
    await expect(streamOne).toContainText('hello');
    await expect(streamThree).toContainText('7');
    await expect(streamOne).toContainText('TCP stream offset');
    await expect(streamOne).toContainText('Packets #3-#6');
    await expect(streamOne).toContainText('Time 3.000000s - 6.000000s');
    await expect.poll(() => runtimePosts).toHaveLength(0);
    expect(page.url()).not.toContain('synthetic.pcap');
    expect(await page.evaluate(() => [localStorage.length, sessionStorage.length]))
      .toEqual([0, 0]);

    for (const width of VIEWPORTS) {
      await expectNoHorizontalOverflow(page, width);
    }
  });

  test('retains decoded messages and marks a truncated capture partial', async ({ page }) => {
    const runtimePosts = [];
    page.on('request', (request) => {
      if (request.method() === 'POST' && request.url().includes('/_topcoat/runtime')) {
        runtimePosts.push(request.postData() || '');
      }
    });
    await page.goto('/wire?lang=en');
    const localOption = page.locator('#wire-processing-mode option[value="local"]');
    test.skip(await localOption.isDisabled(), 'This build does not include the optional WASM target');

    await page.locator('#wire-processing-mode').selectOption('local');
    const truncatedRecord = Buffer.alloc(19);
    truncatedRecord.writeUInt32LE(7, 0);
    truncatedRecord.writeUInt32LE(64, 8);
    truncatedRecord.writeUInt32LE(64, 12);
    truncatedRecord.set([0xaa, 0xbb, 0xcc], 16);
    await page.locator('#wire-local-capture-file').setInputFiles({
      name: 'truncated.pcap',
      mimeType: 'application/vnd.tcpdump.pcap',
      buffer: Buffer.concat([syntheticGrpcPcap(), truncatedRecord]),
    });
    await page.getByRole('button', { name: 'Analyze capture' }).click();

    const result = page.locator('#wire-local-result-content');
    await expect(result).toContainText('Local decode incomplete');
    await expect(result).toContainText('Partial capture result');
    await expect(result)
      .toContainText('A PCAP record is malformed or the file ends mid-record; earlier results are retained.');
    const messages = result.locator('.frame-block');
    await expect(messages).toHaveCount(2);
    await expect(messages.filter({ hasText: 'HTTP/2 stream #1' })).toContainText('hello');
    await expect(messages.filter({ hasText: 'HTTP/2 stream #3' })).toContainText('7');
    await expect.poll(() => runtimePosts).toHaveLength(0);
  });

  test('cancels local capture parsing without server fallback', async ({ page }) => {
    const runtimePosts = [];
    await page.route('**/_grpc_toolset/local-wire.wasm', async (route) => {
      await new Promise((resolve) => setTimeout(resolve, 300));
      await route.continue();
    });
    page.on('request', (request) => {
      if (request.method() === 'POST' && request.url().includes('/_topcoat/runtime')) {
        runtimePosts.push(request.postData() || '');
      }
    });
    await page.goto('/wire?lang=en');
    const localOption = page.locator('#wire-processing-mode option[value="local"]');
    test.skip(await localOption.isDisabled(), 'This build does not include the optional WASM target');

    await page.locator('#wire-processing-mode').selectOption('local');
    await page.locator('#wire-local-capture-file').setInputFiles({
      name: 'cancel-test.pcap',
      mimeType: 'application/vnd.tcpdump.pcap',
      buffer: syntheticGrpcPcap(),
    });
    await page.getByRole('button', { name: 'Analyze capture' }).click();
    const cancel = page.getByRole('button', { name: 'Cancel' });
    await expect(cancel).toBeEnabled();
    await cancel.click();
    await expect(page.locator('#wire-local-result-content'))
      .toContainText('The local task was canceled');
    await expect.poll(() => runtimePosts).toHaveLength(0);
  });

  test('compares wire fields by path, repeated occurrence, and raw bytes', async ({ page }) => {
    await page.goto('/wire?lang=en');
    await page.locator('#wire-diff-left').fill('0a 01 61');
    await page.locator('#wire-diff-right').fill('0a 01 61');
    await page.getByRole('button', { name: 'Compare payloads' }).click();
    await expect(page.locator('#wire-diff-result .result-state'))
      .toContainText('Comparison complete: no differences');

    await page.locator('#wire-diff-left').fill('0a 01 61 0a 01 62 10 01');
    await page.locator('#wire-diff-right').fill('0a 01 61 0a 01 63 18 01');
    await page.getByRole('button', { name: 'Compare payloads' }).click();

    const result = page.locator('#wire-diff-result');
    await expect(result).toContainText('Comparison complete');
    await expect(result.locator('.diff-unchanged')).toContainText('Unchanged');
    await expect(result.locator('.diff-changed')).toContainText('Changed');
    await expect(result.locator('.diff-removed')).toContainText('Removed');
    await expect(result.locator('.diff-added')).toContainText('Added');
    await expect(result).toContainText('1[1]');
    await expect(result).toContainText('1[2]');
    await expect(result).toContainText('2[1]');
    await expect(result).toContainText('3[1]');

    await page.locator('#wire-diff-left').fill('0a 02 08 01');
    await page.locator('#wire-diff-right').fill('0a 02 08 02');
    await page.getByRole('button', { name: 'Compare payloads' }).click();
    await expect(result).toContainText('heuristic nesting');
    await expect(result.locator('.diff-uncertain')).toContainText('Uncertain');

    await page.locator('#wire-diff-left').fill('0a 02 08 01');
    await page.locator('#wire-diff-right').fill('0a 02 08 01');
    await page.getByRole('button', { name: 'Compare payloads' }).click();
    const nestedRow = result.locator('.diff-table tbody tr').filter({ hasText: '1[1].1[1]' });
    await expect(nestedRow.locator('.diff-uncertain')).toHaveText('Uncertain');

    const leftFrames = Buffer.concat([
      grpcFrame(Buffer.from([0x0a, 0x01, 0x61]), false),
      grpcFrame(Buffer.from([0x10, 0x01]), false),
    ]);
    const rightFrames = Buffer.concat([
      grpcFrame(Buffer.from([0x0a, 0x01, 0x61]), false),
      grpcFrame(Buffer.from([0x10, 0x02]), false),
    ]);
    await page.locator('#wire-diff-framing').selectOption('framed');
    await page.locator('#wire-diff-left').fill(toHex(leftFrames));
    await page.locator('#wire-diff-right').fill(toHex(rightFrames));
    await page.getByRole('button', { name: 'Compare payloads' }).click();
    await expect(result).toContainText('Frame #1');
    await expect(result).toContainText('L offset 0x8');
    await expect(result).toContainText('R offset 0x8');
    await expect(result).toContainText('Absolute offset 0xd');
    await expect(result.locator('.diff-changed')).toContainText('Changed');

    await page.locator('#wire-diff-framing').selectOption('raw');
    await page.locator('#wire-diff-left').fill('0a 01 61');
    await page.locator('#wire-diff-right').fill('0a 05 61');
    await page.getByRole('button', { name: 'Compare payloads' }).click();
    await expect(result).toContainText('Comparison incomplete');
    await expect(result.locator('[role="alert"]').first()).toBeVisible();
    await expect(result).not.toContainText('Comparison complete: no differences');

    await page.locator('#wire-diff-framing').selectOption('framed');
    await page.locator('#wire-diff-compression').selectOption('identity');
    await page.locator('#wire-diff-left').fill('01 00 00 00 01 ff');
    await page.locator('#wire-diff-right').fill('00 00 00 00 00');
    await page.getByRole('button', { name: 'Compare payloads' }).click();
    await expect(result).toContainText('Comparison incomplete');
    await expect(result).toContainText('Compressed frame was not decompressed');

    for (const width of VIEWPORTS) {
      await expectNoHorizontalOverflow(page, width);
    }
  });

  test('inspects gRPC-Web Binary and chunked Text trailers safely', async ({ page }) => {
    const firstMessage = Buffer.from([0x0a, 0x03, 0x6f, 0x6e, 0x65]);
    const secondMessage = Buffer.from([0x0a, 0x03, 0x74, 0x77, 0x6f]);
    const trailer = Buffer.from('grpc-status: 0\r\nauthorization: private-value\r\n');
    const binaryBody = Buffer.concat([
      grpcWebFrame(0x00, firstMessage),
      grpcWebFrame(0x00, secondMessage),
      grpcWebFrame(0x80, trailer),
    ]);

    await page.goto('/wire?lang=en');
    await page.locator('#wire-frame').selectOption('grpc-web-binary');
    await page.locator('#wire-input').fill(toHex(binaryBody));
    await page.getByRole('button', { name: 'Decode payload' }).click();

    let frames = page.locator('#wire-result-content .frame-block');
    await expect(page.locator('#wire-result-content')).toContainText('gRPC-Web Binary');
    await expect(frames).toHaveCount(3);
    await expect(frames.nth(0)).toContainText('one');
    await expect(frames.nth(1)).toContainText('two');
    await expect(frames.nth(2)).toContainText('gRPC-Web trailer frame');
    await expect(frames.nth(2)).toContainText('grpc-status');
    await expect(frames.nth(2)).toContainText('authorization');
    await expect(frames.nth(2)).toContainText('value hidden');
    await expect(page.locator('#wire-result-content')).not.toContainText('private-value');
    await expect(page.locator('#wire-raw-bytes')).not.toContainText('authorization');
    await expect(page.locator('#wire-base64')).toHaveText(
      Buffer.concat([
        grpcWebFrame(0x00, firstMessage),
        grpcWebFrame(0x00, secondMessage),
      ]).toString('base64'),
    );
    await expect(page.locator('#wire-result-content .ftable')).toHaveCount(2);

    const textChunks = [
      binaryBody.subarray(0, 7),
      binaryBody.subarray(7, 21),
      binaryBody.subarray(21),
    ].map((chunk) => chunk.toString('base64')).join('');
    await page.goto('/wire?lang=en');
    await page.locator('#wire-frame').selectOption('grpc-web-text');
    await expect(page.locator('#wire-enc')).toHaveCount(0);
    await page.locator('#wire-input').fill(textChunks);
    await page.getByRole('button', { name: 'Decode payload' }).click();

    frames = page.locator('#wire-result-content .frame-block');
    await expect(page.locator('#wire-result-content')).toContainText('gRPC-Web Text');
    await expect(page.locator('#wire-result-content')).toContainText('gRPC-Web Text');
    await expect(frames).toHaveCount(3);
    await expect(frames.nth(0)).toContainText('one');
    await expect(frames.nth(1)).toContainText('two');
    await expect(frames.nth(2)).toContainText('grpc-status');
    await expect(page.locator('#wire-result-content')).not.toContainText('private-value');

    for (const width of VIEWPORTS) {
      await expectNoHorizontalOverflow(page, width);
      await expect(page.locator('.trailer-summary')).toBeVisible();
    }

    await page.locator('#wire-input').fill('abcde=');
    await page.getByRole('button', { name: 'Decode payload' }).click();
    await expect(page.locator('#wire-result-content [role="alert"]')).toContainText('base64');
    await expect(page.locator('#wire-result-content')).not.toContainText('abcde=');
  });

  test('limits gRPC-Web trailer rows without exposing values', async ({ page }) => {
    test.skip(
      process.env.GRPC_TOOLSET_LIMIT_TRAILER_LINES !== '1',
      'Run with GRPC_TOOLSET_LIMIT_TRAILER_LINES=1 to force the trailer-line budget',
    );

    const data = grpcWebFrame(0x00, Buffer.from([0x0a, 0x01, 0x78]));
    const trailer = grpcWebFrame(
      0x80,
      Buffer.from('grpc-status: 0\r\nauthorization: private-value\r\n'),
    );
    await page.goto('/wire?lang=en');
    await page.locator('#wire-frame').selectOption('grpc-web-binary');
    await page.locator('#wire-input').fill(toHex(Buffer.concat([data, trailer])));
    await page.getByRole('button', { name: 'Decode payload' }).click();

    await expect(page.locator('#wire-result-content .result-state'))
      .toContainText('partially shown');
    const trailerFrame = page.locator('#wire-result-content .frame-block').nth(1);
    const trailerView = trailerFrame.locator('.trailer-summary');
    await expect(trailerView).toContainText('grpc-status');
    await expect(trailerFrame).toContainText('trailer line count');
    await expect(trailerView.locator('dl.kv > div')).toHaveCount(1);
    await expect(trailerView).not.toContainText('private-value');
  });

  test('exports wire results locally and wraps partial field rows', async ({ page }) => {
    const requests = [];
    page.on('request', (request) => requests.push(request.url()));
    await page.goto('/wire?lang=en&example=1');
    await expect(page.locator('#wire-result-content .result-state')).toContainText('Decode complete');

    const requestCount = requests.length;
    const [hexdumpDownload] = await Promise.all([
      page.waitForEvent('download'),
      page.locator('[data-export-target="wire-raw-bytes"]').click(),
    ]);
    expect(hexdumpDownload.suggestedFilename()).toBe('grpc-toolset-wire-hexdump.txt');
    expect(await readDownloadText(hexdumpDownload))
      .toBe(await page.locator('#wire-raw-bytes').textContent());

    const [base64Download] = await Promise.all([
      page.waitForEvent('download'),
      page.locator('[data-export-target="wire-base64"]').click(),
    ]);
    expect(base64Download.suggestedFilename()).toBe('grpc-toolset-wire-base64.txt');
    expect(await readDownloadText(base64Download))
      .toBe(await page.locator('#wire-base64').textContent());

    const fieldsButton = page.locator('[data-export-target="wire-result-content"]');
    const [fieldsDownload] = await Promise.all([
      page.waitForEvent('download'),
      fieldsButton.click(),
    ]);
    const fields = JSON.parse(await readDownloadText(fieldsDownload));
    expect(Array.isArray(fields)).toBe(true);
    expect(fields[0]).toMatchObject({ frameIndex: 0, Field: '1' });

    await fieldsButton.evaluate((button) => {
      button.dataset.exportComplete = 'false';
      button.dataset.exportReason = 'Synthetic partial result';
    });
    const [partialDownload] = await Promise.all([
      page.waitForEvent('download'),
      fieldsButton.click(),
    ]);
    const partial = JSON.parse(await readDownloadText(partialDownload));
    expect(partial).toMatchObject({
      complete: false,
      reason: 'Synthetic partial result',
      processedRows: fields.length,
    });
    expect(partial.tables[0].rows).toHaveLength(fields.length);
    expect(requests).toHaveLength(requestCount);

    for (const width of VIEWPORTS) {
      await expectNoHorizontalOverflow(page, width);
    }

    await page.locator('#wire-input').fill('zz');
    await page.getByRole('button', { name: 'Decode payload' }).click();
    await expect(page.locator('#wire-result-content [role="alert"]')).toBeVisible();
    await expect(page.locator('[data-export-target]')).toHaveCount(0);
  });

  test('disables truncated raw exports and wraps limited field rows', async ({ page }) => {
    test.skip(
      process.env.GRPC_TOOLSET_LIMIT_ROWS !== '1'
        || process.env.GRPC_TOOLSET_LIMIT_BASE64_CHARS !== '8'
        || process.env.GRPC_TOOLSET_LIMIT_HEXDUMP_CHARS !== '20',
      'Run with row, base64 and hexdump budgets set to the documented test values',
    );

    await page.goto('/wire?lang=en&example=1');
    await expect(page.locator('#wire-result-content .result-state')).toContainText('partially shown');
    await expect(page.locator('[data-export-target="wire-raw-bytes"]')).toBeDisabled();
    await expect(page.locator('#wire-raw-bytes-download-status')).toContainText('hexdump is truncated');
    await expect(page.locator('[data-export-target="wire-base64"]')).toBeDisabled();
    await expect(page.locator('#wire-base64-download-status')).toContainText('base64 output is truncated');

    const fieldsButton = page.locator('[data-export-target="wire-result-content"]');
    await expect(fieldsButton).toBeEnabled();
    await expect(fieldsButton).toHaveAttribute('data-export-complete', 'false');
    const [fieldsDownload] = await Promise.all([
      page.waitForEvent('download'),
      fieldsButton.click(),
    ]);
    const partial = JSON.parse(await readDownloadText(fieldsDownload));
    expect(partial).toMatchObject({ complete: false, processedRows: 1 });
    expect(partial.reason).toContain('Result limited');
  });

  test('disables incomplete schema JSON export and wraps limited fields', async ({ page }) => {
    test.skip(
      process.env.GRPC_TOOLSET_LIMIT_JSON_CHARS !== '16',
      'Run with GRPC_TOOLSET_LIMIT_JSON_CHARS=16 to force JSON truncation',
    );

    await page.goto('/schema?lang=en');
    await expect(page.locator('#schema-decode-result .result-state')).toContainText('partially shown');
    await expect(page.locator('[data-export-target="schema-decode-json"]')).toBeDisabled();
    await expect(page.locator('#schema-decode-json-download-status'))
      .toContainText('JSON output reached its limit');

    const fieldsButton = page.locator('[data-export-target="schema-decode-result"]');
    await expect(fieldsButton).toBeEnabled();
    await expect(fieldsButton).toHaveAttribute('data-export-complete', 'false');
    const [fieldsDownload] = await Promise.all([
      page.waitForEvent('download'),
      fieldsButton.click(),
    ]);
    const partial = JSON.parse(await readDownloadText(fieldsDownload));
    expect(partial).toMatchObject({ complete: false, processedRows: expect.any(Number) });
    expect(partial.reason).toContain('Result limited');
  });

  test('keeps outbound unary RPC disabled without a deployment allowlist', async ({ page }) => {
    const runtimePosts = [];
    page.on('request', (request) => {
      if (request.method() === 'POST' && new URL(request.url()).pathname === '/_topcoat') {
        runtimePosts.push(request.url());
      }
    });

    await page.goto('/schema?lang=en');
    await expect(page.locator('#schema-rpc-call'))
      .toContainText('No RPC test targets are configured');
    await expect(page.locator('#schema-rpc-target')).toBeDisabled();
    await expect(page.locator('#schema-rpc-method')).toBeDisabled();
    await expect(page.locator('#schema-rpc-send')).toBeDisabled();
    await expect(page.locator('#schema-rpc-data-notice'))
      .toContainText('Real outbound call');
    await expect(page.locator('#schema-rpc-result'))
      .toContainText('No RPC has been sent.');
    await expect(page.locator('#schema-rpc-stream'))
      .toContainText('No RPC test targets are configured');
    await expect(page.locator('#schema-rpc-stream-target')).toBeDisabled();
    await expect(page.locator('#schema-rpc-stream-method')).toBeDisabled();
    await expect(page.locator('#schema-rpc-stream-start')).toBeDisabled();
    await expect(page.locator('#schema-rpc-stream-cancel')).toBeDisabled();

    const initialRuntimePosts = runtimePosts.length;
    await page.locator('#schema-rpc-json').fill('{"value":"synthetic"}');
    await page.locator('#schema-rpc-token').fill('synthetic-token');
    await page.locator('#schema-rpc-stream-json').fill('{"value":"synthetic-stream"}');
    await page.locator('#schema-rpc-stream-token').fill('synthetic-stream-token');
    await page.waitForTimeout(100);
    expect(runtimePosts).toHaveLength(initialRuntimePosts);

    const crossOrigin = await page.request.post('/_grpc_toolset/rpc-stream', {
      data: {},
      headers: {
        origin: 'https://attacker.example',
        'content-type': 'application/json',
      },
    });
    expect(crossOrigin.status()).toBe(403);

    const disabledTarget = await page.request.post('/_grpc_toolset/rpc-stream?lang=en', {
      data: {
        targetId: 'staging',
        methodFullName: 'fixture.Service/Watch',
        descriptorSetBase64: descriptorSetWithStringField().toString('base64'),
        json: '{}',
        bearerToken: '',
      },
      headers: {
        origin: new URL(page.url()).origin,
        'content-type': 'application/json',
      },
    });
    expect(disabledTarget.status()).toBe(503);
    await expect(disabledTarget.json()).resolves.toMatchObject({
      error: 'Real RPC is disabled on this deployment.',
    });

    for (const width of VIEWPORTS) {
      await expectNoHorizontalOverflow(page, width);
    }
  });

  test('renders server-stream SSE messages and aborts the fetch on cancel', async ({ page }) => {
    const runtimePosts = [];
    page.on('request', (request) => {
      if (request.method() === 'POST' && new URL(request.url()).pathname === '/_topcoat') {
        runtimePosts.push(request.url());
      }
    });
    await page.addInitScript(() => {
      const originalFetch = window.fetch.bind(window);
      window.fetch = (input, init = {}) => {
        const url = new URL(typeof input === 'string' ? input : input.url, window.location.href);
        if (url.pathname !== '/_grpc_toolset/rpc-stream') return originalFetch(input, init);

        window.__rpcStreamRequestBody = init.body;
        let streamController;
        const stream = new ReadableStream({
          start(controller) {
            streamController = controller;
            const encoder = new TextEncoder();
            controller.enqueue(encoder.encode('data: {"type":"started"}\n\n'));
            controller.enqueue(encoder.encode('data: {"type":"message","sequence":1,"messageJson":"{\\"value\\":\\"first\\"}","messageBytes":7,"totalBytes":7}\n\n'));
            init.signal.addEventListener('abort', () => {
              window.__rpcStreamAborted = true;
              streamController.error(new DOMException('Aborted', 'AbortError'));
            }, { once: true });
          },
        });
        return Promise.resolve(new Response(stream, {
          status: 200,
          headers: { 'Content-Type': 'text/event-stream' },
        }));
      };
    });

    await page.goto('/schema?lang=en');
    const initialRuntimePosts = runtimePosts.length;
    await page.locator('#schema-rpc-stream-target').evaluate((select) => {
      select.add(new Option('Synthetic target', 'synthetic'));
      select.disabled = false;
      select.value = 'synthetic';
      select.dispatchEvent(new Event('change', { bubbles: true }));
    });
    await page.locator('#schema-rpc-stream-method').evaluate((select) => {
      const option = new Option('fixture.Echo/Watch', 'synthetic|fixture.Echo/Watch');
      option.dataset.targetId = 'synthetic';
      option.dataset.methodName = 'fixture.Echo/Watch';
      select.add(option);
      select.disabled = false;
      select.dispatchEvent(new Event('change', { bubbles: true }));
      select.value = 'synthetic|fixture.Echo/Watch';
      select.dispatchEvent(new Event('change', { bubbles: true }));
    });
    await page.locator('#schema-rpc-stream-descriptor').evaluate((input) => {
      input.value = 'synthetic-descriptor';
    });
    await page.locator('#schema-rpc-stream-json').fill('{"value":"request"}');
    await page.locator('#schema-rpc-stream-token').fill('synthetic-stream-token');
    await expect(page.locator('#schema-rpc-stream-start')).toBeEnabled();
    await page.locator('#schema-rpc-stream-start').click();

    await expect(page.locator('#schema-rpc-stream-events'))
      .toContainText('Message 1');
    await expect(page.locator('#schema-rpc-stream-events'))
      .toContainText('first');
    await expect(page.locator('#schema-rpc-stream-cancel')).toBeEnabled();
    await expect(page.locator('#schema-rpc-stream-token')).toHaveValue('');
    const submitted = await page.evaluate(() => JSON.parse(window.__rpcStreamRequestBody));
    expect(submitted).toMatchObject({
      targetId: 'synthetic',
      methodFullName: 'fixture.Echo/Watch',
      json: '{"value":"request"}',
      bearerToken: 'synthetic-stream-token',
    });

    await page.locator('#schema-rpc-stream-cancel').click();
    await expect(page.locator('#schema-rpc-stream-status'))
      .toContainText('Cancelled; kept 1 partial messages.');
    await expect.poll(() => page.evaluate(() => window.__rpcStreamAborted)).toBe(true);
    expect(runtimePosts).toHaveLength(initialRuntimePosts);
  });

  test('compiles and uses a temporary multi-file Schema workspace', async ({ page }) => {
    await page.goto('/schema?lang=en');
    await page.locator('#schema-entry-file').fill('main.proto');
    await page.locator('#schema-src').fill([
      'syntax = "proto3";',
      'package fixture;',
      'import "models/child.proto";',
      'message Envelope { Child child = 1; }',
    ].join('\n'));
    await page.locator('#schema-add-file').click();
    await page.locator('#schema-file-2-name').fill('models/child.proto');
    await page.locator('#schema-file-2-source').fill([
      'syntax = "proto3";',
      'package fixture;',
      'message Child { string name = 1; }',
    ].join('\n'));
    await page.locator('#schema-add-file').click();
    await expect(page.locator('#schema-file-3-name')).toBeVisible();
    await page.locator('#schema-add-file').click();
    await expect(page.locator('#schema-file-4-name')).toBeVisible();
    await expect(page.locator('#schema-add-file')).toHaveCount(0);
    await page.locator('#schema-remove-file-4').click();
    await page.locator('#schema-remove-file-3').click();
    await expect(page.locator('#schema-file-3-name')).toHaveCount(0);
    await page.getByRole('button', { name: 'Apply schema' }).click();
    await expect(page.locator('#schema-apply-result')).toContainText('Schema applied');
    await expect(page.locator('#schema-apply-result .msgpick'))
      .toContainText('fixture.Envelope');
    await expect(page.locator('#schema-apply-result .msgpick'))
      .toContainText('fixture.Child');

    await page.getByRole('button', { name: 'fixture.Envelope', exact: true }).click();
    await page.locator('#schema-payload').fill('0a 05 0a 03 62 6f 62');
    await submitWithShortcut(page.locator('#schema-payload'));
    await expect(page.locator('#schema-decode-result .result-state'))
      .toContainText('Deserialization complete');
    await expect(page.locator('#schema-decode-json')).toContainText('bob');

    await page.locator('#schema-json').fill('{"child":{"name":"alice"}}');
    await submitWithShortcut(page.locator('#schema-json'));
    await expect(page.locator('#schema-encode-result .result-state'))
      .toContainText('Serialization complete');
    await expect(page.locator('#schema-encode-hex')).not.toBeEmpty();

    for (const width of VIEWPORTS) {
      await expectNoHorizontalOverflow(page, width);
    }

    await page.locator('#schema-remove-file-2').click();
    await expect(page.locator('#schema-file-2-name')).toHaveCount(0);
    await page.locator('#schema-add-file').click();
    await page.locator('#schema-file-2-name').fill('../child.proto');
    await page.locator('#schema-file-2-source').fill('syntax = "proto3";');
    await page.getByRole('button', { name: 'Apply schema' }).click();
    await expect(page.locator('#schema-apply-result [role="alert"]')).toBeVisible();
    await expect(page.locator('#schema-apply-result code'))
      .toContainText('normalized relative .proto paths');

    await page.reload();
    await expect(page.locator('#schema-entry-file')).toHaveValue('schema.proto');
    await expect(page.locator('#schema-file-2-name')).toHaveCount(0);
  });

  test('compares schema versions and explains compatibility risks', async ({ page }) => {
    await page.goto('/schema?lang=en');
    const oldSchema = [
      'syntax = "proto3";',
      'package compatibility;',
      'enum State { STATE_UNSPECIFIED = 0; STATE_READY = 1; STATE_BUSY = 2; }',
      'message Request {',
      '  string old_name = 1;',
      '  int32 count = 2;',
      '  repeated int32 values = 3;',
      '  string alias = 4;',
      '  map<string, int32> labels = 5;',
      '  int32 legacy = 6;',
      '  int32 presence = 7;',
      '  State state = 8;',
      '}',
    ].join('\n');
    await page.locator('#schema-compat-old').fill(oldSchema);
    await page.locator('#schema-compat-new').fill(oldSchema);
    await page.getByRole('button', { name: 'Compare versions' }).click();

    const result = page.locator('#schema-compat-result');
    await expect(result).toContainText('No detected changes');

    const newSchema = [
      'syntax = "proto3";',
      'package compatibility;',
      'enum State { STATE_UNSPECIFIED = 0; STATE_READY = 2; STATE_DONE = 1; }',
      'message Request {',
      '  string new_name = 1;',
      '  sint32 count = 2;',
      '  string values = 3;',
      '  oneof selection { string alias = 4; }',
      '  map<string, string> labels = 5;',
      '  string replacement = 6;',
      '  optional int32 presence = 7;',
      '  State state = 8;',
      '}',
    ].join('\n');
    await page.locator('#schema-compat-new').fill(newSchema);
    await page.getByRole('button', { name: 'Compare versions' }).click();

    await expect(result).toContainText('Changes detected');
    await expect(result.locator('.compatibility-wire-risk').first()).toHaveText('Potential wire risk');
    await expect(result.locator('.compatibility-json-change').first()).toHaveText('JSON / source-level change');
    await expect(result.locator('.compatibility-review').first()).toHaveText('Manual review');
    await expect(result).toContainText('JSON field name changed');
    await expect(result).toContainText('Field number repurposed');
    await expect(result).toContainText('Wire type changed');
    await expect(result).toContainText('Cardinality changed');
    await expect(result).toContainText('oneof membership changed');
    await expect(result).toContainText('Map shape changed');
    await expect(result).toContainText('Presence semantics changed');
    await expect(result).toContainText('Enum number may be repurposed');
    await expect(result).toContainText('Enum number changed');
    const reusedEnumFinding = result.locator('.compatibility-finding')
      .filter({ hasText: 'compatibility.State #1' });
    await expect(reusedEnumFinding.locator('.compatibility-wire-risk'))
      .toHaveText('Potential wire risk');

    await page.locator('#schema-compat-new').fill('this is not a schema');
    await page.getByRole('button', { name: 'Compare versions' }).click();
    await expect(result).toContainText('The new schema could not be compiled');
    await expect(result).not.toContainText('No detected changes');
    expect(page.url()).not.toContain('compatibility');

    for (const width of VIEWPORTS) {
      await expectNoHorizontalOverflow(page, width);
    }
  });

  test('imports a local FileDescriptorSet without uploading until apply', async ({ page }) => {
    const requests = [];
    page.on('request', (request) => requests.push(request.url()));
    await page.goto('/schema?lang=en');
    await page.locator('#schema-mode').selectOption('descriptor-set');
    const corruptDescriptor = Buffer.from('not a descriptor set').toString('base64');
    await page.locator('#schema-descriptor-base64').fill(corruptDescriptor);
    await page.getByRole('button', { name: 'Apply schema' }).click();
    await expect(page.locator('#schema-apply-result [role="alert"]')).toBeVisible();
    await expect(page.locator('#schema-apply-result code'))
      .toContainText('FileDescriptorSet is invalid or corrupt');
    await expect(page.locator('#schema-apply-result code'))
      .not.toContainText('not a descriptor set');

    const baselineRequests = requests.length;
    const descriptorSet = descriptorSetWithStringField();
    await page.locator('#schema-descriptor-file').setInputFiles({
      name: 'fixture.binpb',
      mimeType: 'application/octet-stream',
      buffer: descriptorSet,
    });

    await expect(page.locator('#schema-descriptor-file-status'))
      .toContainText('File read locally');
    await expect(page.locator('#schema-descriptor-base64'))
      .toHaveValue(descriptorSet.toString('base64'));
    expect(requests).toHaveLength(baselineRequests);

    await page.getByRole('button', { name: 'Apply schema' }).click();
    await expect(page.locator('#schema-apply-result')).toContainText('Schema applied');
    await expect(page.locator('#schema-apply-result .msgpick'))
      .toContainText('fixture.Message');
    await page.getByRole('button', { name: 'fixture.Message', exact: true }).click();

    await page.locator('#schema-json').fill('{"name":"descriptor"}');
    await submitWithShortcut(page.locator('#schema-json'));
    await expect(page.locator('#schema-encode-result .result-state'))
      .toContainText('Serialization complete');
    const encodedHex = await page.locator('#schema-encode-hex').textContent();
    await page.locator('#schema-payload').fill(encodedHex);
    await submitWithShortcut(page.locator('#schema-payload'));
    await expect(page.locator('#schema-decode-result .result-state'))
      .toContainText('Deserialization complete');
    await expect(page.locator('#schema-decode-json')).toContainText('descriptor');

    for (const width of VIEWPORTS) {
      await expectNoHorizontalOverflow(page, width);
    }

    await page.reload();
    await expect(page.locator('#schema-mode')).toHaveValue('proto');
    await expect(page.locator('#schema-descriptor-base64')).toHaveCount(0);
  });

  test('rejects oversized FileDescriptorSet files locally', async ({ page }) => {
    test.skip(
      process.env.GRPC_TOOLSET_LIMIT_PAYLOAD_BYTES !== '1',
      'Run with GRPC_TOOLSET_LIMIT_PAYLOAD_BYTES=1 to force the file-size limit',
    );

    const requests = [];
    page.on('request', (request) => requests.push(request.url()));
    await page.goto('/schema?lang=en');
    await page.locator('#schema-mode').selectOption('descriptor-set');
    const baselineRequests = requests.length;
    await page.locator('#schema-descriptor-file').setInputFiles({
      name: 'oversized.binpb',
      mimeType: 'application/octet-stream',
      buffer: Buffer.from('larger than the configured one-byte limit'),
    });

    await expect(page.locator('#schema-descriptor-file-status'))
      .toContainText('File exceeds the current payload byte limit');
    await expect(page.locator('#schema-descriptor-base64')).toHaveValue('');
    expect(requests).toHaveLength(baselineRequests);
  });

  test('exports schema JSON, hex, base64 and field rows', async ({ page }) => {
    const requests = [];
    page.on('request', (request) => requests.push(request.url()));
    await page.goto('/schema?lang=en');
    await expect(page.locator('#schema-decode-result .result-state')).toContainText('Deserialization complete');
    await expect(page.locator('#schema-decode-result')).toContainText('Downloads are generated locally in your browser');
    await expectCopyAndDownloadAdjacent(
      page,
      '[data-copy-target="schema-decode-json"]',
      '[data-export-target="schema-decode-json"]',
    );

    const [jsonDownload] = await Promise.all([
      page.waitForEvent('download'),
      page.locator('[data-export-target="schema-decode-json"]').click(),
    ]);
    expect(jsonDownload.suggestedFilename()).toBe('grpc-toolset-schema-decode.json');
    const jsonText = await readDownloadText(jsonDownload);
    expect(JSON.parse(jsonText)).toEqual(JSON.parse(await page.locator('#schema-decode-json').textContent()));

    const [decodeFieldsDownload] = await Promise.all([
      page.waitForEvent('download'),
      page.locator('[data-export-target="schema-decode-result"]').click(),
    ]);
    const decodeFields = JSON.parse(await readDownloadText(decodeFieldsDownload));
    expect(Array.isArray(decodeFields)).toBe(true);
    expect(decodeFields[0]).toHaveProperty('Field');

    await page.locator('#schema-json').fill('{"message":"encoded"}');
    await submitWithShortcut(page.locator('#schema-json'));
    await expect(page.locator('#schema-encode-result .result-state')).toContainText('Serialization complete');
    const requestCount = requests.length;

    const [hexDownload] = await Promise.all([
      page.waitForEvent('download'),
      page.locator('[data-export-target="schema-encode-hex"]').click(),
    ]);
    expect(hexDownload.suggestedFilename()).toBe('grpc-toolset-schema-encode.hex');
    expect(await readDownloadText(hexDownload))
      .toBe(await page.locator('#schema-encode-hex').textContent());

    const [base64Download] = await Promise.all([
      page.waitForEvent('download'),
      page.locator('[data-export-target="schema-encode-base64"]').click(),
    ]);
    expect(base64Download.suggestedFilename()).toBe('grpc-toolset-schema-encode-base64.txt');
    expect(await readDownloadText(base64Download))
      .toBe(await page.locator('#schema-encode-base64').textContent());

    const [encodeFieldsDownload] = await Promise.all([
      page.waitForEvent('download'),
      page.locator('[data-export-target="schema-encode-result"]').click(),
    ]);
    expect(Array.isArray(JSON.parse(await readDownloadText(encodeFieldsDownload)))).toBe(true);
    expect(requests).toHaveLength(requestCount);

    await page.goto('/wire?lang=zh&example=1');
    await expect(page.locator('#wire-result-content')).toContainText('下载文件在浏览器本地生成');

    for (const width of VIEWPORTS) {
      await expectNoHorizontalOverflow(page, width);
    }
  });

  test('covers schema apply, decode, encode, ARIA errors, and copy outputs', async ({
    context,
    page,
  }) => {
    await context.grantPermissions(['clipboard-read', 'clipboard-write'], {
      origin: `http://127.0.0.1:${process.env.GRPC_TOOLSET_TEST_PORT || '1234'}`,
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