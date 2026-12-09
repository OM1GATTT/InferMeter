import { useState, type FormEvent } from "react"
import { getVersion } from "@tauri-apps/api/app"
import { Activity, ChevronDown, Monitor, Moon, Pencil, Plus, RadioTower, Settings2, Sun } from "lucide-react"
import { version as previewVersion } from "../package.json"
import { api, collectionInterval, connectedApp, gatewayAddress, type Card, type Gateway, type Target, type Theme } from "./api"
import { cardStatus } from "./Dashboard"
import { useAction } from "./Dialogs"
import { type Language, type Translate, useLocale } from "./locale"
import { usePoll } from "./usePoll"

export type SettingsPage = "general" | "collection" | "service"

const sections = [
  { id: "general", icon: Settings2, name: (t: Translate) => t("通用", "General") },
  { id: "collection", icon: Activity, name: (t: Translate) => t("采集", "Collection") },
  { id: "service", icon: RadioTower, name: (t: Translate) => t("网关服务", "Gateway service") },
] as const

type SettingsProps = {
  page: SettingsPage; navigate: (page: SettingsPage) => void; native: boolean
  theme: Theme; changeTheme: (theme: Theme) => void; changeLanguage: (language: Language) => void
  interval: number; changeInterval: (interval: number) => void; cards: Card[]; loaded: boolean
  add: () => void; edit: (target: Target) => void; notify: (message: string) => void
}

export function SettingsPanel(props: SettingsProps) {
  const { t } = useLocale()
  return (
    <div className="settings-panel">
      <nav className="settings-nav" aria-label={t("设置类别", "Settings categories")}>
        {sections.map(({ id, icon: Icon, name }) => <button key={id} type="button" aria-current={props.page === id ? "page" : undefined} onClick={() => props.navigate(id)}>
          <Icon size={16} aria-hidden="true" />{name(t)}
        </button>)}
      </nav>
      {props.page === "general" && <GeneralSettings {...props} />}
      {props.page === "collection" && <CollectionSettings {...props} />}
      {props.page === "service" && (connectedApp ? <ServiceSettings notify={props.notify} />
        : <p className="notice">{t("请在 InferMeter 桌面应用中配置网关服务。", "Open the InferMeter desktop app to configure the gateway service.")}</p>)}
    </div>
  )
}

function GeneralSettings({ theme, changeTheme, changeLanguage, native }: Pick<SettingsProps, "theme" | "changeTheme" | "changeLanguage" | "native">) {
  const { language, t } = useLocale()
  const { data: version } = usePoll(native ? getVersion : null, 0)
  const ThemeIcon = theme === "light" ? Sun : theme === "dark" ? Moon : Monitor
  return (
    <section className="surface settings-section" aria-label={t("通用设置", "General settings")}>
      <label className="settings-row">
        <span>{t("界面语言", "Display language")}</span>
        <span className="settings-picker">
          <select value={language} onChange={(event) => changeLanguage(event.target.value as Language)}>
            <option value="zh-CN" lang="zh-CN">简体中文</option><option value="en" lang="en">English</option>
          </select>
          <ChevronDown size={14} aria-hidden="true" />
        </span>
      </label>
      <label className="settings-row">
        <span>{t("外观", "Appearance")}</span>
        <span className="settings-picker theme-picker">
          <ThemeIcon size={17} aria-hidden="true" />
          <select value={theme} onChange={(event) => changeTheme(event.target.value as Theme)}>
            <option value="system">{t("跟随系统", "System")}</option>
            <option value="light">{t("浅色主题", "Light")}</option>
            <option value="dark">{t("深色主题", "Dark")}</option>
          </select>
          <ChevronDown size={14} aria-hidden="true" />
        </span>
      </label>
      <div className="settings-row"><span>{t("应用版本", "App version")}</span><code className="settings-version">{version ?? previewVersion}</code></div>
    </section>
  )
}

function CollectionSettings({ interval, changeInterval, cards, loaded, native, add, edit, notify }: Pick<SettingsProps, "interval" | "changeInterval" | "cards" | "loaded" | "native" | "add" | "edit" | "notify">) {
  const { t } = useLocale()
  const [value, setValue] = useState(String(interval))
  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    changeInterval(Number(value))
    notify(t("已保存默认采集间隔", "Default collection interval saved"))
  }
  return (
    <>
      <section className="surface settings-section" aria-labelledby="collection-defaults">
        <div className="surface-heading"><h2 id="collection-defaults">{t("采集默认值", "Collection defaults")}</h2></div>
        <form className="dialog-form settings-form" onSubmit={submit}>
          <label className="settings-number">{t("默认采集间隔（ms）", "Default collection interval (ms)")}
            <input type="number" min={collectionInterval.min} max={collectionInterval.max} required value={value} onChange={(event) => setValue(event.target.value)} />
            <small>{t("作为新实例的初始值。已有实例可在下方单独调整。", "Used for new instances. Edit existing instances individually below.")}</small>
          </label>
          <footer className="dialog-footer"><button className="button primary" disabled={Number(value) === interval}>{t("保存默认值", "Save defaults")}</button></footer>
        </form>
      </section>
      <section className="surface settings-section" aria-labelledby="collection-instances">
        <div className="surface-heading"><h2 id="collection-instances">{t("实例采集配置", "Instance collection")}</h2>
          {native && <button className="button secondary" type="button" onClick={add}><Plus size={16} aria-hidden="true" />{t("添加实例", "Add instance")}</button>}
        </div>
        {cards.length ? <ul className="data-list settings-instances">{cards.map((card) => {
          const status = cardStatus(card, t)
          const label = t(`编辑 ${card.target.name}`, `Edit ${card.target.name}`)
          return <li key={card.target.id}>
            <div><strong>{card.target.name}</strong><small>{card.target.metricsUrl}</small></div>
            <small className="collection-interval">{card.target.intervalMs} ms</small>
            <span className={`status ${status.color}`}><i />{status.text}</span>
            <button className="icon-button" type="button" title={label} aria-label={label} onClick={() => edit(card.target)}><Pencil size={15} aria-hidden="true" /></button>
          </li>
        })}</ul> : <p className="empty-list" role="status">{!loaded ? t("正在加载实例…", "Loading instances…") : native
          ? t("添加实例后，可以在这里调整采集间隔、推理引擎和凭据。", "Add an instance to manage its collection interval, engine, and credentials here.")
          : t("请在桌面应用中添加并配置采集实例。", "Open the desktop app to add and configure collection instances.")}</p>}
      </section>
    </>
  )
}

