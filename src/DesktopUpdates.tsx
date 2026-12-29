import { useEffect, useState } from "react"
import { api, errorMessage } from "./api"
import { ConfirmDialog } from "./Dialogs"
import { useLocale } from "./locale"

export function DesktopUpdates({ visible }: { visible: boolean }) {
  const { t } = useLocale()
  const [update, setUpdate] = useState<{ configured: boolean; version: string | null }>()
  const [checking, setChecking] = useState(false)
  const [error, setError] = useState("")
  const [confirming, setConfirming] = useState(false)

  useEffect(() => {
    let active = true
    void api.checkUpdate().then(result => { if (active) setUpdate(result) }).catch(() => undefined)
    return () => { active = false }
  }, [])

  async function check() {
    setChecking(true)
    setError("")
    try { setUpdate(await api.checkUpdate()) }
    catch (failure) { setError(errorMessage(failure)) }
    finally { setChecking(false) }
  }

  if (!visible && !update?.version) return null
  const version = update?.version
  return <section className="surface recovery-panel" aria-label={t("软件更新", "Software update")}>
    <span role="status">{version ? t(`发现新版本 ${version}`, `Version ${version} is available`)
      : update?.configured === false ? t("此构建未配置自动更新", "Updates are unavailable in this build")
      : update ? t("已是最新版本", "InferMeter is up to date") : t("软件更新", "Software update")}</span>
    <button type="button" className="button secondary" disabled={checking || update?.configured === false} onClick={() => void check()}>{checking ? t("正在检查…", "Checking…") : t("检查更新", "Check for updates")}</button>
    {version && <button type="button" className="button primary" onClick={() => setConfirming(true)}>{t("安装更新", "Install update")}</button>}
    {error && <div className="error-message" role="alert">{error}</div>}
    {version && confirming && <ConfirmDialog title={t("安装更新", "Install update")} label={t("下载安装", "Download and install")}
      detail={t(`下载安装 ${version} 后，应用会退出并启动安装程序。`, `Install version ${version}. InferMeter will close when the installer starts.`)}
      close={() => setConfirming(false)} confirm={async () => { await api.installUpdate(version); setConfirming(false) }} />}
  </section>
}
