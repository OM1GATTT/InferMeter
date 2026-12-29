import { Channel, invoke } from "@tauri-apps/api/core"
import type { Translate } from "./locale"

export type Engine = "auto" | "vllm" | "sglang" | "strata" | "ninfer" | "llama_cpp"
export type Point = [number, number | null]
export type Theme = "system" | "light" | "dark"
export const collectionInterval = { min: 100, max: 60_000, initial: 500 }

export const engines: Record<Engine, string> = {
  auto: "Auto-detect", vllm: "vLLM", sglang: "SGLang", strata: "Strata", ninfer: "NInfer", llama_cpp: "llama.cpp",
}

export const metricNames = [
  ["首 Token 延迟", "Time to first token"], ["输出吞吐", "Output throughput"],
  ["KV Cache 占用", "KV cache utilization"], ["排队请求", "Queued requests"],
  ["运行请求", "Running requests"], ["端到端延迟", "End-to-end latency"],
] as const

export type Target = {
  id: string
  name: string
  url: string
  metricsUrl: string
  engine: Engine
  intervalMs: number
  enabled: boolean
  hasToken: boolean
}

export type TargetInput = Omit<Target, "id" | "hasToken"> & { token?: string }
export type CheckKind = "metrics" | "models"
export type EndpointFailure =
  | { kind: "http"; status: number }
  | { kind: "timeout" | "connect" | "body_interrupted" | "too_large" | "invalid_body" }
export type CheckResult =
  | { kind: "metrics"; durationMs: number; engine: Engine; supported: boolean[] }
  | { kind: "models"; durationMs: number; models: string[] }
  | { kind: "failed"; failure: EndpointFailure }

export type BenchmarkInput = {
  model: string; settings: string; cacheCondition: "as_is" | "cleared_before_run"
}
export type BenchmarkFailure =
  | { kind: "http"; status: number }
  | { kind: "timeout" | "connect" | "not_streaming" | "body_interrupted" | "response_error" | "no_text" }
export type BenchmarkSample = { firstContentMs: number | null; durationMs: number; failure: BenchmarkFailure | null }
export type BenchmarkCase = { name: "short" | "long"; warmup: BenchmarkSample; samples: BenchmarkSample[] }
export type BenchmarkRun = {
  id: string; startedAt: number; serviceUrl: string; suiteVersion: number; input: BenchmarkInput; cases: BenchmarkCase[]
}
export type BenchmarkHistory = { latest: BenchmarkRun | null; baseline: BenchmarkRun | null }

export type Sample = { time: number; engine: Engine; values: (number | null)[]; supported: boolean[] }
export type Card = {
  target: Target
  reading: { latest: Sample | null; lastSuccess: number | null; error: string | null; scrapeMs: number | null }
}
export type Dashboard = { cards: Card[]; storageError: string | null }
export type History = { points: Point[][] }
export type GatewayInput = { enabled: boolean; port: number; adminToken?: string }
export type ModelRoute = { model: string; targetId: string; upstreamModel: string }
export type KeyInput = { name: string; dailyRequests: number | null; dailyTokens: number | null }
export type ClientKey = KeyInput & { id: string; prefix: string; revoked: boolean }
export type NewKey = { key: ClientKey; secret: string }
export type UsageRow = {
  id: number; time: number; keyName: string; model: string; outcome: string; status: number | null
  inputTokens: number | null; outputTokens: number | null; totalTokens: number | null
  durationMs: number | null; firstContentMs: number | null; failureKind: string | null
}
export type Gateway = {
  config: { enabled: boolean; port: number; hasAdminToken: boolean }
  listening: boolean; error: string | null; routes: ModelRoute[]; keys: ClientKey[]
}

export const api = {
  dashboard: () => invoke<Dashboard>("dashboard"),
  saveTarget: (input: TargetInput, id?: string) => invoke<Target>("save_target", { input, id }),
  checkTarget: (input: TargetInput, kind: CheckKind, id?: string) => invoke<CheckResult>("check_target", { input, kind, id }),
  listTargetModels: (targetId: string) => invoke<Extract<CheckResult, { kind: "models" | "failed" }>>("list_target_models", { targetId }),
  benchmarks: (targetId: string) => invoke<BenchmarkHistory>("benchmarks", { targetId }),
  runBenchmark: (id: string, targetId: string, input: BenchmarkInput, onProgress: (value: [number, number]) => void) =>
    invoke<BenchmarkRun | null>("run_benchmark", { id, targetId, input, progress: new Channel(onProgress) }),
  cancelBenchmark: (id: string) => invoke<void>("cancel_benchmark", { id }),
  saveBaseline: (targetId: string, runId: string) => invoke<void>("save_baseline", { targetId, runId }),
  deleteTarget: (id: string) => invoke<void>("delete_target", { id }),
  history: (id: string, start: number, end: number) => invoke<History>("history", { id, start, end, maxPoints: 920 }),
  exportRaw: (id: string, start: number, end: number, path: string) => invoke<number>("export_raw", { id, start, end, path }),
  gateway: () => invoke<Gateway>("gateway"),
  configureGateway: (input: GatewayInput) => invoke<void>("configure_gateway", { input }),
  saveRoute: (route: ModelRoute) => invoke<void>("save_route", { route }),
  deleteRoute: (model: string) => invoke<void>("delete_route", { model }),
  createKey: (input: KeyInput) => invoke<NewKey>("create_key", { input }),
  revokeKey: (id: string) => invoke<void>("revoke_key", { id }),
  usage: () => invoke<UsageRow[]>("usage"),
}

export function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

export function dateTime(value: number, language: string) {
  return new Intl.DateTimeFormat(language, { month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", second: "2-digit", hour12: false }).format(value)
}

export function endpointFailureLabel(failure: EndpointFailure, t: Translate) {
  switch (failure.kind) {
    case "http": return t("端点返回 HTTP ", "Endpoint returned HTTP ") + failure.status
    case "timeout": return t("请求超时（5 秒）", "Request timed out (5 s)")
    case "connect": return t("无法连接端点", "Could not reach endpoint")
    case "body_interrupted": return t("响应传输中断", "Response interrupted")
    case "too_large": return t("响应超过大小限制", "Response exceeded the size limit")
    case "invalid_body": return t("响应格式无效", "Invalid response format")
  }
}
