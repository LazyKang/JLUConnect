<script setup lang="ts">
import type { Client } from '../useClient'
import { computed, defineAsyncComponent, ref } from 'vue'
import { RefreshCw, Trash2, Download } from 'lucide-vue-next'
import { amount, duration, formatTime, type DaySummary } from '../api'
import Button from '../components/Button.vue'

const props = defineProps<{ client: Client }>()
const {
  state,
  prefs,
  history,
  monthTotal,
  quotaPercent,
  dark,
  refreshHistory,
  exportCsv,
  prompt,
} = props.client

const Plot = defineAsyncComponent(() => import('../components/Plot.vue'))
const range = ref<'today' | 'week' | 'month'>('week')
const daily = computed(() => history.value?.days ?? [])
const days30 = computed<DaySummary[]>(() => {
  if (history.value?.days30?.length) return history.value.days30
  return daily.value.map((d) => ({ ...d, onlineSecs: 0, drops: 0 }))
})
const chartDays = computed(() => {
  if (range.value === 'today') return days30.value.slice(-1)
  if (range.value === 'month') return days30.value
  return daily.value
})
const dailyPeak = computed(() =>
  Math.max(0, ...chartDays.value.map((d) => Math.max(d.rx, d.tx))),
)
const dailyUnit = computed(() => (dailyPeak.value >= 1073741824 ? 'GB' : 'MB'))
const dailyDiv = computed(() => (dailyUnit.value === 'GB' ? 1073741824 : 1048576))
const dailySeries = computed(() => {
  const div = dailyDiv.value
  return [chartDays.value.map((d) => d.rx / div), chartDays.value.map((d) => d.tx / div)]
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
function calTone(d: DaySummary) {
  if (d.drops > 0) return 'warn'
  if (d.onlineSecs > 0 || d.rx + d.tx > 0) return 'ok'
  return 'idle'
}
</script>

<template>
  <section v-if="state && prefs" class="stack" data-view="history">
    <div class="page-head">
      <h1>流量与历史</h1>
      <div class="actions">
        <Button size="sm" variant="ghost" @click="exportCsv"><Download :size="13" />CSV</Button>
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
        <div class="sub">掉线 {{ history?.weekDrops ?? 0 }} 次</div>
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
          :title="24 - i + ' 小时前 · 成功 ' + s.received + ' · 超时 ' + s.missed"
        ></span>
      </div>
      <div class="row spread sub">
        <span>24h 前</span><span>橙色表示有超时</span><span>现在</span>
      </div>
    </article>
    <article class="card pad">
      <div class="row card-title">
        <h3>流量统计</h3>
        <div class="range-tabs ml-auto" role="group" aria-label="统计范围">
          <button type="button" :class="{ active: range === 'today' }" @click="range = 'today'">日</button>
          <button type="button" :class="{ active: range === 'week' }" @click="range = 'week'">7 日</button>
          <button type="button" :class="{ active: range === 'month' }" @click="range = 'month'">30 日</button>
        </div>
      </div>
      <div class="row spread" style="margin-bottom: 6px">
        <span class="caption">{{ range === 'today' ? '今日上下行' : range === 'week' ? '近 7 日统计' : '近 30 日统计' }}</span>
        <div class="legend"><i />下载<i />上传</div>
      </div>
      <Plot
        v-if="chartDays.length"
        :x="chartDays.map((d) => d.date.slice(5))"
        :series="dailySeries"
        :labels="['下载', '上传']"
        :unit="dailyUnit"
        bar
        :dark="dark"
        :accent="prefs.accent"
      />
    </article>
    <article v-if="days30.length" class="card pad">
      <div class="row card-title">
        <h3>近 30 日质量日历</h3>
        <span class="caption ml-auto">绿稳 · 橙有掉线</span>
      </div>
      <div class="cal-grid">
        <span
          v-for="d in days30"
          :key="d.date"
          class="cal-cell"
          :class="calTone(d)"
          :title="`${d.date} · 流量 ${amount(d.rx + d.tx)} · 在线 ${duration(d.onlineSecs)} · 掉线 ${d.drops} 次`"
        >{{ d.date.slice(8) }}</span>
      </div>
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
</template>

<style scoped>
.range-tabs {
  display: inline-flex;
  padding: 2px;
  border-radius: 7px;
  background: var(--bg);
  border: 1px solid var(--line);
  gap: 2px;
}
.range-tabs button {
  border: 0;
  background: transparent;
  color: var(--muted);
  font-size: 11px;
  font-weight: 600;
  padding: 2px 7px;
  border-radius: 5px;
  cursor: pointer;
}
.range-tabs button.active {
  background: var(--surface);
  color: var(--primary);
}
.cal-grid {
  display: grid;
  grid-template-columns: repeat(10, 1fr);
  gap: 5px;
}
.cal-cell {
  height: 24px;
  border-radius: 6px;
  display: flex;
  align-items: center;
  justify-content: center;
  font-size: 10px;
  font-weight: 600;
  background: var(--bg);
  color: var(--muted);
  border: 1px solid var(--line);
}
.cal-cell.ok {
  background: rgb(16 185 129 / 0.16);
  color: var(--green);
  border-color: rgb(16 185 129 / 0.35);
}
.cal-cell.warn {
  background: rgb(245 158 11 / 0.18);
  color: var(--gold);
  border-color: rgb(245 158 11 / 0.45);
}
</style>
