import { useState, type FormEvent } from "react"
import { ArrowRight, CircleHelp, Copy, KeyRound, Network, Pencil, Plus, Power, RadioTower, ScrollText, Trash2 } from "lucide-react"
import { api, dateTime, errorMessage, gatewayAddress, gatewayBaseUrl, type ClientKey, type Gateway, type KeyInput, type ModelRoute, type Target } from "./api"
import { ConfirmDialog, Dialog, useAction } from "./Dialogs"
import { type Translate, useLocale } from "./locale"
import { usePoll } from "./usePoll"

type Modal = { type: "route"; route?: ModelRoute } | { type: "key" }
  | { type: "remove"; route: ModelRoute } | { type: "revoke"; key: ClientKey }
  | { type: "secret"; secret: string }

export function GatewayPanel({ targets, notify, configure }: { targets: Target[]; notify: (message: string) => void; configure: () => void }) {
  const { language, t } = useLocale()
  const [gateway, setGateway] = useState<Gateway>()
  const [modal, setModal] = useState<Modal>()
  const [loading, setLoading] = useState(false)
  const [failure, setFailure] = useState("")
  const initial = usePoll(gateway ? null : api.gateway, 0)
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
  if (!current) return <div className={initial.error ? "error-message" : "notice"} role="status">{initial.error ?? t("正在加载网关配置…", "Loading gateway configuration…")}</div>
  const endpoint = gatewayBaseUrl(current)
  const copyLabel = t("复制网关地址", "Copy gateway URL")
  const unlimited = t("不限", "Unlimited")

  return (
    <>
      <section className="gateway-hero">
        <span className="gateway-icon"><RadioTower size={26} strokeWidth={1.7} /></span>
        <div className="gateway-info">
          <div className="row-title"><h2>{t("网关监听", "Gateway listener")}</h2><span className={`status ${current.listening ? "mint" : "neutral"}`}><i />{current.listening ? t("运行中", "Running") : t("已关闭", "Stopped")}</span> <code>{gatewayAddress(current)}</code></div>
          <div className="endpoint">
            {endpoint ? <><code>{endpoint}</code>
              <button type="button" className="icon-button" aria-label={copyLabel} title={copyLabel} onClick={async () => notify(await copyFeedback(endpoint, t))}><Copy size={15} /></button></>
              : <span className="muted">{t("请配置客户端可访问的 Base URL。", "Configure a Base URL clients can reach.")}</span>}
          </div>
        </div>
        <div className="gateway-actions">
          <button className="button secondary" onClick={configure} disabled={loading}><Pencil size={15} />{t("配置", "Configure")}</button>
          <button className={`button ${current.config.enabled ? "secondary" : "primary"}`} disabled={loading} onClick={() => void toggle()}>
            <Power size={16} />{loading ? t("处理中…", "Working…") : current.config.enabled ? t("关闭网关", "Stop gateway") : t("启用网关", "Start gateway")}
          </button>
        </div>
      </section>
      {(failure || current.error) && <div className="error-message" role="alert">{failure || current.error}</div>}

      <div className="gateway-grid">
        <section className="surface">
          <div className="surface-heading"><span className="tile violet"><Network size={18} /></span><h2>{t("模型路由", "Model routes")}</h2>
            <button className="button secondary" onClick={() => setModal({ type: "route" })} disabled={!targets.length}><Plus size={16} />{t("添加", "Add")}</button></div>
          {!current.routes.length ? <p className="empty-list">{targets.length ? t("添加路由，把客户端模型名映射到上游实例。", "Add a route to map a client model name to an upstream instance.")
            : t("添加真实实例后即可配置模型路由。", "Add an instance to configure model routes.")}</p> :
            <ul className="data-list">{current.routes.map((route) => (
              <li key={route.model}>
                <div><strong title={route.model}>{route.model}</strong><small title={route.upstreamModel}>
                  <ArrowRight size={12} />{targets.find((target) => target.id === route.targetId)?.name ?? t("实例", "Instance")} · {route.upstreamModel}
                </small></div>
                <button className="icon-button" aria-label={t(`编辑 ${route.model}`, `Edit ${route.model}`)} onClick={() => setModal({ type: "route", route })}><Pencil size={15} /></button>
                <button className="icon-button" aria-label={t(`移除 ${route.model}`, `Remove ${route.model}`)} onClick={() => setModal({ type: "remove", route })}><Trash2 size={15} /></button>
              </li>
            ))}</ul>}
        </section>
        <section className="surface">
          <div className="surface-heading"><span className="tile mint"><KeyRound size={18} /></span><h2>{t("客户端密钥", "Client keys")}</h2>
            <button className="button secondary" onClick={() => setModal({ type: "key" })}><Plus size={16} />{t("创建", "Create")}</button></div>
          {!current.keys.length ? <p className="empty-list">{t("为每个客户端创建独立密钥，可配置每日配额。", "Create a key for each client with optional daily quotas.")}</p> :
            <ul className="data-list">{current.keys.map((key) => (
              <li key={key.id}><div><strong title={key.name}>{key.name}</strong>
                <small>{key.prefix}… · {key.dailyRequests?.toLocaleString(language) ?? unlimited} {t("请求", "requests")} / {key.dailyTokens?.toLocaleString(language) ?? unlimited} tokens</small></div>
                {key.revoked ? <span className="status neutral">{t("已撤销", "Revoked")}</span> : <button className="text-button" onClick={() => setModal({ type: "revoke", key })}>{t("撤销", "Revoke")}</button>}
              </li>
            ))}</ul>}
        </section>
      </div>

      <GatewayUsage />

      {modal?.type === "route" && <RouteDialog targets={targets} route={modal.route} close={close} persist={async (route) => {
        await api.saveRoute(route); await reload(); close()
      }} />}
      {modal?.type === "key" && <KeyDialog close={close} persist={async (input) => {
        const key = await api.createKey(input)
        setModal({ type: "secret", secret: key.secret })
        try { await reload() } catch (error) { setFailure(errorMessage(error)) }
      }} />}
      {modal?.type === "secret" && <SecretDialog secret={modal.secret} close={close} />}
      {modal?.type === "remove" && <ConfirmDialog title={t("移除模型路由", "Remove model route")} detail={t(`「${modal.route.model}」将从客户端可用模型列表中移除。`, `“${modal.route.model}” will be removed from the available models list.`)} label={t("移除", "Remove")} close={close}
        confirm={async () => { await api.deleteRoute(modal.route.model); await reload(); close() }} />}
      {modal?.type === "revoke" && <ConfirmDialog title={t("撤销客户端密钥", "Revoke client key")} detail={t(`「${modal.key.name}」将无法发起新的网关请求。`, `“${modal.key.name}” will no longer be able to make new gateway requests.`)} label={t("撤销密钥", "Revoke key")} close={close}
        confirm={async () => { await api.revokeKey(modal.key.id); await reload(); close() }} />}
    </>
  )
}

