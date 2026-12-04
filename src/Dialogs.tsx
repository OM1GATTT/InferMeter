import { useEffect, useId, useRef, useState, type FormEvent, type ReactNode } from "react"
import { save } from "@tauri-apps/plugin-dialog"
import { ArrowDownToLine, ChevronDown, X } from "lucide-react"
import { api, collectionInterval, dateTime, engines, errorMessage, type Engine, type Target, type TargetInput } from "./api"
import { useLocale } from "./locale"

export function Dialog({ title, children, close }: { title: string; children: ReactNode; close: () => void }) {
  const { t } = useLocale()
  const ref = useRef<HTMLDialogElement>(null)
  const titleId = useId()
  useEffect(() => {
    const dialog = ref.current!
    dialog.showModal()
    return () => dialog.close()
  }, [])
  return (
    <dialog className="dialog" ref={ref} aria-labelledby={titleId} onCancel={(event) => { event.preventDefault(); close() }}>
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
  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const form = new FormData(event.currentTarget)
    const token = String(form.get("token") ?? "")
    void run(() => persist({
      name: String(form.get("name") ?? ""), url: String(form.get("url") ?? ""),
      metricsUrl: String(form.get("metricsUrl") ?? ""), engine: String(form.get("engine")) as Engine,
      intervalMs: Number(form.get("intervalMs")), enabled: form.get("enabled") === "on",
      token: clearToken ? "" : token || undefined,
    }, target?.id))
  }
  return (
    <Dialog title={target ? t("编辑实例", "Edit instance") : t("添加实例", "Add instance")} close={() => { if (!busy) close() }}>
      <form className="dialog-form" onSubmit={submit}>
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
        {error && <div className="error-message" role="alert">{error}</div>}
        <footer className="dialog-footer">
          <button className="button secondary" type="button" disabled={busy} onClick={close}>{t("取消", "Cancel")}</button>
          <button className="button primary" disabled={busy}>{busy ? t("正在保存…", "Saving…") : target ? t("保存修改", "Save changes") : t("添加实例", "Add instance")}</button>
        </footer>
      </form>
    </Dialog>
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
  target: Target; start: number; end: number; close: () => void; done: (time: number) => void
}) {
  const { language, t } = useLocale()
  const { busy, error, run } = useAction()
  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const value = new FormData(event.currentTarget).get("time")
    const time = Math.min(end, new Date(String(value)).getTime() + 999)
    void run(async () => {
      const path = await save({
        title: t("导出 Prometheus 原始指标", "Export raw Prometheus metrics"),
        defaultPath: `infermeter-${new Date(time).toISOString().replace(/[:.]/g, "-")}.prom`,
        filters: [{ name: "Prometheus metrics", extensions: ["prom", "txt"] }],
      })
      if (path) done(await api.exportRaw(target.id, start, time, path))
    })
  }
  return (
    <Dialog title={t("导出原始指标", "Export raw metrics")} close={() => { if (!busy) close() }}>
      <form className="dialog-form" onSubmit={submit}>
        <p className="muted">{t(`导出「${target.name}」在所选时间之前最近一次抓取的 Prometheus 文本。原始抓取保留约 48 小时。`, `Export the latest Prometheus scrape for “${target.name}” at or before the selected time. Raw scrapes are retained for about 48 hours.`)}</p>
        <label>{t("抓取截止时间", "Scrape cutoff time")}
          <input type="datetime-local" name="time" required step={1} defaultValue={dateInput(end)} min={dateInput(start)} max={dateInput(end)} />
          <small>{dateTime(start, language)} — {dateTime(end, language)}</small>
        </label>
        {error && <div className="error-message" role="alert">{error}</div>}
        <footer className="dialog-footer">
          <button className="button secondary" type="button" disabled={busy} onClick={close}>{t("取消", "Cancel")}</button>
          <button className="button primary" disabled={busy}><ArrowDownToLine size={16} />{busy ? t("正在导出…", "Exporting…") : t("选择保存位置", "Choose save location")}</button>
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
