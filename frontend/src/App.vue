<script setup lang="ts">
import { version as appVersion } from '../package.json'
import {
  computed,
  ref,
  shallowRef,
  watch,
  onMounted,
  onUnmounted,
  nextTick,
  defineAsyncComponent,
} from 'vue'
import {
  LayoutDashboard,
  ChartNoAxesCombined,
  Activity,
  CircleUserRound,
  Settings2,
  ArrowDown,
  ArrowUp,
  ArrowLeft,
  Minus,
  X,
  Check,
  RefreshCw,
  ChevronRight,
  CirclePower,
  Clock3,
  Monitor,
  Moon,
  Sun,
  ExternalLink,
  AlertCircle,
  Copy,
  ShieldCheck,
  PlugZap,
  Eye,
  EyeOff,
  Info,
  Trash2,
  EthernetPort,
  FlaskConical,
  Bell,
  CircleCheck,
  CircleAlert,
  FolderOpen,
  Gauge,
} from 'lucide-vue-next'
import Campus from './components/Campus.vue'
import AccountList from './components/AccountList.vue'
import Toggle from './components/Toggle.vue'
import Button from './components/Button.vue'
import {
  api,
  bytes,
  amount,
  duration,
  formatMinutes,
  formatTime,
  type Snapshot,
  type Prefs,
  type Report,
  type Diagnosis,
} from './api'
const Plot = defineAsyncComponent(() => import('./components/Plot.vue'))
const views = [
  { id: 'home', name: '概览', title: '网络概览', icon: LayoutDashboard },
  { id: 'history', name: '流量', title: '流量与历史', icon: ChartNoAxesCombined },
  { id: 'diagnose', name: '诊断', title: '网络诊断', icon: Activity },
  { id: 'account', name: '账户', title: '账户管理', icon: CircleUserRound },
  { id: 'settings', name: '设置', title: '偏好设置', icon: Settings2 },
] as const
type Page = (typeof views)[number]['id']
const page = ref<Page>('home')
const state = shallowRef<Snapshot>()
const prefs = computed(() => state.value?.preferences)
const selected = computed(() => state.value?.selected)
const status = computed(() => state.value?.status ?? 'offline')
const active = computed(() =>
  ['online', 'waiting', 'connecting', 'retrying', 'suspended'].includes(status.value),
)
const online = computed(() => status.value === 'online')
const enteredMain = ref(false)
type LoginPane = 'login' | 'diagnose' | 'settings' | 'accounts'
const preLoginView = ref<LoginPane>('login')
const previewForm = ref(false)
const showDashboard = computed(
  () => status.value === 'online' || (enteredMain.value && active.value),
)
watch(status, (next) => {
  if (next === 'online') {
    enteredMain.value = true
    preLoginView.value = 'login'
    previewForm.value = false
  } else if (next === 'offline' || next === 'paused') {
    enteredMain.value = false
  }
})
const statusName = computed(
  () =>
    ({
      online: '已连接',
      offline: '未连接',
      connecting: '正在连接',
      paused: '已暂停',
      retrying: '准备重连',
      waiting: '等待网络',
      suspended: '已挂起',
    })[status.value],
)
const link = computed(() =>
  selected.value?.up
    ? selected.value.speed
      ? selected.value.speed >= 1000
        ? selected.value.speed / 1000 + ' Gbps'
        : selected.value.speed + ' Mbps'
      : '已接入'
    : '未接入',
)
const history = shallowRef<Report>()
const report = shallowRef<Diagnosis>()
const user = ref(''),
  password = ref(''),
  reveal = ref(false),
  remember = ref(true),
  switching = ref(false)
const savedAccounts = computed(() => state.value?.accounts ?? [])
const removeId = ref('')
const removeHint = computed(() => savedAccounts.value.find((a) => a.id === removeId.value)?.hint)
function requestRemoval(id: string) {
  removeId.value = id
  prompt('remove')
}
const usingSaved = computed(() => !!state.value?.accountHint && !switching.value)
const toast = ref(''),
  loadError = ref(''),
  busy = ref(false),
  pending = ref(''),
  reminder = ref(''),
  quotaGb = ref(0),
  serverIp = ref(''),
  serverPort = ref(61440),
  showCalibrate = ref(false),
  portalPaste = ref(''),
  calBalance = ref(''),
  calMac = ref(''),
  loadingDiag = ref(false)
