import { useEffect, useState } from "react"
import { isTauri } from "@tauri-apps/api/core"
import { Activity, ArrowUpRight, CheckCircle2, ChevronDown, ChevronRight, LayoutDashboard, Moon, Network, Plus, Sun, Monitor } from "lucide-react"
import logo from "../assets/brand/icon.svg"
import inverseLogo from "../assets/brand/icon-inverse.svg"
import { api, engines, type Card, type Dashboard, type Target, type Theme } from "./api"
import { cardStatus, DashboardPanel } from "./Dashboard"
import { demoCard, demoId } from "./demo"
import { ConfirmDialog, TargetDialog } from "./Dialogs"
import { GatewayPanel } from "./Gateway"
import { usePoll } from "./usePoll"

type Page = "dashboard" | "gateway"
type Modal = { type: "add" } | { type: "edit" | "remove"; target: Target }

const native = isTauri()
const demo = demoCard()
const emptyDashboard: Dashboard = { cards: [], storageError: null }
const darkQuery = matchMedia("(prefers-color-scheme: dark)")

function initialTheme(): Theme {
  const stored = localStorage.getItem("infermeter-theme")
  return stored === "light" || stored === "dark" ? stored : "system"
}

export default function App() {
  const [page, setPage] = useState<Page>("dashboard")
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
  const visible = cards.length ? cards : loaded ? [demo] : []
  const card = visible.find((item) => item.target.id === selected) ?? visible[0]
  const add = () => setModal({ type: "add" })
  const close = () => setModal(undefined)
  const ThemeIcon = theme === "light" ? Sun : theme === "dark" ? Moon : Monitor

  return (
    <div className="app">
      <aside className="sidebar">
        <div className="branding"><img src={dark ? inverseLogo : logo} alt="" /><span>InferMeter</span></div>
        <nav className="navigation" aria-label="工作区">
          <div className="sidebar-label">工作区</div>
          <button className={page === "dashboard" ? "selected" : ""} aria-current={page === "dashboard" ? "page" : undefined} onClick={() => setPage("dashboard")}>
            <LayoutDashboard size={17} /> 性能看板
          </button>
          <button className={page === "gateway" ? "selected" : ""} aria-current={page === "gateway" ? "page" : undefined} onClick={() => setPage("gateway")}>
            <Network size={17} /> 模型网关
          </button>
        </nav>
        <div className="instance-nav">
          <div className="sidebar-label instance-label">实例 <button className="icon-button" onClick={add} aria-label="添加实例" title="添加实例"><Plus size={17} /></button></div>
          <div className="instance-list">
            {visible.map((item) => <InstanceLink key={item.target.id} item={item} active={page === "dashboard" && item.target.id === card?.target.id}
              select={() => { setSelected(item.target.id); setPage("dashboard") }} />)}
          </div>
        </div>
        <div className="sidebar-footer">
          <label className="theme-picker"><ThemeIcon size={17} aria-hidden="true" />
            <select aria-label="主题" value={theme} onChange={(event) => setTheme(event.target.value as Theme)}>
              <option value="system">跟随系统</option><option value="light">浅色主题</option><option value="dark">深色主题</option>
            </select>
            <ChevronDown size={14} aria-hidden="true" />
          </label>
        </div>
      </aside>
      <main className="main">
        <header className="topbar">
          <div className="breadcrumb"><span>工作区</span><ChevronRight size={13} /><span>{page === "dashboard" ? "性能看板" : "模型网关"}</span></div>
          <button className="button primary add-instance" onClick={add}><Plus size={17} />添加实例</button>
        </header>
        <div className="content">
          <div className="page-heading">
            <h1>{page === "dashboard" ? "性能看板" : "模型网关"}</h1>
            <p>{page === "dashboard" ? "查看推理实例的实时延迟、吞吐与负载。" : "通过一个 OpenAI 兼容入口连接多个推理实例。"}</p>
          </div>
          {polling.error && <div className="error-message" role="alert">{polling.error}</div>}
          {dashboard.storageError && <div className="error-message" role="alert">{dashboard.storageError}</div>}
          {page === "dashboard" && (
            card ? <DashboardPanel card={card} dark={dark} key={card.target.id} edit={() => setModal({ type: "edit", target: card.target })}
              remove={() => setModal({ type: "remove", target: card.target })} notify={setToast} /> : <div className="notice" role="status">正在加载实例…</div>
          )}
          {page === "gateway" && (native ? <GatewayPanel targets={cards.map((card) => card.target)} notify={setToast} /> : <div className="notice">请在 InferMeter 桌面应用中配置模型网关。</div>)}
        </div>
      </main>
      {toast && <div className="toast" role="status"><CheckCircle2 size={17} />{toast}</div>}
      {(modal?.type === "add" || modal?.type === "edit") && <TargetDialog close={close} target={modal.type === "edit" ? modal.target : undefined}
        persist={async (input, id) => {
          if (!native) throw new Error("请在 InferMeter 桌面应用中添加实例。")
          const target = await api.saveTarget(input, id)
          const data = await api.dashboard()
          setDashboard(data)
          setLoaded(true)
          setSelected(target.id)
          setPage("dashboard")
          setToast(id ? "已更新实例" : "已添加实例")
          close()
        }} />}
      {modal?.type === "remove" && <ConfirmDialog title="移除实例" label="移除实例" detail={`「${modal.target.name}」的采集任务和关联的模型路由会被移除。已抓取的数据按保留期清理。`}
        close={close} confirm={async () => {
          await api.deleteTarget(modal.target.id)
          setDashboard(await api.dashboard())
          setToast("已移除实例")
          close()
        }} />}
    </div>
  )
}

function InstanceLink({ item, active, select }: { item: Card; active: boolean; select: () => void }) {
  const status = cardStatus(item)
  const engine = item.reading.latest?.engine ?? item.target.engine
  return <button type="button" className={`instance-link ${active ? "active" : ""}`} onClick={select}
    aria-current={active ? "true" : undefined} title={`${item.target.name} · ${status.text}`}>
    <span className={`instance-dot ${status.color}`}><Activity size={15} /></span>
    <span className="instance-text"><strong>{item.target.name}</strong><small>{item.target.id === demoId ? "演示数据" : engines[engine]}</small></span>
    {active && <ArrowUpRight className="instance-arrow" size={14} />}
  </button>
}
