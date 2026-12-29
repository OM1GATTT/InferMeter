import { expect, test } from "@playwright/test"
import { readFile } from "node:fs/promises"

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("infermeter-language", "en"))
})

test("dashboard preview supports chart details, time ranges, and settings", async ({ page }) => {
  await page.goto("http://127.0.0.1:1429")
  await expect(page.getByRole("heading", { name: "Performance dashboard" })).toBeVisible()
  const expand = page.locator("button.metric-expand").first()
  await expand.click()
  await expect(page.getByRole("dialog")).toBeVisible()
  await page.keyboard.press("Escape")
  await expect(page.getByRole("dialog")).toHaveCount(0)
  const hour = page.getByRole("button", { name: "1 hour", exact: true })
  await hour.click()
  await expect(hour).toHaveAttribute("aria-pressed", "true")
  await page.getByRole("button", { name: "Settings", exact: true }).click()
  await expect(page.getByRole("heading", { name: "Settings", exact: true })).toBeVisible()
})

test("headless dashboard authenticates, recovers a failed history request, and downloads data", async ({ page, request }) => {
  const url = "http://127.0.0.1:18750"
  const token = "infermeter-e2e-management-token"
  const headers = { Authorization: `Bearer ${token}` }
  expect((await request.get(`${url}/api/status`)).status()).toBe(401)
  await page.goto(url)
  await page.getByLabel("Management token").fill("wrong-token")
  await page.getByRole("button", { name: "Sign in" }).click()
  await expect(page.getByRole("alert")).toHaveText("Invalid management token.")
  await page.getByLabel("Management token").fill(token)
  await page.getByRole("button", { name: "Sign in" }).click()
  await expect(page.getByRole("heading", { name: "Performance dashboard" })).toBeVisible()
  await page.locator(".add-instance").click()
  await page.locator('input[name="url"]').fill("http://127.0.0.1:18710")
  await page.locator('input[name="name"]').fill("Browser mock vLLM")
  await page.locator(".target-form button[type=submit], .target-form footer button:last-child").last().click()
  await expect(page.getByRole("heading", { name: "Browser mock vLLM" })).toBeVisible()
  const sglang = await request.post(`${url}/api/commands/save_target`, {
    headers, data: { input: { name: "Mock SGLang", url: "http://127.0.0.1:18711", token: "infermeter-mock-sglang", engine: "sglang", intervalMs: 200, enabled: true } },
  })
  expect(sglang.ok()).toBeTruthy()
  await expect.poll(async () => {
    const response = await request.post(`${url}/api/commands/dashboard`, { headers, data: {} })
    return (await response.json()).cards.filter(card => typeof card.reading.latest?.values[4] === "number").map(card => card.reading.latest.engine).sort()
  }).toEqual(["sglang", "vllm"])

  const route = "**/api/commands/history"
  await page.route(route, intercept => intercept.fulfill({ status: 503, json: { error: "Fixture history unavailable" } }))
  await page.getByRole("button", { name: "1 hour", exact: true }).click()
  await expect(page.getByRole("alert")).toHaveText("Fixture history unavailable")
  await page.unroute(route)
  await page.getByRole("button", { name: "5 min", exact: true }).click()
  await expect(page.getByText("Fixture history unavailable")).toHaveCount(0)
  // Live readings can precede the first persisted batch used by history and export.
  const running = page.getByRole("article").filter({ has: page.getByRole("heading", { name: "Running requests" }) })
  await expect(running.locator(".metric-plot.has-chart")).toBeVisible()
  await page.getByRole("button", { name: "Export metrics", exact: true }).click()
  await page.getByLabel("Format").selectOption("json")
  const downloaded = page.waitForEvent("download")
  await page.getByRole("button", { name: "Download metrics" }).click()
  const result = JSON.parse(await readFile((await (await downloaded).path())!, "utf8"))
  expect(result.schemaVersion).toBe(1)
  expect(result.metrics.map(metric => metric.unit)).toEqual(["ms", "tok/s", "%", "count", "count", "ms"])
  expect(result.points.some(point => point.values[4] > 0)).toBeTruthy()
})
