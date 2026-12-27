// SPDX-License-Identifier: MIT OR Apache-2.0

import { existsSync } from 'node:fs';
import { defineConfig } from '@playwright/test';

// Only the image's Containerfile creates this file. The tests start a bus, a
// PipeWire and a backend: on a developer's PC they would meet the real ones, so
// nothing starts outside the container.
if (!existsSync('/etc/blue2th-e2e')) {
  throw new Error('these tests only run in their container: use scripts/e2e.sh');
}

export default defineConfig({
  testDir: 'tests',
  outputDir: 'results',
  preserveOutput: 'failures-only',
  // The bound of a whole scenario. The longest one waits for the page's scan
  // window (8 s), then for the backend to find a lost speaker again (30 s).
  timeout: 120_000,
  // Two missed health probes, 2 s apart, with room for a slow runner.
  expect: { timeout: 15_000 },
  workers: 1,
  // A test that passes on its second attempt is a defect to look at, so it is
  // not given one.
  retries: 0,
  forbidOnly: true,
  reporter: 'list',
  use: {
    browserName: 'chromium',
    // The backend's certificate is self-signed.
    ignoreHTTPSErrors: true,
    viewport: { width: 420, height: 900 },
    actionTimeout: 15_000,
    trace: 'retain-on-failure',
    screenshot: 'only-on-failure',
  },
});
