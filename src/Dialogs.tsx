import { useId, useLayoutEffect, useRef, useState, type FormEvent, type ReactNode } from "react"
import { save } from "@tauri-apps/plugin-dialog"
import { ArrowDownToLine, ChevronDown, Radio, Network, X } from "lucide-react"
import { api, collectionInterval, connectedApp, dateTime, endpointFailureLabel, engines, errorMessage, metricNames, serverApp, type CheckKind, type CheckResult, type Engine, type Target, type TargetInput } from "./api"
import { useLocale } from "./locale"

export function Dialog({ title, children, close, className }: {
  title: string; children: ReactNode; close: () => void; className?: string
}) {
  const { t } = useLocale()
  const ref = useRef<HTMLDialogElement>(null)
  const titleId = useId()
  useLayoutEffect(() => {
    const dialog = ref.current!
    dialog.showModal()
    return () => dialog.close()
  }, [])
  return (
    <dialog className={className ? `dialog ${className}` : "dialog"} ref={ref} aria-labelledby={titleId} onCancel={(event) => { event.preventDefault(); close() }}>
      <header className="dialog-header">
        <h2 id={titleId}>{title}</h2>
        <button className="icon-button" type="button" aria-label={t("关闭", "Close")} onClick={close}><X size={19} /></button>
      </header>
      {children}
    </dialog>
  )
}

export function useAction() {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState("")
  async function run(work: () => Promise<void>) {
    setError("")
    setBusy(true)
    try { await work() }
    catch (error) { setError(errorMessage(error)) }
    finally { setBusy(false) }
  }
  return { busy, error, run }
}

export function TargetDialog({ target, defaultInterval, close, persist }: {
  target?: Target; defaultInterval: number; close: () => void; persist: (input: TargetInput, id?: string) => Promise<void>
}) {
  const { t } = useLocale()
  const { busy, error, run } = useAction()
  const customMetrics = target && target.metricsUrl !== `${target.url}/metrics` ? target.metricsUrl : ""
  const [clearToken, setClearToken] = useState(false)
  const formRef = useRef<HTMLFormElement>(null)
  const [checking, setChecking] = useState<CheckKind>()
  const [checks, setChecks] = useState<Partial<Record<CheckKind, CheckResult | { error: string }>>>({})
  const locked = busy || Boolean(checking)

  function readInput(form: HTMLFormElement): TargetInput {
    const fields = new FormData(form)
    const token = String(fields.get("token") ?? "")
    return {
      name: String(fields.get("name") ?? ""), url: String(fields.get("url") ?? ""),
      metricsUrl: String(fields.get("metricsUrl") ?? ""), engine: String(fields.get("engine")) as Engine,
      intervalMs: Number(fields.get("intervalMs")), enabled: fields.get("enabled") === "on",
      token: clearToken ? "" : token || undefined,
    }
  }

  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (locked) return
    const input = readInput(event.currentTarget)
    void run(() => persist(input, target?.id))
  }

  async function check(kind: CheckKind) {
    const form = formRef.current
    if (!form || locked || !form.reportValidity()) return
    const input = readInput(form)
    setChecking(kind)
    setChecks((previous) => ({ ...previous, [kind]: undefined }))
    try {
      const result = await api.checkTarget(input, kind, target?.id)
      setChecks((previous) => ({ ...previous, [kind]: result }))
    } catch (error) {
      setChecks((previous) => ({ ...previous, [kind]: { error: errorMessage(error) } }))
    } finally {
      setChecking(undefined)
    }
  }

  return (
    <Dialog title={target ? t("编辑实例", "Edit instance") : t("添加实例", "Add instance")} close={() => { if (!locked) close() }}>
      <form ref={formRef} className="dialog-form target-form" onSubmit={submit} onChange={() => setChecks({})}>
        <fieldset className="target-fields" disabled={locked} aria-label={t("实例配置", "Instance configuration")}>
        <label>{t("服务 URL", "Service URL")} <span className="required">*</span>
          <input name="url" type="url" required placeholder="http://127.0.0.1:8000" defaultValue={target?.url} autoFocus />
          <small>{t("支持服务根地址或直接填写 /metrics 地址。", "Enter the service base URL or the /metrics URL.")}</small>
        </label>
        <label>{t("实例名称", "Instance name")} <span className="optional">{t("可选", "Optional")}</span>
          <input name="name" maxLength={64} placeholder={t("默认使用主机名和端口", "Defaults to hostname and port")} defaultValue={target?.name} />
        </label>
        <div className="field-row">
          <label>{t("推理引擎", "Inference engine")}
            <select name="engine" defaultValue={target?.engine ?? "auto"}>{Object.entries(engines).map(([value, label]) => <option key={value} value={value}>{value === "auto" ? t("自动识别", label) : label}</option>)}</select>
          </label>
          <label>{t("采集间隔（ms）", "Collection interval (ms)")}
            <input name="intervalMs" type="number" required min={collectionInterval.min} max={collectionInterval.max} defaultValue={target?.intervalMs ?? defaultInterval} />
          </label>
        </div>
        <details className="advanced" open={Boolean(customMetrics)}>
          <summary>{t("高级设置", "Advanced settings")} <ChevronDown size={16} /></summary>
          <div className="advanced-fields">
            <label>{t("自定义指标 URL", "Custom metrics URL")}
              <input name="metricsUrl" type="url" placeholder={t("默认使用服务地址的 /metrics", "Defaults to /metrics on the service URL")} defaultValue={customMetrics} />
            </label>
            <label>{t("上游 Bearer token", "Upstream bearer token")}
              <input name="token" type="password" maxLength={4096} autoComplete="off" disabled={clearToken}
                placeholder={target?.hasToken ? t("留空保留现有凭据", "Leave blank to keep the current token") : t("需要鉴权时填写", "Enter if authentication is required")} />
            </label>
            {target?.hasToken && <label className="checkbox"><input type="checkbox" checked={clearToken} onChange={(event) => setClearToken(event.target.checked)} /> {t("清除已保存的凭据", "Remove the saved token")}</label>}
          </div>
        </details>
        <label className="checkbox"><input name="enabled" type="checkbox" defaultChecked={target?.enabled ?? true} /> {t("启用采集", "Enable collection")}</label>
        </fieldset>
        {connectedApp && <div className="connection-checks">
          <div className="connection-actions">
            <button className="button secondary" type="button" disabled={locked} onClick={() => void check("metrics")}>
              <Radio size={15} />{checking === "metrics" ? t("正在检查指标…", "Checking metrics…") : t("测试指标连接", "Test metrics")}
            </button>
            <button className="button secondary" type="button" disabled={locked} onClick={() => void check("models")}>
              <Network size={15} />{checking === "models" ? t("正在检查模型…", "Checking models…") : t("测试模型列表", "Test model list")}
            </button>
          </div>
          {(["metrics", "models"] as const).map((kind) => {
            const result = checks[kind]
            return result && <ConnectionResult key={kind} kind={kind} result={result} />
          })}
        </div>}
        {error && <div className="error-message" role="alert">{error}</div>}
        <footer className="dialog-footer">
          <button className="button secondary" type="button" disabled={locked} onClick={close}>{t("取消", "Cancel")}</button>
          <button className="button primary" disabled={locked}>{busy ? t("正在保存…", "Saving…") : target ? t("保存修改", "Save changes") : t("添加实例", "Add instance")}</button>
        </footer>
      </form>
    </Dialog>
  )
}

