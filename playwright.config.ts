import { defineConfig, devices } from "@playwright/test";

const isDev = process.env.KDOC_E2E_DEV === "1";

export default defineConfig({
  testDir: "./e2e",
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 2 : 0,
  workers: process.env.CI ? 2 : undefined,
  reporter: process.env.CI
    ? [["github"], ["html", { open: "never" }]]
    : [["list"], ["html", { open: "never" }]],
  snapshotPathTemplate:
    "{testDir}/__screenshots__/{platform}/{testFilePath}/{arg}{ext}",
  use: {
    baseURL: "http://127.0.0.1:5195",
    viewport: { width: 1280, height: 800 },
    reducedMotion: "reduce",
    trace: "on-first-retry",
    screenshot: "only-on-failure",
    video: "retain-on-failure",
  },
  webServer: {
    command: isDev
      ? "pnpm --dir playground exec vite --port 5195 --strictPort --host 127.0.0.1"
      : "pnpm --dir playground exec vite preview --port 5195 --strictPort --host 127.0.0.1",
    url: "http://127.0.0.1:5195",
    reuseExistingServer: !process.env.CI,
    timeout: 60_000,
  },
  projects: [
    {
      name: "chromium",
      use: { ...devices["Desktop Chrome"] },
    },
    {
      name: "firefox-smoke",
      grep: /@smoke/,
      use: { ...devices["Desktop Firefox"] },
    },
    {
      name: "webkit-smoke",
      grep: /@smoke/,
      use: { ...devices["Desktop Safari"] },
    },
  ],
});
