<script setup lang="ts">
import type { Client } from '../useClient'
import { ChartNoAxesCombined, RefreshCw, ExternalLink, Bell } from 'lucide-vue-next'
import { api, amount, formatMinutes, formatTime } from '../api'
import AccountList from '../components/AccountList.vue'
import Button from '../components/Button.vue'

const props = defineProps<{ client: Client }>()
const {
  state,
  prefs,
  active,
  online,
  requestRemoval,
  billing,
  gwUsage,
  balanceSource,
  balanceLabel,
  alertBadge,
  tell,
  sync,
  run,
  save,
  portal,
  portalSync,
  wifiPortal,
  refreshGateway,
  selectAccount,
  prompt,
  resetAccountForm,
  busy,
  reminder,
  quotaGb,
  showCalibrate,
  portalPaste,
  calBalance,
  calMac,
} = props.client

async function importText(raw: string, view = state.value) {
  if (!view || !online.value) return tell('请先连接校园网')
  try {
    const res = await api.importPortal(view, raw)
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
  const view = state.value
  if (!view || !online.value) return tell('请先连接校园网')
  try {
    const text = await navigator.clipboard.readText()
    if (!online.value || state.value?.sessionAccountId !== view.sessionAccountId || state.value?.generation !== view.generation) {
      tell('连接已变化，请重新导入')
      return
    }
    if (!text.trim()) {
      showCalibrate.value = true
      tell('剪贴板为空，请先在营业厅「信息」页复制')
      return
    }
    await importText(text, view)
  } catch {
    showCalibrate.value = true
    tell('请直接粘贴到下方输入框')
  }
}
async function submitCalibration() {
  const bal = String(calBalance.value).trim()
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
  const view = state.value
  if (!view || !online.value) return tell('请先连接校园网')
  if (await run(() => api.saveBilling(view, balanceNum, mac || null), '已保存校准')) resetAccountForm()
}
async function clearBilling() {
  const view = state.value
  if (!view || !online.value) return tell('请先连接校园网')
  if (await run(() => api.saveBilling(view, null, null, true), '已清除本地校准')) resetAccountForm()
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
</script>

<template>
  <section v-if="state && prefs" class="stack" data-view="account">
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
            <span class="caption">{{ balanceSource }}</span>
            <span class="billing-badge" :class="alertBadge.cls">{{ alertBadge.text }}</span>
          </div>
          <strong class="billing-big">{{ balanceLabel }}</strong>
          <div class="sub">
            {{
              billing?.paidThrough
                ? '预计可用至 ' + billing.paidThrough + '（剩 ' + billing.remainingMonths + ' 月）'
                : billing?.alert === 'arrears' ? '请前往营业厅核实欠费情况' : '同步后按 20 元/月（2、7 月免费）估算'
            }}
          </div>
        </div>
      </div>
      <p v-if="billing?.syncedAt || billing?.syncedDate" class="caption sync-time">
        {{ billing.source === 'gateway' ? '网关更新' : '本地校准' }}
        {{ billing.syncedAt ? formatTime(billing.syncedAt) : billing.syncedDate }}
      </p>
      <p v-if="billing?.stale" class="caption warn">校准已过期，请重新导入余额或手动填写。</p>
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
      <p v-if="gwUsage && (billing?.source !== 'gateway' || billing.gatewayStale)" class="caption sync-time">
        {{ billing?.gatewayStale ? '网关记录已过期，最后更新' : '网关用量更新于' }}
        {{ formatTime(gwUsage.fetchedAt) }}
      </p>
      <div v-if="billing?.registeredMac" class="mac-check-row">
        <span>登记 MAC：<code>{{ billing.registeredMac }}</code></span>
        <span class="billing-badge" :class="billing.macMismatch ? 'warn' : 'ok'">{{
          billing.macMismatch ? '不一致' : '已匹配'
        }}</span>
      </div>
      <div class="row date quick-dates">
        <Button size="sm" variant="primary" :disabled="busy || !online" @click="portalSync"
          >内置同步</Button
        >
        <Button size="sm" @click="portal">营业厅<ExternalLink :size="12" /></Button>
        <Button size="sm" :disabled="busy || !online" @click="importFromClipboard">剪贴板导入</Button>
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
            :disabled="busy || !online || !portalPaste.trim()"
            @click="importText(portalPaste)"
            >识别导入</Button
          >
        </div>
        <div class="server-grid">
          <label class="caption">
            余额（元）
            <input v-model="calBalance" type="number" step="0.01" min="-1000" max="100000" placeholder="留空不变" />
          </label>
          <label class="caption">
            登记 MAC
            <input v-model="calMac" placeholder="AA:BB:CC:DD:EE:FF" />
          </label>
        </div>
        <div class="row date quick-dates">
          <Button size="sm" variant="primary" :disabled="busy || !online" @click="submitCalibration"
            >保存校准</Button
          >
          <Button
            v-if="billing?.syncedBalanceCents != null || billing?.registeredMac"
            size="sm"
            variant="ghost"
            :disabled="busy || !online"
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
</template>