function ConnectionResult({ kind, result }: { kind: CheckKind; result: CheckResult | { error: string } }) {
  const { language, t } = useLocale()
  const heading = kind === "metrics" ? t("指标端点", "Metrics endpoint") : t("模型列表", "Model list")
  if ("error" in result || result.kind === "failed") {
    const failure = "error" in result ? result.error : endpointFailureLabel(result.failure, t)
    return <p className="error-message" role="status"><strong>{heading}</strong> · {failure}</p>
  }

  const online = t("可读取", "Readable")
  const duration = result.durationMs === 0 ? "<1" : result.durationMs.toLocaleString(language)
  return (
    <div className="connection-result" role="status">
      <div className="row-title"><strong>{heading}</strong><span className="status mint"><i />{online}</span><small>{duration} ms</small></div>
      {result.kind === "metrics" ? <>
        <p>{result.engine === "auto" ? t("未识别推理引擎", "Inference engine not recognized") : engines[result.engine]}</p>
        {result.supported.some(Boolean)
          ? <ul className="check-metrics">{metricNames.map(([zh, en], index) => result.supported[index] && <li key={en}>{t(zh, en)}</li>)}</ul>
          : <p>{t("可以采集原始指标，暂无可归一化的看板指标。", "Raw metrics are available. No dashboard metrics were recognized.")}</p>}
      </> : <p>{result.models.length
        ? result.models.slice(0, 5).join(" · ") + (result.models.length > 5 ? t(" 等 " + result.models.length + " 个", " · " + result.models.length + " total") : "")
        : t("上游返回了空列表。", "The upstream returned an empty list.")}</p>}
    </div>
  )
}

function dateInput(value: number) {
  const time = new Date(value)
  return new Date(value - time.getTimezoneOffset() * 60_000).toISOString().slice(0, 19)
}

