<script setup lang="ts">
import { cva } from 'class-variance-authority'
import { twMerge } from 'tailwind-merge'
import { clsx } from 'clsx'
const props = withDefaults(
  defineProps<{
    variant?: 'primary' | 'outline' | 'ghost' | 'danger' | 'light'
    size?: 'sm' | 'md'
    type?: 'button' | 'submit' | 'reset'
    class?: string
  }>(),
  { variant: 'outline', size: 'md', type: 'button' },
)
const styles = cva(
  'btn inline-flex shrink-0 items-center justify-center gap-2 transition-colors disabled:opacity-50 disabled:pointer-events-none',
  {
    variants: {
      variant: {
        primary: 'primary',
        outline: 'outline-btn',
        ghost: 'ghost',
        danger: 'danger',
        light: 'light',
      },
      size: { sm: 'small', md: 'regular' },
    },
  },
)
</script>
<template>
  <button :type="props.type" :class="twMerge(clsx(styles({ variant, size }), props.class))"><slot /></button>
</template>
