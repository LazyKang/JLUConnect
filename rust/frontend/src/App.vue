<script setup lang="ts">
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
  Cable,
  ArrowDown,
  ArrowUp,
  Minus,
  Square,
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
  ArrowRight,
  Bell,
  CircleCheck,
  CircleAlert,
  FolderOpen,
} from 'lucide-vue-next'
import Campus from './components/Campus.vue'
import Toggle from './components/Toggle.vue'
import Button from './components/Button.vue'
import {
  api,
  bytes,
  amount,
  duration,
  formatTime,
  type Snapshot,
  type Prefs,
  type Report,
  type Diagnosis,
} from './api'
const Plot = defineAsyncComponent(() => import('./components/Plot.vue'))
const views = [
  { id: 'home', name: '网络概览', icon: LayoutDashboard },
  { id: 'history', name: '流量与历史', icon: ChartNoAxesCombined },
  { id: 'diagnose', name: '网络诊断', icon: Activity },
  { id: 'account', name: '账户管理', icon: CircleUserRound },
  { id: 'settings', name: '偏好设置', icon: Settings2 },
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
  remember = ref(false),
  switching = ref(false)
const usingSaved = computed(() => !!state.value?.accountHint && !switching.value)
const logging = computed(() => !active.value && !state.value?.demo && !usingSaved.value)
const toast = ref(''),
  loadError = ref(''),
  busy = ref(false),
  pending = ref(''),
  reminder = ref(''),
  loadingDiag = ref(false)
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
  { key: 'autoLogin', name: '启动时自动登录', desc: '使用本版记住的账号，手动断开后保持离线' },
  { key: 'retry', name: '断线自动重连', desc: '网络超时后逐步重试，顶号、欠费或密码错误时暂停' },
  { key: 'wake', name: '唤醒后恢复连接', desc: '休眠前在线时，等待有线网卡准备就绪' },
  { key: 'startAtLogin', name: '开机启动', desc: '登录 Windows 后静默运行到托盘' },
  { key: 'traySpeed', name: '托盘显示实时速率', desc: '将鼠标移到托盘图标查看上下行速度' },
  { key: 'hotkey', name: '全局快捷键', desc: '按 Ctrl + Alt + J 打开吉连' },
  { key: 'quiet', name: '全屏免打扰', desc: '全屏或演示时推迟续费提醒' },
  { key: 'compact', name: '紧凑首页', desc: '收起校园插画，降低图表高度' },
] as const
const now = ref(Math.floor(Date.now() / 1000))
const elapsed = computed(() => duration(now.value - (state.value?.connectedAt ?? now.value)))
const retryText = computed(() =>
  state.value?.retryAt ? ' · ' + Math.max(0, state.value.retryAt - now.value) + ' 秒后重试' : '',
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
    icon: Activity,
    tone: 'gold',
  },
])
const maximized = ref(false)
const axis = Array.from({ length: 61 }, (_, i) => (i === 60 ? '现在' : i - 60 + 's'))
const speedPeak = computed(() =>
  Math.max(0, ...(state.value?.samples ?? []).map((s) => Math.max(s.down, s.up))),
)
const speedUnit = computed(() => (speedPeak.value >= 1048576 ? 'MB/s' : 'KB/s'))
const speedDiv = computed(() => (speedUnit.value === 'MB/s' ? 1048576 : 1024))
const series = computed(() => {
  const data = state.value?.samples ?? []
  const div = speedDiv.value
  return (['down', 'up'] as const).map((k) => [
    ...new Array<null>(Math.max(0, 61 - data.length)).fill(null),
    ...data.map((s) => s[k] / div),
  ])
})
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
const sums = computed(
  () =>
    [
      ['本次运行', (state.value?.rx ?? 0) + (state.value?.tx ?? 0)],
      ['今日流量', (daily.value.at(-1)?.rx ?? 0) + (daily.value.at(-1)?.tx ?? 0)],
      ['近 7 日', daily.value.reduce((v, d) => v + d.rx + d.tx, 0)],
    ] as [string, number][],
)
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
      if (lost) result = '最近一次恢复用时 ' + duration(e.at - lost) + '，重试 ' + count + ' 次'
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
  off2: (() => void) | undefined,
  offResize: (() => void) | undefined
