'use strict'
const { h, ref, createApp } = Vue
const { call, followTheme, request } = window.portBridge
const { app, title, fields, customer, notice } = {
  app: 'streamnotify',
  title: 'Stream Notify',
  fields:
    'title description wallet:wallet chain:chain clientId clientSecret:password channel currency:text:USD amount:number:10',
  customer: 'name comment sats:number:10',
  notice:
    'Connect Streamlabs to receive alerts for confirmed donations. Use test credentials only.',
}
const origin = new URL(location.href).origin
const page = ref({}),
  busy = ref(false),
  error = ref(''),
  result = ref(null)
const view = ref('loading'),
  offset = ref(0)
let key, timer, sessionKey, attempt
const url = (id) => origin + '/ext/' + app + '/p/' + id
const api = (route) => origin + '/api/v1/ext/' + app + route
const card = (...children) => h('section', children)
const note = (text) => h('p', text)
const qr = (value) =>
  h('div', { class: 'qr' }, [
    h(QrcodeVue.default, { value, size: 228, level: 'M' }),
  ])
const link = (url, caption) =>
  button(caption, () => request({ action: 'navigation.open_new_tab', url }))
async function run(fn) {
  if (busy.value) return
  busy.value = true
  error.value = ''
  try {
    await fn()
  } catch (e) {
    error.value = e.message || 'Operation failed'
  } finally {
    busy.value = false
  }
}
const button = (label, fn) =>
  h(
    'button',
    { type: 'button', disabled: busy.value, onClick: () => run(fn) },
    label,
  )
const labels = {
  clientId: 'Streamlabs client ID',
  clientSecret: 'Streamlabs client secret',
  channel: 'Twitch channel',
  wallet: 'Receiving wallet',
  amount: 'Minimum donation (sats)',
  sats: 'Donation (sats)',
  currency: 'Alert currency',
  comment: 'Message',
  confirmation: 'Type ARCHIVE to confirm',
  chain: 'Optional on-chain wallet for Lightning services',
  method: 'Payment method',
}
function form(spec, submit, handler, initial = {}) {
  const inputs = spec
    .split(' ')
    .filter(Boolean)
    .map((item) => {
      const [name, kind = 'text', fallback = ''] = item.split(':')
      const wallets = (page.value.wallets || []).filter((w) => w.ready)
      const options =
        kind === 'wallet'
          ? wallets.map((w) => [w.id, w.name + ' · ' + w.type])
          : kind === 'chain'
            ? [
                ['', 'None'],
                ...wallets
                  .filter((w) => w.type === 'onchain')
                  .map((w) => [w.id, w.name]),
              ]
            : kind === 'method'
              ? page.value.methods.map((m) => [
                  m,
                  m === 'lightning' ? 'Lightning' : 'Bitcoin on-chain',
                ])
              : null
      const props = {
        name,
        type: kind,
        autocomplete: 'off',
        required: !['description', 'comment', 'chain'].includes(name),
        value: initial[name] ?? fallback,
      }
      if (kind === 'number') props.min = name === 'sats' ? page.value.amount : 1
      if (name === 'name') props.maxLength = 25
      if (name === 'title') props.maxLength = 140
      if (name === 'comment') props.maxLength = 255
      const input = options
        ? h(
            'select',
            { name, required: props.required },
            options.map(([id, text]) =>
              h('option', { value: id, selected: initial[name] === id }, text),
            ),
          )
        : h('input', props)
      return h('label', [
        labels[name] || name[0].toUpperCase() + name.slice(1),
        input,
      ])
    })
  return h(
    'div',
    {
      class: 'editor',
      onClick: (event) => {
        if (event.target.tagName !== 'BUTTON') return
        event.preventDefault()
        const node = event.currentTarget,
          values = {}
        for (const field of node.querySelectorAll('input,select')) {
          if (!field.reportValidity()) return
          if (field.name)
            values[field.name] =
              field.type === 'checkbox'
                ? field.checked
                : field.type === 'number'
                  ? field.valueAsNumber
                  : field.value
        }
        run(async () => {
          await handler(values)
          for (const input of node.querySelectorAll('input[type=password]'))
            input.value = ''
        })
      },
    },
    [...inputs, h('button', { type: 'button', disabled: busy.value }, submit)],
  )
}
async function reload() {
  page.value = await call(
    view.value === 'owner'
      ? '/dashboard?offset=' + offset.value
      : '/view/' + key + '?offset=' + offset.value,
  )
}
async function action(data) {
  const res = await call(
    view.value === 'owner' ? '/manage' : '/submit/' + key,
    'POST',
    data,
  )
  result.value = res
  await reload()
}

