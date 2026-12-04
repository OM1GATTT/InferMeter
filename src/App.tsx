import { useEffect, useState } from "react"
import { isTauri } from "@tauri-apps/api/core"
import { Activity, ArrowUpRight, CheckCircle2, ChevronRight, LayoutDashboard, Network, Plus, Settings } from "lucide-react"
import logo from "../assets/brand/icon.svg"
import inverseLogo from "../assets/brand/icon-inverse.svg"
import { api, collectionInterval, engines, type Card, type Dashboard, type Target, type Theme } from "./api"
import { cardStatus, DashboardPanel } from "./Dashboard"
import { demoCard, demoId } from "./demo"
import { ConfirmDialog, TargetDialog } from "./Dialogs"
import { GatewayPanel } from "./Gateway"
import { LanguageContext, useLocale, type Language } from "./locale"
import { SettingsPanel, type SettingsPage } from "./Settings"
import { usePoll } from "./usePoll"
import { WindowControls } from "./WindowControls"

type Page = "dashboard" | "gateway" | "settings"
type Modal = { type: "add" } | { type: "edit" | "remove"; target: Target }

const native = isTauri()
const demo = demoCard()
const emptyDashboard: Dashboard = { cards: [], storageError: null }
const darkQuery = matchMedia("(prefers-color-scheme: dark)")

function initialTheme(): Theme {
  const stored = localStorage.getItem("infermeter-theme")
  return stored === "light" || stored === "dark" ? stored : "system"
}

function initialInterval() {
  const stored = Number(localStorage.getItem("infermeter-collection-interval"))
  return Number.isInteger(stored) && stored >= collectionInterval.min && stored <= collectionInterval.max ? stored : collectionInterval.initial
}

export default function App() {
  const [language, setLanguage] = useState<Language>(() => localStorage.getItem("infermeter-language") === "en" ? "en" : "zh-CN")
  useEffect(() => {
    document.documentElement.lang = language
    localStorage.setItem("infermeter-language", language)
  }, [language])
  return <LanguageContext value={language}><Workspace changeLanguage={setLanguage} /></LanguageContext>
}