function tell(text: unknown) {
  toast.value = String(text)
  clearTimeout(toastTimer)
  toastTimer = window.setTimeout(() => (toast.value = ''), 3300)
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
  if (!state.value?.demo && !usingSaved.value && (!user.value.trim() || !password.value)) {
    tell('请填写账号和密码')
    return
  }
  const stored = usingSaved.value || state.value?.demo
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
  }
}
async function simulate(what: 'kick' | 'timeout') {
  await run(() => api.action(what))
}
const portal = () => run(() => api.action('portal'))
const demo = () => run(() => api.action('demo'))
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
    tell('已复制分享版，已省略地址、网卡名与进程信息')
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
    await run(() => api.action('forget'), '已清除本版保存的账号')
    user.value = ''
    password.value = ''
  }
}
const main = ref<HTMLElement>()
watch(page, async (next) => {
  toast.value = ''
  password.value = ''
  reveal.value = false
  switching.value = false
  main.value?.scrollTo({ top: 0 })
  if (next === 'history') await refreshHistory()
  if (next === 'diagnose') await diagnose()
  if (next === 'account') reminder.value = prefs.value?.reminder ?? ''
})
watch(
  () => state.value?.historyRevision,
  () => {
    if (page.value === 'history') void refreshHistory()
  },
)
watch(
  () => state.value?.status,
  () => {
    if (page.value === 'diagnose') void diagnose()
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
    const win = api.window()
    maximized.value = await win.isMaximized()
    offResize = await win.onResized(async () => {
      try {
        maximized.value = await win.isMaximized()
      } catch {}
    })
  } catch {}
  try {
    off1 = await api.watch((s) => {
      state.value = s
    })
    off2 = await api.notices(tell)
    await sync()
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
  offResize?.()
  media.removeEventListener('change', updateTheme)
})
</script>

