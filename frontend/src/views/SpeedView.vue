<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { ArrowDown, ArrowUp, Clock3, Gauge, Square, RefreshCw } from 'lucide-vue-next'
import Button from '../components/Button.vue'
import { api, formatTime, type Measurement, type SpeedTarget } from '../api'
import type { Client } from '../useClient'

const props = defineProps<{ client: Client }>()
const { state, busy, online, run } = props.client
const speed = computed(() => state.value?.speed)
const selected = ref<SpeedTarget>('cernet')
const rows = computed(() => speed.value?.history ?? [])
const phases = [
  { key: 'preparing', name: '准备' },
  { key: 'latency', name: '延迟' },
  { key: 'download', name: '下载' },
  { key: 'upload', name: '上传' },
]
const step = computed(() => phases.findIndex((p) => p.key === speed.value?.stage))
const running = computed(() => step.value >= 0)
const live = computed(() => (running.value ? speed.value?.live ?? null : null))

watch(
  () => [running.value, speed.value?.target] as const,
  ([isRunning, activeTarget]) => {
    if (isRunning && activeTarget) selected.value = activeTarget
  },
  { immediate: true },
)

const targetOf = (m?: Measurement): SpeedTarget => m?.target ?? 'cloudflare'
const sameTargetRows = computed(() => rows.value.filter((r) => targetOf(r) === selected.value))
const latest = computed(() => sameTargetRows.value[0])

const targetMeta: Record<SpeedTarget, { label: string; short: string; desc: string }> = {
  campus: {
    label: '校内',
    short: '校内',
    desc: '吉大校内局域网（speedtest.jlu.edu.cn），测宿舍网线与楼内千兆链路。',
  },
  cernet: {
    label: '教育网',
    short: '教育网',
    desc: 'CERNET 北京骨干节点（speedtest-bj-001.sec.edu.cn），贴近国内日常与 Speedtest 体验。',
  },
  cloudflare: {
    label: '国际',
    short: '国际',
    desc: 'Cloudflare 国际节点（speed.cloudflare.com），测教育网直连海外出口质量。',
  },
}

const headline = computed(() => {
  if (running.value) {
    const base = ['正在检查路由', '正在检测延迟', '正在测试下载', '正在测试上传'][step.value]
    const pct = live.value?.progress ?? 0
    return step.value >= 1 && pct > 0 ? `${base} · ${pct}%` : base
  }
  if (speed.value?.stage === 'failed') return '未完成测速'
  if (speed.value?.stage === 'cancelled') return '已取消测速'
  return latest.value ? `${targetMeta[selected.value].label} · 最近结果` : '准备就绪'
})

const shownDownload = computed(() => (running.value ? live.value?.download : latest.value?.download))
const shownUpload = computed(() => (running.value ? live.value?.upload : latest.value?.upload))
const shownLatency = computed(() => (running.value ? live.value?.latency : latest.value?.latency))
const shownJitter = computed(() => (running.value ? live.value?.jitter : latest.value?.jitter))
const shownLoss = computed(() => (running.value ? live.value?.loss : latest.value?.loss))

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
  return key === 'download' ? shownDownload.value : shownUpload.value
}
function channelActive(key: 'download' | 'upload') {
  return running.value && speed.value?.stage === key
}
function change(key: 'download' | 'upload') {
  const cur = latest.value?.[key]
  const prev = sameTargetRows.value[1]?.[key]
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
  const op = running.value ? 'speed_cancel' : `speed_start_${selected.value}`
  void run(() => api.action(op))
}
</script>