const billing = computed(() => state.value?.billing)
const gwUsage = computed(() => state.value?.gatewayUsage)
const balanceLabel = computed(() => {
  const cents = billing.value?.estimatedBalanceCents
  if (cents == null) return '未同步'
  return '¥ ' + (cents / 100).toFixed(2)
})
const alertBadge = computed(() => {
  if (billing.value?.estimatedBalanceCents == null) return { text: '待同步', cls: 'muted' }
  return (
    {
      none: { text: '充足', cls: 'ok' },
      low: { text: '偏低', cls: 'low' },
      zero: { text: '已归零', cls: 'warn' },
      arrears: { text: '预计欠费', cls: 'warn' },
    }[billing.value.alert] ?? { text: '正常', cls: 'ok' }
  )
})
const accountAlertDot = computed(
  () =>
    !!state.value?.reminderDue ||
    ['zero', 'arrears'].includes(billing.value?.alert ?? '') ||
    !!billing.value?.macMismatch,
)
const monthTotal = computed(
  () => (history.value?.monthRx ?? 0) + (history.value?.monthTx ?? 0),
)
const monthBadgeBytes = computed(() => state.value?.monthBytes ?? monthTotal.value)
const quotaLimitBytes = computed(() => (prefs.value?.quotaGb ?? 0) * 1073741824)
const quotaPercent = computed(() =>
  quotaLimitBytes.value > 0
    ? Math.min(100, (monthTotal.value / quotaLimitBytes.value) * 100)
    : 0,
)
const dialog = ref<HTMLDialogElement>()
const media = matchMedia('(prefers-color-scheme:dark)')
const systemDark = ref(media.matches)
const dark = computed(
  () => prefs.value?.theme === 'dark' || (prefs.value?.theme === 'system' && systemDark.value),
)
const themeModes = [
  { key: 'system', icon: Monitor, label: '系统' },
  { key: 'light', icon: Sun, label: '浅色' },
  { key: 'dark', icon: Moon, label: '深色' },
] as const
const accents = [
  { key: 'blue', color: '#2765dc', label: '吉大蓝' },
  { key: 'teal', color: '#028676', label: '青绿' },
  { key: 'violet', color: '#7953c4', label: '紫罗兰' },
] as const
const toggles = [
  { key: 'autoLogin', name: '启动时自动登录', desc: '手动断开后保持离线' },
  { key: 'retry', name: '断线自动重连', desc: '超时逐步重试，顶号或欠费暂停' },
  { key: 'wake', name: '唤醒后恢复连接', desc: '休眠前在线时自动恢复' },
  { key: 'startAtLogin', name: '开机启动', desc: '登录后静默驻留托盘' },
  { key: 'traySpeed', name: '托盘显示速率', desc: '悬停托盘查看上下行速度' },
  { key: 'hotkey', name: '全局快捷键', desc: 'Ctrl + Alt + J 打开吉连' },
  { key: 'quiet', name: '全屏免打扰', desc: '全屏演示时推迟通知' },
  { key: 'compact', name: '紧凑首页', desc: '收起横幅插画，压缩图表' },
] as const
const now = ref(Math.floor(Date.now() / 1000))
const elapsed = computed(() => duration(now.value - (state.value?.connectedAt ?? now.value)))
const retryText = computed(() =>
  state.value?.retryAt ? ' · ' + Math.max(0, state.value.retryAt - now.value) + 's 后重试' : '',
)
const current = computed(() => state.value?.samples.at(-1) ?? { down: 0, up: 0 })
const stats = computed(() => [
  { label: '下载速度', value: bytes(current.value.down, true), icon: ArrowDown, tone: 'blue' },
  { label: '上传速度', value: bytes(current.value.up, true), icon: ArrowUp, tone: 'jade' },
  {
    label: '心跳延迟',
    value: [
      state.value?.latency == null
        ? '—'
        : state.value.latency < 10
          ? state.value.latency.toFixed(1)
          : state.value.latency.toFixed(0),
      'ms',
    ],
    icon: Gauge,
    tone: 'gold',
  },
])
const axis = Array.from({ length: 61 }, (_, i) => (i === 60 ? '现在' : i - 60 + 's'))
// A background sample is an average over several seconds. Only chart its measured interval.
const timeline = computed(() => {
  const slots: (Snapshot['samples'][number] | null)[] = Array(61).fill(null)
  for (const sample of state.value?.samples ?? []) {
    const end = 60 - (now.value - sample.at)
    if (end < 0 || end > 60) continue
    const first = Math.max(0, end - Math.max(1, sample.seconds) + 1)
    slots.fill(sample, first, end + 1)
  }
  return slots
})
const speedPeak = computed(() =>
  Math.max(0, ...timeline.value.map((s) => (s ? Math.max(s.down, s.up) : 0))),
)
const speedUnit = computed(() => (speedPeak.value >= 1048576 ? 'MB/s' : 'KB/s'))
const speedDiv = computed(() => (speedUnit.value === 'MB/s' ? 1048576 : 1024))
const series = computed(() =>
  (['down', 'up'] as const).map((k) =>
    timeline.value.map((s) => (s ? s[k] / speedDiv.value : null)),
  ),
)
const daily = computed(() => history.value?.days ?? [])
const dailyPeak = computed(() =>
  Math.max(0, ...daily.value.map((d) => Math.max(d.rx, d.tx))),
)
const dailyUnit = computed(() => (dailyPeak.value >= 1073741824 ? 'GB' : 'MB'))
const dailyDiv = computed(() => (dailyUnit.value === 'GB' ? 1073741824 : 1048576))
const dailySeries = computed(() => {
  const div = dailyDiv.value
  return [daily.value.map((d) => d.rx / div), daily.value.map((d) => d.tx / div)]
})
const slots = computed(() => history.value?.quality ?? [])
const q = computed(() => {
  const ok = slots.value.reduce((n, s) => n + s.received, 0),
    missed = slots.value.reduce((n, s) => n + s.missed, 0)
  const pairs = slots.value.reduce((n, s) => n + s.pairs, 0)
  return {
    n: ok + missed,
    missed,
    mean: ok ? (slots.value.reduce((n, s) => n + s.totalMs, 0) / ok).toFixed(1) + ' ms' : '—',
    jitter: pairs ? (slots.value.reduce((n, s) => n + s.deltaMs, 0) / pairs).toFixed(1) + ' ms' : '—',
    rate: ok + missed ? ((100 * missed) / (ok + missed)).toFixed(2) + '%' : '—',
  }
})
const recovery = computed(() => {
  const rows = [...(history.value?.events ?? [])].reverse()
  let up = false
  let lost = 0
  let count = 0
  let result = ''
  for (const e of rows) {
    if (e.kind === 'online') {
      if (lost) result = '最近恢复用时 ' + duration(e.at - lost) + '，重试 ' + count + ' 次'
      lost = 0
      count = 0
      up = true
    } else if (e.kind === 'manual' || e.kind === 'suspend') {
      lost = 0
      count = 0
      up = false
    } else if (up && ['failure', 'lost'].includes(e.kind)) lost ||= e.at
    else if (lost && e.kind === 'retry') count++
  }
  return result
})
const names: Record<string, string> = {
  online: '已连接',
  manual: '已断开',
  failure: '连接中断',
  lost: '网络断开',
  retry: '自动重试',
  suspend: '休眠',
}
let toastTimer = 0,
  tick = 0,
  off1: (() => void) | undefined,
  off2: (() => void) | undefined
function tell(text: unknown) {
  toast.value = String(text)
  clearTimeout(toastTimer)
  toastTimer = window.setTimeout(() => (toast.value = ''), 3200)
}
async function sync() {
  state.value = await api.state()
}
async function run(job: () => Promise<unknown>, message?: string) {
  if (busy.value) return
  busy.value = true
  try {
    await job()
    if (message) tell(message)
  } catch (e) {
    tell(e)
  } finally {
    busy.value = false
    try {
      await sync()
    } catch (e) {
      tell(e)
    }
  }
}
async function save(changes: Partial<Prefs>) {
  if (!prefs.value || busy.value) return
  await run(() => api.save({ ...prefs.value!, ...changes }), '设置已保存')
}
function toggleTheme() {
  void save({ theme: dark.value ? 'light' : 'dark' })
}
function dockRight() {
  void api.action('dock_right').catch(() => {})
}
function cancelSwitch() {
  switching.value = false
  password.value = ''
}
async function clearReminder() {
  reminder.value = ''
  await save({ reminder: '' })
}
function formatLocalDate(d: Date) {
  const y = d.getFullYear()
  const m = String(d.getMonth() + 1).padStart(2, '0')
  const day = String(d.getDate()).padStart(2, '0')
  return `${y}-${m}-${day}`
}
function pickEndOfMonth() {
  const t = new Date()
  reminder.value = formatLocalDate(new Date(t.getFullYear(), t.getMonth() + 1, 0))
}
function pickPlus30() {
  const t = new Date()
  t.setDate(t.getDate() + 30)
  reminder.value = formatLocalDate(t)
}
const openLogs = () => run(() => api.action('open_logs'))

