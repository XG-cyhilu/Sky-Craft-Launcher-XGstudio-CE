/**
 * 主题逻辑：读取配置中的 theme，跟随系统深色模式切换。
 */

type ThemeMode = 'light' | 'dark' | 'system'

let currentMode: ThemeMode = 'system'
const darkMq = window.matchMedia('(prefers-color-scheme: dark)')

function apply(): void {
  const resolved = currentMode === 'system' ? (darkMq.matches ? 'dark' : 'light') : currentMode
  document.documentElement.dataset.theme = resolved
}

export function initTheme(api: { getState(): Promise<{ config: { theme?: string } }> }): void {
  void api.getState().then((s) => {
    const theme = (s.config.theme ?? 'system') as ThemeMode
    currentMode = theme
    apply()
  })
  window.scl.onConfigChanged((patch) => {
    if (patch.theme) {
      currentMode = patch.theme as ThemeMode
      apply()
    }
  })
  darkMq.addEventListener('change', apply)
  apply()
}

export function getThemeMode(): ThemeMode {
  return currentMode
}