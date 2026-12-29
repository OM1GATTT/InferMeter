import { useEffect, useRef, useState } from "react"
import { init, use, type EChartsType } from "echarts/core"
import { LineChart } from "echarts/charts"
import { GridComponent, TooltipComponent } from "echarts/components"
import { CanvasRenderer } from "echarts/renderers"
import { Activity, Clock3, Database, Hourglass, Layers3, Maximize2, Zap } from "lucide-react"
import { metricNames, type Point, type Sample } from "./api"
import { Dialog } from "./Dialogs"
import { type Language, useLocale } from "./locale"

use([LineChart, GridComponent, TooltipComponent, CanvasRenderer])

const metrics = [
  { key: "ttft", title: metricNames[0], definition: ["相邻抓取之间观测到的平均首 Token 延迟", "Mean time to first token between scrapes"], unit: "ms", icon: Zap, color: "#8159dd", dark: "#aa96ff", tone: "violet" },
  { key: "throughput", title: metricNames[1], definition: ["每秒生成的 Token 数", "Tokens generated per second"], unit: "tok/s", icon: Activity, color: "#13816a", dark: "#66d2b1", tone: "mint" },
  { key: "kv", title: metricNames[2], definition: ["上游报告的 KV 缓存占用率", "KV cache utilization reported by the upstream"], unit: "%", icon: Database, color: "#437bc5", dark: "#83b7ff", tone: "blue" },
  { key: "waiting", title: metricNames[3], definition: ["等待处理的请求数", "Number of requests waiting to be processed"], unit: "count", icon: Hourglass, color: "#b76532", dark: "#f0a874", tone: "peach" },
  { key: "running", title: metricNames[4], definition: ["正在处理的请求数", "Number of requests in progress"], unit: "count", icon: Layers3, color: "#4668b5", dark: "#9daaff", tone: "indigo" },
  { key: "latency", title: metricNames[5], definition: ["相邻抓取之间完成请求的平均总耗时", "Mean total latency for requests completed between scrapes"], unit: "ms", icon: Clock3, color: "#a34a7b", dark: "#ed98c3", tone: "rose" },
] as const

function chartFormatters(language: Language) {
  const number = new Intl.NumberFormat(language, { maximumFractionDigits: 1 })
  const compact = new Intl.NumberFormat(language, { notation: "compact", maximumFractionDigits: 1 })
  return {
    value: number.format,
    shortValue: (value: number) => (Math.abs(value) >= 10_000 ? compact : number).format(value),
    time: new Intl.DateTimeFormat(language, { hour: "2-digit", minute: "2-digit", hour12: false }).format,
    date: new Intl.DateTimeFormat(language, { month: "numeric", day: "numeric", hour: "2-digit", minute: "2-digit", hour12: false }).format,
    clock: new Intl.DateTimeFormat(language, { hour: "2-digit", minute: "2-digit", second: "2-digit", hour12: false }).format,
    tooltip: new Intl.DateTimeFormat(language, { month: "numeric", day: "numeric", hour: "2-digit", minute: "2-digit", second: "2-digit", hour12: false }).format,
  }
}
const chartFormats = { "zh-CN": chartFormatters("zh-CN"), en: chartFormatters("en") }

type PlotProps = {
  points: Point[]; color: string; dark: boolean; unit: string; count: boolean
  start: number; end: number; format: ReturnType<typeof chartFormatters>; large?: boolean
}

function Plot({ points, color, dark, unit, count, start, end, format, large }: PlotProps) {
  const element = useRef<HTMLDivElement>(null)
  const chart = useRef<EChartsType | null>(null)
  useEffect(() => {
    const node = element.current!
    const item = init(node, undefined, { renderer: "canvas", devicePixelRatio: Math.min(devicePixelRatio, 2) })
    chart.current = item
    const observer = new ResizeObserver(() => item.resize())
    observer.observe(node)
    return () => { observer.disconnect(); item.dispose(); chart.current = null }
  }, [])
  useEffect(() => {
    const label = dark ? "#a5a0b1" : "#6d6779"
    const grid = dark ? "#353142" : "#edeaf2"
    const isolated = points.map((point, i) =>
      point[1] != null && points[i - 1]?.[1] == null && points[i + 1]?.[1] == null,
    )
    const span = end - start
    const axisTime = span < 120_000 ? format.clock : span > 12 * 3_600_000 ? format.date : format.time
    const labelSize = large ? 12 : 10
    chart.current?.setOption({
      animation: false,
      textStyle: { fontFamily: "Inter Variable, system-ui" },
      grid: large ? { top: 14, left: 58, right: 25, bottom: 32 } : { top: 8, left: 39, right: 15, bottom: 24 },
      tooltip: {
        trigger: "axis", confine: true, renderMode: "richText",
        backgroundColor: dark ? "#302b3d" : "#ffffff",
        borderColor: dark ? "#4c425d" : "#e8e1ef", textStyle: { color: dark ? "#f3effa" : "#221b2d", fontSize: 12 },
        axisPointer: { type: "line", lineStyle: { color, type: "dashed" } },
        formatter: (params: { value: Point }[]) => {
          const [time, value] = params[0]?.value ?? []
          return time == null ? "" : `${format.tooltip(time)}\n${value == null ? "—" : `${format.value(value)} ${unit}`.trimEnd()}`
        },
      },
      xAxis: {
        type: "time", min: start, max: end, splitNumber: large ? 6 : 3, boundaryGap: false,
        axisLine: { lineStyle: { color: grid } }, axisTick: { show: false }, splitLine: { show: false },
        axisLabel: { color: label, fontSize: labelSize, hideOverlap: true, showMinLabel: false, showMaxLabel: false,
          formatter: axisTime,
        },
      },
      yAxis: {
        type: "value", min: 0, max: unit === "%" ? 100 : undefined, interval: unit === "%" ? 25 : undefined,
        minInterval: count ? 1 : 0,
        splitNumber: large ? 5 : 3, axisLabel: { color: label, fontSize: labelSize, formatter: format.shortValue }, splitLine: { lineStyle: { color: grid, type: "dashed" } },
      },
      series: [{
        type: "line", data: points, step: count ? "end" : false, connectNulls: false, color,
        showSymbol: isolated.some(Boolean),
        symbolSize: (_: unknown, { dataIndex }: { dataIndex: number }) => isolated[dataIndex] ? 5 : 0,
        lineStyle: { width: large ? 2.2 : 1.8, color },
        areaStyle: { color: { type: "linear", x: 0, y: 0, x2: 0, y2: 1, colorStops: [
          { offset: 0, color: `${color}37` }, { offset: 1, color: `${color}03` },
        ] } },
      }],
    })
  }, [points, color, dark, unit, count, start, end, format, large])
  return <div aria-hidden="true" className="plot" ref={element} />
}