<template>
  <div id="desktop" :data-accent="prefs?.accent" :class="{ dark, compact: prefs?.compact }">
    <aside data-tauri-drag-region>
      <div class="brand" data-tauri-drag-region>
        <svg width="37" height="37" viewBox="0 0 40 40" aria-hidden="true">
          <rect width="40" height="40" rx="12" fill="var(--primary)" />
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
        <div><b>吉连</b><small>JLU Connect</small></div>
      </div>
      <nav aria-label="主导航">
        <button
          v-for="v in views"
          :key="v.id"
          :class="{ selected: page === v.id }"
          @click="page = v.id"
          :aria-current="page === v.id ? 'page' : undefined"
        >
          <component :is="v.icon" :size="18" />{{ v.name
          }}<span v-if="v.id === 'account' && state?.reminderDue" class="due-dot" />
        </button>
      </nav>
      <div class="sidebar-bottom">
        <button v-if="state && !state.demo" class="try" @click="demo">
          <FlaskConical :size="15" />离线演示<ArrowRight :size="14" />
        </button>
        <div class="sidebar-session">
          <span class="lamp" :class="{ ok: online }" />{{ state?.demo ? '演示会话' : statusName
          }}<span>v0.5.0</span>
        </div>
      </div>
    </aside>
    <section class="body">
      <div class="titlebar" data-tauri-drag-region @dblclick.self="api.window().toggleMaximize()">
        <span v-if="state?.demo" class="tag demo"><FlaskConical :size="13" />离线演示 · 模拟数据</span>
        <button title="最小化" @click="api.window().minimize()"><Minus :size="15" /></button>
        <button :title="maximized ? '向下还原' : '最大化'" @click="api.window().toggleMaximize()">
          <svg
            v-if="maximized"
            width="12"
            height="12"
            viewBox="0 0 12 12"
            fill="none"
            stroke="currentColor"
            stroke-width="1.15"
            aria-hidden="true"
          >
            <rect x="2" y="4" width="6.5" height="6.5" rx="0.8" />
            <path d="M4 4V2.2a.7.7 0 0 1 .7-.7h5.1a.7.7 0 0 1 .7.7v5.1a.7.7 0 0 1-.7.7H8.5" />
          </svg>
          <Square v-else :size="12" />
        </button>
        <button title="关闭窗口并保留托盘" class="close" @click="api.window().close()">
          <X :size="16" />
        </button>
      </div>
      <main ref="main" v-if="state && prefs">
        <div class="content">
          <header class="row heading">
            <h1>{{ views.find((v) => v.id === page)?.name }}</h1>
            <Button
              v-if="page === 'home'"
              class="ml-auto"
              variant="ghost"
              size="sm"
              @click="page = 'diagnose'"
              ><Activity :size="16" />网络诊断<ChevronRight :size="14"
            /></Button>
            <div v-else-if="page === 'history'" class="actions">
              <Button size="sm" variant="ghost" @click="prompt('clear')"
                ><Trash2 :size="14" />清空</Button
              ><Button size="sm" @click="refreshHistory"><RefreshCw :size="14" />刷新</Button>
            </div>
            <div v-else-if="page === 'diagnose'" class="actions">
              <Button v-if="!state.demo" size="sm" variant="ghost" @click="openLogs"
                ><FolderOpen :size="14" />日志目录</Button
              ><Button :disabled="!report" size="sm" @click="copy"><Copy :size="14" />复制分享版</Button
              ><Button size="sm" variant="primary" @click="diagnose"
                ><RefreshCw :size="14" :class="{ spin: loadingDiag }" />重新检查</Button
              >
            </div>
          </header>
          <div v-if="state.storageWarning" class="banner">
            <AlertCircle />本地数据或凭据保存失败，请检查数据目录和系统凭据管理器。
          </div>
          <div v-if="state.reminderDue && page !== 'account'" class="banner">
            <Bell />已到续费提醒日期，请核对套餐。<button @click="page = 'account'">查看账户</button>
          </div>
          <section v-if="page === 'home'" class="stack" data-view="home">
            <div class="hero">
              <Campus v-if="!prefs.compact" />
              <div class="hero-text">
                <div class="hero-cap"><EthernetPort :size="15" />吉林大学<span />有线校园网</div>
                <h2>
                  <span class="signal" :class="{ on: online }"><span /></span>{{ statusName }}
                </h2>
                <div class="duration" v-if="online">
                  <Clock3 :size="15" />在线时长 <b>{{ elapsed }}</b>
                </div>
                <div class="hero-message" v-else>
                  {{ state.legacyBusy ? '旧版吉连正在运行，已保护当前连接' : state.message + retryText }}
                </div>
              </div>
              <Button
                v-if="!logging && !state.legacyBusy"
                class="hero-action"
                variant="light"
                :disabled="busy"
                @click="connect"
              >
                <CirclePower :size="16" />{{ online ? '断开连接' : active ? '取消连接' : '连接校园网' }}
              </Button>
              <Button v-else-if="state.legacyBusy" class="hero-action" variant="light" @click="demo"
                ><FlaskConical :size="16" />体验离线演示</Button
              >
            </div>
            <div v-if="state.legacyBusy" class="banner">
              <Info />要使用 Rust 版登录，请先从旧版托盘退出吉连。离线演示可同时运行。
            </div>
            <form v-else-if="logging" class="card login-box" @submit.prevent="connect">
              <div class="fields">
                <label
                  >校园网账号<input
                    v-model.trim="user"
                    autocomplete="off"
                    placeholder="吉大邮箱前缀"
                    maxlength="36"
                    required
                /></label>
                <label
                  >密码<span class="password"
                    ><input
                      :type="reveal ? 'text' : 'password'"
                      v-model="password"
                      placeholder="输入密码"
                      autocomplete="off"
                      required /><button
                      type="button"
                      :title="reveal ? '隐藏密码' : '显示密码'"
                      @click="reveal = !reveal"
                    >
                      <EyeOff v-if="reveal" :size="17" /><Eye v-else :size="17" /></button></span
                ></label>
                <Button :disabled="busy || !user || !password" variant="primary" type="submit"
                  ><PlugZap :size="16" />连接校园网</Button
                >
              </div>
              <div class="remember">
                <label><input type="checkbox" v-model="remember" />记住密码</label
                ><span>仅保存到此 Windows 用户的凭据管理器</span
                ><button
                  v-if="switching"
                  type="button"
                  @click="cancelSwitch"
                >
                  取消切换
                </button>
              </div>
            </form>
            <div v-else-if="!active && usingSaved && !state.demo" class="row saved">
              <CircleUserRound :size="16" />{{ state.accountHint
              }}<button @click="switching = true">切换账号</button>
            </div>
            <div class="metrics">
              <article v-for="stat in stats" :key="stat.label" class="card metric">
                <div class="metric-icon" :class="stat.tone">
                  <component :is="stat.icon" :size="21" :stroke-width="2.2" />
                </div>
                <div>
                  <div class="caption">{{ stat.label }}</div>
                  <strong>{{ stat.value[0] }}</strong> <small>{{ stat.value[1] }}</small>
                </div>
              </article>
            </div>
            <article class="card speed-card">
              <div class="row card-title">
                <h3>实时网速</h3>
                <span class="caption">最近 60 秒</span>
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
            <button class="card connection row" @click="page = 'settings'">
              <Cable :size="19" /><strong>{{ selected?.name || '未选择网卡' }}</strong
              ><span>{{ link }}</span
              ><span class="addr">{{ selected?.ip ?? '等待 IPv4 地址' }}</span
              ><span
                class="ipv6-pill"
                :class="{ on: !!selected?.ipv6 }"
                :title="selected?.ipv6 || '未分配全局 IPv6 地址'"
                >{{ selected?.ipv6 ? 'IPv6' : '无 IPv6' }}</span
              ><span class="ml-auto">网卡设置</span><ChevronRight :size="15" />
            </button>
            <div v-if="state.demo" class="row demo-control">
              <span>模拟会话不会访问认证服务器</span
              ><button :disabled="!online" @click="simulate('timeout')">模拟超时</button
              ><button :disabled="!online" @click="simulate('kick')">模拟顶号</button>
            </div>
          </section>
          <section v-else-if="page === 'history'" class="stack" data-view="history">
            <p class="caption">
              {{
                state.demo
                  ? '演示数据仅保留至本次退出'
                  : '流量按当前有线网卡收发量统计，实际计费以学校为准'
              }}
            </p>
            <div class="metrics">
              <article v-for="item in sums" :key="item[0]" class="card sum">
                <div class="caption">{{ item[0] }}</div>
                <strong>{{ amount(item[1]) }}</strong>
              </article>
            </div>
            <article class="card pad">
              <div class="row card-title">
                <h3>近 24 小时连接质量</h3>
                <span class="caption ml-auto">{{
                  q.n ? q.n + ' 次心跳 · 超时 ' + q.missed + ' 次' : '等待心跳样本'
                }}</span>
              </div>
              <div class="quality">
                <div
                  v-for="m in [
                    ['平均延迟', q.mean],
                    ['平均抖动', q.jitter],
                    ['心跳超时率', q.rate],
                  ]"
                  :key="m[0]"
                >
                  <span class="caption">{{ m[0] }}</span
                  ><b>{{ m[1] }}</b>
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
                          46 +
                        'px',
                  }"
                  :title="
                    24 -
                    i +
                    ' 小时前起 · ' +
                    s.received +
                    ' 次成功 · ' +
                    s.missed +
                    ' 次超时' +
                    (s.received ? ' · ' + (s.totalMs / s.received).toFixed(1) + ' ms' : '')
                  "
                ></span>
              </div>
              <div class="row spread sub">
                <span>24 小时前</span><span>每小时平均延迟 · 橙色代表有超时</span><span>现在</span>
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
                <time>{{ formatTime(e.at) }}</time
                ><b :class="e.kind">{{ names[e.kind] || e.kind }}</b
                ><span>{{ e.detail }}</span>
              </div>
            </article>
          </section>
          <section v-else-if="page === 'diagnose'" class="stack" data-view="diagnose">
            <article class="card pad">
              <div class="row diagnose-top">
                <div class="metric-icon blue"><ShieldCheck :size="22" /></div>
                <div>
                  <h3>本地连接检查</h3>
                  <p class="caption">检查网卡、路由和认证端口。不会发起登录或修改网络配置。</p>
                </div>
                <b class="ml-auto"
                  >{{ report?.checks.filter((c) => c.ok).length || 0 }} /
                  {{ report?.checks.length || 0 }} 项通过</b
                >
              </div>
              <div class="check-row" v-for="check in report?.checks" :key="check.name">
                <CircleCheck v-if="check.ok" :size="18" class="success" /><Info
                  v-else-if="check.level === 'info'"
                  :size="18"
                  class="info-icon"
                /><CircleAlert v-else class="warn" :size="18" />
                <b>{{ check.name }}</b><span>{{ check.hint }}</span>
              </div>
              <div v-if="report?.portOwner" class="banner">
                <Info />端口占用程序为 {{ report.portOwner }}
              </div>
              <div v-if="report?.proxyServer" class="banner">
                <Info />系统代理已指向 {{ report.proxyServer }}（分享版已隐藏）
              </div>
            </article>
            <p class="caption">
              分享版只包含检查项、结果和通用建议。网卡名称、地址、进程名和 PID 仅在本机显示。
            </p>
          </section>
          <section v-else-if="page === 'account'" class="stack" data-view="account">
            <article class="card pad">
              <div class="row account">
                <div class="metric-icon blue"><CircleUserRound :size="25" /></div>
                <div>
                  <h3>
                    {{
                      state.demo ? '演示账号' : state.sessionHint || state.accountHint || '尚未保存账号'
                    }}
                  </h3>
                  <p class="caption">
                    {{
                      state.demo
                        ? '演示模式使用虚构网络和内存数据库'
                        : state.accountHint
                          ? '本版已在 Windows 凭据管理器中保存 ' + state.accountHint
                          : '在首页登录时可以选择记住密码'
                    }}
                  </p>
                </div>
                <Button
                  v-if="!state.demo && state.accountHint"
                  class="ml-auto"
                  variant="danger"
                  size="sm"
                  :disabled="active"
                  @click="prompt('forget')"
                  >清除账号</Button
                >
                <Button v-else-if="!active" class="ml-auto" size="sm" @click="page = 'home'"
                  >前往登录</Button
                >
              </div>
            </article>
            <article class="card pad">
              <div class="row card-title">
                <Bell :size="18" />
                <h3>续费提醒</h3>
              </div>
              <p class="caption explain">
                手动填写提醒日期。到期后将在窗口和托盘中提醒，缴费后请更改或取消提醒。
              </p>
              <div class="row date quick-dates">
                <input type="date" v-model="reminder" /><Button
                  size="sm"
                  variant="ghost"
                  @click="pickEndOfMonth"
                  >本月底</Button
                ><Button size="sm" variant="ghost" @click="pickPlus30">+30 天</Button><Button
                  variant="primary"
                  @click="save({ reminder })"
                  :disabled="!reminder || busy"
                  >保存提醒</Button
                ><Button
                  v-if="prefs.reminder"
                  @click="clearReminder"
                  >取消提醒</Button
                >
              </div>
              <p v-if="prefs.reminder" class="caption explain">提醒日期 {{ prefs.reminder }}</p>
            </article>
            <article class="card pad row">
              <div>
                <h3>吉林大学校园网自助营业厅</h3>
                <p class="caption explain">前往 ip.jlu.edu.cn 核对余额、套餐和网卡绑定</p>
              </div>
              <Button class="ml-auto" @click="portal">打开营业厅<ExternalLink :size="15" /></Button>
            </article>
          </section>
          <section v-else class="stack settings" data-view="settings">
            <article class="card pad">
              <div class="row card-title">
                <EthernetPort :size="18" />
                <h3>有线网卡</h3>
              </div>
              <select
                aria-label="绑定网卡"
                :value="prefs.adapterId"
                :disabled="active || busy || state.demo"
                @change="save({ adapterId: ($event.target as HTMLSelectElement).value })"
              >
                <option value="">自动选择可用的物理有线网卡</option>
                <option v-if="prefs.adapterId && !selected" :value="prefs.adapterId">
                  原绑定网卡暂不可用
                </option>
                <option v-for="a in state.adapters" :key="a.id" :value="a.id">
                  {{ a.name }} · {{ a.ip || '未分配地址' }}
                </option>
              </select>
              <p class="caption">
                {{
                  active
                    ? '断开会话后可以切换网卡'
                    : '按网卡 GUID 记忆选择。绑定网卡缺失时，不会自动切换。'
                }}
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
                    <component :is="t.icon" :size="14" />{{ t.label }}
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
                    <Check v-if="prefs.accent === a.key" :size="15" />
                  </button>
                </div>
              </div>
            </article>
            <article class="card pad">
              <h3>连接与托盘</h3>
              <div v-for="t in toggles" :key="t.key" class="setting">
                <div>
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
            <article class="card pad row">
              <div>
                <h3>吉连 · JLU Connect 0.5.0</h3>
                <p class="caption explain">
                  Rust · Tauri 2 · Vue 3　|　关闭窗口会回到托盘。要结束会话，请右键托盘图标选择退出。
                </p>
              </div>
              <Button v-if="!state.demo" class="ml-auto" size="sm" @click="openLogs"
                ><FolderOpen :size="14" />打开日志目录</Button
              >
            </article>
          </section>
        </div>
      </main>
      <div v-else class="startup">{{ loadError || '正在读取会话…' }}</div>
    </section>
    <Transition
      ><div v-if="toast" class="toast" role="status">{{ toast }}</div></Transition
    >
    <dialog ref="dialog">
      <h3>{{ pending === 'clear' ? '清空本地历史？' : '清除已保存的账号？' }}</h3>
      <p>
        {{
          pending === 'clear'
            ? '流量、心跳质量和连接事件将被清空。此操作无法撤销。'
            : '这会移除 Rust 版保存的凭据并关闭自动登录。'
        }}
      </p>
      <div class="row justify-end">
        <Button @click="dialog?.close()">取消</Button
        ><Button variant="danger" @click="confirmAction">确认清除</Button>
      </div>
    </dialog>
  </div>
</template>
