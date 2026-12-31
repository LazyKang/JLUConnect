<script setup lang="ts">
import { CircleUserRound, Trash2 } from 'lucide-vue-next'
import type { Snapshot } from '../api'
import Button from './Button.vue'

defineProps<{ state: Snapshot; active: boolean; busy: boolean }>()
defineEmits<{
  select: [id: string]
  remove: [id: string]
  clear: []
}>()
</script>

<template>
  <article class="card pad">
    <div class="row card-title">
      <CircleUserRound :size="17" />
      <h3>{{ state.demo ? '演示账号' : '已保存账号' }}</h3>
      <Button
        v-if="!state.demo && state.accounts?.length"
        class="ml-auto"
        size="sm"
        variant="danger"
        :disabled="active || busy"
        @click="$emit('clear')"
        >全部清除</Button
      >
    </div>
    <p class="caption explain">
      {{
        state.demo
          ? '演示模式不会保存真实凭据'
          : !state.accounts?.length
            ? '登录时勾选记住密码，即可在这里管理账号'
            : active
              ? '更改默认账号会在下次登录时生效。断开后可移除当前账号。'
              : '默认账号用于下次登录。移除默认账号后会关闭自动登录。'
      }}
    </p>
    <div v-if="!state.demo" class="account-list">
      <div v-for="acc in state.accounts" :key="acc.id" class="account-item">
        <div class="account-name">
          <b>{{ acc.label ? acc.label + ' · ' + acc.hint : acc.hint }}</b>
          <span v-if="acc.id === state.activeAccountId" class="ipv6-pill on">默认</span>
          <span v-if="acc.id === state.sessionAccountId && active" class="ipv6-pill on">当前</span>
        </div>
        <div class="actions">
          <Button
            v-if="acc.id !== state.activeAccountId"
            size="sm"
            variant="ghost"
            :disabled="busy"
            @click="$emit('select', acc.id)"
            >设为默认</Button
          >
          <Button
            size="sm"
            variant="danger"
            :aria-label="'移除账号 ' + acc.hint"
            :disabled="busy || (active && acc.id === state.sessionAccountId)"
            @click="$emit('remove', acc.id)"
          >
            <Trash2 :size="13" />移除
          </Button>
        </div>
      </div>
    </div>
  </article>
</template>
