import { useState, type FormEvent } from "react"
import { ArrowRight, CircleHelp, Copy, KeyRound, Network, Pencil, Plus, Power, RadioTower, Trash2 } from "lucide-react"
import { api, dateTime, errorMessage, type ClientKey, type Gateway, type KeyInput, type ModelRoute, type Target } from "./api"
import { ConfirmDialog, Dialog, useAction } from "./Dialogs"
import { usePoll } from "./usePoll"

type Modal = { type: "settings" } | { type: "route"; route?: ModelRoute } | { type: "key" }
  | { type: "remove"; route: ModelRoute } | { type: "revoke"; key: ClientKey }
  | { type: "secret"; secret: string }

export function GatewayPanel({ targets, notify }: { targets: Target[]; notify: (message: string) => void }) {
  const [gateway, setGateway] = useState<Gateway>()
  const [modal, setModal] = useState<Modal>()
  const [loading, setLoading] = useState(false)
  const [failure, setFailure] = useState("")
  const initial = usePoll(gateway ? null : api.gateway, 0)
  const { data: usage, error: usageError } = usePoll(api.usage, 2000)
  const current = gateway ?? initial.data
  const close = () => setModal(undefined)

  async function reload() { setGateway(await api.gateway()) }
  async function toggle() {
    if (!current) return
    setLoading(true)
    setFailure("")
    try { await api.configureGateway({ enabled: !current.config.enabled, port: current.config.port }); await reload() }
    catch (error) { setFailure(errorMessage(error)) }
    finally { setLoading(false) }
  }
  if (!current) return <div className={initial.error ? "error-message" : "notice"} role="status">{initial.error ?? "正在加载网关配置…"}</div>
  const endpoint = `http://127.0.0.1:${current.config.port}/v1`

  return (
    <>
      <section className="gateway-hero">
        <span className="gateway-icon"><RadioTower size={26} strokeWidth={1.7} /></span>
        <div className="gateway-info">
          <div className="row-title"><h2>本机监听</h2><span className={`status ${current.listening ? "mint" : "neutral"}`}><i />{current.listening ? "运行中" : "已关闭"}</span></div>
          <div className="endpoint">
            <code>{endpoint}</code>
            <button type="button" className="icon-button" aria-label="复制网关地址" title="复制网关地址" onClick={async () => notify(await copyFeedback(endpoint))}><Copy size={15} /></button>
          </div>
        </div>
        <div className="gateway-actions">
          <button className="button secondary" onClick={() => setModal({ type: "settings" })}><Pencil size={15} />配置</button>
          <button className={`button ${current.config.enabled ? "secondary" : "primary"}`} disabled={loading} onClick={() => void toggle()}>
            <Power size={16} />{loading ? "处理中…" : current.config.enabled ? "关闭网关" : "启用网关"}
          </button>
        </div>
      </section>
      {(failure || current.error) && <div className="error-message" role="alert">{failure || current.error}</div>}

      <div className="gateway-grid">
        <section className="surface">
          <div className="surface-heading"><span className="tile violet"><Network size={18} /></span><h2>模型路由</h2>
            <button className="button secondary" onClick={() => setModal({ type: "route" })} disabled={!targets.length}><Plus size={16} />添加</button></div>
          {!current.routes.length ? <p className="empty-list">{targets.length ? "添加路由，把客户端模型名映射到上游实例。" : "添加真实实例后即可配置模型路由。"}</p> :
            <ul className="data-list">{current.routes.map((route) => (
              <li key={route.model}>
                <div><strong title={route.model}>{route.model}</strong><small title={route.upstreamModel}>
                  <ArrowRight size={12} />{targets.find((target) => target.id === route.targetId)?.name ?? "实例"} · {route.upstreamModel}
                </small></div>
                <button className="icon-button" aria-label={`编辑 ${route.model}`} onClick={() => setModal({ type: "route", route })}><Pencil size={15} /></button>
                <button className="icon-button" aria-label={`移除 ${route.model}`} onClick={() => setModal({ type: "remove", route })}><Trash2 size={15} /></button>
              </li>
            ))}</ul>}
        </section>
        <section className="surface">
          <div className="surface-heading"><span className="tile mint"><KeyRound size={18} /></span><h2>客户端密钥</h2>
            <button className="button secondary" onClick={() => setModal({ type: "key" })}><Plus size={16} />创建</button></div>
          {!current.keys.length ? <p className="empty-list">为每个客户端创建独立密钥，可配置每日配额。</p> :
            <ul className="data-list">{current.keys.map((key) => (
              <li key={key.id}><div><strong title={key.name}>{key.name}</strong>
                <small>{key.prefix}… · {key.dailyRequests?.toLocaleString() ?? "不限"} 请求 / {key.dailyTokens?.toLocaleString() ?? "不限"} token</small></div>
                {key.revoked ? <span className="status neutral">已撤销</span> : <button className="text-button" onClick={() => setModal({ type: "revoke", key })}>撤销</button>}
              </li>
            ))}</ul>}
        </section>
      </div>

      <section className="surface ledger">
        <div className="surface-heading"><h2 id="usage-heading">用量记录</h2><span className="muted">最近 100 条</span></div>
        {usageError && <div className="error-message" role="alert">{usageError}</div>}
        {usage?.length ? (
          <div className="table-wrap" role="region" aria-labelledby="usage-heading" tabIndex={0}><table className="usage-table">
            <thead><tr><th scope="col">时间</th><th scope="col">客户端</th><th scope="col">模型</th><th scope="col">结果</th><th scope="col">输入</th><th scope="col">输出</th><th scope="col">总 Token</th></tr></thead>
            <tbody>{usage.map((row, index) => <tr key={`${row.time}-${index}`}>
              <td>{dateTime(row.time)}</td><td>{row.keyName}</td><td>{row.model}</td>
              <td><span className="usage-outcome">
                <span>{outcomes[row.outcome] ?? row.outcome}</span>{row.status != null && <span className="usage-code">{row.status}</span>}
              </span></td>
              <td>{row.inputTokens?.toLocaleString() ?? "—"}</td><td>{row.outputTokens?.toLocaleString() ?? "—"}</td><td>{row.totalTokens?.toLocaleString() ?? "—"}</td>
            </tr>)}</tbody>
          </table></div>
        ) : <p className="empty-list">客户端调用网关后，用量会记在这里。</p>}
      </section>

      {modal?.type === "settings" && <SettingsDialog gateway={current} close={close} persist={async (port, adminToken) => {
        await api.configureGateway({ enabled: current.config.enabled, port, adminToken }); await reload(); close()
      }} />}
      {modal?.type === "route" && <RouteDialog targets={targets} route={modal.route} close={close} persist={async (route) => {
        await api.saveRoute(route); await reload(); close()
      }} />}
      {modal?.type === "key" && <KeyDialog close={close} persist={async (input) => {
        const key = await api.createKey(input)
        setModal({ type: "secret", secret: key.secret })
        try { await reload() } catch (error) { setFailure(errorMessage(error)) }
      }} />}
      {modal?.type === "secret" && <SecretDialog secret={modal.secret} close={close} />}
      {modal?.type === "remove" && <ConfirmDialog title="移除模型路由" detail={`「${modal.route.model}」将从客户端可用模型列表中移除。`} label="移除" close={close}
        confirm={async () => { await api.deleteRoute(modal.route.model); await reload(); close() }} />}
      {modal?.type === "revoke" && <ConfirmDialog title="撤销客户端密钥" detail={`「${modal.key.name}」将无法发起新的网关请求。`} label="撤销密钥" close={close}
        confirm={async () => { await api.revokeKey(modal.key.id); await reload(); close() }} />}
    </>
  )
}

