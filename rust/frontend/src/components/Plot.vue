<script setup lang="ts">
import { ref, onMounted, onUnmounted, watch } from 'vue'
import { init, use, type ECharts, graphic } from 'echarts/core'
import { LineChart, BarChart } from 'echarts/charts'
import { GridComponent, TooltipComponent } from 'echarts/components'
import { CanvasRenderer } from 'echarts/renderers'
use([LineChart, BarChart, GridComponent, TooltipComponent, CanvasRenderer])
const props = defineProps<{
  x: string[]
  series: (number | null)[][]
  labels: string[]
  unit: string
  bar?: boolean
  colors?: string[]
  dark: boolean
  accent: string
}>()
const host = ref<HTMLElement>()
let chart: ECharts | undefined
let observer: ResizeObserver | undefined
let lastSignature = ''
function draw() {
  if (!host.value || !chart) return
  const signature = `${!!props.bar}|${props.dark}|${props.accent}|${props.unit}|${props.series.length}`
  const structuralChanged = signature !== lastSignature
  lastSignature = signature
  const primary = getComputedStyle(host.value).getPropertyValue('--primary').trim()
  const colors = [primary, props.accent === 'teal' ? '#e7a445' : '#15b69c']
  const text = props.dark ? '#aebed4' : '#73869e'
  const lines = props.dark ? '#314255' : '#e6edf6'
  const n = props.x.length
  chart.setOption(
    {
      animation: false,
      grid: { left: 4, right: 10, bottom: 4, top: 10, containLabel: true },
      tooltip: {
        trigger: 'axis',
        confine: true,
        renderMode: 'richText',
        padding: 10,
        textStyle: { fontSize: 12 },
        valueFormatter: (v: number | null) => (v == null ? '—' : v.toFixed(2) + ' ' + props.unit),
      },
      xAxis: {
        type: 'category',
        data: props.x,
        boundaryGap: !!props.bar,
        axisTick: { show: false },
        axisLine: { show: false },
        axisLabel: {
          color: text,
          fontSize: 11,
          margin: 9,
          interval: props.bar ? (n === 24 ? 3 : 0) : (i: number) => i % 15 === 0 || i === n - 1,
        },
      },
      yAxis: {
        type: 'value',
        min: 0,
        minInterval: props.unit === 'KB/s' ? 1 : 0.01,
        splitNumber: 3,
        max: (v: { max: number }) =>
          props.unit === 'KB/s'
            ? v.max < 8
              ? 10
              : undefined
            : v.max < 0.05
              ? 0.06
              : undefined,
        splitLine: { lineStyle: { type: 'dashed', color: lines } },
        axisLabel: {
          color: text,
          fontSize: 11,
          formatter: (v: number) => Number(v.toFixed(2)) + ' ' + props.unit,
        },
      },
      series: props.series.map((data, i) => ({
        name: props.labels[i],
        data,
        type: props.bar ? 'bar' : 'line',
        symbol: 'none',
        smooth: 0.32,
        barMaxWidth: 23,
        itemStyle: {
          color: props.colors ? (e: { dataIndex: number }) => props.colors![e.dataIndex] : colors[i],
          borderRadius: [4, 4, 0, 0],
        },
        lineStyle: { width: 2.4, color: colors[i] },
        areaStyle: props.bar
          ? undefined
          : {
              color: new graphic.LinearGradient(0, 0, 0, 1, [
                { offset: 0, color: colors[i] + '50' },
                { offset: 1, color: colors[i] + '02' },
              ]),
            },
      })),
    },
    structuralChanged,
  )
}
onMounted(() => {
  chart = init(host.value!)
  observer = new ResizeObserver(() => chart?.resize())
  observer.observe(host.value!)
  draw()
})
watch(() => [props.x, props.series, props.dark, props.accent, props.unit], draw, { flush: 'post' })
onUnmounted(() => {
  observer?.disconnect()
  chart?.dispose()
})
</script>
<template><div class="plot" ref="host" role="img" :aria-label="labels.join('、') + '曲线'" /></template>
