<script setup lang="ts">
import { ref } from 'vue'
import type { Client } from '../useClient'
import { version as appVersion } from '../../package.json'
import { Check, EthernetPort, FolderOpen, Download, Upload, RefreshCw, ExternalLink } from 'lucide-vue-next'
import Toggle from '../components/Toggle.vue'
import Button from '../components/Button.vue'

const props = defineProps<{ client: Client; preLogin?: boolean }>()
const {
  state,
  prefs,
  selected,
  active,
  themeModes,
  accents,
  toggles,
  save,
  openLogs,
  exportConfig,
  importConfig,
  importNotes,
  updateInfo,
  checkingUpdate,
  installingUpdate,
  updateError,
  checkUpdate,
  installUpdate,
  openReleases,
  saveServer,
  resetServer,
  busy,
  serverIp,
  serverPort,
} = props.client
const showImport = ref(false)
const importText = ref('')
importNotes.value = []
async function submitImport() {
  if ((await importConfig(importText.value)) && !importNotes.value.length) {
    importText.value = ''
    showImport.value = false
  }
}
</script>

<template>
  <section v-if="state && prefs" class="stack settings" data-view="settings">
    <div v-if="!preLogin" class="page-head">
      <h1>偏好设置</h1>
    </div>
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
      <p class="caption">
        {{ active ? '断开会话后可切换网卡' : '按网卡 GUID 记忆选择' }}
      </p>
    </article>

    <article class="card pad">
      <h3>外观</h3>
      <div class="setting">
        <span>应用主题</span>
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

    <article class="card pad">
      <h3>连接与托盘</h3>
      <div v-for="t in toggles" :key="t.key" class="setting">
        <div class="setting-copy">
          <span>{{ t.name }}</span>
          <p class="caption">{{ t.desc }}</p>
        </div>
        <Toggle
          :label="t.name"
          :value="prefs[t.key]"
          :disabled="
            busy ||
            (state.demo && ['startAtLogin', 'hotkey', 'autoLogin'].includes(t.key)) ||
            (t.key === 'autoLogin' && !state.accountHint)
          "
          @change="(v) => save({ [t.key]: v })"
        />
      </div>
    </article>

    <article class="card pad">
      <h3>高级 · 认证服务器</h3>
      <p class="caption explain">默认 10.100.61.3:61440，断开后可改。</p>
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
        <Button
          size="sm"
          variant="primary"
          :disabled="active || busy || state.demo"
          @click="saveServer"
          >保存</Button
        >
        <Button
          size="sm"
          variant="ghost"
          :disabled="active || busy || state.demo"
          @click="resetServer"
          >恢复默认</Button
        >
      </div>
    </article>

    <article class="card pad">
      <h3>配置备份与恢复</h3>
      <p class="caption explain">仅包含界面、连接偏好与提醒日期，绝不包含账号与密码。</p>
      <p v-if="active" class="caption">连接期间会保留当前网卡和认证服务器。断开后可在登录页的设置中完整导入。</p>
      <p v-for="note in importNotes" :key="note" class="caption warn">{{ note }}</p>
      <div class="row date quick-dates">
        <Button size="sm" :disabled="busy" @click="exportConfig"><Download :size="13" />导出配置</Button>
        <Button size="sm" variant="ghost" :disabled="busy" @click="showImport = !showImport"
          ><Upload :size="13" />{{ showImport ? '收起导入' : '导入配置' }}</Button
        >
      </div>
      <div v-if="showImport" class="calibrate-box">
        <textarea
          v-model="importText"
          @input="importNotes = []"
          class="portal-paste"
          rows="4"
          placeholder="粘贴吉连导出的配置 JSON 内容"
        />
        <div class="row date">
          <Button
            size="sm"
            variant="primary"
            :disabled="busy || !importText.trim()"
            @click="submitImport"
            >确认导入</Button
          >
        </div>
      </div>
    </article>

    <article class="card pad">
      <div class="row">
        <div>
          <h3>吉连 · v{{ appVersion }}</h3>
          <p class="caption">Rust · Tauri 2 · Vue 3</p>
        </div>
        <div class="row ml-auto" style="gap: 6px">
          <Button
            size="sm"
            variant="primary"
            :disabled="checkingUpdate || installingUpdate"
            @click="checkUpdate"
          >
            <RefreshCw :size="13" :class="{ spin: checkingUpdate }" />
            {{ checkingUpdate ? '检查中' : '检查更新' }}
          </Button>
          <Button v-if="!state.demo" size="sm" variant="ghost" @click="openLogs"
            ><FolderOpen :size="13" />日志</Button
          >
        </div>
      </div>
      <div v-if="updateInfo" class="calibrate-box">
        <p class="caption" style="color: var(--ink); font-weight: 600">
          {{
            updateInfo.hasUpdate
              ? `发现新版本 v${updateInfo.latest}（当前 v${updateInfo.current}）`
              : `当前已是最新版本（v${updateInfo.current}）`
          }}
        </p>
        <p v-if="updateInfo.hasUpdate && updateInfo.notes" class="caption">
          {{ updateInfo.notes }}
        </p>
        <p v-if="updateInfo.hasUpdate && updateInfo.portable" class="caption">
          当前为便携模式，请前往发布页下载新版压缩包覆盖。
        </p>
        <p v-if="updateInfo.canAutoInstall" class="caption">
          升级会短暂断网并重新打开吉连。是否自动连接取决于自动登录设置和断开前的状态。
        </p>
        <div v-if="updateInfo.hasUpdate" class="row date quick-dates">
          <Button
            v-if="updateInfo.canAutoInstall"
            size="sm"
            variant="primary"
            :disabled="installingUpdate"
            @click="installUpdate"
          >
            <Download :size="13" />
            {{ installingUpdate ? '校验下载中…' : '下载并覆盖安装' }}
          </Button>
          <Button size="sm" variant="ghost" @click="openReleases"
            >发布页<ExternalLink :size="12" /></Button
          >
        </div>
      </div>
      <p v-else-if="updateError" class="caption warn" style="margin-top: 8px">
        {{ updateError }}
      </p>
    </article>
  </section>
</template>
