import { act, type ComponentProps } from "react"
import { createRoot } from "react-dom/client"
import { afterEach, beforeEach, expect, test, vi } from "vitest"
import { ErrorBoundary } from "../../src/ErrorBoundary"
import { LanguageContext } from "../../src/locale"
import { ExportDialog } from "../../src/Dialogs"
import { api, endpointFailureLabel } from "../../src/api"

const mocks = vi.hoisted(() => ({ save: vi.fn(), invoke: vi.fn() }))
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke: mocks.invoke, Channel: vi.fn() }))
vi.mock("@tauri-apps/plugin-dialog", () => ({ save: mocks.save }))

let host: HTMLDivElement
let root: ReturnType<typeof createRoot>
const reactTest = globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT: boolean }

beforeEach(() => {
  reactTest.IS_REACT_ACT_ENVIRONMENT = true
  HTMLDialogElement.prototype.showModal ??= function () { this.setAttribute("open", "") }
  HTMLDialogElement.prototype.close ??= function () { this.removeAttribute("open") }
  document.documentElement.lang = "en"
  host = document.createElement("div")
  document.body.append(host)
  root = createRoot(host)
})

afterEach(() => {
  act(() => root.unmount())
  host.remove()
  vi.restoreAllMocks()
  vi.clearAllMocks()
})

test("a render failure can be retried with bilingual recovery UI", () => {
  vi.spyOn(console, "error").mockImplementation(() => undefined)
  let broken = true
  function Chart() {
    if (broken) throw new Error("test render failure")
    return <p>Chart ready</p>
  }
  act(() => root.render(<ErrorBoundary area="charts"><Chart /></ErrorBoundary>))
  expect(host.querySelector('[role="alert"]')?.textContent).toContain("The charts could not be displayed.")
  broken = false
  act(() => host.querySelector("button")?.click())
  expect(host.textContent).toBe("Chart ready")
})

test("JSON export sends the full interval and a native .json destination", async () => {
  const done = vi.fn()
  const target: ComponentProps<typeof ExportDialog>["target"] = { id: "fixture", name: "Test", url: "http://127.0.0.1", metricsUrl: "", engine: "vllm", intervalMs: 500, enabled: true, hasToken: false }
  const start = Date.now() - 5000
  const end = Date.now()
  mocks.save.mockResolvedValue("C:/isolated/metrics.json")
  const exportMetrics = vi.spyOn(api, "exportMetrics")
  act(() => root.render(<LanguageContext value="en"><ExportDialog target={target} start={start} end={end} done={done} close={() => undefined} /></LanguageContext>))
  const select = document.querySelector("select")!
  act(() => { select.value = "json"; select.dispatchEvent(new Event("change", { bubbles: true })) })
  expect(document.querySelector('input[name="time"]')).toBeNull()
  await act(async () => { document.querySelector("form")!.dispatchEvent(new SubmitEvent("submit", { bubbles: true, cancelable: true })) })
  expect(exportMetrics).toHaveBeenCalledWith("fixture", start, end, "C:/isolated/metrics.json")
  expect(done).toHaveBeenCalledWith(null)
})

test("preserves the HTTP status when formatting probe failures", () => {
  expect(endpointFailureLabel({ kind: "http", status: 401 }, (_, en) => en)).toBe("Endpoint returned HTTP 401")
})
