import { defineConfig } from "@playwright/test"

export default defineConfig({
  testDir: "tests/e2e",
  workers: 1,
  timeout: 60_000,
  expect: { timeout: 10_000 },
  use: {
    browserName: "chromium",
    channel: process.env.INFERMETER_E2E_CHANNEL || undefined,
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
  },
  reporter: process.env.CI ? [["list"], ["html", { open: "never" }]] : "list",
  webServer: [
    { command: "npm run dev -- --host 127.0.0.1 --port 1429", url: "http://127.0.0.1:1429" },
    { command: "npm run mock:upstreams", url: "http://127.0.0.1:18710/metrics" },
    { command: "node scripts/e2e-server.mjs", url: "http://127.0.0.1:18750/healthz", timeout: 420_000 },
  ],
})
