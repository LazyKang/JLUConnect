<script setup lang="ts">
import type { Client } from '../useClient'
import { computed, defineAsyncComponent } from 'vue'
import { RefreshCw, Trash2 } from 'lucide-vue-next'
import { amount, duration, formatTime } from '../api'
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
  prompt,
} = props.client

const Plot = defineAsyncComponent(() => import('../components/Plot.vue'))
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
</script>

<template>
  <section v-if="state && prefs" class="stack" data-view="history">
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
</template>
