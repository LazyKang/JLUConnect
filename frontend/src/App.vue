<script setup lang="ts">
import { useClient } from './useClient'
import LoginView from './views/LoginView.vue'
import HomeView from './views/HomeView.vue'
import HistoryView from './views/HistoryView.vue'
import SpeedView from './views/SpeedView.vue'
import DiagnosisView from './views/DiagnosisView.vue'
import AccountView from './views/AccountView.vue'
import SettingsView from './views/SettingsView.vue'
import { Minus, X, Moon, Sun, AlertCircle, Bell } from 'lucide-vue-next'
import { api } from './api'
import Button from './components/Button.vue'

const client = useClient()
const {
  views,
  page,
  state,
  prefs,
  showDashboard,
  removeHint,
  toast,
  billing,
  accountAlertDot,
  dialog,
  dark,
  toggleTheme,
  dockRight,
  portal,
  wifiPortal,
  confirmAction,
  loadError,
  pending,
} = client
</script>

<template>
  <div id="desktop" :data-accent="prefs?.accent" :class="{ dark, compact: prefs?.compact }">
    <header class="titlebar" data-tauri-drag-region @dblclick.self="dockRight">
      <div class="tb-brand" data-tauri-drag-region>
        <svg width="20" height="20" viewBox="0 0 40 40" aria-hidden="true">
          <rect width="40" height="40" rx="11" fill="var(--primary)" />
          <path
            d="M12 12h14v9.5a7.5 7.5 0 0 1-15 0"
            stroke="#fff"
            stroke-width="4.2"
            fill="none"
            stroke-linecap="round"
          />
          <path d="M14 17h6" stroke="#8ef4ef" stroke-width="3.2" stroke-linecap="round" />
        </svg>
        <span>吉连</span>
        <span v-if="state?.demo" class="tb-pill">演示</span>
      </div>
      <div class="tb-controls">
        <button
          v-if="prefs"
          :title="dark ? '切换到浅色' : '切换到深色'"
          @click="toggleTheme"
        >
          <Sun v-if="dark" :size="14" /><Moon v-else :size="14" />
        </button>
        <button title="最小化" @click="api.window().minimize()"><Minus :size="14" /></button>
        <button title="关闭到托盘" class="close" @click="api.window().close()">
          <X :size="15" />
        </button>
      </div>
    </header>

    <template v-if="state && prefs">
      <main v-if="!showDashboard" ref="main" class="gate-main">
        <LoginView :client="client" />
      </main>

      <template v-else>
        <main ref="main" class="dash-main">
          <div class="content">
            <div v-if="state.storageWarning" class="banner">
              <AlertCircle /><span>本地数据或凭据保存失败，请检查目录权限。</span>
            </div>
            <div v-if="state.reminderDue && page !== 'account'" class="banner">
              <Bell /><span>已到续费提醒日期</span>
              <button @click="page = 'account'">查看</button>
            </div>
            <div v-if="state.quotaDue && page !== 'history'" class="banner">
              <AlertCircle /><span>本月流量已达 {{ prefs.quotaGb }} GB 预警</span>
              <button @click="page = 'history'">查看</button>
            </div>
            <div
              v-if="!billing?.stale && ['zero', 'arrears'].includes(billing?.alert ?? '') && page !== 'account'"
              class="banner"
            >
              <AlertCircle /><span>预计余额不足，请及时续费</span>
              <button @click="page = 'account'">查看</button>
            </div>
            <div v-if="billing?.macMismatch && page !== 'account'" class="banner">
              <AlertCircle /><span>有线 MAC 与营业厅登记不一致</span>
              <button @click="portal">营业厅</button>
            </div>
            <div v-if="state.wireless?.kind === 'jlu_wifi' && state.status !== 'online'" class="banner">
              <AlertCircle /><span>已连接校园无线 {{ state.wireless.ssid }}</span>
              <button @click="wifiPortal">网页认证</button>
            </div>

            <HomeView v-if="page === 'home'" :client="client" />

            <HistoryView v-else-if="page === 'history'" :client="client" />
            <SpeedView v-else-if="page === 'speed'" :client="client" />

            <DiagnosisView v-else-if="page === 'diagnose'" :client="client" />

            <AccountView v-else-if="page === 'account'" :client="client" />

            <SettingsView v-else :client="client" />
          </div>
        </main>

        <nav class="tabbar" aria-label="主导航">
          <button
            v-for="v in views"
            :key="v.id"
            :class="{ selected: page === v.id }"
            @click="page = v.id"
            :aria-current="page === v.id ? 'page' : undefined"
          >
            <span class="tab-icon">
              <component :is="v.icon" :size="18" />
              <i v-if="v.id === 'account' && accountAlertDot" class="due-dot" />
            </span>
            <span>{{ v.name }}</span>
          </button>
        </nav>
      </template>
    </template>
    <div v-else class="startup">{{ loadError || '正在读取会话…' }}</div>

    <Transition
      ><div v-if="toast" class="toast" role="status">{{ toast }}</div></Transition
    >
    <dialog ref="dialog">
      <h3>{{ pending === 'clear' ? '清空本地历史？' : pending === 'remove' ? '移除账号 ' + removeHint + '？' : '清除全部账号？' }}</h3>
      <p>
        {{
          pending === 'clear'
            ? '将清空历史流量、测速、心跳质量和连接事件，保留本次运行累计。此操作无法撤销。'
            : pending === 'remove'
              ? '将移除该账号的本机凭据、计费资料和提醒。校方账号不受影响。'
              : '将移除本版全部账号的本机凭据、计费资料和提醒，并关闭自动登录。'
        }}
      </p>
      <div class="row justify-end">
        <Button @click="dialog?.close()">取消</Button
        ><Button variant="danger" @click="confirmAction">确认清除</Button>
      </div>
    </dialog>
  </div>
</template>
