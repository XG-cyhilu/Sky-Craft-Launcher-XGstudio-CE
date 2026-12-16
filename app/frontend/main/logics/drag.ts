/**
 * 无边框窗口拖拽：代替 Electron 的 -webkit-app-region。
 * 命中可拖拽区域（且不在交互控件上）时按下左键即调用 Tauri 的 startDragging。
 */

const DRAG_ZONES = '.card-bar, .sidebar, .topbar, .home-drag, .launch-card, .login-card'
const NO_DRAG =
  'button, a, input, select, textarea, label, [role="button"], .card-bar-actions, .brand, .nav, .account, .home-win, .picker-pop, .picker-pop-portal, .task-chip'

interface TauriWindowHandle {
  startDragging(): Promise<void>
}

function startDragging(): void {
  const t = (window as unknown as { __TAURI__?: { window?: { getCurrentWindow?: () => TauriWindowHandle } } })
    .__TAURI__
  const handle = t?.window?.getCurrentWindow?.()
  if (handle) void handle.startDragging()
}

export function initWindowDrag(): void {
  document.addEventListener(
    'mousedown',
    (e) => {
      if (e.button !== 0) return
      const target = e.target as Element | null
      if (!target || typeof target.closest !== 'function') return
      if (target.closest(NO_DRAG)) return
      if (!target.closest(DRAG_ZONES)) return
      e.preventDefault()
      startDragging()
    },
    { capture: true }
  )
}