import { useCallback, useRef, useState, type FormEvent } from "react"
import { Activity, Gauge, BookmarkPlus, RefreshCw } from "lucide-react"
import { api, dateTime, endpointFailureLabel, errorMessage, type BenchmarkCase, type BenchmarkFailure, type BenchmarkInput, type BenchmarkRun, type Target } from "./api"
import { Dialog, useAction } from "./Dialogs"
import { type Translate, useLocale } from "./locale"
import { usePoll } from "./usePoll"

export function BenchmarkPanel({ target, open, reopen, close, notify }: {
  target: Target; open: boolean; reopen: () => void; close: () => void; notify: (message: string) => void
}) {
  const { t } = useLocale()
  const load = useCallback(() => api.benchmarks(target.id), [target.id])
  const saved = usePoll(load, 0)
  const [newRun, setNewRun] = useState<BenchmarkRun>()
  const [newBaseline, setNewBaseline] = useState<BenchmarkRun>()
  const results = useRef<HTMLElement>(null)
  const baselineAction = useAction()
  const latest = newRun ?? saved.data?.latest
  const baseline = newBaseline ?? saved.data?.baseline
  const comparable = Boolean(latest && baseline && latest.id !== baseline.id &&
    latest.serviceUrl === baseline.serviceUrl && latest.suiteVersion === baseline.suiteVersion &&
    latest.input.model === baseline.input.model && latest.input.cacheCondition === baseline.input.cacheCondition)
  const canSave = latest && latest.id !== baseline?.id && latest.cases.every((test) => test.samples.some((sample) => !sample.failure))

  return (
    <>
      {saved.error && !saved.data && <p className="error-message" role="alert">{saved.error}</p>}
      {latest && <section className="surface benchmark-results" ref={results} aria-labelledby="benchmark-heading" tabIndex={-1}>
        <div className="surface-heading benchmark-heading">
          <span className="tile violet"><Gauge size={18} /></span>
          <h2 id="benchmark-heading">{t("测速对比", "Benchmark comparison")}</h2>
          <div className="benchmark-actions">
            {canSave && <button className="button secondary" disabled={baselineAction.busy} type="button" onClick={() => void baselineAction.run(async () => {
              await api.saveBaseline(target.id, latest.id)
              setNewBaseline(latest)
              notify(t("已保存测速基线", "Benchmark baseline saved"))
            })}><BookmarkPlus size={15} />{baseline ? t("替换基线", "Replace baseline") : t("保存为基线", "Save as baseline")}</button>}
            <button className="button secondary" type="button" onClick={reopen}><RefreshCw size={15} />{t("再测一次", "Run again")}</button>
          </div>
        </div>
        <p className="muted benchmark-note">{t("从发出请求开始计时。首段文本和完整响应耗时均取成功请求的中位数。", "Timing starts at request send. First text and total time are medians across successful requests.")}</p>
        {baselineAction.error && <p className="error-message" role="alert">{baselineAction.error}</p>}
        {baseline && baseline.id !== latest.id && !comparable &&
          <p className="notice">{t("服务地址、模型、测试方案或缓存条件有差异，仅展示各轮结果。", "Service URL, model, test suite or cache condition differs. Results are shown separately.")}</p>}
        <div className="benchmark-grid">
          {baseline && <RunCard run={baseline} label={t("基线", "Baseline")} tone="violet" />}
          {latest.id !== baseline?.id && <RunCard run={latest} label={t("最近一次", "Latest run")} tone="mint" compare={comparable ? baseline ?? undefined : undefined} />}
        </div>
      </section>}
      {open && <BenchmarkDialog target={target} previous={latest?.input ?? baseline?.input} close={close} onDone={(run) => {
        setNewRun(run)
        close()
        requestAnimationFrame(() => {
          results.current?.focus({ preventScroll: true })
          results.current?.scrollIntoView({ block: "nearest" })
        })
      }} />}
    </>
  )
}

