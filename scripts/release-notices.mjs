import { execFileSync } from "node:child_process"
import { readdirSync, readFileSync, writeFileSync } from "node:fs"
import { dirname, resolve } from "node:path"

const root = resolve(import.meta.dirname, "..")
const output = process.argv[2]
if (!output) throw new Error("Usage: node scripts/release-notices.mjs OUTPUT [cargo-target]")
const sections = [readFileSync(resolve(root, "THIRD_PARTY.md"), "utf8").trim(),
  "## DuckDB native library\n\n" + readFileSync(resolve(root, "third-party/duckdb-LICENSE.txt"), "utf8").trim()]

function addPackage(name, version, license, path) {
  const names = readdirSync(path, { withFileTypes: true })
    .filter(file => file.isFile() && /^(licen[cs]e|copying|notice|ofl)([._-].*|s)?$/i.test(file.name))
    .map(file => file.name).sort()
  sections.push(`## ${name} ${version} (${license ?? "see package files"})\n\n${names.map(name => `### ${name}\n\n${readFileSync(resolve(path, name), "utf8").trim()}`).join("\n\n")}`)
}

const lock = JSON.parse(readFileSync(resolve(root, "package-lock.json"), "utf8"))
for (const [path, info] of Object.entries(lock.packages)) {
  if (!path || info.dev) continue
  addPackage(info.name ?? path.split("node_modules/").at(-1), info.version, info.license, resolve(root, path))
}

if (process.argv[3]) {
  const target = process.argv[3]
  const metadata = JSON.parse(execFileSync("cargo", ["metadata", "--locked", "--format-version", "1", "--filter-platform", target],
    { cwd: root, encoding: "utf8", maxBuffer: 64 * 1024 * 1024 }))
  const packages = new Map(metadata.packages.map(pkg => [pkg.id, pkg]))
  const nodes = new Map(metadata.resolve.nodes.map(node => [node.id, node]))
  const application = metadata.packages.find(pkg => pkg.name === "infermeter" && !pkg.source)
  if (!application) throw new Error("Desktop package missing in Cargo metadata")
  const pending = [application.id]
  const visited = new Set()
  while (pending.length) {
    const id = pending.pop()
    if (visited.has(id)) continue
    visited.add(id)
    for (const dependency of nodes.get(id)?.deps ?? []) {
      if (dependency.dep_kinds.some(kind => kind.kind === null)) pending.push(dependency.pkg)
    }
  }
  for (const pkg of Array.from(visited, id => packages.get(id)).filter(pkg => pkg.source).sort((a, b) => a.name.localeCompare(b.name))) {
    addPackage(pkg.name, pkg.version, pkg.license, dirname(pkg.manifest_path))
  }
}

writeFileSync(output, sections.join("\n\n") + "\n")
