import { useEffect, useId, useRef, useState, type FormEvent, type ReactNode } from "react"
import { save } from "@tauri-apps/plugin-dialog"
import { ArrowDownToLine, ChevronDown, X } from "lucide-react"
import { api, dateTime, engines, errorMessage, type Engine, type Target, type TargetInput } from "./api"

export function Dialog({ title, children, close }: { title: string; children: ReactNode; close: () => void }) {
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
        <button className="icon-button" type="button" aria-label="关闭" onClick={close}><X size={19} /></button>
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

export function TargetDialog({ target, close, persist }: {
  target?: Target; close: () => void; persist: (input: TargetInput, id?: string) => Promise<void>
}) {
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
    <Dialog title={target ? "编辑实例" : "添加实例"} close={() => { if (!busy) close() }}>
      <form className="dialog-form" onSubmit={submit}>
        <label>服务 URL <span className="required">*</span>
          <input name="url" type="url" required placeholder="http://127.0.0.1:8000" defaultValue={target?.url} autoFocus />
          <small>支持服务根地址或直接填写 /metrics 地址。</small>
        </label>
        <label>实例名称 <span className="optional">可选</span>
          <input name="name" maxLength={64} placeholder="默认使用主机名和端口" defaultValue={target?.name} />
        </label>
        <div className="field-row">
          <label>推理引擎
            <select name="engine" defaultValue={target?.engine ?? "auto"}>{Object.entries(engines).map(([value, label]) => <option key={value} value={value}>{label}</option>)}</select>
          </label>
          <label>采集间隔（ms）
            <input name="intervalMs" type="number" required min={100} max={60000} defaultValue={target?.intervalMs ?? 500} />
          </label>
        </div>
        <details className="advanced" open={Boolean(customMetrics)}>
          <summary>高级设置 <ChevronDown size={16} /></summary>
          <div className="advanced-fields">
            <label>自定义指标 URL
              <input name="metricsUrl" type="url" placeholder="默认使用服务地址的 /metrics" defaultValue={customMetrics} />
            </label>
            <label>上游 Bearer token
              <input name="token" type="password" maxLength={4096} autoComplete="off" disabled={clearToken}
                placeholder={target?.hasToken ? "留空保留现有凭据" : "需要鉴权时填写"} />
            </label>
            {target?.hasToken && <label className="checkbox"><input type="checkbox" checked={clearToken} onChange={(event) => setClearToken(event.target.checked)} /> 清除已保存的凭据</label>}
          </div>
        </details>
        <label className="checkbox"><input name="enabled" type="checkbox" defaultChecked={target?.enabled ?? true} /> 启用采集</label>
        {error && <div className="error-message" role="alert">{error}</div>}
        <footer className="dialog-footer">
          <button className="button secondary" type="button" disabled={busy} onClick={close}>取消</button>
          <button className="button primary" disabled={busy}>{busy ? "正在保存…" : target ? "保存修改" : "添加实例"}</button>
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
  const [error, setError] = useState("")
  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const form = new FormData(event.currentTarget)
    const from = new Date(String(form.get("start"))).getTime()
    const to = new Date(String(form.get("end"))).getTime()
    if (!(to > from && to <= Date.now() && to - from <= 30 * 86_400_000)) {
      setError("请选择过去的有效时间范围，最长 30 天。")
      return
    }
    pick(from, to)
  }
  return (
    <Dialog title="选择历史时间范围" close={close}>
      <form className="dialog-form" onSubmit={submit}>
        <label>开始时间<input type="datetime-local" name="start" required step={1} defaultValue={dateInput(start)} /></label>
        <label>结束时间<input type="datetime-local" name="end" required step={1} defaultValue={dateInput(end)} max={dateInput(Date.now())} /></label>
        {error && <div className="error-message" role="alert">{error}</div>}
        <footer className="dialog-footer">
          <button className="button secondary" type="button" onClick={close}>取消</button>
          <button className="button primary">查看历史数据</button>
        </footer>
      </form>
    </Dialog>
  )
}

export function ExportDialog({ target, start, end, close, done }: {
  target: Target; start: number; end: number; close: () => void; done: (time: number) => void
}) {
  const { busy, error, run } = useAction()
  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const value = new FormData(event.currentTarget).get("time")
    const time = Math.min(end, new Date(String(value)).getTime() + 999)
    void run(async () => {
      const path = await save({
        title: "导出 Prometheus 原始指标",
        defaultPath: `infermeter-${new Date(time).toISOString().replace(/[:.]/g, "-")}.prom`,
        filters: [{ name: "Prometheus metrics", extensions: ["prom", "txt"] }],
      })
      if (path) done(await api.exportRaw(target.id, start, time, path))
    })
  }
  return (
    <Dialog title="导出原始指标" close={() => { if (!busy) close() }}>
      <form className="dialog-form" onSubmit={submit}>
        <p className="muted">导出「{target.name}」在所选时间之前最近一次抓取的 Prometheus 文本。原始抓取保留约 48 小时。</p>
        <label>抓取截止时间
          <input type="datetime-local" name="time" required step={1} defaultValue={dateInput(end)} min={dateInput(start)} max={dateInput(end)} />
          <small>{dateTime(start)} — {dateTime(end)}</small>
        </label>
        {error && <div className="error-message" role="alert">{error}</div>}
        <footer className="dialog-footer">
          <button className="button secondary" type="button" disabled={busy} onClick={close}>取消</button>
          <button className="button primary" disabled={busy}><ArrowDownToLine size={16} />{busy ? "正在导出…" : "选择保存位置"}</button>
        </footer>
      </form>
    </Dialog>
  )
}

export function ConfirmDialog({ title, detail, label, close, confirm }: {
  title: string; detail: string; label: string; close: () => void; confirm: () => Promise<void>
}) {
  const { busy, error, run } = useAction()
  return (
    <Dialog title={title} close={() => { if (!busy) close() }}>
      <div className="dialog-form">
        <p className="muted">{detail}</p>
        {error && <div className="error-message" role="alert">{error}</div>}
        <footer className="dialog-footer">
          <button className="button secondary" type="button" onClick={close} disabled={busy} autoFocus>取消</button>
          <button className="button danger" type="button" onClick={() => void run(confirm)} disabled={busy}>{busy ? "处理中…" : label}</button>
        </footer>
      </div>
    </Dialog>
  )
}
