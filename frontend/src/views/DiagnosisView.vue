<script setup lang="ts">
import type { Client } from '../useClient'
import {
  RefreshCw,
  Copy,
  ShieldCheck,
  Info,
  CircleCheck,
  CircleAlert,
  FolderOpen,
  Wrench,
  Wifi,
} from 'lucide-vue-next'
import { formatTime } from '../api'
import Button from '../components/Button.vue'

const props = defineProps<{ client: Client }>()
const {
  state,
  prefs,
  busy,
  openLogs,
  exportDiag,
  copy,
  report,
  loadingDiag,
  diagnose,
  repairNetwork,
  wifiPortal,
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
    <article v-if="state.wireless?.kind === 'jlu_wifi'" class="card pad">
      <div class="row">
        <Wifi :size="16" style="color: var(--primary)" />
        <span>当前检测到校园无线 <b>{{ state.wireless.ssid }}</b></span>
        <Button size="sm" variant="primary" class="ml-auto" @click="wifiPortal">网页认证</Button>
      </div>
    </article>
    <article class="card pad">
      <div class="row card-title">
        <Wrench :size="16" />
        <h3>一键修复</h3>
        <span class="caption ml-auto">点击才执行</span>
      </div>
      <div v-if="report?.proxyDead" class="banner" style="margin-bottom: 10px">
        <CircleAlert /><span>检测到失效系统代理，建议点击下方「关闭代理」恢复上网</span>
      </div>
      <div class="repair-grid">
        <Button size="sm" :disabled="busy" @click="repairNetwork('flush_dns')">刷新 DNS</Button>
        <Button size="sm" :disabled="busy" @click="repairNetwork('renew_dhcp')">续约 DHCP</Button>
        <Button
          size="sm"
          :variant="report?.proxyDead ? 'primary' : 'outline'"
          :disabled="busy || (!state.demo && !report?.proxyEnabled && !report?.proxyDead)"
          @click="repairNetwork('disable_proxy')"
          >{{ report?.proxyDead ? '关闭失效代理' : '关闭代理' }}</Button
        >
        <Button size="sm" variant="ghost" :disabled="busy" @click="repairNetwork('open_network_settings')"
          >网络设置</Button
        >
      </div>
    </article>
    <article class="card pad">
      <div class="row diagnose-top">
        <div class="metric-icon blue"><ShieldCheck :size="20" /></div>
        <div>
          <h3>本地与外网检查</h3>
          <p class="caption">
            {{
              loadingDiag
                ? '正在检查…'
                : report?.connectivity
                  ? '检测于 ' + formatTime(report.connectivity.checkedAt)
                  : '不会修改系统配置'
            }}
          </p>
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

<style scoped>
.repair-grid {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 8px;
}
.repair-grid .btn {
  width: 100%;
  justify-content: center;
}
</style>
