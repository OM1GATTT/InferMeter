import assert from "node:assert/strict"
import { execFile } from "node:child_process"
import { randomUUID } from "node:crypto"
import { createServer } from "node:http"
import { setTimeout } from "node:timers/promises"
import { promisify } from "node:util"

const docker = promisify(execFile)
const run = async (...args) => (await docker("docker", args)).stdout.trim()
const image = process.argv[2] ?? "infermeter:local"
const name = `infermeter-smoke-${randomUUID()}`
const volume = `${name}-data`
const admin = "fixture-server-management-token"
const secret = "fixture-upstream-secret"
const prompt = "fixture-private-prompt"
const reply = "fixture-private-reply"

const upstream = createServer(async (req, res) => {
  if (req.headers.authorization !== `Bearer ${secret}`) return res.writeHead(401).end()
  if (req.url === "/metrics") return res.end("vllm:num_requests_running 3\nfixture_metric 42\n")
  if (req.url !== "/v1/chat/completions") return res.writeHead(404).end()
  const chunks = []
  for await (const chunk of req) chunks.push(chunk)
  const body = JSON.parse(Buffer.concat(chunks).toString())
  if (body.stream) {
    res.writeHead(200, { "Content-Type": "text/event-stream" })
    return res.end(`data: ${JSON.stringify({ choices: [{ delta: { content: reply } }] })}\n\ndata: {"usage":{"total_tokens":4}}\n\ndata: [DONE]\n\n`)
  }
  res.writeHead(200, { "Content-Type": "application/json" })
  res.end(JSON.stringify({ choices: [{ message: { content: reply } }], usage: { total_tokens: 3 } }))
})

async function eventually(task, name) {
  const deadline = Date.now() + 30_000
  let last
  do {
    try {
      const result = await task()
      if (result) return result
    } catch (error) { last = error }
    await setTimeout(250)
  } while (Date.now() < deadline)
  throw new Error(`${name} did not become ready`, { cause: last })
}

async function fetchFrom(base, path, token, body) {
  const headers = token ? { Authorization: `Bearer ${token}` } : {}
  if (body !== undefined) headers["Content-Type"] = "application/json"
  return fetch(`${base}${path}`, { headers, method: body === undefined ? "GET" : "POST", body: JSON.stringify(body), signal: AbortSignal.timeout(8000) })
}

async function main() {
  await new Promise((resolve, reject) => upstream.once("error", reject).listen(0, "0.0.0.0", resolve))
  await run("volume", "create", volume)
  await run("run", "-d", "--name", name, "--stop-timeout", "15", "--add-host", "host.docker.internal:host-gateway",
    "--mount", `type=volume,source=${volume},target=/data`, "-p", "127.0.0.1::8750", "-p", "127.0.0.1::8765",
    "-e", `INFERMETER_ADMIN_TOKEN=${admin}`, "-e", "RUST_LOG=infermeter_core=debug,infermeter_server=info", image)
  let management = `http://${await run("port", name, "8750/tcp")}`
  const gateway = `http://${await run("port", name, "8765/tcp")}`
  const command = async (name, body = {}) => {
    const response = await fetchFrom(management, `/api/commands/${name}`, admin, body)
    const result = await response.json()
    assert.equal(response.status, 200, `${name}: ${JSON.stringify(result)}`)
    return result
  }
  await eventually(async () => (await fetchFrom(management, "/readyz")).ok, "management API")
  assert.equal(await run("inspect", "--format", "{{.Config.User}}", name), "10001:10001")
  assert.equal((await fetchFrom(management, "/healthz")).status, 200)
  const html = await (await fetchFrom(management, "/")).text()
  assert.match(html, /name="infermeter-server"/)
  const js = html.match(/src="(\/assets\/[^" ]+\.js)"/)?.[1]
  assert.ok(js)
  assert.equal((await fetchFrom(management, js)).status, 200)
  assert.equal((await fetchFrom(management, "/api/status")).status, 401)
  assert.equal((await command("gateway")).listening, false)

  const start = Date.now() - 1000
  const { id } = await command("save_target", { input: { name: "Fixture", url: `http://host.docker.internal:${upstream.address().port}`,
    engine: "vllm", enabled: true, intervalMs: 100, token: secret } })
  const recent = () => ({ id, start, end: Date.now(), maxPoints: 920 })
  await eventually(async () => (await command("history", recent())).points[4].some(([, value]) => value === 3), "normalized metrics")
  const raw = await fetchFrom(management, "/api/metrics/raw", admin, recent())
  assert.equal(raw.status, 200)
  assert.match(await raw.text(), /fixture_metric 42/)
  await command("save_route", { route: { model: "fixture", targetId: id, upstreamModel: "fixture-upstream" } })
  const { secret: key } = await command("create_key", { input: { name: "Client", dailyRequests: 10 } })
  assert.equal((await fetchFrom(management, "/api/instances", key)).status, 401)
  await command("configure_gateway", { input: { enabled: true, port: 8765, bindHost: "0.0.0.0" } })
  assert.equal((await fetchFrom(gateway, "/api/status", admin)).status, 404)
  assert.equal((await fetchFrom(gateway, "/v1/models", admin)).status, 401)
  const requestIds = []
  for (const stream of [false, true]) {
    const response = await fetchFrom(gateway, "/v1/chat/completions", key, { model: "fixture", messages: [{ role: "user", content: prompt }], stream })
    assert.equal(response.status, 200)
    requestIds.push(response.headers.get("x-request-id"))
    assert.match(await response.text(), stream ? /\[DONE\]/ : /total_tokens/)
  }
  assert.equal((await command("usage")).length, 2)
  await run("stop", name)
  assert.equal(await run("inspect", "--format", "{{.State.ExitCode}}", name), "0")
  await run("start", name)
  management = `http://${await run("port", name, "8750/tcp")}`
  await eventually(async () => (await fetchFrom(management, "/readyz")).ok, "restarted server")
  assert.equal((await command("dashboard")).cards[0].target.id, id)
  assert.equal((await command("gateway")).listenAddress, "0.0.0.0:8765")
  assert.ok((await command("history", recent())).points[4].length > 0)

  const output = await run("logs", name)
  const logs = output.split("\n").map(line => JSON.parse(line).fields)
  for (const request_id of requestIds) {
    assert.ok(logs.some(event => event.request_id === request_id && event.message === "gateway request admitted"))
    assert.ok(logs.some(event => event.request_id === request_id && event.message === "gateway request settled"))
  }
  assert.ok(logs.some(event => event.message === "shutdown requested"))
  for (const sensitive of [admin, key, secret, prompt, reply]) assert.ok(!output.includes(sensitive))
  console.log("Container smoke passed: authenticated UI/API, collection, export, gateway, grace period, volume, and JSON logs")
}

try {
  await main()
} catch (error) {
  const logs = await run("logs", name).catch(() => "")
  if (logs) console.error(logs)
  throw error
} finally {
  upstream.close()
  await run("rm", "-f", name).catch(() => {})
  await run("volume", "rm", volume).catch(() => {})
}
