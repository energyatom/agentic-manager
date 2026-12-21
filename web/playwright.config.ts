import { defineConfig, devices } from "@playwright/test";

// Story 5.1 (R15): the shell loads on Chromium, WebKit and Firefox engines and
// on Edge. CI installs them all. On a Mac that has only an installed browser,
// AM_E2E_CHANNEL=chrome (or msedge) runs the one project against it.
const channel = process.env.AM_E2E_CHANNEL;

export default defineConfig({
  testDir: "e2e",
  fullyParallel: false,
  workers: 1,
  retries: 0,
  reporter: process.env.CI ? [["github"], ["list"]] : "list",
  timeout: 60_000,
  projects: channel
    ? [{ name: `local-${channel}`, use: { ...devices["Desktop Chrome"], channel } }]
    : [
        { name: "chromium", use: { ...devices["Desktop Chrome"] } },
        { name: "webkit", use: { ...devices["Desktop Safari"] } },
        { name: "firefox", use: { ...devices["Desktop Firefox"] } },
        { name: "edge", use: { ...devices["Desktop Edge"], channel: "msedge" } },
      ],
});
