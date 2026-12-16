/**
 * Tauri 运行时桥：对 `window.__TAURI__` 的薄封装。
 * 前端其余代码只通过 services/scl.ts 访问后端，不直接接触 Tauri API。
 */

type Unlisten = () => void

interface TauriCore {
  invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T>
}

interface TauriEvent {
  listen<T>(name: string, handler: (event: { payload: T }) => void): Promise<Unlisten>
}

function core(): TauriCore {
  const t = (window as unknown as { __TAURI__?: { core?: TauriCore } }).__TAURI__
  if (!t?.core) throw new Error('Tauri 运行时不可用（未注入 __TAURI__）')
  return t.core
}

function events(): TauriEvent {
  const t = (window as unknown as { __TAURI__?: { event?: TauriEvent } }).__TAURI__
  if (!t?.event) throw new Error('Tauri 事件系统不可用')
  return t.event
}

export function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  return core().invoke<T>(cmd, args ?? {})
}

/** 订阅后端事件；返回取消订阅函数（在注册完成前调用也会正确释放）。 */
export function listen<T>(name: string, cb: (payload: T) => void): Unlisten {
  let disposed = false
  let un: Unlisten | null = null
  void events()
    .listen<T>(name, (event) => cb(event.payload))
    .then((u) => {
      if (disposed) u()
      else un = u
    })
    .catch(() => {
      /* 事件系统尚未就绪时忽略 */
    })
  return () => {
    disposed = true
    if (un) {
      un()
      un = null
    }
  }
}