import { computed, ref, useTemplateRef, shallowRef, watch, onMounted, onUnmounted, nextTick } from 'vue'
import { LayoutDashboard, ChartNoAxesCombined, Activity, CircleUserRound, Settings2, Monitor, Moon, Sun, Gauge } from 'lucide-vue-next'
import { api, duration, type Snapshot, type Prefs, type Report, type Diagnosis, type UpdateInfo } from './api'
import { useNetwork } from './useNetwork'

export function useClient() {
  const views = [
    { id: 'home', name: '概览', title: '网络概览', icon: LayoutDashboard },
    { id: 'history', name: '流量', title: '流量与历史', icon: ChartNoAxesCombined },
    { id: 'speed', name: '测速', title: '网络测速', icon: Gauge },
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
  const { report, health, loadingDiag, diagnose } = useNetwork(state, tell)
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
    calBalance = ref<number | ''>(''),
    calMac = ref('')
  const billing = computed(() => state.value?.billing)
  const gwUsage = computed(() => state.value?.gatewayUsage)
  const balanceSource = computed(() => {
    const labels = { gateway: '网关余额', portal: '营业厅估算', manual: '手动估算', legacy: '本地估算', none: '账户余额' }
    return labels[billing.value?.source ?? 'none']
  })
  const balanceLabel = computed(() => {
    const cents = billing.value?.estimatedBalanceCents
    if (cents == null) return '未同步'
    return '¥ ' + (cents / 100).toFixed(2)
  })
  const alertBadge = computed(() => {
    if (billing.value?.estimatedBalanceCents == null) return { text: '待同步', cls: 'muted' }
    if (billing.value.stale) return { text: '待校准', cls: 'low' }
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
      (!billing.value?.stale && ['zero', 'arrears'].includes(billing.value?.alert ?? '')) ||
      !!billing.value?.stale ||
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
  async function run(job: () => Promise<unknown>, message?: string): Promise<boolean> {
    if (busy.value) return false
    busy.value = true
    try {
      await job()
      if (message) tell(message)
      return true
    } catch (e) {
      tell(e)
      return false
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
  const portalSync = () => {
    const view = state.value
    if (!view || !online.value) return tell('请先连接校园网')
    return run(
      () => api.portalSync(view),
      view.demo ? '演示模式：已模拟同步营业厅数据' : '已打开内置营业厅，登录后将自动同步',
    )
  }
  const wifiPortal = () => run(() => api.action('wifi_portal'))
  const demo = () => run(() => api.action('demo'))
  const refreshGateway = () => run(() => api.action('refresh_gateway'), '已刷新校方计费数据')
  async function repairNetwork(op: string) {
    if (busy.value) return
    busy.value = true
    try {
      const res = await api.repair(op)
      tell(res?.message || '已执行修复操作')
      await sync()
      if (op !== 'open_network_settings') void diagnose()
    } catch (e) {
      tell(e)
    } finally {
      busy.value = false
    }
  }
  async function exportData(kind: 'csv' | 'config') {
    if (busy.value) return
    const label = kind === 'csv' ? '流量报表' : '配置备份'
    await run(async () => {
      const result = await api.action<{ path: string; csv?: string; json?: string }>('export_' + kind)
      const text = kind === 'csv' ? result.csv : result.json
      let copied = false
      try {
        if (text) {
          await navigator.clipboard.writeText(text)
          copied = true
        }
      } catch {
        // A file may still have been saved when the OS denied clipboard access.
      }
      if (result.path) {
        tell(label + (copied ? '已保存到 exports 并复制' : '已保存到 exports，剪贴板写入失败'))
      } else if (copied) {
        tell(label + (state.value?.demo ? '已复制（演示模式不保存文件）' : '已复制，文件保存失败'))
      } else {
        tell(label + '导出失败，未保存文件也未写入剪贴板')
      }
    })
  }
  const exportCsv = () => exportData('csv')
  const exportConfig = () => exportData('config')
  const updateInfo = shallowRef<UpdateInfo | null>(null)
  const checkingUpdate = ref(false)
  const installingUpdate = ref(false)
  const updateError = ref('')
  async function checkUpdate() {
    if (checkingUpdate.value || installingUpdate.value) return
    checkingUpdate.value = true
    updateInfo.value = null
    updateError.value = ''
    try {
      const info = await api.action<UpdateInfo>('check_update')
      updateInfo.value = info
      tell(info.hasUpdate ? `发现新版本 v${info.latest}` : `当前已是最新版本（v${info.current}）`)
    } catch (e) {
      updateError.value = String(e)
      tell(e)
    } finally {
      checkingUpdate.value = false
    }
  }
  async function installUpdate() {
    const info = updateInfo.value
    if (!info?.canAutoInstall || checkingUpdate.value || installingUpdate.value) return
    installingUpdate.value = true
    try {
      const res = await api.installUpdate(info.latest)
      updateInfo.value = null
      tell(res?.message || '正在启动覆盖安装…')
    } catch (e) {
      tell(e)
    } finally {
      installingUpdate.value = false
    }
  }
  const openReleases = () => run(() => api.action('open_releases'))
  const importNotes = ref<string[]>([])
  async function importConfig(raw: string) {
    importNotes.value = []
    if (!raw.trim()) {
      tell('请先粘贴导出的配置 JSON')
      return false
    }
    const ok = await run(async () => {
      const result = await api.importConfig(raw)
      importNotes.value = result.notes ?? []
      tell(importNotes.value.length ? '部分配置已导入，请查看下方说明' : '配置已导入（保留现有账号与密码）')
    })
    if (ok) {
      serverIp.value = prefs.value?.serverIp ?? ''
      serverPort.value = prefs.value?.serverPort ?? 61440
    }
    return ok
  }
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
    const port = Number(serverPort.value)
    if (!Number.isInteger(port) || port < 1 || port > 65535) {
      tell('UDP 端口须为 1 至 65535 的整数')
      return
    }
    await save({ serverIp: serverIp.value.trim(), serverPort: port })
  }
  async function resetServer() {
    serverIp.value = ''
    serverPort.value = 61440
    await save({ serverIp: '', serverPort: 61440 })
  }
  async function refreshHistory() {
    try {
      history.value = await api.action<Report>('history')
    } catch (e) {
      tell(e)
    }
  }
  async function copy() {
    if (!report.value) return
    const text = [
      '吉连 · ' + (report.value.demo ? '离线演示' : '有线网') + '诊断分享版',
      ...report.value.checks.map((v) => v.name + ' · ' + (v.ok ? '通过' : v.level === 'info' ? '提示' : '待检查') + ' · ' + v.hint),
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
    // Leaving the balance blank preserves the date and source on a MAC-only update.
    calBalance.value = ''
    calMac.value = billing.value?.registeredMac ?? ''
    portalPaste.value = ''
    showCalibrate.value = false
  }
  watch(
    [() => state.value?.sessionAccountId, () => state.value?.temporaryAccount, () => state.value?.generation],
    resetAccountForm,
  )
  const main = useTemplateRef<HTMLElement>('main')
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
    [status, () => selected.value?.id, () => selected.value?.ip, () => selected.value?.ipv6, () => state.value?.connectedAt],
    () => {
      if ((showDashboard.value ? page.value : preLoginView.value) === 'diagnose') void diagnose()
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
        if (!diag.demo || diag.connectivity?.internet !== 'ok' || h.days.length !== 7 || state.value.status !== 'online')
          throw Error('自检状态错误')
        // The hidden self-check runs only on a synthetic session with an in-memory database.
        const demoView = state.value
        await api.portalSync(demoView)
        if ((await api.state()).billing?.estimatedBalanceCents !== 6000)
          throw Error('模拟营业厅同步失败')
        const stale = { ...demoView, generation: demoView.generation + 1 }
        const rejected = await api.importPortal(stale, '余额 88 元').then(() => false, () => true)
        if (!rejected || (await api.state()).billing?.estimatedBalanceCents !== 6000)
          throw Error('已过期的计费结果未被拦截')
        await api.saveBilling(demoView, null, null, true)
        for (const view of views) {
          page.value = view.id
          await nextTick()
          await new Promise((r) => setTimeout(r, 110))
          if (!document.querySelector('[data-view="' + view.id + '"]')) throw Error('页面加载失败')
          if (view.id === 'speed') {
            const before = state.value.speed.history.length
            await api.startSpeed({ target: null, family: 'ipv6' })
            for (let i = 0; i < 65 && state.value.speed.history.length === before; i++)
              await new Promise((r) => setTimeout(r, 100))
            if (state.value.speed.history.length !== before + 1 || state.value.speed.stage !== 'complete')
              throw Error('模拟测速未送达界面')
            const result = state.value.speed.history[0]
            if (result.target !== 'cernet' || result.details?.family !== 'ipv6' ||
                !result.details.automatic || !result.details.nicDownload)
              throw Error('模拟测速参数或网卡对照数据缺失')
          }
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

  return {
    views,
    page,
    state,
    prefs,
    selected,
    status,
    active,
    online,
    preLoginView,
    previewForm,
    showDashboard,
    statusName,
    link,
    history,
    user,
    savedAccounts,
    removeHint,
    requestRemoval,
    usingSaved,
    toast,
    billing,
    gwUsage,
    balanceSource,
    balanceLabel,
    alertBadge,
    accountAlertDot,
    monthTotal,
    monthBadgeBytes,
    quotaPercent,
    dialog,
    dark,
    themeModes,
    accents,
    toggles,
    now,
    elapsed,
    retryText,
    tell,
    sync,
    run,
    save,
    toggleTheme,
    dockRight,
    cancelSwitch,
    openLogs,
    connect,
    simulate,
    portal,
    portalSync,
    wifiPortal,
    demo,
    refreshGateway,
    repairNetwork,
    exportCsv,
    exportConfig,
    importConfig,
    importNotes,
    updateInfo,
    checkingUpdate,
    installingUpdate,
    updateError,
    checkUpdate,
    installUpdate,
    openReleases,
    selectAccount,
    exportDiag,
    saveServer,
    resetServer,
    refreshHistory,
    copy,
    prompt,
    confirmAction,
    openPreLogin,
    resetAccountForm,
    password,
    reveal,
    remember,
    switching,
    loadError,
    busy,
    pending,
    reminder,
    quotaGb,
    serverIp,
    serverPort,
    showCalibrate,
    portalPaste,
    calBalance,
    calMac,
    health,
    report,
    loadingDiag,
    diagnose,
  }
}

export type Client = ReturnType<typeof useClient>