function Workspace({ changeLanguage }: { changeLanguage: (language: Language) => void }) {
  const { t } = useLocale()
  const [page, setPage] = useState<Page>("dashboard")
  const [settings, setSettings] = useState<SettingsPage>("general")
  const [defaultInterval, setDefaultInterval] = useState(initialInterval)
  const [selected, setSelected] = useState<string>()
  const [modal, setModal] = useState<Modal>()
  const [toast, setToast] = useState("")
  const [theme, setTheme] = useState<Theme>(initialTheme)
  const [systemDark, setSystemDark] = useState(darkQuery.matches)
  const [dashboard, setDashboard] = useState<Dashboard>(emptyDashboard)
  const [loaded, setLoaded] = useState(!native)
  const polling = usePoll(native ? api.dashboard : null, 1000)
  useEffect(() => {
    if (polling.data) { setDashboard(polling.data); setLoaded(true) }
  }, [polling.data])
  useEffect(() => {
    const listener = (event: MediaQueryListEvent) => setSystemDark(event.matches)
    darkQuery.addEventListener("change", listener)
    return () => darkQuery.removeEventListener("change", listener)
  }, [])
  const dark = theme === "dark" || (theme === "system" && systemDark)
  useEffect(() => {
    document.documentElement.dataset.theme = dark ? "dark" : "light"
    localStorage.setItem("infermeter-theme", theme)
  }, [dark, theme])
  useEffect(() => {
    if (!toast) return
    const id = setTimeout(() => setToast(""), 3500)
    return () => clearTimeout(id)
  }, [toast])
  const cards = dashboard.cards
  const visible = cards.length ? cards : loaded ? [{ ...demo, target: { ...demo.target, name: t("vLLM 示例", "vLLM sample") } }] : []
  const card = visible.find((item) => item.target.id === selected) ?? visible[0]
  const add = () => setModal({ type: "add" })
  const close = () => setModal(undefined)
  const pageTitle = { dashboard: t("性能看板", "Performance dashboard"), gateway: t("模型网关", "Model gateway"), settings: t("设置", "Settings") }[page]
  const settingsLabel = t("设置", "Settings")
  const addLabel = t("添加实例", "Add instance")

  return (
    <div className="app">
      <aside className="sidebar">
        <div className="branding" data-tauri-drag-region={native ? "deep" : undefined}><img src={dark ? inverseLogo : logo} alt="" /><span>InferMeter</span></div>
        <nav className="navigation" aria-label={t("工作区", "Workspace")}>
          <div className="sidebar-label">{t("工作区", "Workspace")}</div>
          <button className={page === "dashboard" ? "selected" : ""} aria-current={page === "dashboard" ? "page" : undefined} onClick={() => setPage("dashboard")}>
            <LayoutDashboard size={17} /> {t("性能看板", "Dashboard")}
          </button>
          <button className={page === "gateway" ? "selected" : ""} aria-current={page === "gateway" ? "page" : undefined} onClick={() => setPage("gateway")}>
            <Network size={17} /> {t("模型网关", "Model gateway")}
          </button>
        </nav>
        <div className="instance-nav">
          <div className="sidebar-label instance-label">{t("实例", "Instances")} <button className="icon-button" onClick={add} aria-label={addLabel} title={addLabel}><Plus size={17} /></button></div>
          <div className="instance-list">
            {visible.map((item) => <InstanceLink key={item.target.id} item={item} active={page === "dashboard" && item.target.id === card?.target.id}
              select={() => { setSelected(item.target.id); setPage("dashboard") }} />)}
          </div>
        </div>
        <div className="sidebar-footer">
          <button className="settings-entry" type="button" aria-current={page === "settings" ? "page" : undefined} onClick={() => setPage("settings")}>
            <Settings size={17} aria-hidden="true" />{settingsLabel}
          </button>
        </div>
      </aside>
      <main className="main">
        <header className={page === "settings" ? "topbar settings-topbar" : "topbar"} data-tauri-drag-region={native ? "deep" : undefined}>
          <div className="breadcrumb"><span>{t("工作区", "Workspace")}</span><ChevronRight size={13} /><span>{pageTitle}</span></div>
          <div className="topbar-actions">
            {page !== "settings" && <button className="button primary add-instance" onClick={add}><Plus size={17} />{addLabel}</button>}
            {native && <WindowControls notify={setToast} />}
          </div>
        </header>
        <div className="content">
          <div className="page-heading">
            <h1>{pageTitle}</h1>
            {page === "dashboard" && <p>{t("查看推理实例的实时延迟、吞吐与负载。", "Track live latency, throughput, and load across inference instances.")}</p>}
            {page === "gateway" && <p>{t("通过一个 OpenAI 兼容入口连接多个推理实例。", "Connect multiple inference instances through one OpenAI-compatible endpoint.")}</p>}
          </div>
          {polling.error && <div className="error-message" role="alert">{polling.error}</div>}
          {dashboard.storageError && <div className="error-message" role="alert">{dashboard.storageError}</div>}
          {page === "dashboard" && (
            card ? <DashboardPanel card={card} dark={dark} key={card.target.id} edit={() => setModal({ type: "edit", target: card.target })}
              remove={() => setModal({ type: "remove", target: card.target })} notify={setToast} /> : <div className="notice" role="status">{t("正在加载实例…", "Loading instances…")}</div>
          )}
          {page === "gateway" && (native ? <GatewayPanel targets={cards.map((card) => card.target)} notify={setToast} configure={() => { setSettings("service"); setPage("settings") }} />
            : <div className="notice">{t("请在 InferMeter 桌面应用中配置模型网关。", "Open the InferMeter desktop app to configure the model gateway.")}</div>)}
          {page === "settings" && <SettingsPanel page={settings} navigate={setSettings} native={native} theme={theme} changeTheme={setTheme}
            changeLanguage={(value) => { setToast(""); changeLanguage(value) }}
            interval={defaultInterval} changeInterval={(value) => { localStorage.setItem("infermeter-collection-interval", String(value)); setDefaultInterval(value) }} cards={cards} loaded={loaded}
            add={add} edit={(target) => setModal({ type: "edit", target })} notify={setToast} />}
        </div>
      </main>
      {toast && <div className="toast" role="status"><CheckCircle2 size={17} />{toast}</div>}
      {(modal?.type === "add" || modal?.type === "edit") && <TargetDialog close={close} defaultInterval={defaultInterval} target={modal.type === "edit" ? modal.target : undefined}
        persist={async (input, id) => {
          if (!native) throw new Error(t("请在 InferMeter 桌面应用中添加实例。", "Open the InferMeter desktop app to add an instance."))
          const target = await api.saveTarget(input, id)
          const data = await api.dashboard()
          setDashboard(data)
          setLoaded(true)
          setSelected(target.id)
          if (page !== "settings") setPage("dashboard")
          setToast(id ? t("已更新实例", "Instance updated") : t("已添加实例", "Instance added"))
          close()
        }} />}
      {modal?.type === "remove" && <ConfirmDialog title={t("移除实例", "Remove instance")} label={t("移除实例", "Remove instance")} detail={t(`「${modal.target.name}」的采集任务和关联的模型路由会被移除。已抓取的数据按保留期清理。`, `Collection and model routes for “${modal.target.name}” will be removed. Existing samples expire according to their retention period.`)}
        close={close} confirm={async () => {
          await api.deleteTarget(modal.target.id)
          setDashboard(await api.dashboard())
          setToast(t("已移除实例", "Instance removed"))
          close()
        }} />}
    </div>
  )
}

function InstanceLink({ item, active, select }: { item: Card; active: boolean; select: () => void }) {
  const { t } = useLocale()
  const status = cardStatus(item, t)
  const engine = item.reading.latest?.engine ?? item.target.engine
  return <button type="button" className={`instance-link ${active ? "active" : ""}`} onClick={select}
    aria-current={active ? "true" : undefined} title={`${item.target.name} · ${status.text}`}>
    <span className={`instance-dot ${status.color}`}><Activity size={15} /></span>
    <span className="instance-text"><strong>{item.target.name}</strong><small>{item.target.id === demoId ? t("演示数据", "Sample data") : engine === "auto" ? t("自动识别", engines.auto) : engines[engine]}</small></span>
    {active && <ArrowUpRight className="instance-arrow" size={14} />}
  </button>
}
