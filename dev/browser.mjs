import assert from 'node:assert/strict'
import { createRequire } from 'node:module'

const { chromium } = createRequire(
  process.env.LNBITS_CORE_PATH + '/package.json',
)('playwright')
const config = createRequire(import.meta.url)('../config.json')
const { BASE_URL: base, ADMIN_TOKEN: token, ENTRY_ID: id } = process.env
assert.equal(new URL(base).hostname, '127.0.0.1')
const browser = await chromium.launch()
const errors = []

async function visit(path, width, owner, exercise) {
  const context = await browser.newContext({
    viewport: { width, height: width === 390 ? 844 : 960 },
  })
  try {
    if (owner)
      await context.addCookies([
        { name: 'cookie_access_token', value: token, url: base },
        { name: 'is_lnbits_user_authorized', value: 'true', url: base },
      ])
    await context.route('**/*', (route) =>
      new URL(route.request().url()).origin === base
        ? route.continue()
        : route.abort(),
    )
    const page = await context.newPage()
    page.setDefaultTimeout(20000)
    await page.addInitScript(() => {
      if (window === window.top)
        localStorage.setItem('lnbits.disclaimerShown', 'true')
    })
    page.on('pageerror', (err) => errors.push(err.message))
    page.on('console', (msg) => {
      if (/content security policy|violates.*directive/i.test(msg.text()))
        errors.push(msg.text())
    })
    await page.goto(base + path + '?dark=' + (width === 390))
    const frame = page.frameLocator('iframe.wasm-extension-frame')
    await exercise(frame, width, page)
    await frame
      .locator('body')
      .evaluate(() => document.fonts.ready.then(() => true))
    assert.ok(
      await frame
        .locator('html')
        .evaluate((el) => el.scrollWidth <= el.clientWidth + 1),
      'Horizontal overflow at ' + width,
    )
    assert.equal(await frame.getByRole('alert').count(), 0)
    if (process.env.SCREENSHOTS)
      await page.screenshot({
        path: 'dist/' + (owner ? 'owner' : 'public') + '-' + width + '.png',
      })
  } finally {
    await context.close()
  }
}

async function management(frame) {
  await frame.getByText('Fixture', { exact: true }).first().waitFor()
  await frame
    .getByRole('button', { name: 'Pause', exact: true })
    .first()
    .click()
  await frame
    .getByRole('button', { name: 'Resume', exact: true })
    .first()
    .click()
  await frame
    .getByRole('button', { name: 'Pause', exact: true })
    .first()
    .waitFor()
}

async function customer(frame, width, page) {
  await frame.getByText('Fixture', { exact: true }).first().waitFor()
  await frame.getByLabel('Name', { exact: true }).fill('Streamer')
  await frame.getByLabel('Donation (sats)').fill('100')
  const submission = page.waitForRequest(
    (req) => req.method() === 'POST' && req.url().endsWith('/submit/' + id),
  )
  await frame.getByRole('button', { name: 'Create invoice' }).click()
  const attempt = (await submission).postDataJSON().attempt
  assert.match(attempt, /^[a-f0-9]{32}$/)
  await frame.getByText('Pay with Lightning').waitFor()
  await frame.getByRole('button', { name: 'Check payment' }).click()
  const payment = await frame.locator('code.invoice').textContent()
  assert.ok(payment.startsWith('ln'))
  await frame.locator('canvas').waitFor()
  if (width === 390) {
    // Simulate a lost POST result, with only the attempt surviving a reload.
    await page.evaluate(
      ({ id, attempt }) =>
        sessionStorage.setItem(
          'lnbits.ext.session.streamnotify.donation.' + id,
          attempt,
        ),
      { id, attempt },
    )
  }
  await page.reload()
  await frame.getByText('Pay with Lightning').waitFor()
  assert.equal(await frame.locator('code.invoice').textContent(), payment)
  await frame.getByText('Save private receipt link').click()
  const href = await frame.getByText('/ext/streamnotify/r/').innerText()
  assert.ok(href.startsWith(base + '/ext/streamnotify/r/'))
  await page.goto(href)
  await frame.getByText('Pay with Lightning').waitFor()
  assert.equal(await frame.locator('code.invoice').textContent(), payment)
  // The script receives only the temporary FakeWallet payer key. The public
  // browser page remains unauthenticated and never receives that key.
  const paid = await fetch(base + '/api/v1/payments', {
    method: 'POST',
    headers: {
      'X-Api-Key': process.env.FAKE_PAYER_KEY,
      'Content-Type': 'application/json',
    },
    body: JSON.stringify({ out: true, bolt11: payment }),
  })
  assert.ok(paid.ok)
  await frame.getByRole('heading', { name: 'paid', exact: true }).waitFor()
  assert.equal(await frame.locator('canvas,code.invoice').count(), 0)
  await page.reload()
  await frame.getByRole('heading', { name: 'paid', exact: true }).waitFor()
  assert.equal(await frame.locator('canvas,code.invoice').count(), 0)
}

try {
  for (const width of [1440, 390]) {
    const prefix = '/ext/' + config.id
    await visit(prefix, width, true, management)
    if (config.ui_routes.some((route) => route.path.includes('/p/')))
      await visit(prefix + '/p/' + id, width, false, customer)
  }
  assert.deepEqual(errors, [])
  console.log('Verified desktop and mobile LNbits frames', config.id)
} finally {
  await browser.close()
}
