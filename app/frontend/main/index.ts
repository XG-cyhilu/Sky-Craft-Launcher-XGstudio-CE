/**
 * Shell 层入口：初始化 window.scl、主题与窗口拖拽等宿主逻辑。
 * 渲染层只负责渲染，不关心运行时是 Tauri 还是其他壳。
 */

import { installScl } from '../services/scl'
import { initTheme } from './logics/theme'
import { initWindowDrag } from './logics/drag'

export function bootstrap(): void {
  const api = installScl()
  initTheme(api)
  initWindowDrag()
}