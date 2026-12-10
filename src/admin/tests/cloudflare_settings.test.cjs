const assert = require('node:assert/strict');
const { readFileSync } = require('node:fs');
const { join } = require('node:path');
const { test } = require('node:test');
const { runInNewContext } = require('node:vm');

const script = readFileSync(join(__dirname, '../assets/admin.js'), 'utf8');
const detectPath = '/admin/api/plugins/cloudflare/detect-source-ip';
const savePath = '/admin/api/plugins/cloudflare/settings';
const verifyPath = '/admin/api/plugins/cloudflare/verify';

class Element extends EventTarget {
  dataset = {};
  nodes = {};
  attributes = new Map();
  children = [];
  disabled = false;
  textContent = '';
  classList = { toggle() {} };

  querySelector(selector) { return this.nodes[selector] ?? null; }
  querySelectorAll(selector) { return this.nodes[selector] ?? []; }
  setAttribute(name, value) { this.attributes.set(name, value); }
  removeAttribute(name) { this.attributes.delete(name); }
  appendChild(child) { this.children.push(child); }
  set innerHTML(_) { this.children = []; }
  get innerHTML() { return ''; }
  focus() { this.focused = true; }
  select() { this.selected = true; }
  emit(name, fields = {}) {
    const event = new Event(name, { cancelable: true });
    for (const [key, value] of Object.entries(fields)) {
      Object.defineProperty(event, key, { value });
    }
    this.dispatchEvent(event);
  }
}

function setup({ auto = true, value = '', hash = '' } = {}) {
  const dialog = new Element();
  const trigger = new Element();
  const form = new Element();
  const controls = new Element();
  const input = new Element();
  const detect = new Element();
  const edit = new Element();
  const status = new Element();
  const save = new Element();
  const saveResult = new Element();
  const verify = new Element();
  const verifyResult = new Element();
  const domainCard = new Element();
  const addDomain = new Element();
  const document = new Element();
  const requests = [];

  let reloads = 0;
  const location = { hash, pathname: '/admin/cloudflare', search: '', reload: () => reloads++ };
  const history = { replaceState() { location.hash = ''; } };
  const modal = {
    shown: false,
    show(relatedTarget) {
      dialog.emit('show.bs.modal', { relatedTarget });
      this.shown = true;
      dialog.emit('shown.bs.modal');
    },
    hide() {
      dialog.emit('hide.bs.modal');
      this.shown = false;
      dialog.emit('hidden.bs.modal');
    },
  };

  Object.assign(input, { name: 'TIAOTIAOMAO_SOURCE_IP', value });
  form.dataset.plugin = 'cloudflare';
  form.elements = {};
  form.nodes = {
    '[data-plugin-origin-auto]': controls,
    '#plugin-origin-status': status,
    '#plugin-save-result': saveResult,
    '#plugin-verify-result': verifyResult,
    'button[type=submit]': save,
    '.plugin-field input': [input],
  };
  controls.dataset.pluginOriginAuto = String(auto);
  controls.nodes = {
    input,
    '[data-plugin-origin-detect]': detect,
    '[data-plugin-origin-edit]': edit,
  };
  document.body = { dataset: {} };
  domainCard.dataset.ready = 'false';
  addDomain.dataset.action = 'cf-add-one';
  addDomain.closest = (selector) => selector === 'tr' ? { dataset: { domain: 'origin.example' } } : null;
  document.createElement = () => new Element();
  document.nodes = {
    '#plugin-settings-toggle': trigger,
    '#cloudflare-settings-dialog': dialog,
    '#plugin-form': form,
    '#cf-card': domainCard,
  };
  const fetch = (url, options) => new Promise((resolve) => {
    requests.push({ url, options, respond(status, body) {
      resolve({ status, ok: status >= 200 && status < 300, json: async () => body });
    } });
  });
  const window = { location, history, tabler: { Modal: { getOrCreateInstance: () => modal } } };
  runInNewContext(script, { document, window, location, fetch });

  return {
    trigger, form, status, input, detect, edit, saveResult, verifyResult, modal, requests, addDomain,
    reloads: () => reloads,
    add: () => document.emit('click', { target: { closest: (selector) => (
      selector === '[data-action]' ? addDomain : null
    ) } }),
    verify: () => form.emit('click', { target: { closest: (selector) => (
      selector === '[data-plugin-verify]' ? verify : null
    ) } }),
  };
}

