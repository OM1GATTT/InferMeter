# InferMeter

[English documentation](README.en.md)

InferMeter 提供 Windows 11 桌面应用和 Linux 无界面服务。添加一个推理实例 URL 即可查看延迟、吞吐、KV 缓存占用和请求负载。模型网关可选启用，用同一个 OpenAI 兼容入口连接多个上游。

## Linux 服务

在 Linux x64 或 ARM64 主机上，使用 Docker Compose 从源码启动。先在 shell 中生成并保存独立管理凭据，再将它输入浏览器登录页。

```bash
export INFERMETER_ADMIN_TOKEN="$(openssl rand -hex 32)"
docker compose up -d --build
docker compose ps
```

管理看板在宿主机 `http://127.0.0.1:8750/`，可通过 SSH 端口转发访问。对网络开放时，在现有 HTTPS 反向代理上为看板和网关使用各自的入口，浏览器端的看板和 `/api` 保持同源。管理凭据也可以通过 `INFERMETER_ADMIN_TOKEN_FILE` 传入单独的容器，确保容器用户 `10001` 能读该文件。管理 API 和客户端 `sk-im-` 密钥各自独立。

从看板添加容器能访问的上游服务 URL。推理引擎在同一个 Compose 网络时，使用服务名和端口。容器里的 `localhost` 指向容器自身。若要通过 Compose 映射的端口访问网关，在看板创建路由和客户端密钥，然后将网关监听地址设为 `0.0.0.0`、端口设为 `8765` 并启用。若在 HTTPS 反代后提供网关，客户端 Base URL 填反代对外提供的 `/v1` 地址。

Server 也可直接从源码运行。`npm run build` 后执行 `cargo run --locked -p infermeter-server -- --data-dir ./data --web-dir ./dist --management-bind 127.0.0.1:8750`。运行时还可分别用 `INFERMETER_DATA_DIR`、`INFERMETER_WEB_DIR` 和 `INFERMETER_MANAGEMENT_BIND` 设置默认值。`/healthz` 和 `/readyz` 返回最小健康状态。服务收到 `SIGTERM` 后停止接收请求，允许在途请求完成并刷写已排队的采集记录。

提交到 `main` 或发起 PR 时，GitHub Actions 自动构建前端、Windows 安装包和 Linux AMD64、ARM64 容器镜像。测试在本地运行。正式 GitHub Release 使用 `vX.Y.Z` tag，工作流在两种架构的镜像构建成功后发布 `ghcr.io/om1gattt/infermeter:vX.Y.Z`。镜像发布后可用 `INFERMETER_IMAGE` 指定精确 tag，再执行 `docker compose pull` 和 `docker compose up -d --no-build`。

数据存放在 Compose 的 `infermeter-data` 卷。升级前停写并备份完整 `/data`，其中包括 SQLite、WAL 和 DuckDB 文件。可用以下命令生成备份，恢复时将完整备份解压到同一服务使用的空卷，保留文件所有权。

```bash
docker compose stop infermeter
docker compose run --rm --no-deps -T --entrypoint tar infermeter -C /data -czf - . > infermeter-data.tar.gz
docker compose up -d
```

Server 日志为 JSON，使用 `docker compose logs infermeter` 查看，可用 `RUST_LOG` 调整级别。网关响应的 `X-Request-Id` 可关联结算日志，设置 `RUST_LOG=infermeter_core=debug,infermeter_server=info` 后可同时查看准入事件。Windows 桌面端将每日轮转的 JSONL 日志写入其本地数据目录下的 `logs`。

## 开发与构建

