import { Component, type ReactNode } from "react"

export class ErrorBoundary extends Component<{ children: ReactNode; area?: "charts" }, { failed: boolean }> {
  state = { failed: false }

  static getDerivedStateFromError() { return { failed: true } }

  render() {
    if (!this.state.failed) return this.props.children
    const english = document.documentElement.lang === "en"
    const message = this.props.area === "charts"
      ? (english ? "The charts could not be displayed." : "图表加载失败。")
      : (english ? "InferMeter could not display this workspace." : "InferMeter 暂时无法显示工作区。")
    return <section className="surface recovery-panel" role="alert">
      <p>{message}</p>
      <button type="button" className="button secondary" onClick={() => this.setState({ failed: false })}>{english ? "Try again" : "重试"}</button>
    </section>
  }
}
