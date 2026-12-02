import { createServer } from "node:http"
import { setTimeout as delay } from "node:timers/promises"

const vllm = {
  tokens: "vllm:generation_tokens_total", ttft: "vllm:time_to_first_token_seconds", latency: "vllm:e2e_request_latency_seconds",
  kv: "vllm:kv_cache_usage_perc", waiting: "vllm:num_requests_waiting", running: "vllm:num_requests_running",
}
const profiles = [
  { name: "vLLM", model: "qwen3-32b", route: "vllm/qwen3-32b", rate: 148, ttft: .044, latency: .64, kv: .48, metrics: vllm },
  {
    name: "SGLang", model: "deepseek-r1-distill-qwen-32b", route: "sglang/deepseek-r1-distill-qwen-32b",
    rate: 192, ttft: .061, latency: .88, kv: .66, token: "infermeter-mock-sglang",
    metrics: {
      tokens: "sglang:generation_tokens_total", ttft: "sglang:time_to_first_token_seconds", latency: "sglang:e2e_request_latency_seconds",
      kv: "sglang:token_usage", waiting: "sglang:num_queue_reqs", running: "sglang:num_running_reqs",
    },
  },
  { name: "Strata", model: "gemma-3-27b-it", route: "strata/gemma-3-27b", rate: 81, ttft: .079, latency: 1.24, kv: .77, metrics: vllm },
  {
    name: "NInfer", model: "qwen3-8b", route: "ninfer/qwen3-8b", rate: 121, ttft: .034, latency: .51, kv: .41,
    metrics: {
      tokens: "ninfer_generation_tokens_total", ttft: "ninfer_time_to_first_token_seconds", latency: "ninfer_request_duration_seconds",
      waiting: "ninfer_requests_waiting", running: "ninfer_requests_running",
    },
  },
  {
    name: "llama.cpp", model: "llama-3.2-3b-instruct", route: "llamacpp/llama-3.2-3b",
    rate: 47, kv: .33, metrics: {
      tokens: "llamacpp:tokens_predicted_total", kv: "llamacpp:kv_cache_usage_ratio",
      waiting: "llamacpp:requests_deferred", running: "llamacpp:requests_processing",
    },
  },
].map((profile, index) => ({ ...profile, index, port: 18710 + index }))

function metricsSource(profile) {
  const started = performance.now()
  let previous = started
  let tokens = 0, requests = 0, ttftSum = 0, latencySum = 0
  return () => {
    const time = performance.now()
    const seconds = (time - previous) / 1000
    previous = time
    const phase = (time - started) / 3300 + profile.index
    const wave = Math.sin(phase) * .6 + Math.sin(phase * 2.7) * .4
    const completed = Math.max(1, Math.round(seconds * 5))
    requests += completed
    tokens += Math.round(seconds * profile.rate * (1 + wave * .2))
    ttftSum += (profile.ttft ?? 0) * completed * (1 + wave * .26)
    latencySum += (profile.latency ?? 0) * completed * (1 + wave * .18)
    const names = profile.metrics
    const lines = [
      [names.tokens, tokens],
      [names.waiting, Math.max(0, Math.round(profile.index + wave * 3))],
      [names.running, Math.round(7 + profile.index * 2 + wave * 4)],
    ]
    if (names.kv) lines.push([names.kv, profile.kv + wave * .05])
    if (names.ttft) lines.push([`${names.ttft}_sum`, ttftSum], [`${names.ttft}_count`, requests])
    if (names.latency) lines.push([`${names.latency}_sum`, latencySum], [`${names.latency}_count`, requests])
    if (profile.name === "Strata") lines.push(["strata:uptime_seconds", (time - started) / 1000])
    return lines.map(([name, value]) => `${name} ${value}\n`).join("")
  }
}

function json(res, status, value) {
  res.writeHead(status, { "content-type": "application/json" }).end(JSON.stringify(value))
}

async function readBody(req) {
  const chunks = []
  let size = 0
  for await (const chunk of req) {
    size += chunk.length
    if (size > 256 * 1024) throw new Error("fixture body exceeds 256 KiB")
    chunks.push(chunk)
  }
  return JSON.parse(Buffer.concat(chunks))
}

