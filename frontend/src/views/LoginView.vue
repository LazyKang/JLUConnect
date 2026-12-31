<script setup lang="ts">
import type { Client } from '../useClient'
import { version as appVersion } from '../../package.json'
import { Activity, CircleUserRound, Settings2, ArrowLeft, Check, RefreshCw, ChevronRight, CirclePower, AlertCircle, ShieldCheck, PlugZap, Eye, EyeOff, Info, EthernetPort, FlaskConical, CircleCheck, CircleAlert } from 'lucide-vue-next'
import Campus from '../components/Campus.vue'
import AccountList from '../components/AccountList.vue'
import Button from '../components/Button.vue'

const props = defineProps<{ client: Client }>()
const {
  state,
  prefs,
  selected,
  status,
  active,
  preLoginView,
  previewForm,
  statusName,
  link,
  user,
  savedAccounts,
  requestRemoval,
  usingSaved,
  themeModes,
  accents,
  retryText,
  save,
  cancelSwitch,
  connect,
  portal,
  wifiPortal,
  demo,
  selectAccount,
  saveServer,
  resetServer,
  prompt,
  openPreLogin,
  password,
  reveal,
  remember,
  switching,
  busy,
  serverIp,
  serverPort,
  report,
  loadingDiag,
  diagnose,
} = props.client
</script>