export function RangeDialog({ start, end, close, pick }: {
  start: number; end: number; close: () => void; pick: (start: number, end: number) => void
}) {
  const { t } = useLocale()
  const [error, setError] = useState("")
  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const form = new FormData(event.currentTarget)
    const from = new Date(String(form.get("start"))).getTime()
    const to = new Date(String(form.get("end"))).getTime()
    if (!(to > from && to <= Date.now() && to - from <= 30 * 86_400_000)) {
      setError(t("请选择过去的有效时间范围，最长 30 天。", "Select a valid past time range of up to 30 days."))
      return
    }
    pick(from, to)
  }
  return (
    <Dialog title={t("选择历史时间范围", "Select historical range")} close={close}>
      <form className="dialog-form" onSubmit={submit}>
        <label>{t("开始时间", "Start time")}<input type="datetime-local" name="start" required step={1} defaultValue={dateInput(start)} /></label>
        <label>{t("结束时间", "End time")}<input type="datetime-local" name="end" required step={1} defaultValue={dateInput(end)} max={dateInput(Date.now())} /></label>
        {error && <div className="error-message" role="alert">{error}</div>}
        <footer className="dialog-footer">
          <button className="button secondary" type="button" onClick={close}>{t("取消", "Cancel")}</button>
          <button className="button primary">{t("查看历史数据", "View historical data")}</button>
        </footer>
      </form>
    </Dialog>
  )
}

export function ExportDialog({ target, start, end, close, done }: {
  target: Target; start: number; end: number; close: () => void; done: (time: number | null) => void
}) {
  const { language, t } = useLocale()
  const { busy, error, run } = useAction()
  const [format, setFormat] = useState<"prom" | "json">("prom")
  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const value = new FormData(event.currentTarget).get("time")
    const time = Math.min(end, new Date(String(value)).getTime() + 999)
    void run(async () => {
      if (format === "json") {
        if (serverApp) { await api.downloadMetrics(target.id, start, end); done(null); return }
        const path = await save({ title: t("导出指标 JSON", "Export metrics JSON"), defaultPath: `infermeter-metrics-${end}.json`, filters: [{ name: "JSON", extensions: ["json"] }] })
        if (path) { await api.exportMetrics(target.id, start, end, path); done(null) }
        return
      }
      if (!Number.isFinite(time) || time <= start) throw new Error(t("请选择有效的截止时间。", "Select a valid cutoff time."))
      if (serverApp) { done(await api.downloadRaw(target.id, start, time)); return }
      const path = await save({
        title: t("导出 Prometheus 原始指标", "Export raw Prometheus metrics"),
        defaultPath: `infermeter-${new Date(time).toISOString().replace(/[:.]/g, "-")}.prom`,
        filters: [{ name: "Prometheus metrics", extensions: ["prom", "txt"] }],
      })
      if (path) done(await api.exportRaw(target.id, start, time, path))
    })
  }
  return (
    <Dialog title={t("导出指标", "Export metrics")} close={() => { if (!busy) close() }}>
      <form className="dialog-form" onSubmit={submit}>
        <label>{t("格式", "Format")}<select disabled={busy} value={format} onChange={(event) => setFormat(event.target.value === "json" ? "json" : "prom")}>
          <option value="prom">{t("Prometheus 原文", "Raw Prometheus")}</option>
          <option value="json">{t("归一化指标 JSON", "Normalized metrics JSON")}</option>
        </select></label>
        <p className="muted">{format === "json" ? t("导出所选区间内保留的归一化样本和聚合桶。", "Export retained samples and aggregate buckets for the selected range.") : t(`导出「${target.name}」在所选时间之前最近一次抓取的 Prometheus 文本。原始抓取保留约 48 小时。`, `Export the latest Prometheus scrape for “${target.name}” at or before the selected time. Raw scrapes are retained for about 48 hours.`)}</p>
        {format === "prom" && <label>{t("抓取截止时间", "Scrape cutoff time")}
          <input type="datetime-local" name="time" required step={1} defaultValue={dateInput(end)} min={dateInput(start)} max={dateInput(end)} />
        </label>}
        <small>{dateTime(start, language)} — {dateTime(end, language)}</small>
        {error && <div className="error-message" role="alert">{error}</div>}
        <footer className="dialog-footer">
          <button className="button secondary" type="button" disabled={busy} onClick={close}>{t("取消", "Cancel")}</button>
          <button className="button primary" disabled={busy}><ArrowDownToLine size={16} />{busy ? t("正在导出…", "Exporting…") : serverApp ? t("下载指标", "Download metrics") : t("选择保存位置", "Choose save location")}</button>
        </footer>
      </form>
    </Dialog>
  )
}

export function ConfirmDialog({ title, detail, label, close, confirm }: {
  title: string; detail: string; label: string; close: () => void; confirm: () => Promise<void>
}) {
  const { t } = useLocale()
  const { busy, error, run } = useAction()
  return (
    <Dialog title={title} close={() => { if (!busy) close() }}>
      <div className="dialog-form">
        <p className="muted">{detail}</p>
        {error && <div className="error-message" role="alert">{error}</div>}
        <footer className="dialog-footer">
          <button className="button secondary" type="button" onClick={close} disabled={busy} autoFocus>{t("取消", "Cancel")}</button>
          <button className="button danger" type="button" onClick={() => void run(confirm)} disabled={busy}>{busy ? t("处理中…", "Working…") : label}</button>
        </footer>
      </div>
    </Dialog>
  )
}
