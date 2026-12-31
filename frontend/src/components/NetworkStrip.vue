<script setup lang="ts">
import { ChevronRight } from 'lucide-vue-next'
import type { CheckState, Connectivity } from '../api'

defineProps<{ health?: Connectivity }>()
defineEmits<{ open: [] }>()
const checks = [
  ['campus', '校内'],
  ['internet', '外网'],
  ['dns', 'DNS'],
  ['ipv6', 'IPv6'],
] as const
const labels: Record<CheckState, string> = {
  ok: '正常',
  unavailable: '无地址',
  timeout: '超时',
  intercepted: '响应异常',
  dnsFailed: '解析失败',
  unreachable: '待核实',
}
</script>

<template>
  <button class="card network-strip" @click="$emit('open')" title="打开网络诊断">
    <span v-for="[key, name] in checks" :key="key" :data-check="health?.[key]">
      <i />{{ name }}
      <small>{{ health ? labels[health[key]] : '检测中' }}</small>
    </span>
    <ChevronRight :size="15" />
  </button>
</template>

<style scoped>
.network-strip {
  display: grid;
  grid-template-columns: repeat(4, 1fr) 16px;
  text-align: center;
  align-items: center;
  padding: 7px 7px 7px 2px;
  color: var(--muted);
  font-size: 11px;
  cursor: pointer;
}
.network-strip:hover { border-color: var(--primary) }
span { color: var(--ink); font-weight: 600; line-height: 1.45 }
span + span { border-left: 1px solid var(--line) }
small { display: block; font-size: 10px; font-weight: 400; color: var(--muted) }
i { display: inline-block; width: 6px; height: 6px; background: var(--muted); border-radius: 50%; margin: 0 5px 1px 0 }
[data-check] i { background: var(--gold) }
[data-check="ok"] i { background: var(--green) }
[data-check="unavailable"] i { background: var(--muted) }
</style>