function ServiceSettings({ notify }: { notify: (message: string) => void }) {
  const { t } = useLocale()
  const initial = usePoll(api.gateway, 0)
  const [gateway, setGateway] = useState<Gateway>()
  const current = gateway ?? initial.data
  if (!current) return <p className={initial.error ? "error-message" : "notice"} role={initial.error ? "alert" : "status"}>{initial.error ?? t("正在加载网关配置…", "Loading gateway configuration…")}</p>
  return <ServiceForm gateway={current} saved={setGateway} notify={notify} />
}

function ServiceForm({ gateway, saved, notify }: { gateway: Gateway; saved: (gateway: Gateway) => void; notify: (message: string) => void }) {
  const { t } = useLocale()
  const { busy, error, run } = useAction()
  const [enabled, setEnabled] = useState(gateway.config.enabled)
  const [port, setPort] = useState(String(gateway.config.port))
  const [host, setHost] = useState(gateway.config.bindHost)
  const [publicUrl, setPublicUrl] = useState(gateway.config.publicBaseUrl ?? "")
  const changed = enabled !== gateway.config.enabled || Number(port) !== gateway.config.port ||
    host.trim() !== gateway.config.bindHost || publicUrl.trim() !== (gateway.config.publicBaseUrl ?? "")

  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    void run(async () => {
      await api.configureGateway({ enabled, port: Number(port), bindHost: host.trim(), publicBaseUrl: publicUrl.trim() })
      const current = await api.gateway()
      saved(current)
      setEnabled(current.config.enabled)
      setPort(String(current.config.port))
      setHost(current.config.bindHost)
      setPublicUrl(current.config.publicBaseUrl ?? "")
      notify(t("已保存网关服务配置", "Gateway service configuration saved"))
    })
  }

  return (
    <section className="surface settings-section" aria-labelledby="gateway-service">
      <div className="surface-heading settings-service-heading"><h2 id="gateway-service">{t("网关监听", "Gateway listener")}</h2>
        <span className={`status ${gateway.listening ? "mint" : "neutral"}`}><i />{gateway.listening ? t("运行中", "Running") : t("已关闭", "Stopped")}</span>
      </div>
      <p className="muted settings-endpoint"><code>{gatewayAddress(gateway)}</code></p>
      <form className="dialog-form settings-form" onSubmit={submit}>
        <label className="checkbox"><input type="checkbox" checked={enabled} disabled={busy} onChange={(event) => setEnabled(event.target.checked)} />{t("启用网关服务", "Enable gateway service")}</label>
        <label>{t("监听地址", "Listen address")}
          <input value={host} required disabled={busy} onChange={(event) => setHost(event.target.value)} />
          <small>{t("填写 IPv4 或 IPv6 地址，例如 127.0.0.1、::1 或 0.0.0.0。", "Enter an IPv4 or IPv6 address, such as 127.0.0.1, ::1, or 0.0.0.0.")}</small>
        </label>
        <label className="settings-number">{t("监听端口", "Listen port")}
          <input type="number" min={1} max={65535} required value={port} disabled={busy} onChange={(event) => setPort(event.target.value)} />
        </label>
        <label>{t("客户端 Base URL", "Client Base URL")}
          <input type="url" placeholder="https://gateway.example.com/v1" maxLength={2048} value={publicUrl} disabled={busy} onChange={(event) => setPublicUrl(event.target.value)} />
          <small>{t("使用反向代理或通配监听时，填写客户端可达的 /v1 地址。", "For a reverse proxy or wildcard listener, enter the /v1 URL clients can reach.")}</small>
        </label>
        {(error || gateway.error) && <div className="error-message" role="alert">{error || gateway.error}</div>}
        <footer className="dialog-footer"><button className="button primary" disabled={busy || !changed}>{busy ? t("正在保存…", "Saving…") : t("保存配置", "Save configuration")}</button></footer>
      </form>
    </section>
  )
}