const outcomes: Record<string, string> = { pending: "进行中", complete: "完成", upstream_error: "上游异常", interrupted: "已中断" }

async function copyFeedback(value: string) {
  try {
    await navigator.clipboard.writeText(value)
    return "已复制到剪贴板"
  } catch {
    return "复制失败，请手动选中并复制"
  }
}

function SecretDialog({ secret, close }: { secret: string; close: () => void }) {
  const [feedback, setFeedback] = useState("")
  return <Dialog title="客户端密钥已创建" close={close}>
    <div className="dialog-form">
      <p className="muted">完整密钥仅在此处显示。请保存到客户端的凭据配置中。</p>
      <label>客户端密钥<input className="mono" value={secret} readOnly autoFocus onFocus={(event) => event.target.select()} /></label>
      {feedback && <p className="copy-feedback" role="status">{feedback}</p>}
      <footer className="dialog-footer">
        <button className="button secondary" onClick={close}>完成</button>
        <button className="button primary" onClick={async () => setFeedback(await copyFeedback(secret))}><Copy size={16} />复制密钥</button>
      </footer>
    </div>
  </Dialog>
}

function SettingsDialog({ gateway, close, persist }: {
  gateway: Gateway; close: () => void; persist: (port: number, token?: string) => Promise<void>
}) {
  const { busy, error, run } = useAction()
  const [removeToken, setRemoveToken] = useState(false)
  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const form = new FormData(event.currentTarget)
    const token = String(form.get("token") ?? "")
    void run(() => persist(Number(form.get("port")), removeToken ? "" : token || undefined))
  }
  return <Dialog title="网关配置" close={() => { if (!busy) close() }}>
    <form className="dialog-form" onSubmit={submit}>
      <label>本机监听端口<input name="port" type="number" min={1} max={65535} defaultValue={gateway.config.port} required /></label>
      <label>管理 API Bearer token<input name="token" type="password" disabled={removeToken} placeholder={gateway.config.hasAdminToken ? "留空保留现有凭据" : "可选"} autoComplete="off" maxLength={4096} />
        <small>用于本机 /api 管理接口。</small></label>
      {gateway.config.hasAdminToken && <label className="checkbox"><input type="checkbox" checked={removeToken} onChange={(event) => setRemoveToken(event.target.checked)} />清除管理凭据</label>}
      <FormActions close={close} busy={busy} error={error} label="保存配置" />
    </form>
  </Dialog>
}