<template>
  <template v-if="state && prefs">
    <div v-if="preLoginView === 'login'" class="login-gate">
      <div class="gate-hero">
        <Campus class="gate-campus" />
        <div class="gate-logo-row">
          <svg width="42" height="42" viewBox="0 0 40 40" aria-hidden="true">
            <rect width="40" height="40" rx="12" fill="rgba(255,255,255,0.22)" />
            <path
              d="M12 12h14v9.5a7.5 7.5 0 0 1-15 0"
              stroke="#fff"
              stroke-width="4.1"
              fill="none"
              stroke-linecap="round"
            />
            <path d="M14 17h6" stroke="#8ef4ef" stroke-width="3.2" stroke-linecap="round" />
            <circle cx="31" cy="8" r="2.5" fill="#71eadb" />
          </svg>
          <div>
            <h1>吉连 · JLU Connect</h1>
            <p>吉林大学宿舍有线校园网</p>
          </div>
        </div>
        <div class="gate-status-row">
          <span class="signal" :class="{ on: active }"><span /></span>
          <span>{{
            state.legacyBusy ? '旧版吉连正在运行' : statusName + retryText
          }}</span>
        </div>
      </div>

      <div v-if="state.legacyBusy" class="banner">
        <Info />请先从旧版托盘退出吉连以释放端口，或体验离线演示。
      </div>
      <div v-else-if="state.wireless?.kind === 'jlu_wifi' && status !== 'online'" class="banner">
        <Info /><span>已连接校园无线 {{ state.wireless.ssid }}，可直接网页认证</span>
        <button @click="wifiPortal">网页认证</button>
      </div>
      <div v-else-if="state.wireless?.kind === 'hotspot' && status !== 'online'" class="banner">
        <Info /><span>当前正使用无线/热点联网，有线认证已静默待机</span>
      </div>
      <div v-else-if="status !== 'offline' && state.message" class="banner">
        <AlertCircle /><span>{{ state.message }}</span>
      </div>
      <div
        v-if="state.failure === 'IpMismatch' || state.failure === 'MacMismatch'"
        class="banner"
      >
        <AlertCircle /><span>IP/MAC 与绑定不一致</span>
        <button @click="portal">营业厅</button>
      </div>

      <section class="card gate-card">
        <div v-if="state.legacyBusy" class="gate-stack">
          <p class="caption explain">当前检测到旧版吉连仍在保活校园网。退出旧版后此处会自动显示登录框。</p>
          <Button variant="primary" class="w-full" @click="demo">
            <FlaskConical :size="15" />体验离线演示
          </Button>
        </div>
        <div v-else-if="active && !state.demo" class="gate-stack">
          <p class="caption">{{ state.sessionHint }} {{ statusName }}{{ retryText }}</p>
          <Button variant="outline" :disabled="busy" @click="connect">取消连接</Button>
        </div>
        <div v-else-if="state.demo && !previewForm" class="gate-stack">
          <div class="gate-saved-box">
            <div class="metric-icon blue"><FlaskConical :size="20" /></div>
            <div>
              <b>演示账号</b>
              <p class="caption">本地模拟会话 · 不访问认证服务器</p>
            </div>
          </div>
          <Button variant="primary" class="w-full gate-submit" :disabled="busy" @click="connect">
            <PlugZap :size="16" />{{ active ? '取消连接' : '连接演示会话' }}
          </Button>
          <button class="text-link" type="button" @click="previewForm = true">
            预览账号密码登录框
          </button>
        </div>
        <div v-else-if="usingSaved && !state.demo && !previewForm" class="gate-stack">
          <div class="gate-saved-box">
            <div class="metric-icon blue"><CircleUserRound :size="22" /></div>
            <div class="min-w-0 flex-1">
              <select
                v-if="savedAccounts.length > 1"
                class="saved-select w-full"
                aria-label="选择已保存账号"
                :value="state.activeAccountId"
                :disabled="busy || active"
                @change="selectAccount(($event.target as HTMLSelectElement).value)"
              >
                <option v-for="acc in savedAccounts" :key="acc.id" :value="acc.id">
                  {{ acc.label ? acc.label + ' · ' + acc.hint : acc.hint }}
                </option>
              </select>
              <template v-else>
                <b>{{ state.accountHint }}</b>
                <p class="caption">使用当前 Windows 用户保存的凭据</p>
              </template>
            </div>
          </div>
          <Button variant="primary" class="w-full gate-submit" :disabled="busy" @click="connect">
            <CirclePower v-if="active" :size="16" /><PlugZap v-else :size="16" />
            {{ status === 'connecting' ? '正在连接…' : active ? '取消连接' : '连接校园网' }}
          </Button>
          <button
            v-if="!active"
            class="text-link"
            type="button"
            @click="switching = true"
          >
            使用其他账号登录
          </button>
        </div>
        <form v-else class="gate-stack" @submit.prevent="connect">
          <label class="gate-field">
            <span>校园网账号</span>
            <input
              v-model.trim="user"
              autocomplete="off"
              placeholder="吉大邮箱前缀"
              maxlength="36"
              required
            />
          </label>
          <label class="gate-field">
            <span>密码</span>
            <span class="password">
              <input
                :type="reveal ? 'text' : 'password'"
                v-model="password"
                placeholder="输入校园网密码"
                autocomplete="off"
                required
              />
              <button
                type="button"
                :title="reveal ? '隐藏密码' : '显示密码'"
                @click="reveal = !reveal"
              >
                <EyeOff v-if="reveal" :size="16" /><Eye v-else :size="16" />
              </button>
            </span>
          </label>
          <div class="gate-remember">
            <label><input type="checkbox" v-model="remember" />记住密码</label>
            <span>仅存于本机凭据管理器</span>
          </div>
          <Button
            :disabled="busy || (!state.demo && (!user || !password))"
            variant="primary"
            type="submit"
            class="w-full gate-submit"
          >
            <PlugZap :size="16" />{{ state.demo ? '连接演示会话' : '连接校园网' }}
          </Button>
          <button
            v-if="switching || previewForm"
            class="text-link"
            type="button"
            @click="
              previewForm = false;
              cancelSwitch()
            "
          >
            返回已保存账号
          </button>
        </form>
      </section>

      <button class="card gate-nic" @click="openPreLogin('settings')">
        <EthernetPort :size="16" />
        <strong>{{ selected?.name || '未识别有线网卡' }}</strong>
        <span class="dot-sep">·</span>
        <span>{{ link }}</span>
        <span
          class="ipv6-pill ml-auto"
          :class="{ on: !!selected?.ipv6 }"
          >{{ selected?.ipv6 ? 'IPv6' : 'IPv4' }}</span
        >
        <ChevronRight :size="14" />
      </button>

      <footer class="gate-footer">
        <button v-if="!state.demo && savedAccounts.length" @click="openPreLogin('accounts')">
          <CircleUserRound :size="13" />管理账号
        </button>
        <button @click="openPreLogin('diagnose')"><Activity :size="13" />诊断</button>
        <button @click="openPreLogin('settings')"><Settings2 :size="13" />设置</button>
        <button v-if="!state.demo" @click="demo"><FlaskConical :size="13" />演示</button>
        <span class="ml-auto">v{{ appVersion }}</span>
      </footer>
    </div>

    <div v-else class="content">
      <div class="subview-head">
        <Button size="sm" variant="ghost" @click="preLoginView = 'login'">
          <ArrowLeft :size="14" />返回登录
        </Button>
        <h2>{{ preLoginView === 'diagnose' ? '网络诊断' : preLoginView === 'accounts' ? '管理账号' : '偏好设置' }}</h2>
      </div>

      <section v-if="preLoginView === 'diagnose'" class="stack">
        <article class="card pad">
          <div class="row diagnose-top">
            <div class="metric-icon blue"><ShieldCheck :size="20" /></div>
            <div>
              <h3>本地连接检查</h3>
              <p class="caption">
                {{ report?.checks.filter((c) => c.ok).length || 0 }} /
                {{ report?.checks.length || 0 }} 项通过
              </p>
            </div>
            <Button class="ml-auto" size="sm" variant="primary" :disabled="loadingDiag" @click="diagnose">
              <RefreshCw :size="13" :class="{ spin: loadingDiag }" />重测
            </Button>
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
        </article>
      </section>

      <AccountList
        v-else-if="preLoginView === 'accounts'"
        :state="state"
        :active="active"
        :busy="busy"
        @select="selectAccount"
        @remove="requestRemoval"
        @clear="prompt('forget')"
      />
      <section v-else class="stack settings">
        <article class="card pad">
          <div class="row card-title">
            <EthernetPort :size="17" />
            <h3>有线网卡</h3>
          </div>
          <select
            aria-label="绑定网卡"
            :value="prefs.adapterId"
            :disabled="active || busy || state.demo"
            @change="save({ adapterId: ($event.target as HTMLSelectElement).value })"
          >
            <option value="">自动选择物理有线网卡</option>
            <option v-if="prefs.adapterId && !selected" :value="prefs.adapterId">
              原绑定网卡暂不可用
            </option>
            <option v-for="a in state.adapters" :key="a.id" :value="a.id">
              {{ a.name }} · {{ a.ip || '无地址' }}
            </option>
          </select>
        </article>
        <article class="card pad">
          <h3>高级 · 认证服务器</h3>
          <div class="server-grid">
            <label class="caption">
              服务器 IPv4
              <input
                v-model.trim="serverIp"
                placeholder="10.100.61.3"
                :disabled="active || busy || state.demo"
              />
            </label>
            <label class="caption">
              UDP 端口
              <input
                type="number"
                min="1"
                max="65535"
                v-model.number="serverPort"
                :disabled="active || busy || state.demo"
              />
            </label>
          </div>
          <div class="row date quick-dates">
            <Button size="sm" variant="primary" :disabled="active || busy || state.demo" @click="saveServer">保存</Button>
            <Button size="sm" variant="ghost" :disabled="active || busy || state.demo" @click="resetServer">恢复默认</Button>
          </div>
        </article>
        <article class="card pad">
          <h3>外观</h3>
          <div class="setting">
            <span>主题模式</span>
            <div class="segmented">
              <button
                v-for="t in themeModes"
                :key="t.key"
                :class="{ picked: prefs.theme === t.key }"
                @click="save({ theme: t.key })"
              >
                <component :is="t.icon" :size="13" />{{ t.label }}
              </button>
            </div>
          </div>
          <div class="setting">
            <span>强调色</span>
            <div class="swatches">
              <button
                v-for="a in accents"
                :key="a.key"
                :title="a.label"
                :aria-label="a.label"
                :style="{ background: a.color }"
                @click="save({ accent: a.key })"
              >
                <Check v-if="prefs.accent === a.key" :size="14" />
              </button>
            </div>
          </div>
        </article>
      </section>
    </div>
  </template>
</template>