async function connect() {
  if (busy.value) return
  if (active.value) {
    await run(() => api.action('logout'))
    return
  }
  const stored = (usingSaved.value || state.value?.demo) && !previewForm.value
  if (!stored && (!user.value.trim() || !password.value)) {
    tell('请填写账号和密码')
    return
  }
  const result = api.login(
    stored ? '' : user.value.trim(),
    stored ? '' : password.value,
    !stored && remember.value,
  )
  password.value = ''
  reveal.value = false
  await run(() => result)
  if (active.value) {
    user.value = ''
    switching.value = false
    previewForm.value = false
    enteredMain.value = status.value === 'online'
  }
}
async function simulate(what: 'kick' | 'timeout') {
  await run(() => api.action(what))
}
const portal = () => run(() => api.action('portal'))
const wifiPortal = () => run(() => api.action('wifi_portal'))
const demo = () => run(() => api.action('demo'))
const refreshGateway = () => run(() => api.action('refresh_gateway'), '已刷新校方计费数据')
async function selectAccount(id: string) {
  await run(() => api.manageAccount('select', id), '已切换默认账号')
}
async function exportDiag() {
  try {
    const res = await api.action<{ text: string }>('export_diag')
    await navigator.clipboard.writeText(res.text)
    tell('已复制脱敏排障报告')
  } catch (e) {
    tell(e)
  }
}
async function saveServer() {
  await save({
    serverIp: serverIp.value.trim(),
    serverPort: Number(serverPort.value) || 61440,
  })
}
async function resetServer() {
  serverIp.value = ''
  serverPort.value = 61440
  await save({ serverIp: '', serverPort: 61440 })
}
async function importText(raw: string) {
  try {
    const res = await api.importPortal(raw)
    const parts: string[] = []
    if (res.balanceCents != null) parts.push('余额 ¥ ' + (res.balanceCents / 100).toFixed(2))
    if (res.registeredMac) parts.push('MAC ' + res.registeredMac)
    tell('已导入 ' + parts.join(' · '))
    await sync()
    resetAccountForm()
  } catch (e) {
    tell(e)
  }
}
async function importFromClipboard() {
  const owner = state.value?.sessionAccountId
  const started = state.value?.connectedAt
  try {
    const text = await navigator.clipboard.readText()
    if (!online.value || state.value?.sessionAccountId !== owner || state.value?.connectedAt !== started) {
      tell('连接已变化，请重新导入')
      return
    }
    if (!text.trim()) {
      showCalibrate.value = true
      tell('剪贴板为空，请先在营业厅「信息」页复制')
      return
    }
    await importText(text)
  } catch {
    showCalibrate.value = true
    tell('请直接粘贴到下方输入框')
  }
}
async function submitCalibration() {
  const bal = calBalance.value.trim()
  const mac = calMac.value.trim()
  const balanceNum = bal === '' ? null : Number(bal)
  if (bal !== '' && !Number.isFinite(balanceNum)) {
    tell('请输入有效的余额数字')
    return
  }
  if (balanceNum == null && mac === '') {
    tell('请至少填写余额或登记 MAC')
    return
  }
  await run(() => api.saveBilling(balanceNum, mac === '' ? null : mac, false), '已保存校准')
  resetAccountForm()
}
async function clearBilling() {
  await run(() => api.saveBilling(null, null, true), '已清除本地校准')
  resetAccountForm()
}
async function refreshHistory() {
  try {
    history.value = await api.action<Report>('history')
  } catch (e) {
    tell(e)
  }
}
async function diagnose() {
  loadingDiag.value = true
  try {
    report.value = await api.action<Diagnosis>('doctor')
  } catch (e) {
    tell(e)
  } finally {
    loadingDiag.value = false
  }
}
async function copy() {
  if (!report.value) return
  const text = [
    '吉连 · ' + (report.value.demo ? '离线演示' : '有线网') + '诊断分享版',
    ...report.value.checks.map((v) => v.name + ' · ' + (v.ok ? '通过' : '待检查') + ' · ' + v.hint),
  ].join('\n')
  try {
    await navigator.clipboard.writeText(text)
    tell('已复制脱敏分享版')
  } catch {
    tell('复制失败，请允许剪贴板访问')
  }
}
function prompt(op: string) {
  pending.value = op
  dialog.value?.showModal()
}
async function confirmAction() {
  dialog.value?.close()
  if (pending.value === 'clear') {
    await run(() => api.action('clear'), '历史已清空')
    await refreshHistory()
  } else {
    if (pending.value === 'remove') {
      await run(() => api.manageAccount('forget', removeId.value), '已移除该账号')
    } else {
      await run(() => api.action('forget'), '已清除已保存账号')
    }
    if (!savedAccounts.value.length) preLoginView.value = 'login'
    switching.value = false
    user.value = ''
    password.value = ''
  }
}
function openPreLogin(target: Exclude<LoginPane, 'login'>) {
  password.value = ''
  reveal.value = false
  main.value?.scrollTo({ top: 0 })
  preLoginView.value = target
  if (target === 'diagnose') void diagnose()
  if (target === 'settings') {
    serverIp.value = prefs.value?.serverIp ?? ''
    serverPort.value = prefs.value?.serverPort ?? 61440
  }
}
function resetAccountForm() {
  reminder.value = prefs.value?.reminder ?? ''
  quotaGb.value = prefs.value?.quotaGb ?? 0
  const cents = billing.value?.syncedBalanceCents
  calBalance.value = cents == null ? '' : (cents / 100).toFixed(2)
  calMac.value = billing.value?.registeredMac ?? ''
  portalPaste.value = ''
  showCalibrate.value = false
}
watch(
  [() => state.value?.sessionAccountId, () => state.value?.temporaryAccount, () => state.value?.connectedAt],
  resetAccountForm,
)
const main = ref<HTMLElement>()
watch(page, async (next) => {
  toast.value = ''
  password.value = ''
  reveal.value = false
  switching.value = false
  main.value?.scrollTo({ top: 0 })
  if (next === 'history') await refreshHistory()
  if (next === 'diagnose') await diagnose()
  if (next === 'account') resetAccountForm()
  if (next === 'settings') {
    serverIp.value = prefs.value?.serverIp ?? ''
    serverPort.value = prefs.value?.serverPort ?? 61440
  }
})
watch(
  () => state.value?.historyRevision,
  () => {
    if (showDashboard.value && page.value === 'history') void refreshHistory()
  },
)
watch(
  () => state.value?.status,
  () => {
    if (page.value === 'diagnose' || preLoginView.value === 'diagnose') void diagnose()
  },
)
watch(dark, (d) => (document.documentElement.style.colorScheme = d ? 'dark' : 'light'), {
  immediate: true,
})
function updateTheme() {
  systemDark.value = media.matches
}
onMounted(async () => {
  media.addEventListener('change', updateTheme)
  tick = window.setInterval(() => (now.value = Math.floor(Date.now() / 1000)), 1000)
  try {
    off1 = await api.watch((s) => {
      state.value = s
    })
    off2 = await api.notices(tell)
    await sync()
    if (state.value?.status === 'online') {
      enteredMain.value = true
    }
    if (window.__JLU_CHECK__ && state.value?.demo) {
      const h = await api.action<Report>('history')
      const diag = await api.action<Diagnosis>('doctor')
      if (!diag.demo || h.days.length !== 7 || state.value.status !== 'online')
        throw Error('自检状态错误')
      for (const view of views) {
        page.value = view.id
        await nextTick()
        await new Promise((r) => setTimeout(r, 110))
        if (!document.querySelector('[data-view="' + view.id + '"]')) throw Error('页面加载失败')
      }
      page.value = 'home'
      await nextTick()
      for (let i = 0; i < 30 && !document.querySelector('canvas'); i++)
        await new Promise((r) => setTimeout(r, 100))
      if (!document.querySelector('canvas')) throw Error('实时图表加载失败')
      await api.action('ready')
    }
  } catch (e) {
    loadError.value = String(e)
  }
})
onUnmounted(() => {
  clearTimeout(toastTimer)
  clearInterval(tick)
  off1?.()
  off2?.()
  media.removeEventListener('change', updateTheme)
})
</script>