function BenchmarkDialog({ target, previous, close, onDone }: {
  target: Target; previous?: BenchmarkInput; close: () => void
  onDone: (run: BenchmarkRun) => void
}) {
  const { t } = useLocale()
  const action = useAction()
  const modelAction = useAction()
  const [models, setModels] = useState<string[]>()
  const [model, setModel] = useState(previous?.model ?? "")
  const [progress, setProgress] = useState<[number, number]>([0, 8])
  const [stopping, setStopping] = useState(false)
  const [cancelled, setCancelled] = useState(false)
  const [stopError, setStopError] = useState("")
  const running = useRef<string | null>(null)

  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (running.current || modelAction.busy) return
    const fields = new FormData(event.currentTarget)
    const input: BenchmarkInput = {
      model: model.trim(),
      settings: String(fields.get("settings") ?? ""),
      cacheCondition: fields.get("cache") === "cleared_before_run" ? "cleared_before_run" : "as_is",
    }
    if (!input.model) return
    const id = crypto.randomUUID()
    running.current = id
    setProgress([0, 8])
    setStopError("")
    setCancelled(false)
    void action.run(async () => {
      try {
        const result = await api.runBenchmark(id, target.id, input, setProgress)
        if (result) onDone(result)
        else setCancelled(true)
      } finally { running.current = null; setStopping(false) }
    })
  }

  async function cancel() {
    if (!running.current) { close(); return }
    setStopping(true)
    setStopError("")
    try { await api.cancelBenchmark(running.current) }
    catch (error) { setStopError(errorMessage(error)); setStopping(false) }
  }

  return (
    <Dialog title={t("实例测速", "Benchmark instance")} close={() => { if (!running.current) close() }}>
      <form className="dialog-form" onSubmit={submit}>
        <p className="form-note"><Activity size={15} />{t(
          "短提示和长提示各预热 1 次，再串行测量 3 次。每次最多生成 64 Token。同一组提示会重复发送，上游可能复用缓存。",
          "Each short and long prompt runs once for warm-up, then three times in sequence. Each request generates up to 64 tokens. Repeated prompts may reuse the upstream cache."
        )}</p>
        <label>{t("上游模型名", "Upstream model")}
          <input name="model" list="benchmark-models" value={model} onChange={(event) => setModel(event.target.value)}
            required maxLength={256} disabled={action.busy} autoFocus />
          <datalist id="benchmark-models">{models?.map((item) => <option value={item} key={item} />)}</datalist>
        </label>
        <div className="connection-actions">
          <button type="button" className="button secondary" disabled={action.busy || modelAction.busy} onClick={() => void modelAction.run(async () => {
            const result = await api.listTargetModels(target.id)
            if (result.kind === "failed") throw new Error(endpointFailureLabel(result.failure, t))
            setModels(result.models)
            if (result.models.length === 1) setModel((current) => current || result.models[0])
          })}><RefreshCw size={14} />{modelAction.busy ? t("正在读取…", "Loading…") : t("读取模型列表", "Load model list")}</button>
          {models && <span className="muted">{t("可选模型", "Available models")} · {models.length}</span>}
        </div>
        {modelAction.error && <p className="error-message" role="status">{modelAction.error}</p>}
        <div className="field-row benchmark-fields">
          <label>{t("运行配置备注", "Run configuration note")}
            <input name="settings" defaultValue={previous?.settings} placeholder={t("如 MTP 2、Prefill 1024", "e.g. MTP 2, Prefill 1024")} maxLength={120} disabled={action.busy} />
          </label>
          <label>{t("缓存条件", "Cache condition")}
            <select name="cache" defaultValue={previous?.cacheCondition ?? "as_is"} disabled={action.busy}>
              <option value="as_is">{cacheLabel("as_is", t)}</option>
              <option value="cleared_before_run">{cacheLabel("cleared_before_run", t)}</option>
            </select>
          </label>
        </div>
        {action.busy && <div className="benchmark-progress" role="status">
          <span>{stopping ? t("正在停止…", "Stopping…") : t("已完成请求", "Requests completed")} · {progress[0]} / {progress[1]}</span>
          <progress value={progress[0]} max={progress[1]} aria-label={t("测速进度", "Benchmark progress")} />
        </div>}
        {cancelled && !action.busy && <p className="notice" role="status">{t("本轮测速已取消。", "Benchmark cancelled.")}</p>}
        {(action.error || stopError) && <p className="error-message" role="alert">{stopError || action.error}</p>}
        <footer className="dialog-footer">
          <button className="button secondary" type="button" disabled={stopping} onClick={() => void cancel()}>
            {action.busy ? t("停止测速", "Stop run") : t("关闭", "Close")}
          </button>
          <button className="button primary" disabled={action.busy || modelAction.busy || !model.trim()}>{t("开始测速", "Run benchmark")}</button>
        </footer>
      </form>
    </Dialog>
  )
}

