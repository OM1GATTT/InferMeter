# InferMeter

[简体中文](README.md)

InferMeter is a performance dashboard and optional OpenAI-compatible gateway for self-hosted LLM inference. It tracks latency, generated tokens per second, KV cache utilization, and request load. It supports vLLM, SGLang, Strata, NInfer, and llama.cpp metrics.

## Windows desktop

Install the x64 NSIS package from GitHub Releases when available. To build from source, use Node.js 22.12+, the Rust 1.94+ MSVC toolchain, Visual Studio C++ build tools, and WebView2.

```powershell
npm ci
npm run desktop:dev
npm run desktop:build
```

The installer is written to `target/release/bundle/nsis/`. The optional model gateway starts disabled and defaults to `127.0.0.1:8765`. The desktop app writes rotating JSONL logs in `logs` under its local data directory. A release built with the production updater public key checks for updates at startup and installs after confirmation. The first updater-enabled release requires a manual install.

## Linux server

On Linux x64 or ARM64, run Docker Compose from the repository.

```bash
export INFERMETER_ADMIN_TOKEN="$(openssl rand -hex 32)"
docker compose up -d --build
```

Open `http://127.0.0.1:8750/` on the host or through an SSH port forward. Enter the management token and add an inference service address reachable from the container. For deployments with an HTTPS reverse proxy, keep the dashboard and management API on the same origin. To use the mapped gateway port, configure `0.0.0.0:8765` in the dashboard and create a separate client API key. Keep the named `infermeter-data` volume for persistence and back it up while the service is stopped.

With Node.js and Rust installed, `npm ci && npm run build` builds the web assets. Start the server with `cargo run --locked -p infermeter-server -- --data-dir ./data --web-dir ./dist --management-bind 127.0.0.1:8750`. Set `INFERMETER_ADMIN_TOKEN` or `INFERMETER_ADMIN_TOKEN_FILE` before launch. Linux release images use `ghcr.io/om1gattt/infermeter:vX.Y.Z` when published.

## Metrics and tests

The export dialog supports Prometheus scrape text and normalized metrics JSON. The JSON uses UTC epoch milliseconds, keeps zero distinct from missing values, and includes retained samples and the minimum/maximum values of 10-second and 60-second buckets. A selected range is capped at 30 days and 128 MiB.

```bash
npm test
npm run build
npx playwright install chromium
npm run test:e2e
cargo test --locked -p infermeter-core -p infermeter-server
```

InferMeter is licensed under [MIT](LICENSE). See the [third-party notices](THIRD_PARTY.md) for bundled components.
