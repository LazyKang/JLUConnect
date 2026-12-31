<script setup lang="ts">
import { SwitchRoot, SwitchThumb } from 'reka-ui'
defineProps<{ value: boolean; disabled?: boolean; label: string }>()
defineEmits<{ change: [enabled: boolean] }>()
</script>
<template>
  <SwitchRoot
    class="toggle"
    :model-value="value"
    :disabled="disabled"
    :aria-label="label"
    @update:model-value="$emit('change', $event)"
  >
    <SwitchThumb class="thumb" />
  </SwitchRoot>
</template>