<template>
  <section class="stack" data-view="speed">
    <div class="page-head">
      <h1>网络测速</h1>
      <div class="node-switch" role="group" aria-label="测速节点">
        <button
          v-for="id in (['campus', 'cernet', 'cloudflare'] as const)"
          :key="id"
          type="button"
          :class="{ active: selected === id }"
          :disabled="running"
          @click="selected = id"
        >
          {{ targetMeta[id].label }}
        </button>
      </div>
    </div>
    <article class="card meter">
      <div class="row status-line" aria-live="polite">
        <RefreshCw v-if="running" class="spin" :size="15" />
        <Gauge v-else :size="17" />
        <b>{{ headline }}</b>
        <span v-if="latest && !running" class="ml-auto">{{ formatTime(latest.at) }}</span>
      </div>
      <div class="phases">
        <div
          v-for="(phase, i) in phases"
          :key="phase.key"
          class="phase-bar"
          :title="phase.name"
        >
          <i
            :class="{ done: i < step || speed?.stage === 'complete', testing: i === step }"
            :style="
              i === step
                ? { width: Math.max(12, live?.progress ?? 12) + '%' }
                : i < step || speed?.stage === 'complete'
                  ? { width: '100%' }
                  : { width: '0%' }
            "
          />
        </div>
      </div>
      <div class="speeds">
        <div v-for="c in channels" :key="c.key" :class="{ live: channelActive(c.key) }">
          <div class="row"><component :is="c.icon" :size="14" />{{ c.name }} · Mbps</div>
          <strong>{{ display(channelValue(c.key)) }}</strong>
          <p v-if="channelValue(c.key) != null" class="mbs">{{ toMBs(channelValue(c.key)) }}</p>
          <p v-else class="mbs">&nbsp;</p>
          <p v-if="sameTargetRows.length > 1 && !running">{{ change(c.key) }}</p>
        </div>
      </div>
      <div v-if="running && curve.length > 1" class="spark-wrap" aria-hidden="true">
        <svg viewBox="0 0 280 36" preserveAspectRatio="none">
          <polygon :points="curveFill" :fill="curveStroke" fill-opacity="0.14" />
          <polyline
            :points="curvePoints"
            fill="none"
            :stroke="curveStroke"
            stroke-width="2"
            stroke-linejoin="round"
            stroke-linecap="round"
          />
        </svg>
      </div>
      <div class="quality">
        <span>延迟<b>{{ displayLatency(shownLatency) }}</b></span>
        <span>抖动<b>{{ display(shownJitter, ' ms') }}</b></span>
        <span>丢包率<b>{{ display(shownLoss, '%') }}</b></span>
      </div>
      <p class="caption notice" v-if="state?.demo">
        仅演示{{ targetMeta[selected].label }}测速流程，不消耗网络流量。
      </p>
      <p class="caption notice" v-else>{{ targetMeta[selected].desc }}</p>
      <Button
        :variant="running ? 'outline' : 'primary'"
        :disabled="busy || (!online && !running)"
        @click="toggle"
      >
        <Square v-if="running" :size="13" /><Gauge v-else :size="16" />
        {{ running ? '取消测速' : latest ? '重新测速' : '开始测速' }}
      </Button>
      <p v-if="speed?.error" class="warn caption" role="alert">{{ speed.error }}</p>
      <p v-else-if="!online" class="caption">校园网恢复连接后可测速。</p>
      <p v-else-if="latest && latest.latency == null && !running" class="caption">
        未收到 ICMP 回应，无法判断延迟和丢包率。
      </p>
    </article>
    <article class="card pad records">
      <div class="row">
        <Clock3 :size="15" />
        <h3>测速记录</h3>
        <span class="caption ml-auto">本机最近 10 次</span>
      </div>
      <p v-if="!rows.length" class="caption">完成两次同节点测速后，可对比上下行速度。</p>
      <template v-else>
        <div class="record labels">
          <span>时间 / 节点</span><span>下载 Mbps</span><span>上传 Mbps</span><span>延迟</span>
        </div>
        <div
          v-for="(r, i) in rows"
          :key="i"
          class="record"
          :title="
            targetMeta[targetOf(r)].label +
            ' · 抖动 ' +
            display(r.jitter, ' ms') +
            ' · 丢包率 ' +
            display(r.loss, '%')
          "
        >
          <span class="rec-time">
            {{ formatTime(r.at).slice(6, -3) }}
            <em class="node-tag" :class="targetOf(r)">{{ targetMeta[targetOf(r)].short }}</em>
          </span>
          <span>{{ display(r.download) }}</span>
          <span>{{ display(r.upload) }}</span>
          <span>{{ displayLatency(r.latency) }}</span>
        </div>
      </template>
    </article>
  </section>
</template>

<style scoped>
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
  padding: 17px;
  background: linear-gradient(150deg, var(--tint), var(--surface) 54%);
}
.status-line { color: var(--primary); font-size: 13px }
.status-line span, .speeds p { font-size: 11px; color: var(--muted) }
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
