import { defineConfig, devices } from '@playwright/test';

const port = 4173;

export default defineConfig({
  testDir: './tests',
  outputDir: './test-results',
  reporter: 'list',
  use: {
    baseURL: `http://localhost:${port}`,
    // shipcased reads the trace: actions, step titles and the screencast frames.
    trace: 'on',
    viewport: { width: 1280, height: 720 },
    // A fast test can end before the screencast shows its last change. A short pause after
    // each action gives every step a settled frame.
    launchOptions: { slowMo: 100 },
    // Recording a video at the viewport's size makes the trace's screenshots full size too
    // (1280×720 instead of 800×450): Playwright shares one screencast per page, and the
    // video asks for this size. Costs a video.webm per test.
    video: { mode: 'on', size: { width: 1280, height: 720 } },
  },
  projects: [{ name: 'chromium', use: { ...devices['Desktop Chrome'], viewport: { width: 1280, height: 720 } } }],
  webServer: {
    command: 'node server.mjs',
    url: `http://localhost:${port}`,
    reuseExistingServer: !process.env.CI,
    env: { PORT: String(port) },
  },
});
