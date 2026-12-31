// Exercise the compiled Vue renderer against a synthetic in-process bridge.
// All HTTP requests are serviced from frontend/dist. The test never calls the campus server.
const { chromium } = require('playwright-core')
const fs = require('node:fs'),
  path = require('node:path'),
  assert = require('node:assert/strict')
const root = path.resolve(__dirname, '../frontend/dist')
const out = process.env.JLU_PREVIEW_DIR
const browserExe = process.env.JLU_BROWSER || [
  process.env['ProgramFiles(x86)'],
  process.env.ProgramFiles,
  process.env.LOCALAPPDATA,
].filter(Boolean).map((p) => path.join(p, 'Microsoft', 'Edge', 'Application', 'msedge.exe')).find((p) => fs.existsSync(p))
if (!browserExe) throw Error('请通过 JLU_BROWSER 指定本地 Edge 或 Chromium 路径')
;(async () => {
  const browser = await chromium.launch({
    executablePath: browserExe,
    headless: true,
    args: ['--disable-background-networking', '--no-first-run'],
  })
  try {
    const page = await browser.newPage({ viewport: { width: 404, height: 668 }, colorScheme: 'light' })
    page.setDefaultTimeout(5000)
    const errors = []
    page.on('pageerror', (e) => { errors.push(e.message); console.error(e.message) })
    await page.route('**/*', (route) => {
      const url = new URL(route.request().url())
      const file = path.resolve(root, '.' + (url.pathname === '/' ? '/index.html' : url.pathname))
      if (url.origin !== 'http://localhost' || !file.startsWith(root + path.sep) || !fs.existsSync(file))
        return route.abort()
      return route.fulfill({ path: file })
    })
    await page.addInitScript(() => {
      const a = {
        name: '演示以太网',
        id: 'example',
        ip: '192.0.2.8',
        speed: 1000,
        up: true,
        routed: true,
      }
      const now = Math.floor(Date.now() / 1000)
      const health = {
        campus: 'ok', internet: 'intercepted', dns: 'ok', ipv6: 'unavailable',
        checkedAt: now, campusRoute: 'wired', publicRoute: 'tunnel', proxy: true,
      }
      const state = {
        speed: { stage: 'idle', error: null, history: [] },
        gatewayUsage: { usedMinutes: 638, usedFlowKb: 1320000, fetchedAt: now - 1900, gatewayBalanceCents: 9000 },
        billing: {
          source: 'portal', syncedAt: now - 40 * 86400, stale: true, gatewayStale: true,
          estimatedBalanceCents: 3500, syncedBalanceCents: 5500, paidThrough: '2027-02',
          remainingMonths: 2, registeredMac: '', alert: 'none',
        },
        status: 'online',
        message: '本地模拟会话',
        demo: true,
        legacyBusy: false,
        selected: a,
        adapters: [a],
        connectedAt: Math.floor(Date.now() / 1000) - 5157,
        accountHint: '',
        sessionHint: '',
        sessionAccountId: '',
        temporaryAccount: false,
        accounts: [],
        activeAccountId: '',
        rx: 12300000,
        tx: 3450000,
        latency: 12,
        historyRevision: 0,
        storageWarning: false,
        reminderDue: false,
        preferences: {
          theme: 'system',
          accent: 'blue',
          retry: true,
          wake: true,
          traySpeed: true,
          hotkey: false,
          quiet: true,
          compact: false,
          reminder: '',
          adapterId: '',
          autoLogin: false,
          startAtLogin: false,
        },
        samples: Array.from({ length: 60 }, (_, i) => ({
          at: Math.floor(Date.now() / 1000) - 59 + i,
          seconds: 1,
          down:
            1300000 +
            480000 * Math.sin(i / 4.5) +
            280000 * Math.cos(i / 1.9) +
            1900000 * Math.sin(i / 13) ** 12,
          up: 210000 + 100000 * Math.cos(i / 7) + 50000 * Math.sin(i / 2.2),
        })),
      }
      // This stale sample must not affect the scale after a long period in the tray.
      state.samples.unshift({ at: Math.floor(Date.now() / 1000) - 300, seconds: 5, down: 1e9, up: 0 })
      // Catch byte/MB unit errors while the last minute of samples is only partly populated.
      const original = CanvasRenderingContext2D.prototype.fillText
      window.__speedTicks = []
      CanvasRenderingContext2D.prototype.fillText = function (value, ...args) {
        if (/^[0-9.]+ MB\/s$/.test(value)) window.__speedTicks.push(Number.parseFloat(value))
        return original.call(this, value, ...args)
      }
      let id = 0, tests = 0
      window.__TAURI_INTERNALS__ = {
        metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main' } },
        transformCallback: () => ++id,
        unregisterCallback: () => {},
        invoke: async (cmd, payload) => {
          if (cmd.startsWith('plugin:')) return 1
          if (cmd === 'snapshot') return structuredClone(state)
          if (cmd === 'action' && payload.op === 'history')
            return {
              days: Array.from({ length: 7 }, (_, i) => ({
                date: '2026-12-' + (16 + i),
                rx: 2e9 + i * 20000000,
                tx: 6e8,
              })),
              days30: Array.from({ length: 30 }, (_, i) => ({
                date: '2026-12-' + String((i % 28) + 1).padStart(2, '0'),
                rx: 1e9 + i * 50000000,
                tx: 3e8,
                onlineSecs: i % 4 === 0 ? 0 : 7200,
                drops: i === 25 ? 1 : 0,
              })),
              quality: Array.from({ length: 24 }, (_, i) => ({
                received: 100,
                missed: i === 8 ? 1 : 0,
                totalMs: (Math.sin(i) + 2) * 500,
                deltaMs: 120,
                pairs: 99,
              })),
              events: [],
            }
          if (cmd === 'action' && payload.op === 'export_csv')
            return { csv: '日期,下载(MB)\r\n2026-12-31,100.00', path: '' }
          if (cmd === 'action' && payload.op === 'export_config')
            return { json: '{"version":"0.9.0","exportedAt":1,"preferences":{"theme":"dark"},"reminder":""}', path: '' }
          if (cmd === 'action' && payload.op === 'portal_sync') {
            Object.assign(state.billing, { source: 'portal', stale: false, syncedAt: now, estimatedBalanceCents: 6000, syncedBalanceCents: 6000 })
            return { balanceCents: 6000, registeredMac: '02:00:00:00:00:01' }
          }
          if (cmd === 'repair') {
            window.__repaired = payload.op
            return { message: '已执行修复：' + payload.op }
          }
          if (cmd === 'import_config') {
            window.__importedConfig = payload.text
            return { ok: true }
          }
          if (cmd === 'action' && payload.op === 'connectivity') return health
          if (cmd === 'action' && payload.op === 'doctor')
            return { connectivity: health, proxyDead: true, proxyEnabled: true, checks: [{ name: '演示网卡', hint: '检查正常', ok: true }], demo: true }
          if (cmd === 'action' && payload.op.startsWith('speed_start')) {
            const target =
              payload.op === 'speed_start_cloudflare'
                ? 'cloudflare'
                : payload.op === 'speed_start_campus'
                  ? 'campus'
                  : 'cernet'
            state.speed.target = target
            if (++tests === 1) {
              state.speed.stage = 'download'
              state.speed.live = {
                download: 512.8,
                upload: null,
                latency: 15,
                jitter: 0.4,
                loss: 0,
                progress: 62,
                curve: [210, 420, 495, 512.8],
              }
            } else {
              state.speed.stage = 'complete'
              state.speed.live = null
              state.speed.history = [
                { at: now, target: 'cernet', download: 682.4, upload: 318.6, latency: 15.2, jitter: 0.5, loss: 0 },
                { at: now - 900, target: 'campus', download: 924.5, upload: 858.2, latency: 0, jitter: 0, loss: 0 },
                { at: now - 1800, target: 'cloudflare', download: 132.6, upload: 145.6, latency: 50, jitter: 0, loss: 0 },
                { at: now - 3600, target: 'cernet', download: 625.0, upload: 340.0, latency: null, jitter: null, loss: null },
              ]
            }
          }
          if (cmd === 'action' && payload.op === 'speed_cancel') {
            state.speed.stage = 'cancelled'
            state.speed.live = null
          }
          if (cmd === 'action' && payload.op === 'clear') state.speed = { stage: 'idle', history: [] }
          if (cmd === 'save_billing') {
            window.__calibration = payload
            if (payload.balanceYuan != null) {
              const cents = Math.round(payload.balanceYuan * 100)
              Object.assign(state.billing, { source: 'manual', stale: false, syncedAt: now,
                estimatedBalanceCents: cents, syncedBalanceCents: cents })
            }
          }
          if (cmd === 'save') state.preferences = payload.prefs
          if (cmd === 'login') {
            state.status = 'online'
            if (payload.remember) {
              state.accounts = [{ id: 'one', hint: 'e***e', label: '' }]
              state.activeAccountId = 'one'
              state.accountHint = 'e***e'
              state.sessionAccountId = 'one'
              state.sessionHint = state.accountHint
            }
            window.__didLogin = true
          }
          if (cmd === 'manage_account' && payload.op === 'forget') {
            if (state.status !== 'offline') throw Error('不可移除当前账号')
            state.accounts = state.accounts.filter((v) => v.id !== payload.id)
            state.activeAccountId = ''
            state.accountHint = ''
            window.__removed = payload.id
          }
          if (cmd === 'action' && payload.op === 'logout') {
            state.status = 'offline'
            state.sessionAccountId = ''
            state.sessionHint = ''
            state.demo = false
            state.message = '请填写校园网账号与密码'
          }
        },
      }
    })
    await page.goto('http://localhost')
    await page.locator('canvas').first().waitFor({ timeout: 8000 })
    async function capture(name) {
      await page.waitForTimeout(450)
      if (out) {
        fs.mkdirSync(out, { recursive: true })
        await page.screenshot({ path: path.join(out, name + '.png') })
      }
      const info = await page.evaluate(() => {
        const m = document.querySelector('main')
        return [
          m.clientWidth,
          m.scrollWidth,
          Array.from(m.querySelectorAll('*'))
            .filter((e) => e.getBoundingClientRect().right > innerWidth + 1)
            .slice(0, 6)
            .map((e) => e.tagName + ' ' + e.className + ' ' + e.getBoundingClientRect().right),
        ]
      })
      assert.equal(info[1] <= info[0], true, name + ' overflow ' + JSON.stringify(info))
    }
    await capture('home')
    const ticks = await page.evaluate(() => window.__speedTicks)
    assert.ok(
      ticks.length > 0 && Math.max(...ticks) < 10,
      'unexpected speed chart axis ' + ticks.join(','),
    )
    const nav = async (label) => page.locator('nav').getByText(label, { exact: true }).click({ timeout: 3000 })
    const button = (name) => page.getByRole('button', { name, exact: true })
    await page.getByText('响应异常').waitFor()
    await page.getByText('无地址').waitFor()
    await page.locator('.network-strip').click()
    await page.getByText('检查正常').waitFor()
    await nav('流量')
    await page.getByText('近 30 日质量日历').waitFor()
    await button('30 日').click()
    await button('7 日').click()
    await button('CSV').click()
    await capture('history')
    await nav('测速')
    await capture('speed')
    await button('开始测速').click()
    await page.getByText('正在测试下载 · 62%').waitFor()
    await page.getByText('512.8').waitFor()
    await page.getByText('≈ 64.1 MB/s').waitFor()
    await button('取消测速').click()
    await page.getByText('已取消测速').waitFor()
    await button('开始测速').click()
    await page.getByText('≈ 85.3 MB/s').waitFor()
    await page.getByText('较上次 +9.2%').waitFor()
    await page.getByText('较上次 -6.3%').waitFor()
    await capture('speed-result')
    await button('校内').click()
    await page.getByText('≈ 115.6 MB/s').waitFor()
    await button('国际').click()
    await page.getByText('≈ 16.6 MB/s').waitFor()
    await button('教育网').click()
    await nav('诊断')
    await page.getByText('检查正常').waitFor({ timeout: 3000 })
    await button('关闭失效代理').click()
    assert.equal(await page.evaluate(() => window.__repaired), 'disable_proxy')
    await button('刷新 DNS').click()
    assert.equal(await page.evaluate(() => window.__repaired), 'flush_dns')
    await nav('账户')
    await page.getByText('营业厅估算').waitFor()
    await page.getByText('网关记录已过期', { exact: false }).waitFor()
    await page.getByText('¥ 35.00').waitFor()
    await capture('account')
    await button('校准').click()
    await page.getByPlaceholder('留空不变').fill('48.50')
    await button('保存校准').click()
    await page.getByText('手动估算').waitFor()
    assert.equal((await page.evaluate(() => window.__calibration)).balanceYuan, 48.5)
    await button('校准').click()
    await page.getByPlaceholder('AA:BB:CC:DD:EE:FF').fill('02:00:00:00:00:01')
    await button('保存校准').click()
    await button('校准').waitFor()
    assert.equal((await page.evaluate(() => window.__calibration)).balanceYuan, null)
    await nav('设置')
    await button('导出配置').click()
    await button('导入配置').click()
    await page.getByPlaceholder('粘贴吉连导出的配置 JSON 内容').fill('{"version":"0.9.0","exportedAt":1,"preferences":{"theme":"dark"},"reminder":""}')
    await button('确认导入').click()
    assert.ok((await page.evaluate(() => window.__importedConfig)).includes('0.9.0'))
    await page.getByText('深色').click()
    await page.getByRole('switch', { name: '紧凑首页' }).click()
    await page.waitForSelector('#desktop.dark.compact', { timeout: 3000 })
    await capture('settings')
    await nav('概览')
    await page.setViewportSize({ width: 370, height: 580 })
    await capture('compact')
    await nav('测速')
    await capture('speed-compact')
    await nav('流量')
    await button('清空').click()
    await button('确认清除').click()
    await nav('测速')
    await button('开始测速').waitFor()
    await nav('概览')
    await button('断开').click()
    await page.getByPlaceholder('吉大邮箱前缀').fill('example')
    await page.locator('input[type=password]').fill('local-test-only')
    await capture('login')
    await page.getByRole('button', { name: '连接校园网' }).click()
    await page.waitForFunction(() => window.__didLogin, null, { timeout: 3000 })
    await nav('账户')
    assert.equal(await button('全部清除').isDisabled(), true)
    assert.equal(await button('移除账号 e***e').isDisabled(), true)
    await nav('概览')
    await button('断开').click()
    await button('管理账号').waitFor()
    await capture('saved')
    await button('管理账号').click()
    assert.equal(await button('全部清除').isEnabled(), true)
    assert.equal(await button('移除账号 e***e').isEnabled(), true)
    await capture('manage')
    await button('移除账号 e***e').click()
    await button('取消').click()
    assert.equal(await page.evaluate(() => window.__removed), undefined)
    await button('移除账号 e***e').click()
    await button('确认清除').click()
    await page.getByPlaceholder('吉大邮箱前缀').waitFor()
    assert.equal(await page.evaluate(() => window.__removed), 'one')
    assert.equal(await button('管理账号').count(), 0)
    assert.deepEqual(errors, [])
    console.log('Renderer checks passed')
  } finally {
    await browser.close()
  }
})().catch((e) => {
  console.error(e.message)
  process.exitCode = 1
})
