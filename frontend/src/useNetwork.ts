import { onMounted, onUnmounted, ref, shallowRef, watch, type Ref } from 'vue'
import { api, type Connectivity, type Diagnosis, type Snapshot } from './api'

// Automatic checks are limited to the open dashboard. Manual diagnostics also work before login.
export function useNetwork(state: Ref<Snapshot | undefined>, tell: (message: unknown) => void) {
  const health = shallowRef<Connectivity>()
  const report = shallowRef<Diagnosis>()
  const loadingDiag = ref(false)
  let revision = 0
  let timer = 0

  async function refreshNetwork() {
    if (document.hidden || state.value?.status !== 'online' || loadingDiag.value) return
    const ticket = ++revision
    try {
      const result = await api.action<Connectivity>('connectivity')
      if (revision === ticket) health.value = result
    } catch {
      if (revision === ticket) health.value = undefined
    }
  }
  async function diagnose() {
    const ticket = ++revision
    loadingDiag.value = true
    try {
      const result = await api.action<Diagnosis>('doctor')
      if (ticket !== revision) return
      report.value = result
      if (result.connectivity) health.value = result.connectivity
    } catch (e) {
      if (ticket === revision) tell(e)
    } finally {
      if (ticket === revision) loadingDiag.value = false
    }
  }
  watch(
    [
      () => state.value?.status,
      () => state.value?.connectedAt,
      () => state.value?.selected?.id,
      () => state.value?.selected?.ip,
      () => state.value?.selected?.ipv6,
    ],
    () => {
      revision++
      loadingDiag.value = false
      report.value = undefined
      health.value = undefined
      void refreshNetwork()
    },
  )
  function onVisible() {
    if (!health.value || Date.now() / 1000 - health.value.checkedAt >= 120) void refreshNetwork()
  }
  onMounted(() => {
    timer = window.setInterval(refreshNetwork, 120_000)
    document.addEventListener('visibilitychange', onVisible)
  })
  onUnmounted(() => {
    revision++
    clearInterval(timer)
    document.removeEventListener('visibilitychange', onVisible)
  })
  return { health, report, loadingDiag, diagnose }
}