function GatewayUsage() {
  const { language, t } = useLocale()
  const { data: usage, error } = usePoll(api.usage, 2000)
  const [model, setModel] = useState("")
  const [sort, setSort] = useState("recent")
  const [errorsOnly, setErrorsOnly] = useState(false)
  const models = [...new Set([model, ...(usage?.map((row) => row.model) ?? [])].filter(Boolean))].sort()
  const rows = usage?.filter((row) => (!model || model === row.model) &&
    (!errorsOnly || row.outcome === "upstream_error" || row.outcome === "interrupted")) ?? []
  if (sort === "slow") rows.sort((a, b) => (b.durationMs ?? -1) - (a.durationMs ?? -1))
  const duration = (value: number | null) => value == null ? "—" : (value === 0 ? "<1" : value.toLocaleString(language)) + " ms"

  return (
    <section className="surface ledger">
      <div className="surface-heading"><span className="tile blue"><ScrollText size={18} /></span>
        <h2 id="usage-heading">{t("用量与请求诊断", "Usage and request diagnostics")}</h2>
        <span className="muted">{t("最近 100 条", "Last 100")}</span>
      </div>
      {error && <div className="error-message" role="alert">{error}</div>}
      {usage?.length ? <>
        <div className="usage-filters">
          <label>{t("模型", "Model")}
            <select value={model} onChange={(event) => setModel(event.target.value)}>
              <option value="">{t("全部模型", "All models")}</option>
              {models.map((item) => <option key={item} value={item}>{item}</option>)}
            </select>
          </label>
          <label>{t("排序", "Sort")}
            <select value={sort} onChange={(event) => setSort(event.target.value)}>
              <option value="recent">{t("最新优先", "Newest first")}</option>
              <option value="slow">{t("耗时最长", "Slowest first")}</option>
            </select>
          </label>
          <label className="usage-checkbox"><input type="checkbox" checked={errorsOnly} onChange={(event) => setErrorsOnly(event.target.checked)} />
            {t("仅异常", "Errors only")}
          </label>
        </div>
        <p className="muted usage-note">{t(
          "耗时从网关处理请求开始计算。首段文本仅在流式响应实际收到文本时记录。",
          "Timings start at gateway request handling. First text is recorded when a stream delivers text."
        )}</p>
        {rows.length ? <div className="table-wrap" role="region" aria-labelledby="usage-heading" tabIndex={0}>
          <table className="usage-table">
            <thead><tr>
              {[[ "时间", "Time" ], [ "客户端", "Client" ], [ "模型", "Model" ], [ "结果", "Result" ],
                [ "耗时", "Duration" ], [ "首段文本", "First text" ], [ "输入", "Input" ],
                [ "输出", "Output" ], [ "总 Token", "Total tokens" ]].map(([zh, en]) => <th key={en} scope="col">{t(zh, en)}</th>)}
            </tr></thead>
            <tbody>{rows.map((row) => <tr key={row.id}>
              <td>{dateTime(row.time, language)}</td><td>{row.keyName}</td><td>{row.model}</td>
              <td><span className="usage-outcome">
                <span>{outcomes[row.outcome]?.(t) ?? row.outcome}</span>{row.status != null && <span className="usage-code">{row.status}</span>}
              </span>{row.failureKind && <small className="usage-failure">{failureKinds[row.failureKind]?.(t) ?? row.failureKind}</small>}</td>
              <td>{duration(row.durationMs)}</td><td>{duration(row.firstContentMs)}</td>
              <td>{row.inputTokens?.toLocaleString(language) ?? "—"}</td><td>{row.outputTokens?.toLocaleString(language) ?? "—"}</td>
              <td>{row.totalTokens?.toLocaleString(language) ?? "—"}</td>
            </tr>)}</tbody>
          </table>
        </div> : <p className="empty-list">{t("没有符合筛选条件的记录。", "No requests match these filters.")}</p>}
      </> : usage && <p className="empty-list">{t("客户端调用网关后，用量会记在这里。", "Client requests will appear here after they use the gateway.")}</p>}
    </section>
  )
}

