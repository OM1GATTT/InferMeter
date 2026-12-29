import { useCallback, useState } from "react"
import { ArrowDownToLine, CalendarDays, CirclePause, CirclePlay, Gauge, Pencil, Trash2 } from "lucide-react"
import { api, dateTime, engines, type Card } from "./api"
import { BenchmarkPanel } from "./Benchmark"
import { Charts } from "./Charts"
import { demoId, demoRange } from "./demo"
import { ExportDialog, RangeDialog } from "./Dialogs"
import { ErrorBoundary } from "./ErrorBoundary"
import { type Translate, useLocale } from "./locale"
import { usePoll } from "./usePoll"

const ranges = [
  { title: ["5 分钟", "5 min"], ms: 300_000 },
  { title: ["1 小时", "1 hour"], ms: 3_600_000 },
  { title: ["24 小时", "24 hours"], ms: 86_400_000 },
  { title: ["7 天", "7 days"], ms: 7 * 86_400_000 },
  { title: ["30 天", "30 days"], ms: 30 * 86_400_000 },
] as const

export function cardStatus(card: Card, t: Translate) {
  if (card.target.id === demoId) return { text: t("演示数据", "Sample data"), color: "violet" }
  if (!card.target.enabled) return { text: t("已暂停", "Paused"), color: "neutral" }
  if (card.reading.error) return { text: t("连接异常", "Connection error"), color: "peach" }
  if (card.reading.lastSuccess) return { text: t("采集在线", "Collecting"), color: "mint" }
  return { text: t("正在连接", "Connecting"), color: "blue" }
}

type Props = {
  card: Card; dark: boolean; edit: () => void; remove: () => void; notify: (message: string) => void
}

export function DashboardPanel(props: Props) {
  // Only the selected duration is shared across instances.
  const [range, setRange] = useState<number>(ranges[0].ms)
  return <InstanceDashboard key={props.card.target.id} {...props} range={range} setRange={setRange} />
}

function InstanceDashboard({ card, dark, edit, remove, notify, range, setRange }: Props & {
  range: number; setRange: (duration: number) => void
}) {
  const { language, t } = useLocale()
  const [pausedAt, setPausedAt] = useState<number | null>(null)
  const [benchOpen, setBenchOpen] = useState(false)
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
  const status = cardStatus(card, t)
  const engine = card.reading.latest?.engine ?? card.target.engine
  const sample = !pausedAt && card.target.enabled && !card.reading.error ? card.reading.latest : undefined
  const interval = card.target.intervalMs.toLocaleString(language)
  const scrapeMs = card.reading.scrapeMs === 0 ? "<1" : card.reading.scrapeMs?.toLocaleString(language)
  const currentInstance = t("当前实例", "Current instance")
  const editLabel = t("编辑实例", "Edit instance")
  const removeLabel = t("移除实例", "Remove instance")
  const historyLabel = t("选择历史时间范围", "Select historical range")
  const pauseLabel = pausedAt ? t("恢复刷新", "Resume updates") : t("暂停刷新", "Pause updates")
  const exportLabel = t("导出指标", "Export metrics")
  const trendHint = pausedAt ? `${t("固定于", "Paused at")} ${dateTime(pausedAt, language)}`
    : isDemo ? t("示例曲线用于预览，添加实例即可开始采集。", "Add an instance to start collecting live metrics.") : null

  return (
    <>
      <section className="instance-hero" aria-label={currentInstance}>
        <div className="hero-info">
          <div className="hero-label">
            <h2 className="hero-title">{card.target.name}</h2>
            <span className={`status ${status.color}`}><i />{status.text}</span>
          </div>
          <div className="hero-meta">
            <span className="hero-url" title={card.target.metricsUrl}>{card.target.metricsUrl}</span><i />
            <span>{engine === "auto" ? t("自动识别", engines.auto) : engines[engine]}</span><i />
            <span>{t(`每 ${interval} ms 抓取`, `Every ${interval} ms`)}</span>
            {scrapeMs && !isDemo && <><i /><span>{t(`抓取耗时 ${scrapeMs} ms`, `Scrape took ${scrapeMs} ms`)}</span></>}
          </div>
        </div>
        {!isDemo && <div className="hero-actions">
          <button className="button secondary benchmark-entry" type="button" onClick={() => setBenchOpen(true)}>
            <Gauge size={16} />{t("测速", "Benchmark")}
          </button>
          <button className="icon-button" onClick={edit} aria-label={editLabel} title={editLabel}><Pencil size={16} /></button>
          <button className="icon-button" onClick={remove} aria-label={removeLabel} title={removeLabel}><Trash2 size={16} /></button>
        </div>}
      </section>
      {card.reading.error && <div className="error-message" role="status">
        {card.reading.error}{card.reading.lastSuccess && ` · ${t("最近成功", "Last success")} ${dateTime(card.reading.lastSuccess, language)}`}
      </div>}
      {engine === "auto" && card.reading.latest && <div className="notice" role="status">{t("已存储原始指标。若已知引擎类型，可在实例设置中手动选择。", "Raw metrics were saved. You can select the engine in the instance settings.")}</div>}
      <section aria-labelledby="trends">
        <div className="section-heading">
          <div><h2 id="trends">{t("性能趋势", "Performance trends")}</h2>{trendHint && <p>{trendHint}</p>}</div>
          <div className="trend-actions">
            <div className="segmented" aria-label={t("时间范围", "Time range")}>{ranges.map((item) =>
              <button onClick={() => setRange(item.ms)} type="button" aria-pressed={range === item.ms} key={item.ms}>{t(item.title[0], item.title[1])}</button>,
            )}</div>
            <div className="trend-tools">
              <button className="icon-button bordered" type="button" title={historyLabel} aria-label={historyLabel} onClick={() => setPickingRange(true)}><CalendarDays size={17} /></button>
              <button className="icon-button bordered" type="button" title={pauseLabel} aria-label={pauseLabel}
                onClick={() => setPausedAt((previous) => previous ? null : current?.end ?? Date.now())}>
                {pausedAt ? <CirclePlay size={18} /> : <CirclePause size={18} />}
              </button>
              {!isDemo && <button className="icon-button bordered" type="button" title={exportLabel} aria-label={exportLabel} onClick={() => setExportRange({ start, end })}><ArrowDownToLine size={17} /></button>}
            </div>
          </div>
        </div>
        {error && <div className="error-message" role="alert">{error}</div>}
        <ErrorBoundary area="charts"><Charts history={current?.history.points} sample={sample} loading={!current && !error} dark={dark} start={start} end={end} /></ErrorBoundary>
      </section>
      {!isDemo && <BenchmarkPanel target={card.target} open={benchOpen} reopen={() => setBenchOpen(true)} close={() => setBenchOpen(false)} notify={notify} />}
      {pickingRange && <RangeDialog start={start} end={end} close={() => setPickingRange(false)} pick={(from, to) => {
        setRange(to - from)
        setPausedAt(to)
        setPickingRange(false)
      }} />}
      {exportRange && <ExportDialog target={card.target} {...exportRange} close={() => setExportRange(null)} done={(time) => {
        setExportRange(null)
        if (time === null) { notify(t("已导出指标 JSON", "Metrics JSON exported")); return }
        const stamp = dateTime(time, language)
        notify(t(`已导出 ${stamp} 的原始指标`, `Raw metrics from ${stamp} exported`))
      }} />}
    </>
  )
}
