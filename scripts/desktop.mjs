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

const mode = process.argv[2]
if (process.platform !== "win32" || !["dev", "build"].includes(mode)) {
  throw new Error("Use npm run desktop:dev or npm run desktop:build on Windows.")
}

const tauri = join(import.meta.dirname, "../node_modules/@tauri-apps/cli/tauri.js")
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
  writeFileSync(config, JSON.stringify({ bundle: { resources: { [destination]: "duckdb.dll" } } }))
  run(process.execPath, [tauri, "bundle", "--config", config])
}
