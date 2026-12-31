<script setup lang="ts">
import type { Client } from '../useClient'
import { RefreshCw, Copy, ShieldCheck, Info, CircleCheck, CircleAlert, FolderOpen } from 'lucide-vue-next'
import { formatTime } from '../api'
import Button from '../components/Button.vue'

const props = defineProps<{ client: Client }>()
const {
  state,
  prefs,
  openLogs,
  exportDiag,
  copy,
  report,
  loadingDiag,
  diagnose,
} = props.client
</script>

<template>
  <section v-if="state && prefs" class="stack" data-view="diagnose">
    <div class="page-head">
      <h1>网络诊断</h1>
      <Button size="sm" variant="primary" :disabled="loadingDiag" @click="diagnose"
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
          <p class="caption">{{ loadingDiag ? '正在检查…' : report?.connectivity ? '检测于 ' + formatTime(report.connectivity.checkedAt) : '不会修改系统配置' }}</p>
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
    </article>
  </section>
</template>
