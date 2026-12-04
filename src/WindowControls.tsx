import { useEffect, useState } from "react"
import { getCurrentWindow } from "@tauri-apps/api/window"
import { Copy, Minus, Square, X } from "lucide-react"
import { useLocale } from "./locale"

export function WindowControls({ notify }: { notify: (message: string) => void }) {
  const { t } = useLocale()
  const [appWindow] = useState(getCurrentWindow)
  const [maximized, setMaximized] = useState(false)

  useEffect(() => {
    let active = true
    const refresh = async () => {
      const value = await appWindow.isMaximized()
      if (active) setMaximized(value)
    }
    const update = () => void refresh().catch(console.error)
    const subscription = appWindow.onResized(update)
    void subscription.then(update).catch(console.error)
    return () => {
      active = false
      void subscription.then((unlisten) => unlisten()).catch(() => {})
    }
  }, [appWindow])

  const run = (action: Promise<void>) => void action.catch(() => notify(t("无法执行窗口操作。", "Window operation failed.")))
  const maximizeLabel = maximized ? t("还原窗口", "Restore window") : t("最大化窗口", "Maximize window")
  const minimizeLabel = t("最小化窗口", "Minimize window")
  const closeLabel = t("关闭窗口", "Close window")
  return (
    <div className="window-controls" role="group" aria-label={t("窗口操作", "Window controls")}>
      <button type="button" className="icon-button" title={minimizeLabel} aria-label={minimizeLabel} onClick={() => run(appWindow.minimize())}>
        <Minus size={15} aria-hidden="true" />
      </button>
      <button type="button" className="icon-button" title={maximizeLabel} aria-label={maximizeLabel} onClick={() => run(appWindow.toggleMaximize())}>
        {maximized ? <Copy size={14} aria-hidden="true" /> : <Square size={13} aria-hidden="true" />}
      </button>
      <button type="button" className="icon-button window-close" title={closeLabel} aria-label={closeLabel} onClick={() => run(appWindow.close())}>
        <X size={16} aria-hidden="true" />
      </button>
    </div>
  )
}