async function respond(request, status, body) {
  request.respond(status, body);
  await new Promise(setImmediate);
}

test('打开未配置的浮窗只自动填表，点击保存才发送配置', async () => {
  const ui = setup();
  assert.equal(ui.requests.length, 0);
  ui.trigger.emit('click');
  assert.equal(ui.modal.shown, true);
  ui.detect.emit('click');
  assert.equal(ui.requests.length, 1);
  assert.equal(ui.requests[0].url, detectPath);
  await respond(ui.requests[0], 200, { ip: '8.8.4.4' });
  assert.equal(ui.input.value, '8.8.4.4');
  assert.match(ui.status.textContent, /核对并保存/);
  assert.equal(ui.requests.length, 1);

  ui.form.emit('submit');
  assert.equal(ui.requests[1].url, savePath);
  assert.deepEqual(JSON.parse(ui.requests[1].options.body), {
    settings: { TIAOTIAOMAO_SOURCE_IP: '8.8.4.4' },
  });
  await respond(ui.requests[1], 200, {});
  assert.equal(ui.reloads(), 1);
});

test('进入已有配置的浮窗保留输入，手动检测失败保留原值并可重试', async () => {
  const ui = setup({ auto: false, value: '8.8.8.8', hash: '#plugin-settings' });
  assert.equal(ui.modal.shown, true);
  assert.equal(ui.input.value, '8.8.8.8');
  assert.equal(ui.requests.length, 0);
  ui.detect.emit('click');
  await respond(ui.requests[0], 502, { error: '检测失败' });
  assert.equal(ui.input.value, '8.8.8.8');
  assert.match(ui.status.textContent, /重试或手动填写/);
  ui.detect.emit('click');
  await respond(ui.requests[1], 200, { ip: '2606:4700::1111' });
  assert.equal(ui.input.value, '2606:4700::1111');
});

test('关闭浮窗和点击手动编辑后，旧响应不覆盖内容', async () => {
  const ui = setup();
  ui.trigger.emit('click');
  ui.modal.hide();
  assert.equal(ui.trigger.focused, true);
  ui.trigger.emit('click');
  assert.equal(ui.requests.length, 2);
  await respond(ui.requests[0], 200, { ip: '1.1.1.1' });
  assert.equal(ui.input.value, '');
  ui.edit.emit('click');
  assert.equal(ui.input.focused, true);
  assert.equal(ui.input.selected, true);
  ui.input.value = '8.8.4.4';
  ui.input.emit('input');
  await respond(ui.requests[1], 200, { ip: '1.0.0.1' });
  assert.equal(ui.input.value, '8.8.4.4');
  ui.modal.hide();
  ui.trigger.emit('click');
  assert.equal(ui.requests.length, 2);
});

test('配置不完整时，接入域名按钮打开同一个浮窗并在关闭后恢复焦点', () => {
  const ui = setup({ auto: false, value: '8.8.8.8' });
  ui.add();
  assert.equal(ui.modal.shown, true);
  assert.equal(ui.requests.length, 0);
  ui.modal.hide();
  assert.equal(ui.addDomain.focused, true);
});

test('保存与连接测试失败后仍在浮窗内，检测中的响应不会覆盖已提交字段', async () => {
  const ui = setup({ auto: false, value: '8.8.8.8' });
  ui.trigger.emit('click');
  ui.detect.emit('click');
  ui.form.emit('submit');
  ui.verify();
  assert.equal(ui.requests[2].url, verifyPath);
  await respond(ui.requests[0], 200, { ip: '1.1.1.1' });
  await respond(ui.requests[1], 400, { error: '无法保存设置' });
  await respond(ui.requests[2], 200, { ok: false, message: '令牌已过期' });
  assert.equal(ui.input.value, '8.8.8.8');
  assert.equal(ui.modal.shown, true);
  assert.equal(ui.reloads(), 0);
  assert.equal(ui.saveResult.children[0].children[0].textContent, '无法保存设置');
  assert.equal(ui.verifyResult.children[0].children[0].textContent, '令牌已过期');
});
