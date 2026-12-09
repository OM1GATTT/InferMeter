import { spawn } from "node:child_process"
import { mkdtemp, rm } from "node:fs/promises"
import { tmpdir } from "node:os"
import { join } from "node:path"

const data = await mkdtemp(join(tmpdir(), "infermeter-e2e-"))
const server = spawn("cargo", ["run", "--locked", "-p", "infermeter-server", "--", "--data-dir", data, "--management-bind", "127.0.0.1:18750"], {
  env: { ...process.env, INFERMETER_ADMIN_TOKEN: "infermeter-e2e-management-token" },
  stdio: "inherit", windowsHide: true,
})
for (const signal of ["SIGINT", "SIGTERM"]) process.once(signal, () => server.kill(signal))
let status = 1
try {
  status = await new Promise((resolve, reject) => {
    server.once("error", reject)
    server.once("exit", code => resolve(code ?? 1))
  })
} finally {
  await rm(data, { recursive: true, force: true })
}
process.exitCode = status