使用 Node.js 22.12+、Rust 1.94+ 的 MSVC 工具链、Visual Studio C++ 构建工具和 WebView2。首次构建会下载与 Cargo 锁文件匹配的 DuckDB 原生库。发布脚本把 DLL 随安装包一起打包。[Tauri 的 Windows 构建要求](https://v2.tauri.app/start/prerequisites/#windows)

```powershell
npm ci
npm run desktop:dev
```

如果 `PATH` 中找不到 Cargo，桌面启动脚本会尝试加载本机已有的 `%LOCALAPPDATA%\InferMeter-build\env.ps1`，环境变量仅在本次启动中生效。

```powershell
cargo test --locked -p infermeter-core -- --nocapture
npm run build
npm run desktop:build
```

Windows x64 安装包默认输出到 `target/release/bundle/nsis/`。运行 `npm run dev` 可在浏览器预览演示看板，采集、网关和文件导出由桌面后端提供。

### 模拟上游

运行 `npm run mock:upstreams` 会在 `127.0.0.1:18710` 至 `18714` 启动五个演示端点。终端会列出每个引擎的服务 URL、上游模型名、建议的网关别名和模拟凭据。各端点提供持续变化的 Prometheus 指标，并支持用于验证网关的普通响应、SSE 和用量字段。

在另一个 PowerShell 窗口运行 `npm run desktop:demo`，打开使用独立配置数据库的模拟版桌面应用。该入口会复用上次配置的模拟实例和路由。

### 本地 NInfer 上游

RTX 50 系列可用 Bonsai 2.5 模型套件下载权重、启动本机 NInfer 服务并采集真实请求指标。 [下载和接入指南](model-kits/README.md)

## 添加实例

填写服务根地址、以 `/v1` 结尾的地址，或直接填写 `/metrics` URL。带路径前缀的 OpenAI 兼容代理也可以添加。高级设置支持覆盖指标 URL、设置 Bearer token 和修改默认 500 ms 的采集间隔。

可自动识别 vLLM、SGLang、Strata 的 Prometheus 兼容输出、NInfer 和 llama.cpp，也可手动指定。vLLM 兼容输出没有 Strata 专属指标时，会识别为 vLLM，归一化结果相同。SGLang 需启用 `--enable-metrics`，llama.cpp 需启用 `--metrics`。可在当前或自定义历史区间内选择要导出的抓取时间。

| 指标 | 归一化方式 |
| --- | --- |
| 首 Token、端到端延迟 | 相邻抓取间的请求直方图增量均值，单位 ms |
| 输出吞吐 | 生成 Token 计数的增量速率，或上游直接提供的速率 |
| KV Cache 占用 | 上游暴露的占用比例，显示为百分比 |
| 排队、运行请求 | 上游当前的请求计数 |

看板会区分上游未提供的指标和所选区间没有观测的指标。延迟只在有新观测的采样区间内绘制，空闲时可查看所选区间内最近一次观测。NInfer 适配器也接受其 `llamacpp:` 兼容指标名。 [vLLM](https://docs.vllm.ai/en/stable/usage/metrics/) · [SGLang](https://github.com/sgl-project/sglang/blob/main/docs/docs/references/production_metrics.mdx) · [Strata](https://github.com/ZSKYC/Strata-N/blob/main/docs/DETAILS.md) · [NInfer](https://github.com/Neroued/ninfer/blob/master/docs/serving.md) · [llama.cpp](https://github.com/ggml-org/llama.cpp/blob/master/tools/server/README.md)

添加或编辑实例时，「测试指标连接」会显示可识别的引擎和看板支持的指标。「测试模型列表」独立验证上游的 `/v1/models`。两项测试都使用表单当前内容，仅保存时才更新实例。

## 实例测速

在实例页点击「测速」，选择或填写上游模型名。短提示和长提示各预热一次，再串行执行三次正式请求。成功的流式请求计入成功率，并用于计算客户端首段文本和完整响应耗时的中位数。重复提示可能命中上游缓存。

可以按实例保存一轮基线，再通过「再测一次」比较改动。仅在服务地址、模型、测试方案版本和声明的缓存条件一致时计算变化量。运行配置备注由用户填写，最近一次结果和基线保存在本机。

## 模型网关

1. 在模型网关页选择已添加的实例，配置「客户端模型名 → 上游模型名」。
2. 创建客户端密钥并保存完整的 `sk-im-` 密钥。可设置每日请求和 Token 配额。
3. 启用网关，在客户端中填写 Base URL `http://127.0.0.1:8765/v1`、密钥和客户端模型名。

支持 `GET /v1/models` 和 `POST /v1/{chat/completions,completions,embeddings,responses}`，具体能力由上游提供。流式响应直接转发，网关从普通响应和 SSE 中提取用量。对于 Chat Completions，网关在请求未指定 `stream_options` 时开启 `include_usage`。兼容上游可接受显式传入的 `{"stream_options":{"include_usage":false}}`。

网关默认关闭，监听地址默认为 `127.0.0.1`。可在设置里调整 IPv4/IPv6 监听地址、端口和客户端 Base URL。Server 的 `GET /api/status`、`GET /api/instances` 和 `GET /api/usage` 位于独立的管理端口，使用管理 Bearer token。Windows 桌面管理使用应用内部接口，升级后模型端口仅提供 `/v1/*`。

请求配额在转发前按 UTC 日事务校验，计入已转发的请求。Token 配额按上游回报的实际用量计算，同一受 Token 配额限制的密钥同一时间仅允许一条请求。单条请求可能超过其剩余 Token 配额。成功响应缺少用量时，受 Token 限制的密钥当日暂停接受后续请求。用量记录显示上游提供的 Token 数和请求结果。「用量与请求诊断」可在最近 100 条记录中按模型和异常状态筛选，按总耗时排序。网关从开始处理请求计时，实际收到流式文本时才记录首段文本耗时。历史记录中未采集的耗时显示为空。

## 数据与绘图

- `crates/core` 负责实例配置、采集、指标归一化、存储和网关。`src-tauri` 提供桌面 IPC 和文件对话框。React 界面位于 `src`。
- `%LOCALAPPDATA%\com.infermeter.desktop` 存放 SQLite WAL 配置和用量账本，以及 DuckDB 时序数据。网关密钥与管理 token 以哈希保存。上游 Bearer 凭据存放于本机数据库，供采集和代理请求使用。
- 完整采样与压缩的原始指标约保留 48 小时。归一化数据随后依次聚合到 10 秒桶（7 天内）和 60 秒桶（30 天内），保留每个指标的低点与高点。
- 每次查询从 DuckDB 读取选中区间，按窗口保留峰谷，向每张 ECharts Canvas 图传输最多约 920 个点。原始抓取可单独导出。

- 「导出指标」可下载选定区间的归一化时序 JSON。格式版本为 `schemaVersion: 1`，区间使用 UTC 毫秒 `[startMs, endMsExclusive)`，分辨率为原始采样、10 秒或 60 秒桶。桶的数据代表完整桶范围，`null` 表示缺测，导出保留实际的 0。单次导出上限为 30 天与 128 MiB。

## 测试与发布

- `npm test` 运行前端单元测试。先 `npm run build`，再运行 `npx playwright install chromium` 和 `npm run test:e2e`，验证演示界面和带鉴权的真实 Server HTTP 流程。Windows 上运行 Server 测试需能从 PATH 调用 Cargo。
- GitHub 的 **Signed Windows release** 工作流从 `main` 构建。为 `windows-release` 环境配置 `WINDOWS_SIGNING_PFX`、`WINDOWS_SIGNING_PASSWORD`、`TAURI_SIGNING_PRIVATE_KEY` 和变量 `INFERMETER_UPDATER_PUBLIC_KEY`。若更新密钥有密码，设置 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`。签名验证后，工作流会将安装器、签名、校验和与 `latest.json` 上传到草稿 Release。
- 已安装的 Windows 客户端要先手动升级到包含正式更新公钥的版本。随后应用会自动检查更新，并在用户确认后下载安装。可在「设置 → 通用」手动检查。

## 许可证

InferMeter 公开源码，自有代码和文档采用 [MIT + NO CLAUDE（MITNC-1.0）](LICENSE) 许可证。第 2 条将 Anthropic 及条款定义的其他主体排除在授权范围之外。根据第 2(c) 条，独立用户出于与 Anthropic 无关的自身目的使用本项目时，可以自行选择工具。再分发时须保留版权声明、许可声明和第 2 条的限制。

此前按 MIT 许可证取得的副本仍适用[原许可条款](https://github.com/OM1GATTT/InferMeter/blob/599e5883558de50376b2575fcd030d0551c257ed5d2c4e6bbe67faa1a54b236b/LICENSE)。[第三方组件](THIRD_PARTY.md)保留各自的许可证。