const outcomes: Record<string, (t: Translate) => string> = {
  pending: (t) => t("进行中", "In progress"), complete: (t) => t("完成", "Complete"),
  upstream_error: (t) => t("上游异常", "Upstream error"), interrupted: (t) => t("已中断", "Interrupted"),
}

const failureKinds: Record<string, (t: Translate) => string> = {
  timeout: (t) => t("上游超时", "Upstream timeout"),
  connect: (t) => t("连接失败", "Connection failed"),
  http: (t) => t("上游 HTTP 异常", "Upstream HTTP error"),
  response_error: (t) => t("响应报错", "Response error"),
  body_interrupted: (t) => t("响应传输中断", "Response interrupted"),
  client_interrupted: (t) => t("客户端连接中断", "Client disconnected"),
  app_restart: (t) => t("应用重启", "App restarted"),
}

async function copyFeedback(value: string, t: Translate) {
  try {
    await navigator.clipboard.writeText(value)
    return t("已复制到剪贴板", "Copied to clipboard")
  } catch {
    return t("复制失败，请手动选中并复制", "Copy failed. Select and copy the text manually.")
  }
}

function SecretDialog({ secret, close }: { secret: string; close: () => void }) {
  const { t } = useLocale()
  const [feedback, setFeedback] = useState("")
  return <Dialog title={t("客户端密钥已创建", "Client key created")} close={close}>
    <div className="dialog-form">
      <p className="muted">{t("完整密钥仅在此处显示。请保存到客户端的凭据配置中。", "Copy the full key into your client’s credentials. The full key is shown only here.")}</p>
      <label>{t("客户端密钥", "Client key")}<input className="mono" value={secret} readOnly autoFocus onFocus={(event) => event.target.select()} /></label>
      {feedback && <p className="copy-feedback" role="status">{feedback}</p>}
      <footer className="dialog-footer">
        <button className="button secondary" onClick={close}>{t("完成", "Done")}</button>
        <button className="button primary" onClick={async () => setFeedback(await copyFeedback(secret, t))}><Copy size={16} />{t("复制密钥", "Copy key")}</button>
      </footer>
    </div>
  </Dialog>
}

