<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { ArrowDown, ArrowUp, Clock3, Gauge, Square, RefreshCw } from 'lucide-vue-next'
import Button from '../components/Button.vue'
import { api, formatTime, type Measurement, type SpeedTarget, type SpeedFamily } from '../api'
import type { Client } from '../useClient'

const props = defineProps<{ client: Client }>()
const { state, busy, online, run } = props.client
const speed = computed(() => state.value?.speed)
const rows = computed(() => speed.value?.history ?? [])
const targets = {
  auto: { label: '自动', desc: '从教育网和 Cloudflare 中选先响应的节点' },
  campus: { label: '校内', desc: '吉大校内 · speedtest.jlu.edu.cn' },
  cernet: { label: '教育网', desc: '北京 · speedtest-bj-001.sec.edu.cn' },
  cloudflare: { label: '国际', desc: 'Cloudflare · speed.cloudflare.com' },
}
const selected = ref<SpeedTarget | 'auto'>(speed.value?.options?.target ?? 'auto')
const family = ref<SpeedFamily>(speed.value?.options?.family ?? 'ipv4')
const pinned = ref<Measurement>()
const page = ref<HTMLElement>()
const phases = [
  { key: 'preparing', name: '准备' },
  { key: 'latency', name: '延迟' },
  { key: 'download', name: '下载' },
  { key: 'upload', name: '上传' },
]
const step = computed(() => phases.findIndex((p) => p.key === speed.value?.stage))
const running = computed(() => step.value >= 0)
const live = computed(() => running.value ? speed.value?.live : null)
const unavailable = computed(() => family.value === 'ipv6' && !state.value?.demo && !state.value?.selected?.ipv6)
const targetOf = (m: Measurement): SpeedTarget => m.target ?? 'cloudflare'
const ipLabel = (m: Measurement) => m.details?.family === 'ipv6' ? 'IPv6' : 'IPv4'
const matches = computed(() => {
  const o = speed.value?.options
  return o && (o.target ?? 'auto') === selected.value && o.family === family.value
})
watch(running, (active) => {
  const opts = speed.value?.options
  if (active && opts) {
    selected.value = opts.target ?? 'auto'
    family.value = opts.family
    pinned.value = undefined
  }
}, { immediate: true })
const latest = computed(() => {
  const record = pinned.value
  if (record && rows.value.some((r) => r.at === record.at)) return record
  return rows.value.find((r) =>
    (selected.value === 'auto' ? r.details?.automatic : targetOf(r) === selected.value)
    && (r.details?.family ?? 'ipv4') === family.value)
})
const comparable = (r: Measurement) =>
  !!r.details && (!r.details.legacyProfile || r.details.legacyProfile === 'standard')
const previous = computed(() => {
  const last = latest.value
  if (!last || !comparable(last)) return
  return rows.value.find((r) => r.at < last.at && targetOf(r) === targetOf(last)
    && r.details?.family === last.details?.family && comparable(r))
})
const actual = computed(() => running.value ? live.value?.resolved : latest.value && targetOf(latest.value))
const details = computed(() => running.value ? live.value?.details : latest.value?.details)
const result = computed(() => running.value ? live.value : latest.value)
const link = computed(() => details.value?.linkMbps || state.value?.selected?.speed)
const failure = computed(() => !pinned.value && matches.value && speed.value?.stage === 'failed' ? speed.value.error : null)
const headline = computed(() => {
  if (running.value) {
    const base = [selected.value === 'auto' ? '正在选择校外节点' : '正在检查有线路由', '正在检测延迟', '正在测试下载', '正在测试上传'][step.value]
    const pct = live.value?.progress ?? 0
    return step.value >= 1 && pct > 0 ? base + ' · ' + pct + '%' : base
  }
  if (latest.value) return targets[targetOf(latest.value)].label + ' · ' +
    (pinned.value ? '历史结果' : comparable(latest.value) ? '最近结果' : '旧版结果')
  if (failure.value) return '未完成测速'
  if (matches.value && speed.value?.stage === 'cancelled') return '已取消测速'
  return '准备就绪'
})
function inspect(r: Measurement) {
  if (running.value) return
  selected.value = targetOf(r)
  family.value = r.details?.family ?? 'ipv4'
  pinned.value = r
  page.value?.closest('main')?.scrollTo({ top: 0 })
}
const curve = computed(() => live.value?.curve ?? [])
const curvePoints = computed(() => {
  const vals = curve.value
  if (vals.length < 2) return ''
  const max = Math.max(...vals, 1) * 1.1
  return vals
    .map((v, i) => {
      const x = (i / (vals.length - 1)) * 280
      const y = 34 - (v / max) * 28
      return `${x.toFixed(1)},${y.toFixed(1)}`
    })
    .join(' ')
})
const curveFill = computed(() =>
  curvePoints.value ? `0,36 ${curvePoints.value} 280,36` : '',
)
const curveStroke = computed(() =>
  speed.value?.stage === 'upload' ? 'var(--green)' : 'var(--primary)',
)

