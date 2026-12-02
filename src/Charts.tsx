import { useEffect, useRef } from "react"
import { init, use, type EChartsType } from "echarts/core"
import { LineChart } from "echarts/charts"
import { GridComponent, TooltipComponent } from "echarts/components"
import { CanvasRenderer } from "echarts/renderers"
import { Activity, Clock3, Database, Hourglass, Layers3, Zap } from "lucide-react"
import type { Point } from "./api"

use([LineChart, GridComponent, TooltipComponent, CanvasRenderer])

const metrics = [
  { key: "ttft", title: "首 Token 延迟", definition: "相邻抓取之间观测到的平均首 Token 延迟", unit: "ms", icon: Zap, color: "#8159dd", dark: "#aa96ff", tone: "violet" },
  { key: "throughput", title: "输出吞吐", definition: "每秒生成的 Token 数", unit: "tok/s", icon: Activity, color: "#13816a", dark: "#66d2b1", tone: "mint" },
  { key: "kv", title: "KV Cache 占用", definition: "上游报告的 KV 缓存占用率", unit: "%", icon: Database, color: "#437bc5", dark: "#83b7ff", tone: "blue" },
  { key: "waiting", title: "排队请求", definition: "等待处理的请求数", unit: "个", icon: Hourglass, color: "#b76532", dark: "#f0a874", tone: "peach" },
  { key: "running", title: "运行请求", definition: "正在处理的请求数", unit: "个", icon: Layers3, color: "#4668b5", dark: "#9daaff", tone: "indigo" },
  { key: "latency", title: "端到端延迟", definition: "相邻抓取之间完成请求的平均总耗时", unit: "ms", icon: Clock3, color: "#a34a7b", dark: "#ed98c3", tone: "rose" },
]

const formatValue = new Intl.NumberFormat("zh-CN", { maximumFractionDigits: 1 })
const compactValue = new Intl.NumberFormat("zh-CN", { notation: "compact", maximumFractionDigits: 1 })
const shortValue = (value: number) => (Math.abs(value) >= 10_000 ? compactValue : formatValue).format(value)
const timeLabels = [
  new Intl.DateTimeFormat("zh-CN", { hour: "2-digit", minute: "2-digit", hour12: false }),
  new Intl.DateTimeFormat("zh-CN", { month: "numeric", day: "numeric", hour: "2-digit", minute: "2-digit", hour12: false }),
]
const tooltipTime = new Intl.DateTimeFormat("zh-CN", { month: "numeric", day: "numeric", hour: "2-digit", minute: "2-digit", second: "2-digit", hour12: false })

type PlotProps = { points: Point[]; color: string; dark: boolean; unit: string; start: number; end: number }

function Plot({ points, color, dark, unit, start, end }: PlotProps) {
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
    const hasValue = (point: Point) => point[1] != null
    const singleValue = points.findIndex(hasValue) === points.findLastIndex(hasValue)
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
          return time == null ? "" : `${tooltipTime.format(time)}\n${value == null ? "—" : `${formatValue.format(value)} ${unit}`}`
        },
      },
      xAxis: {
        type: "time", min: start, max: end, splitNumber: 3, boundaryGap: false,
        axisLine: { lineStyle: { color: grid } }, axisTick: { show: false }, splitLine: { show: false },
        axisLabel: { color: label, fontSize: 10, hideOverlap: true, showMinLabel: false, showMaxLabel: false,
          formatter: (value: number) => timeLabels[end - start > 12 * 3_600_000 ? 1 : 0].format(value),
        },
      },
      yAxis: {
        type: "value", min: 0, max: unit === "%" ? 100 : undefined, minInterval: unit === "个" ? 1 : 0,
        splitNumber: 3, axisLabel: { color: label, fontSize: 10, formatter: shortValue }, splitLine: { lineStyle: { color: grid, type: "dashed" } },
      },
      series: [{
        type: "line", data: points, showSymbol: singleValue, symbolSize: 5, connectNulls: false, color,
        lineStyle: { width: 1.8, color },
        areaStyle: { color: { type: "linear", x: 0, y: 0, x2: 0, y2: 1, colorStops: [
          { offset: 0, color: `${color}37` }, { offset: 1, color: `${color}03` },
        ] } },
      }],
    })
  }, [points, color, dark, unit, start, end])
  return <div aria-hidden="true" className="plot" ref={element} />
}

const empty: Point[] = []

export function Charts({ history, values, dark, start, end }: {
  history?: Point[][]; values?: (number | null)[]; dark: boolean; start: number; end: number
}) {
  return (
    <div className="metric-grid">
      {metrics.map((metric, index) => {
        const Icon = metric.icon
        const points = history?.[index] ?? empty
        const value = values ? values[index] : points.findLast((point) => point[1] != null)?.[1]
        const color = dark ? metric.dark : metric.color
        return (
          <article className="metric" key={metric.key}>
            <div className="metric-title" title={metric.definition}>
              <span className={`tile ${metric.tone}`}><Icon size={17} strokeWidth={2} aria-hidden="true" /></span>
              <h3>{metric.title}</h3>
            </div>
            <div className="metric-value" title={value == null ? undefined : `${formatValue.format(value)} ${metric.unit}`}>
              {value == null ? "—" : shortValue(value)}<span>{metric.unit}</span>
            </div>
            <div className="metric-plot">
              {points.some((point) => point[1] != null)
                ? <Plot points={points} dark={dark} color={color} unit={metric.unit} start={start} end={end} />
                : <span className="plot-empty">暂无观测值</span>}
            </div>
          </article>
        )
      })}
    </div>
  )
}