function entry(e) {
  const change = (name, data = {}) =>
    action({ action: name, id: e.id, ...data })
  return card(
    h('h2', e.title),
    note(e.description),
    note(
      e.archived
        ? 'Archived'
        : (e.active ? 'Active' : 'Paused') +
            ' · ' +
            (e.connected ? 'Connected' : 'Authorization required'),
    ),
    !e.archived && [
      button(e.active ? 'Pause' : 'Resume', () => change('toggle')),
      e.active && button('Connect Streamlabs', () => change('connect')),
      note('Redirect URI for Streamlabs'),
      h('code', api('/oauth/' + e.id)),
      h('details', [
        h('summary', 'Share donation page'),
        note(url(e.id)),
        qr(url(e.id)),
      ]),
      h('details', [
        h('summary', 'Edit service'),
        form(
          'title description channel amount:number',
          'Save',
          (data) => change('edit', data),
          e,
        ),
      ]),
      h('details', [
        h('summary', 'Replace credentials'),
        note('Requires a new authorization.'),
        form(
          'title description channel amount:number clientId clientSecret:password currency',
          'Replace',
          (data) => change('edit', data),
          e,
        ),
      ]),
      !e.active &&
        h('details', [
          h('summary', 'Remove service'),
          note(
            'This permanently erases credentials and stops new donations. Unresolved payments will never deliver alerts after archiving. Reconcile all payments first.',
          ),
          form('confirmation', 'Archive and erase credentials', (values) =>
            change('archive', values),
          ),
        ]),
    ],
  )
}
function record(o) {
  const change = (name) => action({ action: name, id: o.parent, order: o.id })
  return card(
    h('strong', o.details?.name || 'Redacted'),
    note(o.details?.message),
    note(o.service + ' · ' + o.channel),
    o.details && note(o.details.fiat + ' ' + o.details.currency),
    note(o.amount + ' sats · ' + o.status),
    note(o.id),
    o.status === 'pending' &&
      o.depositSeen &&
      note(
        o.received +
          ' sats seen, ' +
          o.confirmed +
          ' confirmed. Check this address before taking action.',
      ),
    o.status === 'pending' &&
      o.review &&
      note('Payment state uncertain. Inspect the wallet ledger.'),
    o.delivery &&
      note(
        'Streamlabs · ' +
          o.delivery +
          (o.httpStatus ? ' · HTTP ' + o.httpStatus : ''),
      ),
    ['uncertain', 'sending'].includes(o.delivery) &&
      note(
        'Check Streamlabs before taking action. Delivery may have succeeded.',
      ),
    ['queued', 'rejected', 'reauthorize'].includes(o.delivery) &&
      (!o.canRetry
        ? note('Resume and authorize the service to deliver alerts.')
        : o.reviewAccount
          ? h('details', [
              h('summary', 'Review changed account'),
              note(
                'Authorization or channel changed after checkout. Verify that ' +
                  o.reviewChannel +
                  ' should receive these donor details.',
              ),
              button('Send to current account', () =>
                action({
                  action: 'retry',
                  id: o.parent,
                  order: o.id,
                  reviewAccount: o.reviewAccount,
                  reviewChannel: o.reviewChannel,
                }),
              ),
            ])
          : button('Retry alert', () => change('retry'))),
    o.delivery === 'delivered' &&
      o.details &&
      button('Remove donor details', () => change('redact')),
    o.status === 'issuing' &&
      note(
        'Issuance uncertain. Reconcile this identifier with the receiving wallet before proceeding.',
      ),
    ['pending', 'failed'].includes(o.status) &&
      button('Check settlement', () => change('check')),
  )
}
function owner() {
  const { entries, orders } = page.value
  return [
    button('Refresh', reload),
    offset.value > 0 &&
      button('Previous', () => {
        offset.value -= 25
        return reload()
      }),
    Math.max(entries.length, orders.length) === 25 &&
      button('Next', () => {
        offset.value += 25
        return reload()
      }),
    result.value?.url &&
      card(
        link(result.value.url, 'Authorize in a new tab'),
        h('code', result.value.url),
      ),
    h('div', { class: 'columns' }, [
      h('div', [
        card(
          h('details', { open: !entries.length }, [
            h('summary', 'New service'),
            form(fields, 'Create', (v) =>
              action({ ...v, action: 'create', origin }),
            ),
          ]),
        ),
        ...entries.map(entry),
      ]),
      h('div', [
        h('h2', 'Donations'),
        orders.length > 0 &&
          button('Export this page', () =>
            request({
              action: 'ui.download_csv',
              filename: 'donations.csv',
              columns: [
                'Service',
                'Channel',
                'Name',
                'Message',
                'Sats',
                'Amount',
                'Currency',
                'Payment',
                'Delivery',
              ],
              rows: orders.map((o) => [
                o.service,
                o.channel,
                o.details?.name || '',
                o.details?.message || '',
                o.amount,
                o.details?.fiat ?? '',
                o.details?.currency || '',
                o.status,
                o.delivery || '',
              ]),
            }),
          ),
        ...orders.map(record),
      ]),
    ]),
  ]
}
async function poll() {
  clearTimeout(timer)
  let status
  try {
    status = await call('/receipt/' + key)
  } catch (error) {
    // A disconnected or stale scan cannot authorize another payment.
    page.value = { status: 'pending', review: true }
    throw error
  }
  page.value = status
  if (status.status === 'pending') timer = setTimeout(() => run(poll), 3000)
  else if (sessionKey && ['paid', 'failed'].includes(status.status)) {
    await request({ action: 'storage.session.set', key: sessionKey, value: '' })
  }
}
async function order(values) {
  attempt ||= crypto.randomUUID().replaceAll('-', '')
  await request({
    action: 'storage.session.set',
    key: sessionKey,
    value: attempt,
  })
  result.value = await call('/submit/' + key, 'POST', { ...values, attempt })
  key = result.value.id
  view.value = 'receipt'
  page.value = { status: 'pending' }
  await request({
    action: 'storage.session.set',
    key: sessionKey,
    value: 'receipt:' + key,
  })
  await poll()
}
function receipt() {
  const s = page.value,
    invoice = s.pr
  return card(
    h('h2', s.status || 'Checking payment'),
    s.status === 'issuing' && [
      note(
        'Checkout issuance uncertain. Check again or contact the streamer before paying.',
      ),
      button('Check payment', poll),
    ],
    s.review &&
      note(
        'Payment state uncertain. Do not send again. Check your wallet or contact the streamer.',
      ),
    s.received != null &&
      note(
        s.received +
          ' of ' +
          s.amount +
          ' sats seen, ' +
          s.confirmed +
          ' confirmed. Do not send again. Contact the streamer for partial or missing payments.',
      ),
    (!s.status || s.status === 'pending') && [
      invoice &&
        (invoice.startsWith('https://')
          ? link(invoice, 'Open checkout')
          : invoice.startsWith('bitcoin:')
            ? [qr(invoice), note(invoice)]
            : [
                qr(invoice),
                note('Pay with Lightning'),
                h('details', [
                  h('summary', 'Invoice'),
                  h('code', { class: 'invoice' }, invoice),
                ]),
              ]),
      button('Check payment', poll),
    ],
    h('details', [
      h('summary', 'Save private receipt link'),
      note(origin + '/ext/' + app + '/r/' + key),
    ]),
    s.channel &&
      link(
        'https://www.twitch.tv/' + encodeURIComponent(s.channel),
        'Back to stream',
      ),

    s.confirmation && note(s.confirmation),
    s.delivery && note('Streamlabs alert · ' + s.delivery),
  )
}
function customerPage() {
  const p = page.value
  return [
    card(
      h('h2', p.title),
      note(p.description),
      note('Donate to ' + p.channel + ' · ' + p.amount + ' sats minimum'),
      p.ready
        ? form('method:method ' + customer, 'Create invoice', order, {
            sats: p.amount,
            name: 'Anonymous',
          })
        : note(
            'The streamer must authorize Streamlabs before accepting donations.',
          ),
    ),
  ]
}
createApp({
  render: () =>
    h('main', [
      h('small', 'LNbits · Use only with FakeWallet'),
      h('h1', title),
      view.value === 'owner' && note(notice),
      error.value && h('aside', { role: 'alert' }, error.value),
      view.value === 'loading'
        ? note('Connecting…')
        : view.value === 'owner'
          ? owner()
          : view.value === 'receipt'
            ? receipt()
            : customerPage(),
    ]),
})
  .use(Quasar)
  .mount('#app')
run(async () => {
  const context = await followTheme()
  key = context.routeParams?.receipt || context.routeParams?.id
  if (context.public && context.routeParams?.id) {
    sessionKey = 'donation.' + key
    const saved = await request({
      action: 'storage.session.get',
      key: sessionKey,
    })
    if (saved.value.startsWith('receipt:')) {
      key = saved.value.slice(8)
      view.value = 'receipt'
      await poll()
      return
    }
    attempt = saved.value
    if (attempt) {
      const prior = await call('/submit/' + key, 'POST', {
        attempt,
        recoverOnly: true,
      })
      if (prior.id) {
        key = prior.id
        view.value = 'receipt'
        await poll()
        return
      }
    }
  }
  if (context.public && context.routeParams?.receipt) {
    view.value = 'receipt'
    await poll()
    return
  }
  page.value = await call(context.public ? '/view/' + key : '/dashboard')
  view.value = context.public ? 'public' : 'owner'
})