const channels = [
  { key: 'download', name: '下载', icon: ArrowDown },
  { key: 'upload', name: '上传', icon: ArrowUp },
] as const

function channelValue(key: 'download' | 'upload') {
  return result.value?.[key]
}
function change(key: 'download' | 'upload') {
  const cur = latest.value?.[key]
  const prev = previous.value?.[key]
  if (cur == null || !prev) return ''
  const delta = 100 * (cur / prev - 1)
  return '较上次 ' + (delta > 0 ? '+' : '') + delta.toFixed(1) + '%'
}
function display(n?: number | null, unit = '') {
  return n == null ? '—' : n.toFixed(1) + unit
}
function displayLatency(n?: number | null) {
  if (n == null) return '—'
  return n < 1 ? '<1 ms' : n.toFixed(1) + ' ms'
}
function toMBs(mbps?: number | null) {
  return mbps == null ? '' : '≈ ' + (mbps / 8).toFixed(1) + ' MB/s'
}
function toggle() {
  if (running.value) return void run(() => api.action('speed_cancel'))
  pinned.value = undefined
  void run(() => api.startSpeed({
    target: selected.value === 'auto' ? null : selected.value,
    family: family.value,
  }))
}
</script>

<template>
  <section ref="page" class="stack" data-view="speed">
    <div class="page-head">
      <h1>网络测速</h1>
      <div class="node-switch" role="group" aria-label="测速节点">
        <button v-for="(t, id) in targets" :key="id" type="button"
          :aria-pressed="selected === id" :class="{ active: selected === id }"
          :disabled="running || busy" :title="t.desc" @click="selected = id; pinned = undefined">{{ t.label }}</button>
      </div>
    </div>
    <article class="card meter">
      <div class="meter-head">
        <div class="summary">
          <div class="row status-line" aria-live="polite">
            <RefreshCw v-if="running" class="spin" :size="15" />
            <Gauge v-else :size="17" />
            <b>{{ headline }}</b>
          </div>
          <span v-if="latest && !running" class="caption" :title="link ? '有线协商速率 ' + link + ' Mbps' : undefined">{{ formatTime(latest.at) }}</span>
          <span v-else-if="link" class="caption">有线 {{ link }} Mbps</span>
        </div>
        <div class="node-switch" role="group" aria-label="网络协议">
          <button v-for="id in (['ipv4', 'ipv6'] as const)" :key="id" type="button"
            :aria-pressed="family === id" :class="{ active: family === id }"
            :disabled="running || busy" @click="family = id; pinned = undefined">{{ id === 'ipv4' ? 'IPv4' : 'IPv6' }}</button>
        </div>
      </div>
      <div class="phases" v-if="running || latest">
        <div v-for="(p, i) in phases" :key="p.key" class="phase-bar" :title="p.name">
          <i :class="{ done: i < step || !running, testing: i === step }"
            :style="{ width: (!running || i < step ? 100 : i === step ? Math.max(12, live?.progress ?? 12) : 0) + '%' }" />
        </div>
      </div>
      <div class="speeds">
        <div v-for="c in channels" :key="c.key" :class="{ live: speed?.stage === c.key }">
          <div class="row"><component :is="c.icon" :size="14" />{{ c.name }} · Mbps</div>
          <strong>{{ display(channelValue(c.key)) }}</strong>
          <p class="mbs">{{ toMBs(channelValue(c.key)) || '　' }}</p>
          <p v-if="previous && !running">{{ change(c.key) }}</p>
        </div>
      </div>
      <div v-if="running && curve.length > 1" class="spark-wrap" aria-hidden="true">
        <svg viewBox="0 0 280 36" preserveAspectRatio="none">
          <polygon :points="curveFill" :fill="curveStroke" fill-opacity="0.14" />
          <polyline :points="curvePoints" :stroke="curveStroke" fill="none" stroke-width="2"
            stroke-linejoin="round" stroke-linecap="round" />
        </svg>
      </div>
      <div class="compare" v-if="details && (details.downloadStreams || details.uploadStreams)">
        <div title="同一采样时段网卡的全部流量，含后台应用和协议开销">
          <span>网卡总速率 · Mbps</span><b>↓ {{ display(details.nicDownload) }}</b><b>↑ {{ display(details.nicUpload) }}</b>
        </div>
        <div title="实际开启的并发数与用于计算结果的采样时长">
          <span>并发 · 采样</span>
          <span v-for="(n,i) in [details.downloadStreams, details.uploadStreams]" :key="i">
            {{ n ? n + ' 路 · ' + ((i ? details.uploadMs : details.downloadMs) / 1000).toFixed(1) + 's' : '—' }}
          </span>
        </div>
      </div>
      <div class="quality">
        <span>延迟<b>{{ displayLatency(result?.latency) }}</b></span>
        <span>抖动<b>{{ display(result?.jitter, ' ms') }}</b></span>
        <span>丢包率<b>{{ display(result?.loss, '%') }}</b></span>
      </div>
      <div class="caption notice">
        <p>{{ targets[actual ?? selected].desc }}</p>
        <p v-if="selected === 'auto' && actual && !running && !state?.demo">自动复测可能更换节点，点击历史记录可固定节点。</p>
        <p v-if="state?.demo">离线演示 · 使用模拟数据，不消耗网络流量</p>
        <p v-else>下载 / 上传阈值 640 / 320 MiB，另有传输开销</p>
      </div>
      <Button :variant="running ? 'outline' : 'primary'"
        :disabled="busy || ((!online || unavailable) && !running)" @click="toggle">
        <Square v-if="running" :size="13" /><Gauge v-else :size="16" />
        {{ running ? '取消测速' : pinned ? '按此节点复测' : latest ? '重新测速' : '开始测速' }}
      </Button>
      <p v-if="failure" class="warn caption" role="alert">{{ failure }}{{ latest ? '，上方保留此前结果。' : '' }}</p>
      <p v-else-if="!online" class="caption">校园网恢复连接后可测速。</p>
      <p v-else-if="unavailable && !running" class="caption">有线网卡缺少 IPv6 地址，请手动切换至 IPv4。</p>
      <p v-else-if="matches && speed?.stage === 'cancelled' && latest && !pinned" class="caption">已取消本次测速，保留此前结果。</p>
      <p v-else-if="latest && latest.latency == null && !running" class="caption">未收到 ICMP 回应，无法判断延迟和丢包。</p>
    </article>
    <article class="card pad records">
      <div class="row">
        <Clock3 :size="15" />
        <h3>测速记录</h3>
        <span class="caption ml-auto">本机最近 10 次</span>
      </div>
      <p v-if="!rows.length" class="caption">同一节点、同一协议的测速结果可以直接比较。</p>
      <template v-else>
        <div class="record labels">
          <span>点击查看详情</span><span>下载 Mbps</span><span>上传 Mbps</span><span>协议</span>
        </div>
        <button type="button" v-for="(r, i) in rows" :key="i" class="record"
          :disabled="running || busy" :class="{ pinned: pinned?.at === r.at }"
          @click="inspect(r)"
          :title="formatTime(r.at) + ' · ' + ipLabel(r) + ' · 延迟 ' + displayLatency(r.latency)">
          <span class="rec-time">{{ formatTime(r.at).slice(6, -3) }}
            <em class="node-tag" :class="targetOf(r)">{{ targets[targetOf(r)].label }}</em>
          </span>
          <span>{{ display(r.download) }}</span>
          <span>{{ display(r.upload) }}</span>
          <span>{{ ipLabel(r) }}</span>
        </button>
      </template>
    </article>
  </section>
