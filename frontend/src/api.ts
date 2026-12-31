import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'

declare global {
  interface Window {
    __JLU_CHECK__?: boolean
  }
}
export interface Prefs {
  adapterId: string
  autoLogin: boolean
  retry: boolean
  wake: boolean
  startAtLogin: boolean
  theme: 'system' | 'dark' | 'light'
  accent: 'blue' | 'teal' | 'violet'
  compact: boolean
  traySpeed: boolean
  reminder: string
  quiet: boolean
  hotkey: boolean
  quotaGb?: number
  serverIp?: string
  serverPort?: number
}
export interface SavedAccount {
  id: string
  hint: string
  label: string
}
export interface Adapter {
  id: string
  name: string
  ip: string | null
  ipv6: string | null
  up: boolean
  routed: boolean
  gateway: boolean
  dns: boolean
  speed: number
}
export interface GatewayUsage {
  usedMinutes: number
  usedFlowKb: number
  gatewayBalanceCents: number | null
  fetchedAt: number
}
export type CheckState = 'ok' | 'unavailable' | 'dnsFailed' | 'timeout' | 'intercepted' | 'unreachable'
export interface Connectivity {
  campus: CheckState
  internet: CheckState
  dns: CheckState
  ipv6: CheckState
  proxy: boolean
  campusRoute: string
  publicRoute: string
  checkedAt: number
}
export type SpeedTarget = 'campus' | 'cernet' | 'cloudflare'
export type SpeedFamily = 'ipv4' | 'ipv6'
export interface SpeedOptions {
  target: SpeedTarget | null
  family: SpeedFamily
}
export interface SpeedDetails {
  legacyProfile?: string
  family: SpeedFamily
  automatic: boolean
  linkMbps: number
  nicDownload: number | null
  nicUpload: number | null
  downloadStreams: number
  uploadStreams: number
  downloadMs: number
  uploadMs: number
}
export interface Measurement {
  details?: SpeedDetails | null
  at: number
  target?: SpeedTarget
  download: number
  upload: number
  latency: number | null
  jitter: number | null
  loss: number | null
}
export interface SpeedLive {
  resolved?: SpeedTarget | null
  details?: SpeedDetails | null
  download: number | null
  upload: number | null
  latency: number | null
  jitter: number | null
  loss: number | null
  progress: number
  curve: number[]
}
export interface SpeedProgress {
  options?: SpeedOptions
  stage: 'idle' | 'preparing' | 'latency' | 'download' | 'upload' | 'cancelled' | 'failed' | 'complete'
  target?: SpeedTarget
  live?: SpeedLive | null
  error: string | null
  history: Measurement[]
}
export interface BillingView {
  source: 'gateway' | 'portal' | 'manual' | 'legacy' | 'none'
  syncedAt: number
  stale: boolean
  gatewayStale: boolean
  syncedBalanceCents: number | null
  syncedDate: string
  estimatedBalanceCents: number | null
  paidThrough: string
  remainingMonths: number
  alert: 'none' | 'low' | 'zero' | 'arrears'
  registeredMac: string
  currentMac: string
  macMismatch: boolean
}
export interface ParsedPortalInfo {
  balanceCents: number | null
  registeredMac: string | null
}
export interface WirelessScene {
  kind: 'none' | 'jlu_wifi' | 'hotspot' | 'wifi_alongside_wired'
  ssid: string
}
export interface DaySummary {
  date: string
  rx: number
  tx: number
  onlineSecs: number
  drops: number
}
export interface Snapshot {
  generation: number
  status: 'offline' | 'connecting' | 'online' | 'paused' | 'retrying' | 'waiting' | 'suspended'
  message: string
  failure: string | null
  demo: boolean
  legacyBusy: boolean
  accountHint: string
  sessionHint: string
  sessionAccountId: string
  temporaryAccount: boolean
  billingNeedsReview: boolean
  accounts?: SavedAccount[]
  activeAccountId?: string
  preferences: Prefs
  adapters: Adapter[]
  selected: Adapter | null
  wireless?: WirelessScene
  connectedAt: number | null
  retryAt: number | null
  attempts: number
  latency: number | null
  misses: number
  samples: { at: number; seconds: number; down: number; up: number }[]
  rx: number
  tx: number
  monthBytes?: number
  quotaDue?: boolean
  gatewayUsage?: GatewayUsage | null
  billing?: BillingView
  speed: SpeedProgress
  historyRevision: number
  storageWarning: boolean
  reminderDue: boolean
}
export interface Quality {
  received: number
  missed: number
  totalMs: number
  pairs: number
  deltaMs: number
}
export interface Report {
  days: { date: string; rx: number; tx: number }[]
  days30?: DaySummary[]
  quality: Quality[]
  events: { at: number; kind: string; detail: string }[]
  monthRx?: number
  monthTx?: number
  todayOnlineSecs?: number
  weekOnlineSecs?: number
  monthOnlineSecs?: number
  weekDrops?: number
  monthDrops?: number
}
export interface Diagnosis {
  connectivity?: Connectivity
  checks: { name: string; ok: boolean; hint: string; level?: 'ok' | 'warn' | 'info' }[]
  portOwner: string | null
  proxyDead?: boolean
  proxyEnabled?: boolean
  demo: boolean
}
export interface UpdateInfo {
  current: string
  latest: string
  hasUpdate: boolean
  notes: string
  releaseUrl: string
  installerName: string
  installerUrl: string
  sha256Url: string
  canAutoInstall: boolean
  portable: boolean
  demo: boolean
}
// Only send the session identity that was current when the user initiated the operation.
function billingSession({ generation, sessionAccountId, temporaryAccount }: Snapshot) {
  return { generation, sessionAccountId, temporaryAccount }
}
export const api = {
  state: () => invoke<Snapshot>('snapshot'),
  login: (user: string, password: string, remember: boolean) =>
    invoke('login', { user, password, remember }),
  connectAccount: (id: string) => invoke('connect_account', { id }),
  manageAccount: (op: 'select' | 'forget', id: string, label?: string) =>
    invoke('manage_account', { op, id, label }),
  saveBilling: (view: Snapshot, balanceYuan: number | null, registeredMac: string | null, clear = false) =>
    invoke('save_billing', { session: billingSession(view), balanceYuan, registeredMac, clear }),
  importPortal: (view: Snapshot, text: string) =>
    invoke<ParsedPortalInfo>('import_portal', { session: billingSession(view), text }),
  portalSync: (view: Snapshot) => invoke('portal_sync', { session: billingSession(view) }),
  repair: (op: string) => invoke<{ message: string }>('repair', { op }),
  importConfig: (text: string) => invoke<{ ok: boolean }>('import_config', { text }),
  installUpdate: (installerUrl: string, sha256Url: string, installerName: string) =>
    invoke<{ message: string }>('install_update', { installerUrl, sha256Url, installerName }),
  save: (prefs: Prefs) => invoke('save', { prefs }),
  startSpeed: (options: SpeedOptions) => invoke('start_speed', { options }),
  action: <T = void>(op: string) => invoke<T>('action', { op }),
  watch: (cb: (s: Snapshot) => void) => listen<Snapshot>('session', (e) => cb(e.payload)),
  notices: (cb: (msg: string) => void) => listen<string>('notice', (e) => cb(e.payload)),
  window: () => getCurrentWindow(),
}
export const bytes = (n: number, rate = false) => {
  const i = Math.min(Math.max(0, Math.floor(Math.log(Math.max(1, n)) / Math.log(1024))), 4)
  return [
    (n / 1024 ** i).toFixed(i === 0 ? 0 : i > 1 ? 2 : 1),
    ['B', 'KB', 'MB', 'GB', 'TB'][i] + (rate ? '/s' : ''),
  ] as const
}
export const amount = (n: number) => bytes(n).join(' ')
export function duration(s: number) {
  const t = Math.max(0, Math.floor(s))
  return [Math.floor(t / 3600), Math.floor(t / 60) % 60, t % 60]
    .map((x) => String(x).padStart(2, '0'))
    .join(':')
}
export function formatMinutes(mins: number) {
  const m = Math.max(0, Math.floor(mins))
  const h = Math.floor(m / 60)
  const r = m % 60
  return h > 0 ? `${h} 小时 ${r} 分` : `${r} 分钟`
}
export function formatTime(t: number) {
  return new Date(t * 1000).toLocaleString('zh-CN', {
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
    hour12: false,
  })
}