<template>
  <div id="desktop" :data-accent="prefs?.accent" :class="{ dark, compact: prefs?.compact }">
    <header class="titlebar" data-tauri-drag-region @dblclick.self="dockRight">
      <div class="tb-brand" data-tauri-drag-region>
        <svg width="20" height="20" viewBox="0 0 40 40" aria-hidden="true">
          <rect width="40" height="40" rx="11" fill="var(--primary)" />
          <path
            d="M12 12h14v9.5a7.5 7.5 0 0 1-15 0"
            stroke="#fff"
            stroke-width="4.2"
            fill="none"
            stroke-linecap="round"
          />
          <path d="M14 17h6" stroke="#8ef4ef" stroke-width="3.2" stroke-linecap="round" />
        </svg>
        <span>吉连</span>
        <span v-if="state?.demo" class="tb-pill">演示</span>
      </div>
      <div class="tb-controls">
        <button
          v-if="prefs"
          :title="dark ? '切换到浅色' : '切换到深色'"
          @click="toggleTheme"
        >
          <Sun v-if="dark" :size="14" /><Moon v-else :size="14" />
        </button>
        <button title="最小化" @click="api.window().minimize()"><Minus :size="14" /></button>
        <button title="关闭到托盘" class="close" @click="api.window().close()">
          <X :size="15" />
        </button>
      </div>
    </header>

    <template v-if="state && prefs">
      <main v-if="!showDashboard" ref="main" class="gate-main">
        <div v-if="preLoginView === 'login'" class="login-gate">
          <div class="gate-hero">
            <Campus class="gate-campus" />
            <div class="gate-logo-row">
              <svg width="42" height="42" viewBox="0 0 40 40" aria-hidden="true">
                <rect width="40" height="40" rx="12" fill="rgba(255,255,255,0.22)" />
                <path
                  d="M12 12h14v9.5a7.5 7.5 0 0 1-15 0"
                  stroke="#fff"
                  stroke-width="4.1"
                  fill="none"
                  stroke-linecap="round"
                />
                <path d="M14 17h6" stroke="#8ef4ef" stroke-width="3.2" stroke-linecap="round" />
                <circle cx="31" cy="8" r="2.5" fill="#71eadb" />
              </svg>
              <div>
                <h1>吉连 · JLU Connect</h1>
                <p>吉林大学宿舍有线校园网</p>
              </div>
            </div>
            <div class="gate-status-row">
              <span class="signal" :class="{ on: active }"><span /></span>
              <span>{{
                state.legacyBusy ? '旧版吉连正在运行' : statusName + retryText
              }}</span>
            </div>
          </div>

          <div v-if="state.legacyBusy" class="banner">
            <Info />请先从旧版托盘退出吉连以释放端口，或体验离线演示。
          </div>
          <div v-else-if="status !== 'offline' && state.message" class="banner">
            <AlertCircle /><span>{{ state.message }}</span>
          </div>
          <div
            v-if="state.failure === 'IpMismatch' || state.failure === 'MacMismatch'"
            class="banner"
          >
            <AlertCircle /><span>IP/MAC 与绑定不一致</span>
            <button @click="portal">营业厅</button>
          </div>

          <section class="card gate-card">
            <div v-if="state.legacyBusy" class="gate-stack">
              <p class="caption explain">当前检测到旧版吉连仍在保活校园网。退出旧版后此处会自动显示登录框。</p>
              <Button variant="primary" class="w-full" @click="demo">
                <FlaskConical :size="15" />体验离线演示
              </Button>
            </div>
            <div v-else-if="active && !state.demo" class="gate-stack">
              <p class="caption">{{ state.sessionHint }} {{ statusName }}{{ retryText }}</p>
              <Button variant="outline" :disabled="busy" @click="connect">取消连接</Button>
            </div>
            <div v-else-if="state.demo && !previewForm" class="gate-stack">
              <div class="gate-saved-box">
                <div class="metric-icon blue"><FlaskConical :size="20" /></div>
                <div>
                  <b>演示账号</b>
                  <p class="caption">本地模拟会话 · 不访问认证服务器</p>
                </div>
              </div>
              <Button variant="primary" class="w-full gate-submit" :disabled="busy" @click="connect">
                <PlugZap :size="16" />{{ active ? '取消连接' : '连接演示会话' }}
              </Button>
              <button class="text-link" type="button" @click="previewForm = true">
                预览账号密码登录框
              </button>
            </div>
            <div v-else-if="usingSaved && !state.demo && !previewForm" class="gate-stack">
              <div class="gate-saved-box">
                <div class="metric-icon blue"><CircleUserRound :size="22" /></div>
                <div class="min-w-0 flex-1">
                  <select
                    v-if="savedAccounts.length > 1"
                    class="saved-select w-full"
                    aria-label="选择已保存账号"
                    :value="state.activeAccountId"
                    :disabled="busy || active"
                    @change="selectAccount(($event.target as HTMLSelectElement).value)"
                  >
                    <option v-for="acc in savedAccounts" :key="acc.id" :value="acc.id">
                      {{ acc.label ? acc.label + ' · ' + acc.hint : acc.hint }}
                    </option>
                  </select>
                  <template v-else>
                    <b>{{ state.accountHint }}</b>
                    <p class="caption">使用当前 Windows 用户保存的凭据</p>
                  </template>
                </div>
              </div>
              <Button variant="primary" class="w-full gate-submit" :disabled="busy" @click="connect">
                <CirclePower v-if="active" :size="16" /><PlugZap v-else :size="16" />
                {{ status === 'connecting' ? '正在连接…' : active ? '取消连接' : '连接校园网' }}
              </Button>
              <button
                v-if="!active"
                class="text-link"
                type="button"
                @click="switching = true"
              >
                使用其他账号登录
              </button>
            </div>
            <form v-else class="gate-stack" @submit.prevent="connect">
              <label class="gate-field">
                <span>校园网账号</span>
                <input
                  v-model.trim="user"
                  autocomplete="off"
                  placeholder="吉大邮箱前缀"
                  maxlength="36"
                  required
                />
              </label>
              <label class="gate-field">
                <span>密码</span>
                <span class="password">
                  <input
                    :type="reveal ? 'text' : 'password'"
                    v-model="password"
                    placeholder="输入校园网密码"
                    autocomplete="off"
                    required
                  />
                  <button
                    type="button"
                    :title="reveal ? '隐藏密码' : '显示密码'"
                    @click="reveal = !reveal"
                  >
                    <EyeOff v-if="reveal" :size="16" /><Eye v-else :size="16" />
                  </button>
                </span>
              </label>
              <div class="gate-remember">
                <label><input type="checkbox" v-model="remember" />记住密码</label>
                <span>仅存于本机凭据管理器</span>
              </div>
              <Button
                :disabled="busy || (!state.demo && (!user || !password))"
                variant="primary"
                type="submit"
                class="w-full gate-submit"
              >
                <PlugZap :size="16" />{{ state.demo ? '连接演示会话' : '连接校园网' }}
              </Button>
              <button
                v-if="switching || previewForm"
                class="text-link"
                type="button"
                @click="
                  previewForm = false;
                  cancelSwitch()
                "
              >
                返回已保存账号
              </button>
            </form>
          </section>

          <button class="card gate-nic" @click="openPreLogin('settings')">
            <EthernetPort :size="16" />
            <strong>{{ selected?.name || '未识别有线网卡' }}</strong>
            <span class="dot-sep">·</span>
            <span>{{ link }}</span>
            <span
              class="ipv6-pill ml-auto"
              :class="{ on: !!selected?.ipv6 }"
              >{{ selected?.ipv6 ? 'IPv6' : 'IPv4' }}</span
            >
            <ChevronRight :size="14" />
          </button>

          <footer class="gate-footer">
            <button v-if="!state.demo && savedAccounts.length" @click="openPreLogin('accounts')">
              <CircleUserRound :size="13" />管理账号
            </button>
            <button @click="openPreLogin('diagnose')"><Activity :size="13" />诊断</button>
            <button @click="openPreLogin('settings')"><Settings2 :size="13" />设置</button>
            <button v-if="!state.demo" @click="demo"><FlaskConical :size="13" />演示</button>
            <span class="ml-auto">v{{ appVersion }}</span>
          </footer>
        </div>

        <div v-else class="content">
          <div class="subview-head">
            <Button size="sm" variant="ghost" @click="preLoginView = 'login'">
              <ArrowLeft :size="14" />返回登录
            </Button>
            <h2>{{ preLoginView === 'diagnose' ? '网络诊断' : preLoginView === 'accounts' ? '管理账号' : '偏好设置' }}</h2>
          </div>

          <section v-if="preLoginView === 'diagnose'" class="stack">
            <article class="card pad">
              <div class="row diagnose-top">
                <div class="metric-icon blue"><ShieldCheck :size="20" /></div>
                <div>
                  <h3>本地连接检查</h3>
                  <p class="caption">
                    {{ report?.checks.filter((c) => c.ok).length || 0 }} /
                    {{ report?.checks.length || 0 }} 项通过
                  </p>
                </div>
                <Button class="ml-auto" size="sm" variant="primary" @click="diagnose">
                  <RefreshCw :size="13" :class="{ spin: loadingDiag }" />重测
                </Button>
              </div>
              <div class="check-row" v-for="check in report?.checks" :key="check.name">
                <CircleCheck v-if="check.ok" :size="16" class="success" />
                <Info v-else-if="check.level === 'info'" :size="16" class="info-icon" />
                <CircleAlert v-else :size="16" class="warn" />
                <div class="check-copy">
                  <b>{{ check.name }}</b>
                  <span>{{ check.hint }}</span>
                </div>
              </div>
            </article>
          </section>

          <AccountList
            v-else-if="preLoginView === 'accounts'"
            :state="state"
            :active="active"
            :busy="busy"
            @select="selectAccount"
            @remove="requestRemoval"
            @clear="prompt('forget')"
          />
          <section v-else class="stack settings">
            <article class="card pad">
              <div class="row card-title">
                <EthernetPort :size="17" />
                <h3>有线网卡</h3>
              </div>
              <select
                aria-label="绑定网卡"
                :value="prefs.adapterId"
                :disabled="active || busy || state.demo"
                @change="save({ adapterId: ($event.target as HTMLSelectElement).value })"
              >
                <option value="">自动选择物理有线网卡</option>
                <option v-if="prefs.adapterId && !selected" :value="prefs.adapterId">
                  原绑定网卡暂不可用
                </option>
                <option v-for="a in state.adapters" :key="a.id" :value="a.id">
                  {{ a.name }} · {{ a.ip || '无地址' }}
                </option>
              </select>
            </article>
            <article class="card pad">
              <h3>高级 · 认证服务器</h3>
              <div class="server-grid">
                <label class="caption">
                  服务器 IPv4
                  <input
                    v-model.trim="serverIp"
                    placeholder="10.100.61.3"
                    :disabled="active || busy || state.demo"
                  />
                </label>
                <label class="caption">
                  UDP 端口
                  <input
                    type="number"
                    min="1"
                    max="65535"
                    v-model.number="serverPort"
                    :disabled="active || busy || state.demo"
                  />
                </label>
              </div>
              <div class="row date quick-dates">
                <Button size="sm" variant="primary" :disabled="active || busy || state.demo" @click="saveServer">保存</Button>
                <Button size="sm" variant="ghost" :disabled="active || busy || state.demo" @click="resetServer">恢复默认</Button>
              </div>
            </article>
            <article class="card pad">
              <h3>外观</h3>
              <div class="setting">
                <span>主题模式</span>
                <div class="segmented">
                  <button
                    v-for="t in themeModes"
                    :key="t.key"
                    :class="{ picked: prefs.theme === t.key }"
                    @click="save({ theme: t.key })"
                  >
                    <component :is="t.icon" :size="13" />{{ t.label }}
                  </button>
                </div>
              </div>
              <div class="setting">
                <span>强调色</span>
                <div class="swatches">
                  <button
                    v-for="a in accents"
                    :key="a.key"
                    :title="a.label"
                    :aria-label="a.label"
                    :style="{ background: a.color }"
                    @click="save({ accent: a.key })"
                  >
                    <Check v-if="prefs.accent === a.key" :size="14" />
                  </button>
                </div>
              </div>
            </article>
          </section>
        </div>
      </main>

      <template v-else>
        <main ref="main" class="dash-main">
          <div class="content">
            <div v-if="state.storageWarning" class="banner">
              <AlertCircle /><span>本地数据或凭据保存失败，请检查目录权限。</span>
            </div>
            <div v-if="state.reminderDue && page !== 'account'" class="banner">
              <Bell /><span>已到续费提醒日期</span>
              <button @click="page = 'account'">查看</button>
            </div>
            <div v-if="state.quotaDue && page !== 'history'" class="banner">
              <AlertCircle /><span>本月流量已达 {{ prefs.quotaGb }} GB 预警</span>
              <button @click="page = 'history'">查看</button>
            </div>
            <div
              v-if="['zero', 'arrears'].includes(billing?.alert ?? '') && page !== 'account'"
              class="banner"
            >
              <AlertCircle /><span>预计余额不足，请及时续费</span>
              <button @click="page = 'account'">查看</button>
            </div>
            <div v-if="billing?.macMismatch && page !== 'account'" class="banner">
              <AlertCircle /><span>有线 MAC 与营业厅登记不一致</span>
              <button @click="portal">营业厅</button>
            </div>

            <section v-if="page === 'home'" class="stack" data-view="home">
              <div class="hero">
                <Campus v-if="!prefs.compact" />
                <div class="hero-top">
                  <div class="hero-state">
                    <span class="signal" :class="{ on: online }"><span /></span>
                    <div>
                      <h2>{{ statusName }}</h2>
                      <div class="duration" v-if="online">
                        <Clock3 :size="12" /><span>{{ elapsed }}</span>
                      </div>
                      <div class="duration" v-else>{{ state.message + retryText }}</div>
                    </div>
                  </div>
                  <Button
                    class="hero-action"
                    variant="light"
                    size="sm"
                    :disabled="busy"
                    @click="connect"
                  >
                    <CirclePower :size="14" />{{ online ? '断开' : '取消' }}
                  </Button>
                </div>
                <div class="hero-meta" @click="page = 'settings'">
                  <EthernetPort :size="13" />
                  <b>{{ selected?.name || '有线网卡' }}</b>
                  <span>{{ link }}</span>
                  <span class="hero-ip">{{ selected?.ip ?? '等待 IPv4' }}</span>
                  <span class="hero-v6" :class="{ on: !!selected?.ipv6 }">{{
                    selected?.ipv6 ? 'IPv6' : 'IPv4'
                  }}</span>
                </div>
              </div>

              <div class="metrics-3">
                <article v-for="stat in stats" :key="stat.label" class="card kpi">
                  <div class="kpi-head">
                    <component :is="stat.icon" :size="13" :class="stat.tone" />
                    <span>{{ stat.label.slice(0, 2) }}</span>
                  </div>
                  <div class="kpi-val">
                    <strong>{{ stat.value[0] }}</strong>
                    <small>{{ stat.value[1] }}</small>
                  </div>
                </article>
              </div>

              <article class="card speed-card">
                <div class="row card-title">
                  <h3>实时网速</h3>
                  <span class="caption">60s</span>
                  <div class="legend"><i />下载<i />上传</div>
                </div>
                <Plot
                  :x="axis"
                  :series="series"
                  :labels="['下载', '上传']"
                  :unit="speedUnit"
                  :dark="dark"
                  :accent="prefs.accent"
                />
              </article>

              <div class="glance-grid">
                <button class="card glance" @click="page = 'history'">
                  <span class="caption">{{ gwUsage ? '校方已用流量' : '本月累计' }}</span>
                  <strong>{{
                    gwUsage ? amount(gwUsage.usedFlowKb * 1024) : amount(monthBadgeBytes)
                  }}</strong>
                  <span class="sub">{{
                    gwUsage ? formatMinutes(gwUsage.usedMinutes) : '查看历史曲线 →'
                  }}</span>
                </button>
                <button class="card glance" @click="page = 'account'">
                  <div class="row">
                    <span class="caption">估算余额</span>
                    <span class="billing-badge" :class="alertBadge.cls">{{ alertBadge.text }}</span>
                  </div>
                  <strong>{{ balanceLabel }}</strong>
                  <span class="sub">{{
                    billing?.paidThrough ? '可用至 ' + billing.paidThrough : '导入营业厅余额 →'
                  }}</span>
                </button>
              </div>

              <div v-if="state.demo" class="row demo-control">
                <span>离线模拟</span>
                <button :disabled="!online" @click="simulate('timeout')">模拟超时</button>
                <button :disabled="!online" @click="simulate('kick')">模拟顶号</button>
              </div>
            </section>

            <section v-else-if="page === 'history'" class="stack" data-view="history">
              <div class="page-head">
                <h1>流量与历史</h1>
                <div class="actions">
                  <Button size="sm" variant="ghost" @click="prompt('clear')"
                    ><Trash2 :size="13" />清空</Button
                  >
                  <Button size="sm" @click="refreshHistory"><RefreshCw :size="13" />刷新</Button>
                </div>
              </div>
              <div class="metrics-2">
                <article class="card sum">
                  <div class="caption">本次运行</div>
                  <strong>{{ amount((state.rx ?? 0) + (state.tx ?? 0)) }}</strong>
                </article>
                <article class="card sum">
                  <div class="caption">今日流量</div>
                  <strong>{{ amount((daily.at(-1)?.rx ?? 0) + (daily.at(-1)?.tx ?? 0)) }}</strong>
                  <div class="sub">在线 {{ duration(history?.todayOnlineSecs ?? 0) }}</div>
                </article>
                <article class="card sum">
                  <div class="caption">近 7 日</div>
                  <strong>{{ amount(daily.reduce((v, d) => v + d.rx + d.tx, 0)) }}</strong>
                  <div class="sub">
                    掉线 {{ history?.weekDrops ?? 0 }} 次
                  </div>
                </article>
                <article class="card sum">
                  <div class="caption">本月累计</div>
                  <strong>{{ amount(monthTotal) }}</strong>
                  <template v-if="(prefs.quotaGb ?? 0) > 0">
                    <div class="quota-bar">
                      <span
                        class="quota-fill"
                        :class="{ over: state.quotaDue }"
                        :style="{ width: quotaPercent + '%' }"
                      />
                    </div>
                    <div class="sub">预警 {{ prefs.quotaGb }} GB</div>
                  </template>
                  <div v-else class="sub">在线 {{ duration(history?.monthOnlineSecs ?? 0) }}</div>
                </article>
              </div>
              <article class="card pad">
                <div class="row card-title">
                  <h3>近 24h 连接质量</h3>
                  <span class="caption ml-auto">{{ q.n ? q.n + ' 次' : '等待样本' }}</span>
                </div>
                <div class="quality">
                  <div
                    v-for="m in [
                      ['平均延迟', q.mean],
                      ['平均抖动', q.jitter],
                      ['超时率', q.rate],
                    ]"
                    :key="m[0]"
                  >
                    <span class="caption">{{ m[0] }}</span>
                    <b>{{ m[1] }}</b>
                  </div>
                </div>
                <div class="bars">
                  <span
                    v-for="(s, i) in slots"
                    :key="i"
                    :class="{ missed: s.missed > 0, empty: !s.received && !s.missed }"
                    :style="{
                      height: !s.received
                        ? '5px'
                        : 8 +
                          (s.totalMs /
                            s.received /
                            Math.max(1, ...slots.map((k) => (k.received ? k.totalMs / k.received : 0)))) *
                            40 +
                          'px',
                    }"
                    :title="
                      24 -
                      i +
                      ' 小时前 · 成功 ' +
                      s.received +
                      ' · 超时 ' +
                      s.missed
                    "
                  ></span>
                </div>
                <div class="row spread sub">
                  <span>24h 前</span><span>橙色表示有超时</span><span>现在</span>
                </div>
              </article>
              <article class="card pad">
                <div class="row card-title">
                  <h3>近 7 日流量</h3>
                  <div class="legend"><i />下载<i />上传</div>
                </div>
                <Plot
                  v-if="daily.length"
                  :x="daily.map((d) => d.date.slice(5))"
                  :series="dailySeries"
                  :labels="['下载', '上传']"
                  :unit="dailyUnit"
                  bar
                  :dark="dark"
                  :accent="prefs.accent"
                />
              </article>
              <article class="card pad">
                <h3>连接事件</h3>
                <p class="caption" v-if="recovery">{{ recovery }}</p>
                <p class="caption empty-state" v-if="!history?.events.length">暂无连接记录</p>
                <div v-for="(e, i) in history?.events" :key="i" class="event-row">
                  <div class="row spread">
                    <b :class="e.kind">{{ names[e.kind] || e.kind }}</b>
                    <time>{{ formatTime(e.at) }}</time>
                  </div>
                  <span>{{ e.detail }}</span>
                </div>
              </article>
            </section>

            <section v-else-if="page === 'diagnose'" class="stack" data-view="diagnose">
              <div class="page-head">
                <h1>网络诊断</h1>
                <Button size="sm" variant="primary" @click="diagnose"
                  ><RefreshCw :size="13" :class="{ spin: loadingDiag }" />重测</Button
                >
              </div>
              <div class="row quick-dates">
                <Button size="sm" @click="exportDiag"><Copy :size="13" />排障包</Button>
                <Button :disabled="!report" size="sm" @click="copy"><Copy :size="13" />分享版</Button>
                <Button v-if="!state.demo" size="sm" variant="ghost" @click="openLogs"
                  ><FolderOpen :size="13" />日志目录</Button
                >
              </div>
              <article class="card pad">
                <div class="row diagnose-top">
                  <div class="metric-icon blue"><ShieldCheck :size="20" /></div>
                  <div>
                    <h3>本地与外网检查</h3>
                    <p class="caption">不会修改系统配置</p>
                  </div>
                  <b class="ml-auto"
                    >{{ report?.checks.filter((c) => c.ok).length || 0 }}/{{
                      report?.checks.length || 0
                    }}</b
                  >
                </div>
                <div class="check-row" v-for="check in report?.checks" :key="check.name">
                  <CircleCheck v-if="check.ok" :size="16" class="success" />
                  <Info v-else-if="check.level === 'info'" :size="16" class="info-icon" />
                  <CircleAlert v-else :size="16" class="warn" />
                  <div class="check-copy">
                    <b>{{ check.name }}</b>
                    <span>{{ check.hint }}</span>
                  </div>
                </div>
                <div v-if="report?.portOwner" class="banner" style="margin-top: 10px">
                  <Info /><span>端口占用：{{ report.portOwner }}</span>
                </div>
                <div v-if="report?.proxyServer" class="banner" style="margin-top: 10px">
                  <Info /><span>系统代理：{{ report.proxyServer }}</span>
                </div>
              </article>
            </section>

            <section v-else-if="page === 'account'" class="stack" data-view="account">
              <div class="page-head">
                <h1>账户管理</h1>
                <Button
                  size="sm"
                  variant="ghost"
                  :disabled="busy || !online"
                  @click="refreshGateway"
                  ><RefreshCw :size="13" />刷新</Button
                >
              </div>
              <article class="card pad">
                <p v-if="!state.demo && state.sessionHint" class="caption account-owner">
                  当前账号 {{ state.sessionHint }}{{ state.temporaryAccount ? ' · 校准和提醒仅本次有效' : '' }}
                </p>
                <p v-if="state.billingNeedsReview" class="caption account-owner">
                  旧版计费资料无法确认归属，请为当前账号重新导入或校准。
                </p>
                <div class="billing-hero-row">
                  <div>
                    <div class="row">
                      <span class="caption">{{
                        gwUsage?.gatewayBalanceCents != null ? '网关实时余额' : '估算余额'
                      }}</span>
                      <span class="billing-badge" :class="alertBadge.cls">{{ alertBadge.text }}</span>
                    </div>
                    <strong class="billing-big">{{ balanceLabel }}</strong>
                    <div class="sub">
                      {{
                        billing?.paidThrough
                          ? '预计可用至 ' + billing.paidThrough + '（剩 ' + billing.remainingMonths + ' 月）'
                          : '同步营业厅后按 20 元/月（2/7 月免费）推算'
                      }}
                    </div>
                  </div>
                </div>
                <div class="billing-grid-2">
                  <div class="billing-cell">
                    <span class="caption">校方已用流量</span>
                    <strong>{{ gwUsage ? amount(gwUsage.usedFlowKb * 1024) : '—' }}</strong>
                  </div>
                  <div class="billing-cell">
                    <span class="caption">校方已用时长</span>
                    <strong>{{ gwUsage ? formatMinutes(gwUsage.usedMinutes) : '—' }}</strong>
                  </div>
                </div>
                <div v-if="billing?.registeredMac" class="mac-check-row">
                  <span>登记 MAC：<code>{{ billing.registeredMac }}</code></span>
                  <span class="billing-badge" :class="billing.macMismatch ? 'warn' : 'ok'">{{
                    billing.macMismatch ? '不一致' : '已匹配'
                  }}</span>
                </div>
                <div class="row date quick-dates">
                  <Button size="sm" @click="portal">1. 营业厅<ExternalLink :size="12" /></Button>
                  <Button size="sm" variant="primary" :disabled="busy" @click="importFromClipboard"
                    >2. 剪贴板导入</Button
                  >
                  <Button size="sm" variant="ghost" @click="showCalibrate = !showCalibrate">{{
                    showCalibrate ? '收起' : '校准'
                  }}</Button>
                </div>
                <div v-if="showCalibrate" class="calibrate-box">
                  <textarea
                    v-model="portalPaste"
                    class="portal-paste"
                    rows="3"
                    placeholder="在营业厅「信息」页按 Ctrl+A、Ctrl+C 复制并粘贴到此处"
                  />
                  <div class="row date">
                    <Button
                      size="sm"
                      variant="primary"
                      :disabled="busy || !portalPaste.trim()"
                      @click="importText(portalPaste)"
                      >识别导入</Button
                    >
                  </div>
                  <div class="server-grid">
                    <label class="caption">
                      余额（元）
                      <input v-model="calBalance" type="number" step="0.01" placeholder="60.00" />
                    </label>
                    <label class="caption">
                      登记 MAC
                      <input v-model="calMac" placeholder="AA:BB:CC:DD:EE:FF" />
                    </label>
                  </div>
                  <div class="row date quick-dates">
                    <Button size="sm" variant="primary" :disabled="busy" @click="submitCalibration"
                      >保存校准</Button
                    >
                    <Button
                      v-if="billing?.syncedBalanceCents != null || billing?.registeredMac"
                      size="sm"
                      variant="ghost"
                      :disabled="busy"
                      @click="clearBilling"
                      >清除</Button
                    >
                  </div>
                </div>
              </article>

              <AccountList
                :state="state"
                :active="active"
                :busy="busy"
                @select="selectAccount"
                @remove="requestRemoval"
                @clear="prompt('forget')"
              />

              <article class="card pad">
                <div class="row card-title">
                  <ChartNoAxesCombined :size="17" />
                  <h3>月流量预警</h3>
                </div>
                <div class="row date quick-dates">
                  <input type="number" min="0" max="10000" v-model.number="quotaGb" style="width: 82px" />
                  <span class="caption">GB</span>
                  <Button size="sm" variant="ghost" @click="quotaGb = 0">关</Button>
                  <Button size="sm" variant="ghost" @click="quotaGb = 50">50</Button>
                  <Button size="sm" variant="ghost" @click="quotaGb = 100">100</Button>
                  <Button size="sm" variant="primary" :disabled="busy" @click="save({ quotaGb: Number(quotaGb) || 0 })"
                    >保存</Button
                  >
                </div>
              </article>

              <article class="card pad">
                <div class="row card-title">
                  <Bell :size="17" />
                  <h3>续费提醒</h3>
                </div>
                <div class="row date quick-dates">
                  <input type="date" v-model="reminder" style="width: 148px" />
                  <Button size="sm" variant="ghost" @click="pickEndOfMonth">月底</Button>
                  <Button size="sm" variant="ghost" @click="pickPlus30">+30天</Button>
                  <Button size="sm" variant="primary" :disabled="!reminder || busy" @click="save({ reminder })"
                    >保存</Button
                  >
                  <Button v-if="prefs.reminder" size="sm" variant="ghost" @click="clearReminder"
                    >取消</Button
                  >
                </div>
              </article>

              <article class="card pad row quick-dates">
                <Button size="sm" @click="portal">自助营业厅<ExternalLink :size="13" /></Button>
                <Button size="sm" variant="ghost" @click="wifiPortal"
                  >网页认证入口<ExternalLink :size="13"
                /></Button>
              </article>
            </section>

            <section v-else class="stack settings" data-view="settings">
              <div class="page-head">
                <h1>偏好设置</h1>
              </div>
              <article class="card pad">
                <div class="row card-title">
                  <EthernetPort :size="17" />
                  <h3>有线网卡</h3>
                </div>
                <select
                  aria-label="绑定网卡"
                  :value="prefs.adapterId"
                  :disabled="active || busy || state.demo"
                  @change="save({ adapterId: ($event.target as HTMLSelectElement).value })"
                >
                  <option value="">自动选择物理有线网卡</option>
                  <option v-if="prefs.adapterId && !selected" :value="prefs.adapterId">
                    原绑定网卡暂不可用
                  </option>
                  <option v-for="a in state.adapters" :key="a.id" :value="a.id">
                    {{ a.name }} · {{ a.ip || '无地址' }}
                  </option>
                </select>
                <p class="caption">
                  {{ active ? '断开会话后可切换网卡' : '按网卡 GUID 记忆选择' }}
                </p>
              </article>

              <article class="card pad">
                <h3>外观</h3>
                <div class="setting">
                  <span>应用主题</span>
                  <div class="segmented">
                    <button
                      v-for="t in themeModes"
                      :key="t.key"
                      :class="{ picked: prefs.theme === t.key }"
                      @click="save({ theme: t.key })"
                    >
                      <component :is="t.icon" :size="13" />{{ t.label }}
                    </button>
                  </div>
                </div>
                <div class="setting">
                  <span>强调色</span>
                  <div class="swatches">
                    <button
                      v-for="a in accents"
                      :key="a.key"
                      :title="a.label"
                      :aria-label="a.label"
                      :style="{ background: a.color }"
                      @click="save({ accent: a.key })"
                    >
                      <Check v-if="prefs.accent === a.key" :size="14" />
                    </button>
                  </div>
                </div>
              </article>

              <article class="card pad">
                <h3>连接与托盘</h3>
                <div v-for="t in toggles" :key="t.key" class="setting">
                  <div class="setting-copy">
                    <span>{{ t.name }}</span>
                    <p class="caption">{{ t.desc }}</p>
                  </div>
                  <Toggle
                    :label="t.name"
                    :value="prefs[t.key]"
                    :disabled="
                      busy ||
                      (state.demo && ['startAtLogin', 'hotkey', 'autoLogin'].includes(t.key)) ||
                      (t.key === 'autoLogin' && !state.accountHint)
                    "
                    @change="(v) => save({ [t.key]: v })"
                  />
                </div>
              </article>

              <article class="card pad">
                <h3>高级 · 认证服务器</h3>
                <p class="caption explain">默认 10.100.61.3:61440，断开后可改。</p>
                <div class="server-grid">
                  <label class="caption">
                    服务器 IPv4
                    <input
                      v-model.trim="serverIp"
                      placeholder="10.100.61.3"
                      :disabled="active || busy || state.demo"
                    />
                  </label>
                  <label class="caption">
                    UDP 端口
                    <input
                      type="number"
                      min="1"
                      max="65535"
                      v-model.number="serverPort"
                      :disabled="active || busy || state.demo"
                    />
                  </label>
                </div>
                <div class="row date quick-dates">
                  <Button
                    size="sm"
                    variant="primary"
                    :disabled="active || busy || state.demo"
                    @click="saveServer"
                    >保存</Button
                  >
                  <Button
                    size="sm"
                    variant="ghost"
                    :disabled="active || busy || state.demo"
                    @click="resetServer"
                    >恢复默认</Button
                  >
                </div>
              </article>

              <article class="card pad row">
                <div>
                  <h3>吉连 · v{{ appVersion }}</h3>
                  <p class="caption">Rust · Tauri 2 · Vue 3</p>
                </div>
                <Button v-if="!state.demo" class="ml-auto" size="sm" @click="openLogs"
                  ><FolderOpen :size="13" />日志</Button
                >
              </article>
            </section>
          </div>
        </main>

        <nav class="tabbar" aria-label="主导航">
          <button
            v-for="v in views"
            :key="v.id"
            :class="{ selected: page === v.id }"
            @click="page = v.id"
            :aria-current="page === v.id ? 'page' : undefined"
          >
            <span class="tab-icon">
              <component :is="v.icon" :size="18" />
              <i v-if="v.id === 'account' && accountAlertDot" class="due-dot" />
            </span>
            <span>{{ v.name }}</span>
          </button>
        </nav>
      </template>
    </template>
    <div v-else class="startup">{{ loadError || '正在读取会话…' }}</div>

    <Transition
      ><div v-if="toast" class="toast" role="status">{{ toast }}</div></Transition
    >
    <dialog ref="dialog">
      <h3>{{ pending === 'clear' ? '清空本地历史？' : pending === 'remove' ? '移除账号 ' + removeHint + '？' : '清除全部账号？' }}</h3>
      <p>
        {{
          pending === 'clear'
            ? '流量、心跳质量和连接事件将被清空，无法撤销。'
            : pending === 'remove'
              ? '将移除该账号的本机凭据、计费资料和提醒。校方账号不受影响。'
              : '将移除本版全部账号的本机凭据、计费资料和提醒，并关闭自动登录。'
        }}
      </p>
      <div class="row justify-end">
        <Button @click="dialog?.close()">取消</Button
        ><Button variant="danger" @click="confirmAction">确认清除</Button>
      </div>
    </dialog>
  </div>
</template>
