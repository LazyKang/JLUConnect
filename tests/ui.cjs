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
    page.on('pageerror', (e) => errors.push(e.message))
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
      const state = {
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
      let id = 0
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
              quality: Array.from({ length: 24 }, (_, i) => ({
                received: 100,
                missed: i === 8 ? 1 : 0,
                totalMs: (Math.sin(i) + 2) * 500,
                deltaMs: 120,
                pairs: 99,
              })),
              events: [],
            }
          if (cmd === 'action' && payload.op === 'doctor')
            return { checks: [{ name: '演示网卡', hint: '检查正常', ok: true }], demo: true }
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
    await nav('流量')
    await capture('history')
    await nav('诊断')
    await page.getByText('检查正常').waitFor({ timeout: 3000 })
    await nav('账户')
    await capture('account')
    await nav('设置')
    await page.getByText('深色').click()
    await page.getByRole('switch', { name: '紧凑首页' }).click()
    await page.waitForSelector('#desktop.dark.compact', { timeout: 3000 })
    await capture('settings')
    await nav('概览')
    await page.setViewportSize({ width: 370, height: 580 })
    await capture('compact')
    const button = (name) => page.getByRole('button', { name, exact: true })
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