function RouteDialog({ targets, route, close, persist }: {
  targets: Target[]; route?: ModelRoute; close: () => void; persist: (route: ModelRoute) => Promise<void>
}) {
  const { busy, error, run } = useAction()
  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const form = new FormData(event.currentTarget)
    void run(() => persist({ model: String(form.get("model") ?? ""), upstreamModel: String(form.get("upstream") ?? ""), targetId: String(form.get("target") ?? "") }))
  }
  return <Dialog title={route ? "编辑模型路由" : "添加模型路由"} close={() => { if (!busy) close() }}>
    <form className="dialog-form" onSubmit={submit}>
      <label>客户端模型名<input name="model" required maxLength={256} placeholder="例如 local-chat" defaultValue={route?.model} readOnly={!!route} /></label>
      <label>上游实例<select name="target" required defaultValue={route?.targetId ?? ""}>
        <option value="" disabled>选择已添加的实例</option>
        {targets.map((target) => <option key={target.id} value={target.id}>{target.name}</option>)}
      </select></label>
      <label>上游模型名<input name="upstream" required maxLength={256} placeholder="使用上游 /v1/models 返回的模型 ID" defaultValue={route?.upstreamModel} /></label>
      <FormActions close={close} busy={busy} error={error} label="保存路由" />
    </form>
  </Dialog>
}

function KeyDialog({ close, persist }: { close: () => void; persist: (input: KeyInput) => Promise<void> }) {
  const { busy, error, run } = useAction()
  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const form = new FormData(event.currentTarget)
    void run(() => persist({ name: String(form.get("name") ?? ""), dailyRequests: Number(form.get("requests")) || null, dailyTokens: Number(form.get("tokens")) || null }))
  }
  return <Dialog title="创建客户端密钥" close={() => { if (!busy) close() }}>
    <form className="dialog-form" onSubmit={submit}>
      <label>密钥名称<input name="name" required maxLength={64} placeholder="例如 本地聊天客户端" /></label>
      <div className="field-row">
        <label>每日请求上限<input name="requests" type="number" min={1} max={1_000_000_000} placeholder="不限" /></label>
        <label>每日 Token 上限<input name="tokens" type="number" min={1} max={1_000_000_000_000} placeholder="不限" /></label>
      </div>
      <p className="form-note"><CircleHelp size={15} />配额在 UTC 零点重置。Token 按上游实际回报计量。单次请求可能超过剩余额度，成功响应若缺少用量则暂停该密钥当日的后续请求。</p>
      <FormActions close={close} busy={busy} error={error} label="生成密钥" />
    </form>
  </Dialog>
}

function FormActions({ busy, error, close, label }: { busy: boolean; error: string; close: () => void; label: string }) {
  return <>
    {error && <div className="error-message" role="alert">{error}</div>}
    <footer className="dialog-footer">
      <button className="button secondary" type="button" disabled={busy} onClick={close}>取消</button>
      <button className="button primary" disabled={busy}>{busy ? "正在保存…" : label}</button>
    </footer>
  </>
}