</template>

<style scoped>
.meter-head { display:flex; justify-content:space-between; align-items:center; gap:6px; flex-wrap:wrap }
.summary { display:grid; gap:2px }
.summary .caption { font-variant-numeric:tabular-nums }
.compare { font-size:11px; font-variant-numeric:tabular-nums; color:var(--muted); margin:6px 0 }
.compare div { display:grid; grid-template-columns:1.4fr 1fr 1fr; text-align:right; line-height:1.8 }
.compare div > :first-child { text-align:left }
.compare b { color:var(--ink); font-weight:600 }
button.record { width:100%; background:none; border:0; border-top:1px solid var(--line); color:var(--ink); cursor:pointer }
button.record:enabled:hover, button.record.pinned { color:var(--primary); background:var(--tint) }
button.record:disabled { cursor:default }
.node-switch {
  display: inline-flex;
  padding: 2px;
  border-radius: 8px;
  background: var(--bg);
  border: 1px solid var(--line);
  gap: 2px;
}
.node-switch button {
  border: 0;
  background: transparent;
  color: var(--muted);
  font-size: 11px;
  font-weight: 600;
  padding: 4px 7px;
  border-radius: 6px;
  cursor: pointer;
  white-space: nowrap;
}
.node-switch button.active {
  background: var(--surface);
  color: var(--primary);
  box-shadow: 0 1px 2px rgb(0 0 0 / 0.08);
}
.node-switch button:disabled {
  opacity: 0.6;
  cursor: default;
}
.meter {
  padding: 14px 16px;
  background: linear-gradient(150deg, var(--tint), var(--surface) 54%);
}
.status-line { color: var(--primary); font-size: 13px }
.speeds p { font-size: 11px; color: var(--muted) }
.phases { display: flex; gap: 4px; margin-top: 12px }
.phase-bar { flex: 1; height: 4px; background: var(--line); border-radius: 2px; overflow: hidden }
.phase-bar i { display: block; height: 100%; border-radius: 2px; transition: width 0.18s linear }
.phase-bar .done { background: var(--green) }
.phase-bar .testing { background: var(--primary) }
.speeds, .quality { display: grid; text-align: center; grid-template-columns: 1fr 1fr; margin: 16px 0 12px }
.speeds .row { justify-content: center; gap: 4px; font-size: 12px; font-weight: 600; color: var(--primary) }
.speeds > div + div .row { color: var(--green) }
.speeds > div + div, .quality span + span { border-left: 1px solid var(--line) }
.speeds strong { display: block; font-size: 30px; line-height: 1.35; letter-spacing: -1px; font-variant-numeric: tabular-nums }
.speeds > div.live strong { color: var(--primary) }
.speeds > div + div.live strong { color: var(--green) }
.speeds .mbs { color: var(--ink); opacity: 0.72; font-weight: 500; font-variant-numeric: tabular-nums }
.spark-wrap { height: 36px; margin: -2px 0 10px; border-radius: 8px; background: var(--bg); padding: 2px 4px 0; overflow: hidden }
.spark-wrap svg { width: 100%; height: 100%; display: block }
.quality { grid-template-columns: repeat(3,1fr); margin: 10px 0 12px; padding: 10px 0; border-radius: 10px; background: var(--bg); font-size: 11px; color: var(--muted) }
.quality b { display: block; font-size: 13px; margin-top: 3px; color: var(--ink); font-variant-numeric: tabular-nums }
.notice { margin: 10px 0; text-align: center }
.meter .btn { width: 100%; height: 38px }
.meter .btn + p, .records p { margin-top: 10px }
.record { display: grid; grid-template-columns: 1.55fr 1fr 1fr 0.85fr; font-size: 12px; padding: 8px 0; border-top: 1px solid var(--line); text-align: right; align-items: center; font-variant-numeric: tabular-nums }
.record span:first-child { text-align: left }
.rec-time { display: inline-flex; align-items: center; gap: 4px; white-space: nowrap }
.node-tag { font-style: normal; font-size: 10px; font-weight: 600; padding: 1px 5px; border-radius: 4px; background: var(--tint); color: var(--primary) }
.node-tag.cernet { background: rgb(16 185 129 / 0.14); color: var(--green) }
.node-tag.cloudflare { background: var(--bg); color: var(--muted); border: 1px solid var(--line) }
.labels { margin-top: 8px; border: 0; color: var(--muted); font-size: 11px }
.records .row > svg { color: var(--primary) }
</style>
