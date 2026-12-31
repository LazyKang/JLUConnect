<script setup lang="ts">
import type { Client } from '../useClient'
import { computed, defineAsyncComponent } from 'vue'
import { ArrowDown, ArrowUp, CirclePower, Clock3, EthernetPort, Gauge } from 'lucide-vue-next'
import { bytes, amount, formatMinutes, type Snapshot } from '../api'
import Campus from '../components/Campus.vue'
import Button from '../components/Button.vue'
import NetworkStrip from '../components/NetworkStrip.vue'

const props = defineProps<{ client: Client }>()
const {
  page,
  state,
  prefs,
  selected,
  online,
  statusName,
  link,
  billing,
  gwUsage,
  balanceSource,
  balanceLabel,
  alertBadge,
  monthBadgeBytes,
  dark,
  now,
  elapsed,
  retryText,
  connect,
  simulate,
  busy,
  health,
} = props.client

const Plot = defineAsyncComponent(() => import('../components/Plot.vue'))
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
</script>

<template>
  <section v-if="state && prefs" class="stack" data-view="home">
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

    <NetworkStrip v-if="online" :health="health" @open="page = 'diagnose'" />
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
        <span class="caption">{{ gwUsage ? (billing?.gatewayStale ? '上次校方流量' : '校方已用流量') : '本月累计' }}</span>
        <strong>{{
          gwUsage ? amount(gwUsage.usedFlowKb * 1024) : amount(monthBadgeBytes)
        }}</strong>
        <span class="sub">{{
          gwUsage ? formatMinutes(gwUsage.usedMinutes) : '查看历史曲线 →'
        }}</span>
      </button>
      <button class="card glance" @click="page = 'account'">
        <div class="row">
          <span class="caption">{{ balanceSource }}</span>
          <span class="billing-badge" :class="alertBadge.cls">{{ alertBadge.text }}</span>
        </div>
        <strong>{{ balanceLabel }}</strong>
        <span class="sub">{{
          billing?.stale ? '请重新校准 →' : billing?.paidThrough ? '预计至 ' + billing.paidThrough : billing?.alert === 'arrears' ? '查看账户 →' : '导入营业厅余额 →'
        }}</span>
      </button>
    </div>

    <div v-if="state.demo" class="row demo-control">
      <span>离线模拟</span>
      <button :disabled="!online" @click="simulate('timeout')">模拟超时</button>
      <button :disabled="!online" @click="simulate('kick')">模拟顶号</button>
    </div>
  </section>
</template>