function handler(profile) {
  const metrics = metricsSource(profile)
  const usage = { prompt_tokens: 5 + profile.index, completion_tokens: 6, total_tokens: 11 + profile.index }
  const responsesUsage = { input_tokens: usage.prompt_tokens, output_tokens: usage.completion_tokens, total_tokens: usage.total_tokens }
  return async (req, res) => {
    if (profile.token && req.headers.authorization !== `Bearer ${profile.token}`) {
      json(res, 401, { error: { message: "Mock upstream Bearer token is required" } })
      return
    }
    const path = new URL(req.url, "http://127.0.0.1").pathname
    if (req.method === "GET" && path === "/metrics") {
      res.writeHead(200, { "content-type": "text/plain; version=0.0.4" }).end(metrics())
      return
    }
    if (req.method === "GET" && path === "/v1/models") {
      json(res, 200, { object: "list", data: [{ id: profile.model, object: "model", owned_by: profile.name }] })
      return
    }
    if (req.method !== "POST" || !["/v1/chat/completions", "/v1/completions", "/v1/embeddings", "/v1/responses"].includes(path)) {
      json(res, 404, { error: { message: "Mock endpoint does not exist" } })
      return
    }
    let request
    try { request = await readBody(req) }
    catch { json(res, 400, { error: { message: "Expected a small JSON object" } }); return }
    if (request?.model !== profile.model) {
      json(res, 404, { error: { message: `Expected upstream model ${profile.model}` } })
      return
    }
    if (request.mock_scenario === "unavailable") {
      json(res, 503, { error: { message: "Simulated upstream unavailability" } })
      return
    }

    const model = profile.model, text = `Simulated reply from ${profile.name} / ${model}.`
    const meter = request.mock_scenario !== "missing_usage"
    const chat = path === "/v1/chat/completions"
    const responses = path === "/v1/responses"
    const id = `infermeter-mock-${profile.index}`
    if (path === "/v1/embeddings") {
      json(res, 200, { object: "list", model, data: [{ object: "embedding", index: 0, embedding: [.1, -.2, .3] }],
        usage: meter ? { prompt_tokens: usage.prompt_tokens, total_tokens: usage.prompt_tokens } : undefined })
      return
    }
    if (request.stream) {
      res.writeHead(200, { "content-type": "text/event-stream", "cache-control": "no-cache" })
      const frame = (payload) => res.write(`data: ${JSON.stringify(payload)}\r\n\r\n`)
      if (responses) {
        frame({ type: "response.output_text.delta", delta: text })
        await delay(90)
        frame({ type: "response.completed", response: { id, model, usage: meter ? responsesUsage : undefined } })
      } else {
        const object = chat ? "chat.completion.chunk" : "text_completion"
        const choices = chat ? [{ index: 0, delta: { content: text } }] : [{ index: 0, text }]
        frame({ id, object, model, choices })
        await delay(90)
        if (meter && (!chat || request.stream_options?.include_usage === true)) frame({ id, object, model, choices: [], usage })
      }
      res.end("data: [DONE]\r\n\r\n")
    } else if (responses) {
      json(res, 200, { id, object: "response", model, output_text: text, usage: meter ? responsesUsage : undefined })
    } else {
      const choices = chat ? [{ index: 0, message: { role: "assistant", content: text }, finish_reason: "stop" }]
        : [{ index: 0, text, finish_reason: "stop" }]
      json(res, 200, { id, object: chat ? "chat.completion" : "text_completion", model, choices, usage: meter ? usage : undefined })
    }
  }
}

const servers = profiles.map((profile) => {
  const serve = handler(profile)
  return createServer((request, response) => {
    void serve(request, response).catch((error) => response.destroy(error))
  })
})

try {
  await Promise.all(servers.map((server, index) => new Promise((resolve, reject) => {
    server.once("error", reject).listen(profiles[index].port, "127.0.0.1", resolve)
  })))
} catch (error) {
  for (const server of servers) server.close()
  throw error
}
console.table(profiles.map(({ name, model, route, port, token }) => ({ engine: name, model, route, url: `http://127.0.0.1:${port}`, token })))
