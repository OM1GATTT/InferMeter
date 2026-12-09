import { spawnSync } from "node:child_process"
import { copyFileSync, existsSync, writeFileSync } from "node:fs"
import { delimiter, dirname, join } from "node:path"

function run(program, args, capture = false) {
  const result = spawnSync(program, args, {
    stdio: ["inherit", capture ? "pipe" : "inherit", "inherit"],
    encoding: "utf8",
    maxBuffer: 32 * 1024 * 1024,
  })
  if (result.error) throw result.error
  if (result.status !== 0) process.exit(result.status ?? 1)
  return result.stdout
}

function ensureCargo() {
  const cargo = spawnSync("cargo", ["--version"], { stdio: "ignore" })
  if (!cargo.error) return
  if (cargo.error.code !== "ENOENT") throw cargo.error

  const localAppData = process.env.LOCALAPPDATA
  const toolchain = localAppData && join(localAppData, "InferMeter-build")
  if (!toolchain || !existsSync(join(toolchain, "cargo/bin/cargo.exe")) || !existsSync(join(toolchain, "env.ps1"))) {
    console.error("找不到 Cargo。请安装 Rust 的 MSVC 工具链，并在新的 PowerShell 窗口重试。")
    process.exit(1)
  }

  const names = [
    "Path", "CARGO_HOME", "RUSTUP_HOME", "CC", "CXX", "AR",
    "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER", "INCLUDE", "LIB", "DUCKDB_DOWNLOAD_LIB",
    "HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "CARGO_HTTP_PROXY",
  ]
  const command = `
    $ErrorActionPreference = 'Stop'
    [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
    . (Join-Path $env:LOCALAPPDATA 'InferMeter-build/env.ps1')
    $values = @{}
    foreach ($name in @(${names.map((name) => `'${name}'`).join(",")})) {
      $values[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
    }
    $values | ConvertTo-Json -Compress
  `
  const powershell = join(process.env.SystemRoot ?? "C:/Windows", "System32/WindowsPowerShell/v1.0/powershell.exe")
  const values = JSON.parse(run(powershell, ["-NoProfile", "-NonInteractive", "-Command", command], true))
  for (const name of names) {
    if (values[name] == null) delete process.env[name]
    else process.env[name] = values[name]
  }
  console.log("已加载本机 InferMeter 构建环境")
}

const mode = process.argv[2]
if (process.platform !== "win32" || !["dev", "build"].includes(mode)) {
  throw new Error("Use npm run desktop:dev or npm run desktop:build on Windows.")
}

const tauri = join(import.meta.dirname, "../node_modules/@tauri-apps/cli/tauri.js")
ensureCargo()
if (mode === "build") run(process.execPath, [process.env.npm_execpath, "run", "build"])

const cargoArgs = mode === "dev"
  ? ["-p", "infermeter-core"]
  : ["-p", "infermeter", "--release", "--features", "custom-protocol"]
const messages = run("cargo", ["build", "--locked", "--message-format=json-render-diagnostics", ...cargoArgs], true)
  .trim().split(/\r?\n/).filter(Boolean).map((line) => JSON.parse(line))
const duckdb = messages.find((message) =>
  message.reason === "build-script-executed" && message.package_id.includes("libduckdb-sys@"),
)
const library = duckdb && join(duckdb.out_dir, "duckdb.dll")
if (!library || !existsSync(library)) throw new Error("Cargo did not stage the DuckDB runtime.")

if (mode === "dev") {
  process.env.Path = [dirname(library), process.env.Path].join(delimiter)
  run(process.execPath, [tauri, "dev", ...process.argv.slice(3)])
} else {
  const executable = messages.find((message) =>
    message.reason === "compiler-artifact" && message.target.name === "infermeter" && message.executable,
  )?.executable
  if (!executable) throw new Error("Cargo did not produce InferMeter.exe.")
  const destination = join(dirname(executable), "duckdb.dll")
  copyFileSync(library, destination)
  const config = join(dirname(executable), "infermeter-bundle.json")
  const resources = { [destination]: "duckdb.dll", [join(import.meta.dirname, "../LICENSE")]: "LICENSE" }
  if (process.env.INFERMETER_NOTICES_PATH) resources[process.env.INFERMETER_NOTICES_PATH] = "THIRD-PARTY-NOTICES.txt"
  const bundle = { resources }
  const bundleConfig = { bundle }
  const thumbprint = process.env.WINDOWS_CERTIFICATE_THUMBPRINT
  if (thumbprint) {
    bundle.windows = { certificateThumbprint: thumbprint, digestAlgorithm: "sha256", timestampUrl: "http://timestamp.digicert.com", tsp: true }
  }
  if (process.env.TAURI_SIGNING_PRIVATE_KEY) {
    const pubkey = process.env.INFERMETER_UPDATER_PUBLIC_KEY?.trim()
    if (!pubkey) throw new Error("Set INFERMETER_UPDATER_PUBLIC_KEY for signed updates.")
    bundle.createUpdaterArtifacts = true
    bundleConfig.plugins = { updater: { pubkey } }
  }
  writeFileSync(config, JSON.stringify(bundleConfig))
  run(process.execPath, [tauri, "bundle", "--config", config])
}
