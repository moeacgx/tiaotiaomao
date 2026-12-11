const assert = require('node:assert/strict');
const { readFileSync } = require('node:fs');
const { join } = require('node:path');
const { test } = require('node:test');
const { runInNewContext } = require('node:vm');

const script = readFileSync(join(__dirname, '../assets/admin.js'), 'utf8');

function setup() {
  const document = new EventTarget();
  const form = new EventTarget();
  const unavailable = { hidden: false };
  const error = { hidden: true, focus() { this.focused = true; } };
  const button = { disabled: true, dataset: {}, textContent: '保存用户名' };
  const feedback = { textContent: '' };
  const invalid = new Set();
  const group = { querySelector: () => feedback };
  const fields = {
    username: { value: ' new-operator ' },
    current_password: {
      value: 'secret-pass',
      closest: () => group,
      setAttribute(name, value) { this[name] = value; },
      classList: { add(name) { invalid.add(name); } },
      focus() { this.focused = true; },
    },
    namedItem(name) { return this[name] ?? null; },
  };
  Object.assign(form, {
    elements: fields,
    getAttribute: () => '/admin/api/account/username',
    querySelector: (selector) => ({
      '[data-account-error]': error,
      'button[type="submit"]': button,
    })[selector] ?? null,
    querySelectorAll: () => [],
  });
  Object.assign(document, {
    body: { dataset: { page: 'account' } },
    querySelector: (selector) => selector === '[data-account-unavailable]' ? unavailable : null,
    querySelectorAll: (selector) => selector === '[data-account-form]' ? [form] : [],
  });
  const requests = [];
  const fetch = (url, options) => new Promise((resolve, reject) => {
    requests.push({ url, options, reject, respond(status, json) {
      resolve({ status, ok: status >= 200 && status < 300, json });
    } });
  });
  const navigation = [];
  const location = { replace: (url) => navigation.push(url) };
  runInNewContext(script, { document, window: { location }, location, fetch });
  return { unavailable, button, error, fields, feedback, invalid, requests, navigation,
    submit() {
      const event = new Event('submit', { cancelable: true });
      assert.equal(form.dispatchEvent(event), false);
    },
  };
}

const settle = () => new Promise(setImmediate);

test('改名脚本接管表单后才启用提交，收到保存确认才跳转登录', async () => {
  const ui = setup();
  assert.equal(ui.unavailable.hidden, true);
  assert.equal(ui.button.disabled, false);
  ui.submit();
  ui.submit();
  assert.equal(ui.button.disabled, true);
  assert.equal(ui.requests.length, 1);
  const request = ui.requests[0];
  assert.equal(request.url, '/admin/api/account/username');
  assert.equal(request.options.method, 'PUT');
  assert.equal(request.options.credentials, 'same-origin');
  assert.equal(request.options.headers['Content-Type'], 'application/json');
  assert.deepEqual(JSON.parse(request.options.body), {
    username: 'new-operator', current_password: 'secret-pass',
  });
  request.respond(200, async () => ({ ok: true }));
  await settle();
  assert.deepEqual(ui.navigation, ['/admin/login?account_updated=1']);
});

test('密码错误留在表单并聚焦对应字段', async () => {
  const ui = setup();
  ui.submit();
  ui.requests[0].respond(400, async () => ({ field: 'current_password', error: '当前密码不正确' }));
  await settle();
  assert.deepEqual(ui.navigation, []);
  assert.equal(ui.feedback.textContent, '当前密码不正确');
  assert.equal(ui.fields.current_password['aria-invalid'], 'true');
  assert.equal(ui.invalid.has('is-invalid'), true);
  assert.equal(ui.fields.current_password.focused, true);
  assert.equal(ui.button.disabled, false);
});

test('代理返回 HTML 或写请求未收到响应时提示核对保存结果', async () => {
  for (const reply of [
    (req) => req.respond(200, async () => { throw new SyntaxError('HTML'); }),
    (req) => req.respond(200, async () => ({ ok: false })),
    (req) => req.respond(502, async () => { throw new SyntaxError('HTML'); }),
    (req) => req.reject(new TypeError('连接中断')),
  ]) {
    const ui = setup();
    ui.submit();
    reply(ui.requests[0]);
    await settle();
    assert.deepEqual(ui.navigation, []);
    assert.match(ui.error.textContent, /未能确认.*登录页核对/);
    assert.equal(ui.error.hidden, false);
    assert.equal(ui.error.focused, true);
    assert.equal(ui.button.disabled, false);
  }
});
