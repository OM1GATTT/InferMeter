import type { Card, History } from "./api"

export const demoId = "example"

export function demoRange(start: number, end: number): History {
  const count = 125
  const step = (end - start) / (count - 1)
  const getValues = (i: number) => {
    const pulse = (center: number, width: number) => Math.exp(-Math.pow((i - center) / width, 2))
    const wave = Math.sin(i * 0.09) + Math.sin(i * 0.26) * 0.54
    const noise = Math.sin(i * 2.398) + Math.cos(i * 1.23) * 0.6
    return [
      39 + wave * 6 + noise * 3 + 62 * pulse(27, 2) + 19 * pulse(81, 7),
      114 + wave * 10 + noise * 6 + 36 * pulse(51, 13) + 30 * pulse(105, 8),
      44 + i * 0.22 + wave * 3.2 + noise * 1.6 + 10 * pulse(75, 5),
      Math.max(0, Math.round(1 + wave * 1.4 + noise * 0.65 + 6 * pulse(46, 3) + 5 * pulse(87, 4))),
      Math.round(5 + wave * 1.6 + noise * 1.1 + 5 * pulse(60, 9) + 6 * pulse(100, 14)),
      525 + wave * 68 + noise * 23 + 290 * pulse(39, 5) + 155 * pulse(92, 8),
    ]
  }
  const values = Array.from({ length: count }, (_, i) => getValues(i))
  return { points: values[0].map((_, metric) => values.map((row, i) => [Math.round(start + step * i), row[metric]])) }
}

export function demoCard(): Card {
  const now = Date.now()
  const values = demoRange(now - 300_000, now).points.map((series) => series.at(-1)![1])
  return {
    target: { id: demoId, name: "vLLM 示例", url: "http://127.0.0.1:8000", metricsUrl: "http://127.0.0.1:8000/metrics", engine: "vllm", intervalMs: 500, enabled: true, hasToken: false },
    reading: { lastSuccess: now, error: null, scrapeMs: 12, latest: {
      time: now, engine: "vllm", values, supported: values.map(() => true),
    } },
  }
}
