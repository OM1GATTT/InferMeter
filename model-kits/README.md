# Bonsai 2.5 27B T5 + MTP Q4

这套 Windows 脚本将 Bonsai 2.5 作为 InferMeter 的本地 NInfer 上游。运行包固定为 KVMem `v0.19.1` RTX 50 / SM120a，使用当前附带视觉权重的 6.48 GB `.ninfer` 文件。 [ModelScope 模型卡](https://www.modelscope.cn/models/KVMem/Bonsai2.5-27B-T5-MTP-Q4-NInfer) · [KVMem v0.19.1](https://github.com/kvmem/kvmem/releases/tag/v0.19.1)

## 使用

需要 Windows 11、RTX 50 系列 GPU、兼容 CUDA 13.2 的 NVIDIA 驱动，以及 `PATH` 中由 `pip install modelscope` 安装的 `modelscope.exe`。下载和解压建议预留 10 GB 磁盘空间。 [运行包要求](https://github.com/kvmem/kvmem/releases/tag/v0.19.1)

BAT 入口位于此目录，PowerShell 实现位于 `scripts/`。

在 PowerShell 或 CMD 中进入 `model-kits`，依次下载和启动。使用完毕后执行第三条命令。

```powershell
.\download-model.bat
.\run-model.bat
.\stop-model.bat
```

- `download-model.bat` 下载权重、许可证和来源记录，并验证权重及 KVMem ZIP 的 SHA-256。下载中断时可重跑。若校验失败，按报错移走损坏文件后再试。
- `run-model.bat` 启动后台进程。看到 `NInfer ready` 后即可发请求。启动日志在 `state/server.stdout.log` 和 `state/server.stderr.log`。
- `stop-model.bat` 校验本套件记录的进程 PID、启动时间和程序路径后结束服务。停止时进行中的请求会断开。

该模型是公开仓库，可以匿名下载。如果需要认证，在运行下载脚本的终端环境中设置 `MODELSCOPE_API_TOKEN`。权重、解压后的运行包及日志都在 Git 忽略目录内。 [ModelScope SDK](https://github.com/modelscope/modelscope)

## 接入 InferMeter

| 项目 | 值 |
| --- | --- |
| 实例地址 | `http://127.0.0.1:8091` |
| 引擎 | 自动识别为 `NInfer` |
| OpenAI Base URL | `http://127.0.0.1:8091/v1` |
| 网关上游模型名 | `bonsai2.5-27b` |
| 指标 | `http://127.0.0.1:8091/metrics` |

该版本的 NInfer 在 `/metrics` 用 `llamacpp:` 格式发布吞吐、KV 占用和请求队列数据，InferMeter 的 NInfer 适配器会读取这些指标。首 Token 和端到端请求延迟可在 `state/server.stderr.log` 中查看。

本地服务只监听 `127.0.0.1`，实例 Bearer token 留空。以下命令发送一条测试请求。

```powershell
$body = @{
    model = 'bonsai2.5-27b'
    messages = @(@{ role = 'user'; content = 'Reply with one short sentence about local inference.' })
    max_tokens = 64
} | ConvertTo-Json -Depth 4
Invoke-RestMethod http://127.0.0.1:8091/v1/chat/completions -Method Post -ContentType application/json -Body $body
```

## 推理参数

默认上下文和 GPU KV 容量均为 **262,144 tokens（256K）**。纯文本配置采用 RK4V4 KV、FP16 GDN、CUDA Graph（128 MiB 预算）、并发 1 和 MTP 2，默认关闭 Thinking 和 Host cache。启动时根据可用显存为 Prefill chunk 选择 1,024（至少 8,704 MiB）或 256 tokens。请求的输入和输出共享上下文容量。

RTX 5070 Ti 16 GB 在启动前约有 12,568 MiB 空闲显存时，已成功启动 256K 纯文本服务。客户端可从 `/v1/models` 的 `context_length` 核对当前容量。DeepSeek Harness 中 `contextWindow: 256000` 也适用于这个服务，给实际窗口留出 6,144 tokens 余量。

本机分别以 36,051 和 255,051 tokens 的输入调用 `/v1/chat/completions`，两次都正常返回了输入开头的校验码。255,051-token 请求复用了 32,000 个前缀 tokens，总耗时约 4 分 3 秒。

可用 `-Port 8092` 或 `-Gpu 1` 选择端口或 `nvidia-smi` 中的显卡索引。`-Vision` 启用图片输入，使用 GPU overlay 按需装载视觉塔。`-Drafts 0` 关闭 MTP，可用于对照测试。显存紧张时可用以下命令缩小上下文和 Prefill。

```powershell
.\run-model.bat -Context 6144 -Prefill 256
```

### RTX 5070 Ti 16 GB 实测

以下是选择 Prefill 和 MTP 默认值时的 32K 对照测试。Windows 驱动 621.01，使用同一权重和 NInfer 构建，上下文及 KV 容量均为 32,768。每组先预热，再以贪心采样执行两条短提示各生成 160 tokens，以及两条无前缀缓存命中的 4,214-token 提示。表中数据为本机 SSE 客户端测得的中位数。

| Prefill chunk | MTP 草稿数 | 短提示生成速度（tokens/s） | 长提示首 Token（秒） |
| ---: | ---: | ---: | ---: |
| 1,024 | 0 | 92.4 | 1.730 |
| 4,096 | 3 | 135.2 | 1.709 |
| 4,096 | 2 | 152.7 | 1.720 |
| **1,024** | **2** | **155.5** | **1.662** |
| 2,048 | 2 | 155.7 | 1.684 |

默认的 1,024 + MTP 2 短提示解码比同一 Prefill 设置下关闭 MTP 快约 68%，在这组长提示中首 Token 也略快。速度随提示内容、采样与显卡负载变化。开启 `-Vision` 后，同一组默认参数通过了 PNG 颜色识别测试。