function RouteDialog({ targets, route, close, persist }: {
  targets: Target[]; route?: ModelRoute; close: () => void; persist: (route: ModelRoute) => Promise<void>
}) {
  const { t } = useLocale()
  const { busy, error, run } = useAction()
  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const form = new FormData(event.currentTarget)
    void run(() => persist({ model: String(form.get("model") ?? ""), upstreamModel: String(form.get("upstream") ?? ""), targetId: String(form.get("target") ?? "") }))
  }
  return <Dialog title={route ? t("编辑模型路由", "Edit model route") : t("添加模型路由", "Add model route")} close={() => { if (!busy) close() }}>
    <form className="dialog-form" onSubmit={submit}>
      <label>{t("客户端模型名", "Client model name")}<input name="model" required maxLength={256} placeholder={t("例如 local-chat", "For example, local-chat")} defaultValue={route?.model} readOnly={!!route} /></label>
      <label>{t("上游实例", "Upstream instance")}<select name="target" required defaultValue={route?.targetId ?? ""}>
        <option value="" disabled>{t("选择已添加的实例", "Select an existing instance")}</option>
        {targets.map((target) => <option key={target.id} value={target.id}>{target.name}</option>)}
      </select></label>
      <label>{t("上游模型名", "Upstream model name")}<input name="upstream" required maxLength={256} placeholder={t("使用上游 /v1/models 返回的模型 ID", "Use the model ID from the upstream /v1/models")} defaultValue={route?.upstreamModel} /></label>
      <FormActions close={close} busy={busy} error={error} label={t("保存路由", "Save route")} />
    </form>
  </Dialog>
}

function KeyDialog({ close, persist }: { close: () => void; persist: (input: KeyInput) => Promise<void> }) {
  const { t } = useLocale()
  const { busy, error, run } = useAction()
  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const form = new FormData(event.currentTarget)
    void run(() => persist({ name: String(form.get("name") ?? ""), dailyRequests: Number(form.get("requests")) || null, dailyTokens: Number(form.get("tokens")) || null }))
  }
  return <Dialog title={t("创建客户端密钥", "Create client key")} close={() => { if (!busy) close() }}>
    <form className="dialog-form" onSubmit={submit}>
      <label>{t("密钥名称", "Key name")}<input name="name" required maxLength={64} placeholder={t("例如 本地聊天客户端", "For example, Local chat client")} /></label>
      <div className="field-row">
        <label>{t("每日请求上限", "Daily request limit")}<input name="requests" type="number" min={1} max={1_000_000_000} placeholder={t("不限", "Unlimited")} /></label>
        <label>{t("每日 Token 上限", "Daily token limit")}<input name="tokens" type="number" min={1} max={1_000_000_000_000} placeholder={t("不限", "Unlimited")} /></label>
      </div>
      <p className="form-note"><CircleHelp size={15} />{t("配额在 UTC 零点重置。Token 按上游实际回报计量。单次请求可能超过剩余额度，成功响应若缺少用量则暂停该密钥当日的后续请求。", "Quotas reset at midnight UTC. Token usage comes from the upstream response. One request can exceed the remaining quota. If a successful response omits usage, this key is paused for the rest of the day.")}</p>
      <FormActions close={close} busy={busy} error={error} label={t("生成密钥", "Generate key")} />
    </form>
  </Dialog>
}

function FormActions({ busy, error, close, label }: { busy: boolean; error: string; close: () => void; label: string }) {
  const { t } = useLocale()
  return <>
    {error && <div className="error-message" role="alert">{error}</div>}
    <footer className="dialog-footer">
      <button className="button secondary" type="button" disabled={busy} onClick={close}>{t("取消", "Cancel")}</button>
      <button className="button primary" disabled={busy}>{busy ? t("正在保存…", "Saving…") : label}</button>
    </footer>
  </>
}
