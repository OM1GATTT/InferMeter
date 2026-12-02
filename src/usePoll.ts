import { useEffect, useState } from "react"
import { errorMessage } from "./api"

export function usePoll<T>(load: (() => Promise<T>) | null, interval: number) {
  const [result, setResult] = useState<{ data?: T; error?: string }>({})
  useEffect(() => {
    if (!load) return
    let inactive = false
    let timer: ReturnType<typeof setTimeout>
    async function poll() {
      try {
        const data = await load!()
        if (!inactive) setResult({ data })
      } catch (error) {
        if (!inactive) setResult((previous) => ({ ...previous, error: errorMessage(error) }))
      } finally {
        if (!inactive && interval > 0) timer = setTimeout(poll, interval)
      }
    }
    void poll()
    return () => {
      inactive = true
      clearTimeout(timer)
    }
  }, [load, interval])
  return result
}
