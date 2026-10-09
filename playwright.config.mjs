import { defineConfig } from '@playwright/test';

const port = process.env.GRPC_TOOLSET_TEST_PORT || '1234';
const baseURL = `http://127.0.0.1:${port}`;

export default defineConfig({
  testDir: './tests/e2e',
  outputDir: 'target/playwright/test-results',
  timeout: 30_000,
  expect: {
    timeout: 5_000,
  },
  fullyParallel: false,
  reporter: process.env.CI ? 'line' : 'list',
  use: {
    baseURL,
    headless: true,
    trace: 'retain-on-failure',
    screenshot: 'only-on-failure',
  },
  webServer: {
    command: 'cargo run',
    url: `${baseURL}/`,
    env: {
      PORT: port,
      GRPC_TOOLSET_RPC_TARGETS: '',
    },
    reuseExistingServer: !process.env.CI,
    timeout: 120_000,
  },
});