const empty: Point[] = []

export function Charts({ history, sample, loading, dark, start, end }: {
  history?: Point[][]; sample?: Sample | null; loading: boolean; dark: boolean; start: number; end: number
}) {
  const { language, t } = useLocale()
  const format = chartFormats[language]
  const [expanded, setExpanded] = useState<string | null>(null)
  const expandButtons = useRef<(HTMLButtonElement | null)[]>([])
  // A missing live metric may still have historical observations, including zero.
  const unavailable = metrics.filter((metric, index) =>
    sample?.supported?.[index] === false && expanded !== metric.key &&
    !history?.[index]?.some(([, value]) => value != null))
  return (
    <>
    <div className="metric-grid">
      {metrics.map((metric, index) => {
        if (unavailable.includes(metric)) return null
        const Icon = metric.icon
        const title = t(metric.title[0], metric.title[1])
        const definition = t(metric.definition[0], metric.definition[1])
        const expandLabel = t(`查看「${title}」大图`, `View larger chart for ${title}`)
        function openChart() {
          expandButtons.current[index]?.focus({ preventScroll: true })
          setExpanded(metric.key)
        }
        const points = history?.[index] ?? empty
        const last = points.findLast((point) => point[1] != null)
        const live = sample?.values[index]
        const value = live ?? last?.[1]
        const color = dark ? metric.dark : metric.color
        const count = metric.unit === "count"
        const unit = count ? t("个", "") : metric.unit
        const formatValue = (number: number) => `${format.value(number)} ${unit}`.trimEnd()
        const peak = count || metric.key === "throughput"
          ? points.reduce((maximum, [, point]) => Math.max(maximum, point ?? 0), 0) : 0
        const emptyLabel = loading ? t("正在加载曲线…", "Loading chart…") : t("区间内暂无观测", "No observations in range")
        const plot = { points, dark, color, unit, count, start, end, format }
        return (
          <article className="metric" key={metric.key}>
            <div className="metric-title" title={definition}>
              <span className={`tile ${metric.tone}`}><Icon size={17} strokeWidth={2} aria-hidden="true" /></span>
              <h3>{title}</h3>
              <button className="icon-button metric-expand" type="button" aria-label={expandLabel} title={expandLabel}
                aria-haspopup="dialog" ref={(button) => { expandButtons.current[index] = button }} onClick={openChart}>
                <Maximize2 size={15} aria-hidden="true" />
              </button>
            </div>
            <div className="metric-summary">
              <div className="metric-value" title={value == null ? undefined : formatValue(value)}>
                {value == null ? "—" : format.shortValue(value)}{value != null && unit && <span>{unit}</span>}
              </div>
              {live == null && last ? <div className="metric-context" title={format.tooltip(last[0])}>
                {t("最近观测", "Last observed")} <strong>{format.clock(last[0])}</strong>
              </div> : peak > 0 && <div className="metric-context">
                {t("区间峰值", "Range peak")} <strong>{formatValue(peak)}</strong>
              </div>}
            </div>
            <div className={last ? "metric-plot has-chart" : "metric-plot"} onClick={last ? openChart : undefined}>
              {last
                ? <Plot {...plot} />
                : <span className="plot-empty">{emptyLabel}</span>}
            </div>
            {expanded === metric.key && <Dialog title={title} className="chart-dialog" close={() => setExpanded(null)}>
              <div className="chart-detail">
                <div className="chart-detail-meta">
                  <p>{definition}</p>
                  <p className="chart-detail-range">
                    <time dateTime={new Date(start).toISOString()}>{format.tooltip(start)}</time>
                    <span>–</span>
                    <time dateTime={new Date(end).toISOString()}>{format.tooltip(end)}</time>
                  </p>
                </div>
                {last ? <Plot {...plot} large /> : <span className="plot-empty">{emptyLabel}</span>}
              </div>
            </Dialog>}
          </article>
        )
      })}
    </div>
    {unavailable.length > 0 && <div className="metric-unavailable" role="status">
      <span>{t("上游未提供以下指标", "Not provided by the upstream")}</span>
      {unavailable.map((metric) => <b key={metric.key}>{t(metric.title[0], metric.title[1])}</b>)}
    </div>}
    </>
  )
}
