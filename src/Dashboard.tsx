import { useCallback, useState } from "react"
import { Activity, ArrowDownToLine, CalendarDays, CirclePause, CirclePlay, Pencil, Radio, Trash2 } from "lucide-react"
import { api, dateTime, engines, type Card } from "./api"
import { Charts } from "./Charts"
import { demoId, demoRange } from "./demo"
import { ExportDialog, RangeDialog } from "./Dialogs"
import { usePoll } from "./usePoll"

const ranges = [
  { title: "5 分钟", ms: 300_000 },
  { title: "1 小时", ms: 3_600_000 },
  { title: "24 小时", ms: 86_400_000 },
  { title: "7 天", ms: 7 * 86_400_000 },
  { title: "30 天", ms: 30 * 86_400_000 },
]

export function cardStatus(card: Card) {
  if (card.target.id === demoId) return { text: "演示数据", color: "violet" }
  if (!card.target.enabled) return { text: "已暂停", color: "neutral" }
  if (card.reading.error) return { text: "连接异常", color: "peach" }
  if (card.reading.lastSuccess) return { text: "采集在线", color: "mint" }
  return { text: "正在连接", color: "blue" }
}

type Props = {
  card: Card; dark: boolean; edit: () => void; remove: () => void; notify: (message: string) => void
}

export function DashboardPanel({ card, dark, edit, remove, notify }: Props) {
  const [range, setRange] = useState(ranges[0].ms)
  const [pausedAt, setPausedAt] = useState<number | null>(null)
  const [pickingRange, setPickingRange] = useState(false)
  const [exportRange, setExportRange] = useState<{ start: number; end: number } | null>(null)
  const isDemo = card.target.id === demoId
  const load = useCallback(async () => {
    const end = pausedAt ?? Date.now()
    const start = end - range
    const history = isDemo ? demoRange(start, end) : await api.history(card.target.id, start, end)
    return { start, end, history, range, pausedAt }
  }, [isDemo, card.target.id, range, pausedAt])
  const { data, error } = usePoll(load, pausedAt ? 0 : 1500)
  const current = data?.range === range && data.pausedAt === pausedAt ? data : undefined
  const end = current?.end ?? pausedAt ?? Date.now()
  const start = end - range
  const status = cardStatus(card)
  const engine = card.reading.latest?.engine ?? card.target.engine
  const values = !pausedAt ? card.reading.latest?.values : undefined

  return (
    <>
      <section className="instance-hero" aria-label="当前实例">
        <div className="hero-pattern" aria-hidden="true"><div className="hero-orbit first" /><div className="hero-orbit second" /><div className="hero-orbit third" /><div className="hero-icon"><Activity size={55} strokeWidth={1.55} /></div></div>
        <div className="hero-info">
          <div className="hero-label"><Radio size={16} /> 当前实例 <span className={`status ${status.color}`}><i />{status.text}</span></div>
          <h2 className="hero-title">{card.target.name}</h2>
          <div className="hero-url" title={card.target.metricsUrl}>{card.target.metricsUrl}</div>
          <div className="hero-meta">
            <span>{engines[engine]}</span><i />
            <span>每 {card.target.intervalMs.toLocaleString()} ms 抓取</span>
            {card.reading.scrapeMs != null && !isDemo && <><i /><span>耗时 {card.reading.scrapeMs} ms</span></>}
          </div>
        </div>
        {!isDemo && <div className="hero-actions">
          <button className="icon-button" onClick={edit} aria-label="编辑实例" title="编辑实例"><Pencil size={16} /></button>
          <button className="icon-button" onClick={remove} aria-label="移除实例" title="移除实例"><Trash2 size={16} /></button>
        </div>}
      </section>
      {card.reading.error && <div className="error-message" role="status">
        {card.reading.error}{card.reading.lastSuccess && ` · 最近成功 ${dateTime(card.reading.lastSuccess)}`}
      </div>}
      {engine === "auto" && card.reading.latest && <div className="notice" role="status">已存储原始指标。若已知引擎类型，可在实例设置中手动选择。</div>}
      <section aria-labelledby="trends">
        <div className="section-heading">
          <div><h2 id="trends">性能趋势</h2><p>{pausedAt ? `固定于 ${dateTime(pausedAt)}` : isDemo ? "示例曲线用于预览，添加实例即可开始采集。" : "按所选时间范围显示指标，缺失值显示为 —。"}</p></div>
          <div className="trend-actions">
            <div className="segmented" aria-label="时间范围">{ranges.map((item) =>
              <button onClick={() => setRange(item.ms)} type="button" aria-pressed={range === item.ms} key={item.ms}>{item.title}</button>,
            )}</div>
            <div className="trend-tools">
              <button className="icon-button bordered" type="button" title="选择历史时间范围" aria-label="选择历史时间范围" onClick={() => setPickingRange(true)}><CalendarDays size={17} /></button>
              <button className="icon-button bordered" type="button" title={pausedAt ? "恢复刷新" : "暂停刷新"} aria-label={pausedAt ? "恢复刷新" : "暂停刷新"}
                onClick={() => setPausedAt((previous) => previous ? null : current?.end ?? Date.now())}>
                {pausedAt ? <CirclePlay size={18} /> : <CirclePause size={18} />}
              </button>
              {!isDemo && <button className="icon-button bordered" type="button" title="导出原始指标" aria-label="导出原始指标" onClick={() => setExportRange({ start, end })}><ArrowDownToLine size={17} /></button>}
            </div>
          </div>
        </div>
        {error && <div className="error-message" role="alert">{error}</div>}
        <Charts history={current?.history.points} values={values} dark={dark} start={start} end={end} />
      </section>
      {pickingRange && <RangeDialog start={start} end={end} close={() => setPickingRange(false)} pick={(from, to) => {
        setRange(to - from)
        setPausedAt(to)
        setPickingRange(false)
      }} />}
      {exportRange && <ExportDialog target={card.target} {...exportRange} close={() => setExportRange(null)} done={(time) => {
        setExportRange(null)
        notify(`已导出 ${dateTime(time)} 的原始指标`)
      }} />}
    </>
  )
}