function cacheLabel(condition: BenchmarkInput["cacheCondition"], t: Translate) {
  return condition === "as_is" ? t("沿用上游缓存", "Keep upstream cache") : t("本轮前已手动清理", "Manually cleared before run")
}

function RunCard({ run, label, tone, compare }: { run: BenchmarkRun; label: string; tone: string; compare?: BenchmarkRun }) {
  const { t, language } = useLocale()
  return (
    <article className={"benchmark-run " + tone}>
      <div className="row-title"><h3>{label}</h3><small>{dateTime(run.startedAt, language)}</small></div>
      <strong className="benchmark-model" title={run.serviceUrl}>{run.input.model}</strong>
      <p className="muted">{[run.input.settings, cacheLabel(run.input.cacheCondition, t)].filter(Boolean).join(" · ")}</p>
      {run.cases.map((test) => <CaseResult key={test.name} test={test} reference={compare?.cases.find((item) => item.name === test.name)} />)}
    </article>
  )
}

function median(values: number[]): number | null {
  if (!values.length) return null
  const ordered = values.toSorted((a, b) => a - b)
  const middle = Math.floor(ordered.length / 2)
  return (ordered[middle] + ordered[Math.floor((ordered.length - 1) / 2)]) / 2
}

function CaseResult({ test, reference }: { test: BenchmarkCase; reference?: BenchmarkCase }) {
  const { t, language } = useLocale()
  const success = test.samples.filter((sample) => !sample.failure)
  const referenceSuccess = reference?.samples.filter((sample) => !sample.failure) ?? []
  const first = (samples: BenchmarkCase["samples"]) => median(samples.flatMap((sample) => sample.firstContentMs == null ? [] : [sample.firstContentMs]))
  const total = (samples: BenchmarkCase["samples"]) => median(samples.map((sample) => sample.durationMs))
  const stats = [
    { name: t("首段文本", "First text"), value: first(success), reference: first(referenceSuccess) },
    { name: t("完整响应", "Total time"), value: total(success), reference: total(referenceSuccess) },
  ]
  const failures = test.samples.flatMap((sample) => sample.failure ? [failureLabel(sample.failure, t)] : [])
  const signed = new Intl.NumberFormat(language, { signDisplay: "exceptZero", maximumFractionDigits: 1 })
  return (
    <div className="benchmark-case">
      <div className="row-title">
        <h4>{test.name === "short" ? t("短提示", "Short prompt") : t("长提示", "Long prompt")}</h4>
        <small>{t("成功", "Passed")} {success.length}/{test.samples.length}</small>
      </div>
      <dl>{stats.map((item) => {
        const delta = item.value != null && item.reference != null ? item.value - item.reference : null
        return <div key={item.name}><dt>{item.name}</dt>
          <dd>{item.value == null ? "—" : <>{item.value === 0 ? "<1" : item.value.toLocaleString(language)} <small>ms</small></>}
            {delta != null && <span className={"status " + (delta < 0 ? "mint" : delta > 0 ? "peach" : "neutral")}>{signed.format(delta)} ms</span>}
          </dd></div>
      })}</dl>
      {test.warmup.failure && <p className="benchmark-failure">{t("预热失败", "Warm-up failed")} · {failureLabel(test.warmup.failure, t)}</p>}
      {!!failures.length && <p className="benchmark-failure">{t("请求失败", "Failed requests")} · {[...new Set(failures)].join(" · ")}</p>}
    </div>
  )
}

function failureLabel(failure: BenchmarkFailure, t: Translate) {
  switch (failure.kind) {
    case "http": return "HTTP " + failure.status
    case "timeout": return t("超时", "Timed out")
    case "connect": return t("连接失败", "Connection failed")
    case "not_streaming": return t("上游未返回 SSE", "Upstream did not return SSE")
    case "body_interrupted": return t("响应中断", "Response interrupted")
    case "response_error": return t("上游报错", "Upstream response error")
    case "no_text": return t("未收到文本", "No text received")
  }
}
