import { useEffect, useRef } from "react"
import { init, use, type EChartsType } from "echarts/core"
import { LineChart } from "echarts/charts"
import { GridComponent, TooltipComponent } from "echarts/components"
import { CanvasRenderer } from "echarts/renderers"
import { Activity, Clock3, Database, Hourglass, Layers3, Zap } from "lucide-react"
import type { Point, Sample } from "./api"
import { type Language, useLocale } from "./locale"

use([LineChart, GridComponent, TooltipComponent, CanvasRenderer])

const metrics = [
  { key: "ttft", title: ["首 Token 延迟", "Time to first token"], definition: ["相邻抓取之间观测到的平均首 Token 延迟", "Mean time to first token between scrapes"], unit: "ms", icon: Zap, color: "#8159dd", dark: "#aa96ff", tone: "violet" },
  { key: "throughput", title: ["输出吞吐", "Output throughput"], definition: ["每秒生成的 Token 数", "Tokens generated per second"], unit: "tok/s", icon: Activity, color: "#13816a", dark: "#66d2b1", tone: "mint" },
  { key: "kv", title: ["KV Cache 占用", "KV cache utilization"], definition: ["上游报告的 KV 缓存占用率", "KV cache utilization reported by the upstream"], unit: "%", icon: Database, color: "#437bc5", dark: "#83b7ff", tone: "blue" },
  { key: "waiting", title: ["排队请求", "Queued requests"], definition: ["等待处理的请求数", "Number of requests waiting to be processed"], unit: "count", icon: Hourglass, color: "#b76532", dark: "#f0a874", tone: "peach" },
  { key: "running", title: ["运行请求", "Running requests"], definition: ["正在处理的请求数", "Number of requests in progress"], unit: "count", icon: Layers3, color: "#4668b5", dark: "#9daaff", tone: "indigo" },
  { key: "latency", title: ["端到端延迟", "End-to-end latency"], definition: ["相邻抓取之间完成请求的平均总耗时", "Mean total latency for requests completed between scrapes"], unit: "ms", icon: Clock3, color: "#a34a7b", dark: "#ed98c3", tone: "rose" },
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

type PlotProps = { points: Point[]; color: string; dark: boolean; unit: string; count: boolean; start: number; end: number; format: ReturnType<typeof chartFormatters> }

function Plot({ points, color, dark, unit, count, start, end, format }: PlotProps) {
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
    chart.current?.setOption({
      animation: false,
      textStyle: { fontFamily: "Inter Variable, system-ui" },
      grid: { top: 8, left: 39, right: 15, bottom: 24 },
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
        type: "time", min: start, max: end, splitNumber: 3, boundaryGap: false,
        axisLine: { lineStyle: { color: grid } }, axisTick: { show: false }, splitLine: { show: false },
        axisLabel: { color: label, fontSize: 10, hideOverlap: true, showMinLabel: false, showMaxLabel: false,
          formatter: axisTime,
        },
      },
      yAxis: {
        type: "value", min: 0, max: unit === "%" ? 100 : undefined, interval: unit === "%" ? 25 : undefined,
        minInterval: count ? 1 : 0,
        splitNumber: 3, axisLabel: { color: label, fontSize: 10, formatter: format.shortValue }, splitLine: { lineStyle: { color: grid, type: "dashed" } },
      },
      series: [{
        type: "line", data: points, step: count ? "end" : false, connectNulls: false, color,
        showSymbol: isolated.some(Boolean),
        symbolSize: (_: unknown, { dataIndex }: { dataIndex: number }) => isolated[dataIndex] ? 5 : 0,
        lineStyle: { width: 1.8, color },
        areaStyle: { color: { type: "linear", x: 0, y: 0, x2: 0, y2: 1, colorStops: [
          { offset: 0, color: `${color}37` }, { offset: 1, color: `${color}03` },
        ] } },
      }],
    })
  }, [points, color, dark, unit, count, start, end, format])
  return <div aria-hidden="true" className="plot" ref={element} />
}

const empty: Point[] = []

export function Charts({ history, sample, loading, dark, start, end }: {
  history?: Point[][]; sample?: Sample | null; loading: boolean; dark: boolean; start: number; end: number
}) {
  const { language, t } = useLocale()
  const format = chartFormats[language]
  return (
    <div className="metric-grid">
      {metrics.map((metric, index) => {
        const Icon = metric.icon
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
        const unsupported = sample?.supported?.[index] === false
        const emptyLabel = unsupported ? t("上游未提供此指标", "Unavailable from upstream")
          : loading ? t("正在加载曲线…", "Loading chart…") : t("区间内暂无观测", "No observations in range")
        return (
          <article className="metric" key={metric.key}>
            <div className="metric-title" title={t(metric.definition[0], metric.definition[1])}>
              <span className={`tile ${metric.tone}`}><Icon size={17} strokeWidth={2} aria-hidden="true" /></span>
              <h3>{t(metric.title[0], metric.title[1])}</h3>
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
            <div className="metric-plot">
              {last
                ? <Plot points={points} dark={dark} color={color} unit={unit} count={count} start={start} end={end} format={format} />
                : <span className="plot-empty">{emptyLabel}</span>}
            </div>
          </article>
        )
      })}
    </div>
  )
}
