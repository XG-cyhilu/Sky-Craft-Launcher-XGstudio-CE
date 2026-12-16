/**
 * `window.scl` 的 Tauri 实现：把 McqdqApi 的每个方法映射到后端 command / 事件。
 * 组件代码无需改动，只需继续调用 window.scl。
 */

import type { McqdqApi, ManagerView } from './api'
import { invoke, listen } from './tauri'
import type {
  AppState,
  BugContext,
  BugSubmit,
  BugSubmitResult,
  CrashReport,
  FabricLoader,
  InstallProgress,
  InstallResult,
  LaunchResult,
  LauncherConfig,
  LogLine,
  RemoteVersion,
  UpdateInfo
} from './types'

interface VersionList {
  releases: RemoteVersion[]
  snapshots: RemoteVersion[]
  latest: { release: string; snapshot: string }
}

export function createTauriApi(): McqdqApi {
  const api: McqdqApi = {
    platform: 'win32',

    getState: () => invoke<AppState>('app_state'),
    refresh: () => invoke<AppState>('app_refresh'),
    fetchVersions: () => invoke<VersionList>('fetch_versions'),
    fetchFabricLoaders: (gameVersion) => invoke<FabricLoader[]>('fetch_fabric_loaders', { gameVersion }),

    install: (versionId) => invoke<InstallResult>('install', { versionId }),
    installFabric: (req) => invoke<InstallResult>('install_fabric', { req }),
    abortInstall: () => invoke<void>('abort_install'),

    launch: (versionId, server) => invoke<LaunchResult>('launch', { versionId, server: server ?? null }),
    killGame: () => invoke<void>('kill_game'),

    saveConfig: (patch) => invoke<AppState>('save_config', { patch } as { patch: Partial<LauncherConfig> }),
    saveAccount: (username) => invoke<AppState>('save_account', { username }),
    addAccount: (username) => invoke<AppState>('add_account', { username }),
    openAccount: () => invoke<void>('open_account'),
    switchAccount: (id) => invoke<AppState>('switch_account', { id }),
    deleteAccount: (id) => invoke<AppState>('delete_account', { id }),

    pickJava: () => invoke<string | null>('pick_java'),
    pickDir: () => invoke<string | null>('pick_dir'),
    pickModpackFile: () => invoke<string>('pick_modpack'),
    importModpack: (file) => invoke('import_modpack', { file }),

    openPath: (target) => invoke<void>('open_path', { target }),
    openExternal: (url) => invoke<void>('open_external', { url }),

    bounceWindow: () => invoke<void>('egg_bounce'),
    easterEggFall: () => invoke<void>('egg_fall'),
    eggClang: () => invoke<void>('egg_clang'),
    onEggClang: (cb) => listen<{ audio?: string }>('egg:clang', cb),
    onEggFallImage: (cb) =>
      listen<{ items: Array<{ dataUrl: string; x: number; y: number; w: number; h: number }>; audio?: string }>(
        'eggFall:image',
        cb
      ),

    getBugContext: () => invoke<BugContext>('bug_context'),
    submitBugReport: (submit: BugSubmit) => invoke<BugSubmitResult>('submit_bug', { submit }),
    exportBugReport: (submit: BugSubmit) => invoke('export_bug', { submit }),
    pickBugScreenshot: () => invoke<{ name: string; dataUrl: string } | null>('pick_bug_screenshot'),

    downloadJava: (major) => invoke('download_java', { major }),

    checkUpdate: () => invoke('check_update'),
    downloadUpdate: (url) => invoke('download_update', { url }),
    onUpdateDownloadProgress: (cb) => listen<{ received: number; total: number }>('update:download-progress', cb),
    onUpdateAvailable: (cb) => listen<UpdateInfo>('update:available', cb),
    onCrash: (cb) => listen<CrashReport>('crash:report', cb),
    onWindowAnimating: (cb) => listen<boolean>('window:animating', cb),

    openLogs: () => invoke<void>('open_logs'),
    openManager: (view: ManagerView) => invoke<void>('open_manager', { view }),
    focusHome: () => invoke<void>('focus_home'),
    minimizeWindow: () => invoke<void>('minimize_window'),
    closeWindow: () => invoke<void>('close_window'),
    fitWindow: (height) => invoke<void>('fit_window', { height }),
    resizeWindow: (width, height) => invoke<void>('resize_window', { width, height }),

    notify: (kind, text) => invoke<void>('notify', { kind, text }),
    dismissNotification: () => invoke<void>('dismiss_notification'),

    deleteVersion: (id) => invoke('delete_version', { id }),
    checkVersion: (id) => invoke('check_version', { id }),

    listMods: (versionId) => invoke('list_mods', { versionId: versionId ?? null }),
    toggleMod: (name, versionId) => invoke<boolean>('toggle_mod', { name, versionId: versionId ?? null }),
    deleteMod: (name, versionId) => invoke<boolean>('delete_mod', { name, versionId: versionId ?? null }),
    listSaves: (versionId) => invoke('list_saves', { versionId: versionId ?? null }),
    deleteSave: (name, versionId) => invoke<boolean>('delete_save', { name, versionId: versionId ?? null }),
    listContent: (dir, versionId) => invoke('list_content', { dir, versionId: versionId ?? null }),
    searchContent: (type, query, gameVersion) =>
      invoke('search_content', { kind: type, query, gameVersion: gameVersion ?? null }),
    installContent: (type, id, gameVersion, versionId) =>
      invoke('install_content', {
        kind: type,
        id,
        gameVersion: gameVersion ?? null,
        versionId: versionId ?? null
      }),
    deleteContent: (dir, name, versionId) =>
      invoke<boolean>('delete_content', { dir, name, versionId: versionId ?? null }),

    forgeVersions: (mc) => invoke('forge_versions', { mc }),
    installForge: (mc, forge) => invoke('install_forge', { mc, forgeVersion: forge }),
    quiltLoaders: (mc) => invoke<{ version: string }[]>('quilt_loaders', { mc }),
    installQuilt: (mc, loader) => invoke('install_quilt', { mc, loader }),
    neoVersions: (mc) => invoke<string[]>('neo_versions', { mc }),
    installNeoForge: (mc, version) => invoke('install_neoforge', { mc, version }),

    listServers: (versionId) => invoke('list_servers', { versionId: versionId ?? null }),
    saveServers: (entries, versionId) =>
      invoke<boolean>('save_servers', { entries, versionId: versionId ?? null }),

    searchMods: (req) => invoke('search_mods', { req }),
    installMod: (req) => invoke('install_mod', { req }),

    msStart: () => invoke('ms_start'),
    msPoll: (deviceCode) => invoke('ms_poll', { deviceCode }),
    msWebLogin: () =>
      new Promise((resolve) => {
        let settled = false
        const finish = (value: { ok: boolean; state?: AppState; error?: string }) => {
          if (settled) return
          settled = true
          off()
          resolve(value)
        }
        const off = listen<{ ok: boolean; state?: AppState; error?: string }>('ms:result', finish)
        invoke<void>('ms_web_login').catch((err) => finish({ ok: false, error: String(err) }))
      }),
    msComplete: (code) => invoke('ms_complete', { code }),

    openLoginWindow: (info) => invoke<void>('open_login_window', { info }),
    closeLoginWindow: () => invoke<void>('close_login_window'),

    onNotificationFall: (cb) => listen<{ angle: number }>('notif:fall', cb),
    onNotificationInit: (cb) => listen<{ kind: 'success' | 'error' | 'info'; text: string }>('notify:init', cb),
    onLoginInit: (cb) => listen<{ userCode: string; url: string }>('login:init', cb),

    getRecentLogs: () => invoke<LogLine[]>('recent_logs'),
    onLog: (cb) => listen<LogLine>('log:line', cb),
    onInstallProgress: (cb) => listen<InstallProgress>('install:progress', cb),
    onLaunchExit: (cb) => listen<{ code: number | null }>('launch:exit', cb),
    onStateChanged: (cb) => listen<void>('state:changed', () => cb()),
    onNavigate: (cb) => listen<ManagerView>('manager:navigate', cb),
    onCursor: (cb) => {
      const handler = (e: MouseEvent) => {
        cb({ x: e.clientX, y: e.clientY, w: window.innerWidth, h: window.innerHeight })
      }
      window.addEventListener('mousemove', handler, { passive: true })
      return () => window.removeEventListener('mousemove', handler)
    },
    onViewChange: (cb) => listen<'home' | 'manager'>('view:change', cb),
    onAccountOpen: (cb) => listen<{ returnHome?: boolean } | undefined>('account:open', cb),
    onConfigChanged: (cb) =>
      listen<{ tiltStrength?: number; theme?: 'light' | 'dark' | 'system' }>('config:changed', cb)
  }
  return api
}

/** 挂载 window.scl；由 main/main.ts 在应用启动时调用。 */
export function installScl(): McqdqApi {
  const api = createTauriApi()
  ;(window as unknown as { scl: McqdqApi }).scl = api
  return api
}