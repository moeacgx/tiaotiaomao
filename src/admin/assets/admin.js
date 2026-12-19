/* 跳跳猫 TiaoTiaoMao 后台页面脚本：Tabler UI 兼容版本，原生 JS，不依赖任何外部资源。 */
(function () {
  'use strict';

  var $ = function (sel, root) { return (root || document).querySelector(sel); };
  var $$ = function (sel, root) { return Array.prototype.slice.call((root || document).querySelectorAll(sel)); };
  var page = document.body.dataset.page;

  // ---------- 侧栏折叠（手机） ----------
  document.addEventListener('click', function (e) {
    var toggle = e.target.closest('[data-action="toggle-aside"]');
    if (!toggle) { return; }
    var menu = $('#aside-menu');
    if (!menu) { return; }
    menu.classList.toggle('show');
  });
  document.addEventListener('click', function (e) {
    var link = e.target.closest('.aside-link');
    var menu = $('#aside-menu');
    if (link && menu && menu.classList.contains('show')) {
      menu.classList.remove('show');
    }
  });

  // ---------- 提示 ----------
  function toast(message, kind) {
    var box = $('#toasts');
    if (!box) { return; }
    var el = document.createElement('div');
    // Tabler（Bootstrap）用 .toast:not(.show) 隐藏提示条，必须有 show 才会显示
    el.className = 'toast ' + (kind || 'ok') + ' show';
    var iconHtml = kind === 'err' ? '<svg class="icon"><use href="#icon-alert-circle"/></svg>' : kind === 'info' ? '<svg class="icon"><use href="#icon-info-circle"/></svg>' : '<svg class="icon"><use href="#icon-circle-check"/></svg>';
    el.innerHTML = iconHtml + '<div class="toast-content"></div>';
    $('.toast-content', el).textContent = message;
    box.appendChild(el);
    setTimeout(function () { el.remove(); }, kind === 'err' ? 8000 : 4000);
  }

  // 刷新页面后还要显示的提示
  function flash(message, kind) {
    try { sessionStorage.setItem('flash', JSON.stringify({ message: message, kind: kind || 'ok' })); } catch (e) { /* 忽略 */ }
  }
  try {
    var pending = sessionStorage.getItem('flash');
    if (pending) {
      sessionStorage.removeItem('flash');
      var f = JSON.parse(pending);
      toast(f.message, f.kind);
    }
  } catch (e) { /* 忽略 */ }

  // ---------- 请求 ----------
  function api(method, url, body, signal, keepDraft) {
    var options = { method: method, headers: {}, credentials: 'same-origin' };
    if (signal) { options.signal = signal; }
    if (body !== undefined) {
      options.headers['Content-Type'] = 'application/json';
      options.body = JSON.stringify(body);
    }
    return fetch(url, options).then(function (res) {
      return res.json().catch(function () { return null; }).then(function (data) {
        if (signal && signal.aborted) { throw new Error('请求已取消'); }
        if (res.status === 401) {
          if (!keepDraft) { location.href = '/admin/login'; }
          throw new Error('登录已过期，请重新登录');
        }
        if (!res.ok) {
          var error = new Error((data && data.error) || ('请求失败（状态码 ' + res.status + '）'));
          if (data && data.field) { error.field = data.field; }
          if (res.status >= 500 && !(data && data.error)) { error.uncertain = true; }
          throw error;
        }
        return data;
      });
    }, function () {
      var error = new Error('无法连接服务器，请检查网络后重试');
      error.uncertain = true;
      throw error;
    });
  }

  function busy(button, on) {
    if (!button) { return; }
    if (on) {
      button.dataset.label = button.textContent;
      button.disabled = true;
      button.textContent = '处理中…';
    } else {
      button.disabled = false;
      if (button.dataset.label) { button.textContent = button.dataset.label; }
    }
  }

  function fail(err) { toast(err && err.message ? err.message : '操作失败', 'err'); }

  // ---------- 页内弹窗 ----------
  // 用 Tabler 自带的模态框（bootstrap.Modal）代替浏览器的 prompt / confirm：
  //   askInput(选项)   → Promise<string|null>，取消、Esc、点遮罩都返回 null
  //   askConfirm(选项) → Promise<boolean>，只有点确认按钮才是 true
  // 选项里的文字一律按纯文本写进页面，域名、名称里带 < > 也不会被当成 HTML。
  var dialogSeq = 0;

  // 这份 tabler.min.js 是 UMD 包，只导出全局 `tabler`（tabler.Modal），不会放出 window.bootstrap；
  // 两个名字都认，哪个在就用哪个。都没有就返回 null。
  function modalClass() {
    if (window.bootstrap && window.bootstrap.Modal) { return window.bootstrap.Modal; }
    if (window.tabler && window.tabler.Modal) { return window.tabler.Modal; }
    return null;
  }

  function buildDialog(o) {
    var id = 'mh-dialog-' + (++dialogSeq);
    var tone = o.danger ? 'danger' : 'primary';
    var root = document.createElement('div');
    root.className = 'modal modal-blur fade mh-dialog';
    root.tabIndex = -1;
    root.setAttribute('role', o.input ? 'dialog' : 'alertdialog');
    root.setAttribute('aria-modal', 'true');
    root.setAttribute('aria-labelledby', id + '-title');
    root.innerHTML =
      '<div class="modal-dialog modal-dialog-centered" role="document">' +
      '<form class="modal-content" novalidate>' +
      '<div class="modal-status bg-' + (o.danger ? 'danger' : 'primary') + '"></div>' +
      '<div class="modal-header">' +
      '<h5 class="modal-title" id="' + id + '-title"><span class="dialog-badge dialog-badge-' + tone + '"><svg class="icon"><use href=""/></svg></span><span data-role="title"></span></h5>' +
      '<button type="button" class="btn-close" data-bs-dismiss="modal" aria-label="关闭"></button>' +
      '</div>' +
      '<div class="modal-body">' +
      '<div class="dialog-subject" data-role="subject" hidden></div>' +
      '<p class="dialog-message" data-role="message" hidden></p>' +
      '<ul class="dialog-items" data-role="items" hidden></ul>' +
      '<div class="dialog-field" data-role="field" hidden>' +
      '<label class="form-label" for="' + id + '-input" data-role="label"></label>' +
      '<input type="text" class="form-control" id="' + id + '-input" autocomplete="off" spellcheck="false">' +
      '<div class="form-feedback" data-role="feedback" role="alert"></div>' +
      '</div>' +
      '</div>' +
      '<div class="modal-footer">' +
      '<button type="button" class="btn btn-ghost" data-bs-dismiss="modal" data-role="cancel"></button>' +
      '<button type="submit" class="btn btn-' + tone + '" data-role="ok"></button>' +
      '</div>' +
      '</form></div>';
    var part = function (name) { return $('[data-role="' + name + '"]', root); };
    var d = {
      root: root,
      form: $('form', root),
      input: $('input', root),
      feedback: part('feedback'),
      cancel: part('cancel'),
      ok: part('ok')
    };
    $('use', root).setAttribute('href', o.icon || (o.danger ? '#icon-alert-triangle' : '#icon-info-circle'));
    part('title').textContent = o.title || '';
    if (o.message) { part('message').textContent = o.message; part('message').hidden = false; }
    if (o.subject) {
      var subject = part('subject');
      if (o.subjectLabel) {
        var tag = document.createElement('small');
        tag.className = 'dialog-subject-label';
        tag.textContent = o.subjectLabel;
        subject.appendChild(tag);
      }
      var value = document.createElement('span');
      value.textContent = o.subject;
      subject.appendChild(value);
      subject.hidden = false;
    }
    if (o.items && o.items.length) {
      var list = part('items');
      var shown = o.items.slice(0, 8);
      shown.forEach(function (name) {
        var li = document.createElement('li');
        li.textContent = name;
        list.appendChild(li);
      });
      if (o.items.length > shown.length) {
        var more = document.createElement('li');
        more.className = 'dialog-items-more';
        more.textContent = '…以及另外 ' + (o.items.length - shown.length) + ' 个';
        list.appendChild(more);
      }
      list.hidden = false;
    }
    if (o.input) {
      part('field').hidden = false;
      part('label').textContent = o.label || '';
      d.input.value = o.value || '';
      if (o.placeholder) { d.input.placeholder = o.placeholder; }
      if (o.maxLength) { d.input.maxLength = o.maxLength; }
    }
    if (o.hideConfirm) { d.ok.hidden = true; }
    d.cancel.textContent = o.cancelText || '取消';
    d.ok.textContent = o.confirmText || (o.input ? '保存' : '确定');
    return d;
  }

  function openDialog(o) {
    var cancelled = o.input ? null : false;
    return new Promise(function (resolve) {
      var Modal = modalClass();
      if (!Modal) {
        // 组件没加载出来时宁可什么都不做，也不能当作用户点了确认
        toast('页面组件没有加载完整，请刷新页面后重试', 'err');
        resolve(cancelled);
        return;
      }
      var d = buildDialog(o);
      var result = cancelled;
      document.body.appendChild(d.root);
      var modal = new Modal(d.root);
      d.form.addEventListener('submit', function (e) {
        e.preventDefault();
        if (o.input) {
          if (!o.allowEmpty && !d.input.value.trim()) {
            d.input.classList.add('is-invalid');
            d.feedback.textContent = '这一项不能为空';
            d.input.focus();
            return;
          }
          result = d.input.value;
        } else {
          result = true;
        }
        modal.hide();
      });
      d.input.addEventListener('input', function () {
        d.input.classList.remove('is-invalid');
        d.feedback.textContent = '';
      });
      d.root.addEventListener('shown.bs.modal', function () {
        if (o.input) {
          d.input.focus();
          d.input.select();
        } else if (o.danger) {
          d.cancel.focus(); // 删除类弹窗默认停在「取消」上，手滑按回车不会删
        } else {
          d.ok.focus();
        }
      });
      d.root.addEventListener('hidden.bs.modal', function () {
        modal.dispose();
        d.root.remove();
        resolve(result);
      });
      modal.show();
    });
  }

  function askInput(o) {
    var opts = Object.assign({}, o, { input: true });
    return openDialog(opts);
  }
  function askConfirm(o) { return openDialog(Object.assign({}, o, { input: false })); }

  // ---------- 表单校验 ----------
  function fieldOf(input) { return input.closest('.form-group'); }
  function setError(input, message) {
    var field = fieldOf(input);
    if (!field) { return; }
    input.classList.add('is-invalid');
    var box = $('.form-feedback', field);
    if (box) { box.textContent = message; } else {
      var feedback = document.createElement('div');
      feedback.className = 'form-feedback';
      feedback.textContent = message;
      field.appendChild(feedback);
    }
  }
  function clearErrors(form) {
    $$('input.is-invalid, select.is-invalid, textarea.is-invalid', form).forEach(function (f) { f.classList.remove('is-invalid'); });
    $$('.form-feedback', form).forEach(function (e) { e.textContent = ''; });
  }
  function firstInvalid(form) {
    var field = $('.form-group .is-invalid', form);
    if (field) { field.focus(); }
  }

  function initAccount() {
    var unavailable = $('[data-account-unavailable]');
    if (typeof fetch !== 'function') { return; }
    var uncertain = '未能确认账号是否保存。请先到登录页核对账号，再决定是否重试。';
    $$('[data-account-form]').forEach(function (form) {
      var errorBox = $('[data-account-error]', form);
      var button = $('button[type="submit"]', form);
      var fields = form.elements;
      var changingPassword = Boolean(fields.new_password);

      function accountError(input, message) {
        setError(input, message);
        input.setAttribute('aria-invalid', 'true');
      }

      form.addEventListener('input', function (event) {
        var input = event.target;
        if (!input.hasAttribute('aria-invalid')) { return; }
        input.removeAttribute('aria-invalid');
        input.classList.remove('is-invalid');
        $('.form-feedback', fieldOf(input)).textContent = '';
      });
      if (changingPassword) {
        fields.confirm_password.addEventListener('blur', function () {
          if (fields.confirm_password.value && fields.new_password.value !== fields.confirm_password.value) {
            accountError(fields.confirm_password, '两次输入的新密码不一致');
          }
        });
      }

      form.addEventListener('submit', function (event) {
        event.preventDefault();
        if (button.disabled) { return; }
        clearErrors(form);
        $$('[aria-invalid]', form).forEach(function (field) { field.removeAttribute('aria-invalid'); });
        errorBox.hidden = true;

        var data = { current_password: fields.current_password.value };
        if (changingPassword) {
          data.new_password = fields.new_password.value;
          data.confirm_password = fields.confirm_password.value;
          if (!data.new_password) { accountError(fields.new_password, '请输入新密码'); }
          if (data.new_password !== data.confirm_password) {
            accountError(fields.confirm_password, '两次输入的新密码不一致');
          }
        } else {
          data.username = fields.username.value.trim();
          if (!data.username) { accountError(fields.username, '请输入新用户名'); }
        }
        if ($('.is-invalid', form)) { firstInvalid(form); return; }

        busy(button, true);
        api('PUT', form.getAttribute('action'), data).then(function (result) {
          if (!result || result.ok !== true) { throw new Error(uncertain); }
          location.replace('/admin/login?account_updated=1');
        }).catch(function (error) {
          var field = fields.namedItem(error.field || '');
          if (field && fieldOf(field)) {
            accountError(field, error.message);
            field.focus();
          } else {
            errorBox.textContent = error.uncertain ? uncertain : error.message;
            errorBox.hidden = false;
            errorBox.focus();
          }
          busy(button, false);
        });
      });
      button.disabled = false;
    });
    if (unavailable) { unavailable.hidden = true; }
  }

  // ---------- 时间 ----------
  $$('time[data-ts]').forEach(function (t) {
    var d = new Date(Number(t.dataset.ts) * 1000);
    t.textContent = d.toLocaleString('zh-CN', { hour12: false });
  });

  // ---------- 复制 ----------
  function copyText(text) {
    if (navigator.clipboard && window.isSecureContext) {
      return navigator.clipboard.writeText(text).then(function () { return true; }, function () { return legacyCopy(text); });
    }
    return Promise.resolve(legacyCopy(text));
  }
  function legacyCopy(text) {
    var focused = document.activeElement;
    var ta = document.createElement('textarea');
    ta.value = text;
    ta.style.position = 'fixed';
    ta.style.opacity = '0';
    ($('.modal.show') || document.body).appendChild(ta);
    ta.select();
    var ok = false;
    try { ok = document.execCommand('copy'); } catch (e) { ok = false; }
    ta.remove();
    if (focused) { focused.focus({ preventScroll: true }); }
    return ok;
  }

  // ---------- 标签页 ----------
  $$('.nav-tabs .nav-link[data-tab]').forEach(function (btn) {
    btn.addEventListener('click', function () {
      var container = btn.closest('.card') || btn.closest('[data-tabs-container]');
      $$('.nav-tabs .nav-link', container).forEach(function (b) { b.classList.toggle('active', b === btn); });
      $$('.tab-pane', container).forEach(function (p) { p.classList.toggle('active', p.dataset.pane === btn.dataset.tab); });
    });
  });

  // 兼容旧选择器
  $$('.tabs button[data-tab]').forEach(function (btn) {
    btn.addEventListener('click', function () {
      var card = btn.closest('.card');
      $$('.tabs button', card).forEach(function (b) { b.classList.toggle('active', b === btn); });
      $$('.tab-panel', card).forEach(function (p) { p.hidden = p.dataset.panel !== btn.dataset.tab; });
    });
  });

  // ---------- 全选 ----------
  document.addEventListener('change', function (e) {
    var el = e.target.closest ? e.target.closest('input[data-action="select-all"]') : null;
    if (!el) { return; }
    var table = el.closest('table');
    $$('input.row-check', table).forEach(function (c) { c.checked = el.checked; });
  });

  function checkedDomains(root) {
    return $$('input.row-check:checked', root).map(function (c) { return c.value; });
  }

  function summarize(results, okKey) {
    var failed = results.filter(function (r) { return !r[okKey]; });
    return failed.map(function (r) { return r.root_domain + '：' + r.error; }).join('\n');
  }

  // ---------- 点击动作 ----------
  var actions = {
    'url-qr': showUrlQr,
    'copy': function (el) {
      Promise.resolve(copyText(el.dataset.text)).then(function (ok) {
        if (ok) { toast('已复制：' + el.dataset.text); } else { toast('复制失败，请手动选中复制', 'err'); }
      });
    },

    // ----- 接口与 MCP -----
    'copy-text': function (el) {
      Promise.resolve(copyText(el.dataset.text)).then(function (ok) {
        if (ok) { toast('已复制'); } else { toast('复制失败，请手动选中复制', 'err'); }
      });
    },
    'reload-calls': function () { loadCalls(); },
    'calls-prev': function () {
      if (callsState.page > 1) { callsState.page -= 1; loadCalls(); }
    },
    'calls-next': function () { callsState.page += 1; loadCalls(); },
    'copy-pre': function (el) {
      var pre = document.getElementById(el.dataset.target);
      if (!pre) { return; }
      Promise.resolve(copyText(pre.textContent)).then(function (ok) {
        if (ok) { toast('已复制'); } else { toast('复制失败，请手动选中复制', 'err'); }
      });
    },
    'copy-key': function () {
      var input = $('#key-plain');
      input.select();
      Promise.resolve(copyText(input.value)).then(function (ok) {
        if (ok) { toast('密钥已复制，请妥善保存'); } else { toast('复制失败，请手动选中输入框里的密钥复制', 'err'); }
      });
    },
    'toggle-key': function (el) {
      var row = el.closest('.key-row');
      var disable = row.dataset.disabled !== 'true';
      api('PUT', '/admin/api/keys/' + row.dataset.id + '/disabled', { disabled: disable })
        .then(function () { flash(disable ? 'API 和 MCP 已同时禁用这把密钥' : 'API 和 MCP 已同时启用这把密钥'); location.reload(); }, fail);
    },
    'delete-key': function (el) {
      var row = el.closest('.key-row');
      askConfirm({
        title: '删除密钥',
        icon: '#icon-trash',
        subject: row.dataset.name + ' · #' + row.dataset.id,
        subjectLabel: '密钥',
        message: '删除后，这把密钥将立即失去 API 和 MCP 访问权限，无法恢复。',
        danger: true,
        confirmText: '删除'
      }).then(function (ok) {
        if (!ok) { return; }
        return api('DELETE', '/admin/api/keys/' + row.dataset.id)
          .then(function () { flash('密钥已删除'); location.reload(); }, fail);
      });
    },

    // ----- 域名池 -----
    'delete-domain': function (el) { deleteDomains([el.closest('tr').dataset.domain], el); },
    'delete-selected': function (el) {
      var list = checkedDomains(el.closest('section') || el.closest('[data-pool]'));
      if (!list.length) { toast('请先勾选要删除的域名', 'err'); return; }
      deleteDomains(list, el);
    },
    'edit-note': function (el) {
      var row = el.closest('tr');
      askInput({
        title: '编辑备注',
        icon: '#icon-edit',
        subject: row.dataset.domain,
        subjectLabel: '根域名',
        label: '备注',
        placeholder: '留空表示清除备注',
        value: row.dataset.note || '',
        allowEmpty: true,
        maxLength: 500,
        confirmText: '保存'
      }).then(function (note) {
        if (note === null) { return; }
        return api('PUT', '/admin/api/domains/' + encodeURIComponent(row.dataset.domain), { note: note.trim() })
          .then(function () { flash('备注已保存'); location.reload(); }, fail);
      });
    },

    // ----- 短链 -----
    // 窄屏卡片是 li，宽屏是 tr，找共同的 data-id 容器
    'delete-url': function (el) {
      var row = el.closest('[data-id]');
      askConfirm({
        title: '删除短链',
        icon: '#icon-trash',
        danger: true,
        subject: row.dataset.name,
        message: '已经发出的这条短链会失效，删除后不能恢复。',
        confirmText: '删除短链'
      }).then(function (yes) {
        if (!yes) { return; }
        return api('DELETE', '/admin/api/urls/' + row.dataset.id)
          .then(function () { flash('短链已删除'); location.reload(); }, fail);
      });
    },
    // 窄屏卡片里的备注：点一下在单行省略和全文之间切换
    'expand-note': function (el) {
      var open = el.classList.toggle('is-open');
      el.setAttribute('aria-expanded', open ? 'true' : 'false');
    },
    'remove-from-category': function (el) {
      var row = el.closest('[data-id]');
      var cat = el.closest('[data-category]').dataset.category;
      askConfirm({
        title: '移出分类',
        icon: '#icon-folder-off',
        danger: true,
        subject: row.dataset.name,
        message: '把这条短链移出当前分类。短链本身不会被删除。',
        confirmText: '移出分类'
      }).then(function (yes) {
        if (!yes) { return; }
        return api('DELETE', '/admin/api/urls/' + row.dataset.id + '/categories/' + cat)
          .then(function () { flash('已移出分类'); location.reload(); }, fail);
      });
    },

    // ----- 分类 -----
    'edit-category': function (el) {
      var row = el.closest('tr');
      var modal = $('#category-modal');
      var form = $('#category-edit-form');
      var Modal = modalClass();
      if (!modal || !form || !Modal) { toast('页面组件没有加载完整，请刷新页面后重试', 'err'); return; }
      clearErrors(form);
      form.elements.id.value = row.dataset.id;
      form.elements.name.value = row.dataset.name;
      form.elements.note.value = row.dataset.note;
      Modal.getOrCreateInstance(modal).show();
    },
    'delete-category': function (el) {
      var row = el.closest('tr');
      askConfirm({
        title: '删除分类',
        icon: '#icon-trash',
        danger: true,
        subject: row.dataset.name,
        message: '分类里的短链不会被删除，只是不再属于这个分类。删除后不能恢复。',
        confirmText: '删除分类'
      }).then(function (yes) {
        if (!yes) { return; }
        return api('DELETE', '/admin/api/categories/' + row.dataset.id)
          .then(function () { flash('分类已删除'); location.reload(); }, fail);
      });
    },

    // ----- 拨测监测 -----
    'run-monitor': function (el) {
      startMonitor({ pool: $('#run-pool').value }, el);
    },
    'check-one': function (el) {
      startMonitor({ domains: [el.closest('tr').dataset.domain] }, el);
    },

    // ----- Cloudflare -----
    'cf-add-one': function (el) { cloudflareAdd([el.closest('tr').dataset.domain], el); },
    'cf-ssl-flexible': function (el) { cloudflareSslFlexible(el.closest('tr').dataset.domain, el); },
    'cf-add-selected': function (el) {
      var list = checkedDomains($('#cf-card'));
      if (!list.length) { toast('请先勾选要接入的域名', 'err'); return; }
      cloudflareAdd(list, el);
    }
  };

  document.addEventListener('click', function (e) {
    var el = e.target.closest ? e.target.closest('[data-action]') : null;
    if (!el || !actions[el.dataset.action]) { return; }
    actions[el.dataset.action](el, e);
  });

  function deleteDomains(list, button) {
    askConfirm({
      title: list.length === 1 ? '删除域名' : '批量删除域名',
      icon: '#icon-trash',
      danger: true,
      subject: list.length === 1 ? list[0] : '已选 ' + list.length + ' 个域名',
      items: list.length === 1 ? null : list,
      message: '只删除池子里的记录，不改已经发出的短链。已经接入 Cloudflare 的域名会先清理它的 @ 和 * 解析记录。',
      confirmText: list.length === 1 ? '删除域名' : '删除 ' + list.length + ' 个域名'
    }).then(function (yes) {
      if (yes) { runDeleteDomains(list, button); }
    });
  }

  function runDeleteDomains(list, button) {
    busy(button, true);
    api('DELETE', '/admin/api/domains', { domains: list }).then(function (res) {
      busy(button, false);
      var problems = summarize(res.results, 'removed');
      if (res.deleted_count > 0) {
        flash('已删除 ' + res.deleted_count + ' 个域名' + (problems ? '，有 ' + (res.results.length - res.deleted_count) + ' 个没删掉：\n' + problems : ''), problems ? 'err' : 'ok');
        location.reload();
      } else {
        toast('没有删掉任何域名：\n' + problems, 'err');
      }
    }, function (err) { busy(button, false); fail(err); });
  }

  // ---------- 域名池页 ----------
  function initDomains() {
    var dialog = $('#domain-access-modal');
    var Modal = modalClass();
    var access = dialog && Modal ? new Modal(dialog) : null;
    var active;
    var reloadAfterClose = false;
    var pendingRequest = false;
    if (access) {
      var accessForm = $('form', dialog);
      var method = accessForm.elements.access_method;
      var submit = $('button[type=submit]', dialog);
      var close = $('.btn-close', dialog);
      var feedback = $('[data-access-feedback]', dialog);

      function showFeedback(message, tone) {
        feedback.hidden = !message;
        feedback.className = 'alert alert-' + tone + ' mt-3 mb-0 text-break';
        feedback.textContent = message;
      }
      function updateMethod() {
        var automatic = method && method.value === 'cloudflare';
        $('[data-access-manual]', dialog).hidden = automatic;
        if (method) { $('[data-access-auto]', dialog).hidden = !automatic; }
        submit.textContent = automatic ? '自动接入并验证' : '验证域名';
        showFeedback('', 'info');
      }
      function setAccessState(badge, pooled) {
        badge.className = 'badge ' + (pooled ? 'bg-green-lt' : 'bg-secondary-lt');
        badge.textContent = pooled ? '可用' : '待验证';
      }
      function openAccess(domain, pool, prefix, pooled, trigger, row) {
        active = { domain: domain, trigger: trigger, row: row };
        var entry = pool === 'entry';
        var host = (entry ? prefix : '*') + '.' + domain;
        $$('[data-access-host]', dialog).forEach(function (item) { item.textContent = host; });
        $('[data-access-pool]', dialog).textContent = { entry: '入口域名', transit: '中转域名', exit: '出口域名' }[pool];
        $('[data-access-wildcard]', dialog).hidden = entry;
        setAccessState($('[data-access-state]', dialog), pooled);
        accessForm.reset();
        updateMethod();
        access.show(trigger);
      }

      document.addEventListener('click', function (event) {
        var button = event.target.closest('[data-action="domain-access"]');
        if (!button) { return; }
        var row = button.closest('tr');
        openAccess(row.dataset.domain, row.closest('[data-pool]').dataset.pool, row.dataset.prefix, row.dataset.pooled === 'true', button, row);
      });
      dialog.addEventListener('shown.bs.modal', function () { close.focus(); });
      dialog.addEventListener('hide.bs.modal', function (event) {
        if (pendingRequest) { event.preventDefault(); }
      });
      dialog.addEventListener('hidden.bs.modal', function () {
        if (reloadAfterClose) { location.reload(); return; }
        if (active && active.trigger) { active.trigger.focus(); }
      });
      accessForm.addEventListener('change', updateMethod);
      accessForm.addEventListener('submit', function (event) {
        event.preventDefault();
        if (!active || pendingRequest) { return; }
        var chosen = method ? method.value : 'manual';
        pendingRequest = true;
        busy(submit, true);
        var controls = $$('input, button[data-bs-dismiss]', dialog);
        controls.forEach(function (control) { control.disabled = true; });
        showFeedback(chosen === 'cloudflare' ? '正在配置解析和证书，随后验证公网回源…' : '正在验证解析、公网连接和回源…', 'info');
        api('POST', '/admin/api/domains/' + encodeURIComponent(active.domain) + '/access', { method: chosen })
          .then(function (result) {
            var message = result.message;
            if (result.cloudflare && result.cloudflare.ns_records.length) {
              message += '。请在域名注册商设置 NS 为 ' + result.cloudflare.ns_records.join('、') + '。';
            }
            showFeedback(message, result.pooled ? 'success' : 'warning');
            setAccessState($('[data-access-state]', dialog), result.pooled);
            var row = active.row;
            if (row) {
              var count = $('[data-access-count]', row.closest('[data-pool]'));
              count.textContent = Number(count.textContent) + Number(result.pooled) - Number(row.dataset.pooled === 'true');
              setAccessState($('[data-access-state]', row), result.pooled);
              row.dataset.pooled = String(result.pooled);
            }
          }, function (error) {
            showFeedback(error.message, 'danger');
          }).finally(function () {
            pendingRequest = false;
            controls.forEach(function (control) { control.disabled = false; });
            busy(submit, false);
            submit.focus();
          });
      });
    }

    function toggleEntryFields(select) {
      var form = select.closest('form');
      $$('[data-entry-only]', form).forEach(function (f) { f.style.display = select.value === 'entry' ? '' : 'none'; });
    }
    ['#d-pool', '#b-pool'].forEach(function (sel) {
      var select = $(sel);
      if (!select) { return; }
      select.addEventListener('change', function () { toggleEntryFields(select); });
      toggleEntryFields(select);
    });

    var form = $('#domain-form');
    if (form) {
      form.addEventListener('submit', function (e) {
        e.preventDefault();
        var button = $('button[type=submit]', form);
        if (button.disabled) { return; }
        var errorBox = $('[data-domain-add-error]', form);
        errorBox.hidden = true;
        clearErrors(form);
        var pool = form.elements.pool.value;
        var root = form.elements.root_domain.value.trim();
        var prefix = form.elements.prefix.value.trim();
        if (!root) { setError(form.elements.root_domain, '请填写根域名'); }
        else if (!/^[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)+\.?$/.test(root)) { setError(form.elements.root_domain, '根域名格式不对，例如 example.com'); }
        if (pool === 'entry') {
          if (!prefix) { setError(form.elements.prefix, '入口域名必须填写前缀'); }
          else if (!/^[A-Za-z0-9]([A-Za-z0-9-]*[A-Za-z0-9])?$/.test(prefix)) { setError(form.elements.prefix, '前缀只能用字母、数字和连字符'); }
        }
        if ($('.form-group .is-invalid', form)) { firstInvalid(form); return; }
        busy(button, true);
        api('POST', '/admin/api/domains', {
          root_domain: root, pool: pool, prefix: pool === 'entry' ? prefix : null, note: form.elements.note.value.trim() || null
        }).then(function (result) {
          if (access) {
            reloadAfterClose = true;
            openAccess(result.root_domain, pool, prefix.toLowerCase(), false, button, null);
          } else {
            location.reload();
          }
        }, function (err) {
          busy(button, false);
          errorBox.textContent = err.message;
          errorBox.hidden = false;
        });
      });
    }

    var batch = $('#batch-form');
    if (batch) {
      batch.addEventListener('submit', function (e) {
        e.preventDefault();
        clearErrors(batch);
        var pool = batch.elements.pool.value;
        var defaultPrefix = batch.elements.prefix.value.trim();
        var lines = batch.elements.text.value.split(/\r?\n/).map(function (l) { return l.trim(); }).filter(Boolean);
        if (!lines.length) { setError(batch.elements.text, '请至少填写一行域名'); firstInvalid(batch); return; }
        var domains = lines.map(function (line) {
          var parts = line.split(/[\s,，\t]+/).filter(Boolean);
          if (pool === 'entry') {
            return { root_domain: parts[0], pool: pool, prefix: parts[1] || defaultPrefix || null, note: parts.slice(2).join(' ') || null };
          }
          return { root_domain: parts[0], pool: pool, prefix: null, note: parts.slice(1).join(' ') || null };
        });
        var button = $('button[type=submit]', batch);
        busy(button, true);
        api('POST', '/admin/api/domains/batch', { domains: domains }).then(function (res) {
          busy(button, false);
          if (res.failed === 0) {
            flash('已添加 ' + res.added + ' 个域名，可以逐条配置接入。');
            location.reload();
            return;
          }
          var box = $('#batch-result');
          box.innerHTML = '';
          res.results.forEach(function (r) {
            var item = document.createElement('div');
            item.className = 'result ' + (r.success ? 'ok' : 'fail');
            item.textContent = (r.success ? '[OK] ' : '[FAIL] ') + r.root_domain + (r.success ? ' 已添加' : '：' + r.error);
            box.appendChild(item);
          });
          var refresh = document.createElement('button');
          refresh.type = 'button';
          refresh.className = 'btn btn-sm';
          refresh.textContent = '刷新页面查看域名池';
          refresh.addEventListener('click', function () { location.reload(); });
          box.appendChild(refresh);
          toast(res.added + ' 个已添加，' + res.failed + ' 个失败，详情见下方', res.added ? 'info' : 'err');
        }, function (err) { busy(button, false); fail(err); });
      });
    }
  }

  // ---------- 短链页 ----------
  function showUrlQr(button) {
    var dialog = $('#url-qr-modal');
    var Modal = modalClass();
    if (!dialog || !Modal || !window.qrcode) {
      toast('二维码组件加载失败，请刷新页面后重试', 'err');
      return;
    }

    // 编辑后表格行和卡片会被原位替换，每次从当前记录读取完整的入口短链。
    var row = button.closest('[data-id]');
    var address = $('.addr-link', row).getAttribute('href');
    try {
      var qr = window.qrcode(0, 'M');
      qr.addData(address);
      qr.make();
      // SVG 只包含编码器生成的图形，四周保留四个模块的白边。
      $('#url-qr-picture').innerHTML = qr.createSvgTag({ cellSize: 1, margin: 4, scalable: true });
    } catch (err) {
      toast('二维码生成失败，请复制短链后重试', 'err');
      return;
    }
    $('#url-qr-id').textContent = '#' + row.dataset.id;
    $('#url-qr-name').textContent = row.dataset.name;
    $('#url-qr-address').textContent = address;
    $('[data-action="copy"]', dialog).dataset.text = address;

    var Tooltip = window.tabler?.Tooltip || window.bootstrap?.Tooltip;
    Tooltip?.getInstance(button)?.hide();
    dialog.addEventListener('shown.bs.modal', function () {
      $('.btn-close', dialog).focus();
    }, { once: true });
    dialog.addEventListener('hidden.bs.modal', function () {
      button.focus({ preventScroll: true });
    }, { once: true });
    Modal.getOrCreateInstance(dialog).show(button);
  }

  function initUrls() {
    var openEditor = initUrlEditors(updateList);
    var filter = $('#category-filter');
    if (!filter) { return; }
    var list = $('.url-list-card');
    var mode = $('#urls-mode');
    var all = $('#urls-all');
    var edit = $('#urls-edit');
    var selecting = false;
    var selected = new Set();
    var visible = new Set();

    function sync() {
      $$('.url-check input[value]', list).forEach(function (check) { check.checked = selected.has(check.value); });
      all.disabled = !visible.size;
      all.checked = selected.size > 0 && selected.size === visible.size;
      all.indeterminate = selected.size > 0 && !all.checked;
      $('#urls-selected').textContent = '已选 ' + selected.size + ' 条';
      edit.disabled = !selected.size;
    }
    function setSelecting(on) {
      var top = window.scrollY;
      selecting = on;
      selected.clear();
      list.classList.toggle('is-selecting', on);
      mode.setAttribute('aria-pressed', String(on));
      $('span', mode).textContent = on ? '退出多选' : '多选';
      $('#urls-create').hidden = on;
      $('.url-selection', list).hidden = edit.hidden = !on;
      sync();
      mode.focus({ preventScroll: true });
      window.scrollTo({ top: top, behavior: 'instant' });
    }
    mode.addEventListener('click', function () { setSelecting(!selecting); });
    document.addEventListener('keydown', function (event) {
      if (!selecting || event.key !== 'Escape' || event.isComposing || event.repeat || event.defaultPrevented) { return; }
      if (event.target.closest('.modal') || $('.modal.show')) { return; }
      event.preventDefault();
      // 批量编辑期间复用返回按钮的取消逻辑，保存时按钮已禁用。
      var cancel = $('.url-editor [data-url-cancel]');
      if (cancel) { cancel.click(); return; }
      setSelecting(false);
    });
    filter.addEventListener('change', function () {
      var url = new URL('/admin/urls', location.origin);
      if (filter.value) { url.searchParams.set('category', filter.value); }
      var query = $('#url-search').value;
      if (query) { url.searchParams.set('q', query); }
      selected.clear();
      sync();
      location.href = url.href;
    });
    list.addEventListener('click', function (event) {
      if (!selecting || event.defaultPrevented || event.target.closest('a, button, input, label, [data-bs-toggle]')) { return; }
      var row = event.target.closest('tr[data-id], .url-card[data-id]');
      if (row && visible.has(row.dataset.id)) { $('.url-check input', row).click(); }
    });
    list.addEventListener('change', function (event) {
      if (!selecting) { return; }
      var check = event.target;
      if (check === all) {
        selected = all.checked ? new Set(visible) : new Set();
      } else if (check.matches('.url-check input') && visible.has(check.value)) {
        if (check.checked) { selected.add(check.value); } else { selected.delete(check.value); }
      } else { return; }
      sync();
    });
    edit.addEventListener('click', function () {
      var ids = Array.from(visible).filter(function (id) { return selected.has(id); }).map(Number);
      if (ids.length) { initUrlBatch(openEditor(edit, location.href), ids, filter.options); }
    });
    var applySearch = initUrlSearch(function (shown) {
      visible = shown;
      selected.forEach(function (id) { if (!shown.has(id)) { selected.delete(id); } });
      sync();
    });

    function updateList(result) {
      var matches = !filter.value || result.categories.some(function (category) {
        return String(category.id) === filter.value;
      });
      // 两种布局都由保存后的记录渲染，沿用列表里同一时刻的访问人数。
      var fragments = document.createElement('template');
      fragments.innerHTML = '<table><tbody>' + result.row_html + '</tbody></table><ul>' + result.card_html + '</ul>';
      var items = ['tr', '.url-card'].map(function (selector) {
        var item = selector + '[data-id="' + result.id + '"]';
        var old = $(item, list);
        var replacement = $(item, fragments.content);
        if (!old || !replacement) { throw new Error('已保存，请刷新列表查看最新短链'); }
        return { old: old, replacement: replacement };
      });
      items.forEach(function (item) {
        var old = item.old;
        var replacement = item.replacement;
        disposeTooltips(old);
        if (!matches) { old.remove(); return; }
        var stats = '.td-people, .url-card-people';
        $(stats, replacement).replaceWith($(stats, old));
        old.replaceWith(replacement);
        initTooltips(replacement);
      });
      applySearch();
    }
  }

  // ---------- 短链页：搜索 ----------
  // 编号可以写 12 或 #12。#12 只认编号；12 先认编号，也在名称、短码、入口、目标网址里找。
  function urlMatch(fields, query) {
    var q = String(query || '').trim().toLowerCase();
    if (!q) { return true; }
    var byId = /^#\s*(\d+)$/.exec(q);
    if (byId) { return String(fields.id) === String(Number(byId[1])); }
    if (/^\d+$/.test(q) && String(fields.id) === String(Number(q))) { return true; }
    return ['name', 'code', 'entry', 'target'].some(function (key) {
      return String(fields[key] || '').toLowerCase().indexOf(q) !== -1;
    });
  }

  function initUrlSearch(onFilter) {
    var input = $('#url-search');
    if (!input) { return; }
    // 宽屏是表格行，窄屏是卡片；两套结构同时存在，只有一套可见
    var count = $('#url-count');
    function apply() {
      var rows = $$('tr[data-id], .url-card[data-id]', $('.url-list-card'));
      var totalCount = new Set(rows.map(function (row) { return row.dataset.id; })).size;
      var shown = new Set();
      rows.forEach(function (row) {
        var ok = urlMatch(row.dataset, input.value);
        row.hidden = !ok;
        if (ok) { shown.add(row.dataset.id); }
      });
      onFilter(shown);
      $$('.urls-wrap, .url-cards').forEach(function (layout) { layout.hidden = !shown.size; });
      $('#urls-empty').hidden = shown.size > 0;
      if (count) {
        count.textContent = (input.value.trim() === '' ? '' : '匹配 ' + shown.size + ' 条 / ') + '共 ' + totalCount + ' 条';
      }
    }
    input.value = new URLSearchParams(location.search).get('q') || input.value;
    input.addEventListener('input', apply);
    apply();
    return apply;
  }

  // 单条与批量共用原列表。只在打开时挂载独立草稿，取消同步销毁草稿并恢复原节点。
  function initUrlEditors(updateList) {
    var content = $('.app-content');
    var heading = $('.page-head h1', content);
    var title = heading.textContent;
    var source = location.href;
    var scrollMode = history.scrollRestoration;
    var active = null;
    var reuseEntry = false;

    function restore() {
      var editor = active;
      active = null;
      editor.controller.abort();
      editor.view.remove();
      if (!editor.modal) {
        content.classList.remove('editing-url');
        heading.textContent = title;
      }
      history.scrollRestoration = scrollMode;
      var opener = editor.opener;
      if (!opener.getClientRects().length) {
        // 在编辑期间跨过桌面与卡片断点，聚焦另一套布局中同一条记录。
        opener = $$('a[href$="/edit"]', content).find(function (link) {
          return link.href === editor.opener.href && link.getClientRects().length;
        }) || $('#url-search');
      }
      if (opener) { opener.focus({ preventScroll: true }); }
      window.scrollTo({ top: editor.top, left: editor.left, behavior: 'instant' });
    }

    function cancelEditor() {
      history.replaceState(null, '', source);
      reuseEntry = true;
      restore();
    }

    function openEditor(opener, href, Modal) {
      var view = Modal ? $('#url-editor-template').content.firstElementChild.cloneNode(true) : document.createElement('div');
      var editor = {
        view: view, opener: opener, top: window.scrollY, left: window.scrollX,
        controller: new AbortController(), saving: false,
        finish: function (message, result) {
          if (active !== editor) { return; }
          if (editor.modal) {
            updateList(result);
            editor.saving = false;
            editor.modal.hide();
            toast(message);
            return;
          }
          flash(message);
          var url = new URL(source);
          var search = $('#url-search');
          if (search) {
            if (search.value) { url.searchParams.set('q', search.value); }
            else { url.searchParams.delete('q'); }
          }
          url.hash = '';
          location.replace(url.href);
        }
      };
      active = editor;
      history.scrollRestoration = 'manual';
      // 显式取消把当前记录改回列表。再次编辑复用它，避免历史里堆积编辑页。
      if (reuseEntry) { history.replaceState({ urlEditor: true }, '', href); }
      else { history.pushState({ urlEditor: true }, '', href); }
      if (Modal) {
        $('#url-edit-address', view).textContent = opener.closest('[data-id]').querySelector('.addr-link')?.textContent || '';
        document.body.append(view);
        editor.modal = new Modal(view);
        view.addEventListener('hide.bs.modal', function (event) {
          if (editor.saving) { event.preventDefault(); }
        });
        view.addEventListener('hidden.bs.modal', function () {
          editor.modal.dispose();
          if (editor.fromHistory) { restore(); } else { cancelEditor(); }
        });
        view.addEventListener('keydown', function (event) {
          if (event.key === 'Escape' && event.isComposing) { event.stopImmediatePropagation(); }
        }, true);
        editor.modal.show(opener);
        $('.btn-close', view).focus();
        return editor;
      }
      view.className = 'url-editor';
      content.classList.add('editing-url');
      content.append(view);
      window.scrollTo({ top: 0, behavior: 'instant' });
      view.addEventListener('click', function (event) {
        if (!event.target.closest('[data-url-cancel]')) { return; }
        event.preventDefault();
        if (editor.saving) { return; }
        cancelEditor();
      });
      return editor;
    }

    window.addEventListener('popstate', function (event) {
      reuseEntry = false;
      if (active) {
        if (active.saving) {
          history.pushState({ urlEditor: true }, '', active.opener.href || source);
          return;
        }
        if (active.modal) {
          active.fromHistory = true;
          active.modal.hide();
        } else { restore(); }
      } else if (event.state && event.state.urlEditor) {
        // 后退已丢弃草稿，前进也只恢复列表地址。
        history.replaceState(null, '', source);
        reuseEntry = true;
      }
    });
    content.addEventListener('click', function (event) {
      var link = event.target.closest('a[href^="/admin/urls/"][href$="/edit"]');
      if (!link || event.defaultPrevented || event.button !== 0 ||
          event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) { return; }
      if (active) { event.preventDefault(); return; }
      var Modal = updateList && modalClass();
      if (updateList && !Modal) { return; }
      event.preventDefault();
      var editor = openEditor(link, link.href, Modal);
      var view = editor.view;
      if (!Modal) {
        heading.textContent = '编辑短链';
        view.innerHTML = '<div class="page-toolbar"><span role="status">正在读取短链…</span>' +
          '<button type="button" class="btn btn-ghost ms-auto" data-url-cancel>返回列表</button></div>';
        $('button', view).focus({ preventScroll: true });
      }
      fetch(link.href, { mode: 'same-origin', cache: 'no-store', signal: editor.controller.signal })
        .then(function (response) {
          if (response.redirected || !response.ok) { throw new Error('读取短链失败，请返回列表刷新后重试'); }
          return response.text();
        }).then(function (html) {
          if (active !== editor) { return; }
          var doc = new DOMParser().parseFromString(html, 'text/html');
          var form = $('#url-form', doc);
          if (!form || link.pathname !== '/admin/urls/' + form.dataset.id + '/edit') {
            throw new Error('短链信息已变化，请返回列表刷新后重试');
          }
          if (Modal) { mountUrlDialog(view, form); }
          else { view.replaceChildren(...$$('.app-content > :not(.page-head)', doc)); }
          initUrlForm(editor);
          initTooltips(view, editor.controller.signal);
          if (Modal) {
            $('[role=status]', view).remove();
            $('[data-fields]', view).hidden = false;
            $('button[type=submit]', view).disabled = false;
          }
          $('#u-name', view).focus({ preventScroll: true });
        }).catch(function (error) {
          if (active !== editor) { return; }
          var status = $('[role=status]', view);
          if (status) { status.textContent = '读取短链失败，请返回列表刷新后重试'; }
          else { fail(error); }
        });
    });
    return openEditor;
  }

  // 只移动独立编辑页表单里的原始控件，保留服务端回填、分类多选和短码操作。
  function mountUrlDialog(view, form) {
    var fields = $('[data-fields]', view);
    var basic = $('[data-basic]', fields);
    var options = $('[data-options]', fields);
    var details = $('details', fields);
    var preview = $('#short-preview', form);
    var categories = $('.form-check-group', form);
    var routes = $('#targets-block', form);
    var title = $('#url-edit-title', view);
    title.textContent += ' · 编号 #' + form.dataset.id;
    $('#url-edit-address', view).textContent = $('.addr-link', preview)?.textContent || preview.textContent;
    var notice = $('.app-content > .alert', form.ownerDocument);
    if (notice) { fields.prepend(notice); }
    $$('.form-grid > div', form).forEach(function (group) {
      group.classList.add('form-group');
      var control = $('input[id], select[id]', group);
      if (!control) { return; }
      $('.form-label', group).htmlFor = control.id;
      var feedback = $('.form-feedback', group) || document.createElement('div');
      feedback.className = 'form-feedback';
      if (!feedback.id) { feedback.id = control.id + '-error'; }
      control.setAttribute('aria-describedby', feedback.id);
      group.append(feedback);
    });
    var categoryLabel = $('.form-label', categories.parentElement);
    categoryLabel.id = 'url-category-label';
    categories.setAttribute('role', 'group');
    categories.setAttribute('aria-labelledby', categoryLabel.id);
    categories.parentElement.classList.remove('wide');
    basic.append($('#u-name', form).parentElement, categories.parentElement);
    ['u-entry', 'u-layers', 'u-target-mode', 'u-open-mode', 'u-tp', 'u-ep', 'u-exit', 'u-note'].forEach(function (id) {
      options.append($('#' + id, form).parentElement);
    });
    options.append($('#prefix-length-wrap', form), preview.parentElement);
    $('.targets-head', routes).append($('.target-add', routes));
    $('.targets-options', routes).remove();
    $('[data-routes]', fields).append(routes);
    fields.replaceWith(form);
    form.replaceChildren(fields);
    form.autocomplete = 'off';
    function summary() {
      var mode = form.elements.target_mode.selectedOptions[0].textContent;
      var layers = form.elements.transit_layers.value;
      $('summary span', details).textContent = mode + ' · ' + (layers || '—') + ' 层中转';
    }
    summary();
    form.addEventListener('input', function (event) {
      var input = event.target;
      if (input.classList.contains('is-invalid') && !input.closest('.target-row')) {
        input.classList.remove('is-invalid');
        input.removeAttribute('aria-invalid');
        $('.form-feedback', fieldOf(input)).textContent = '';
      }
      $('[data-save-error]', form).textContent = '';
      if (input.name === 'transit_layers' || input.name === 'target_mode') { summary(); }
    });
    details.addEventListener('toggle', function () {
      if (details.open && !$('.is-invalid', details)) {
        details.scrollIntoView({ block: 'nearest' });
      }
    });
  }

  // 预览中的名称、分类、地址和高亮片段都按纯文本插入。
  function batchNode(tag, text, style) {
    var node = document.createElement(tag);
    node.textContent = text;
    if (style) { node.className = style; }
    return node;
  }

  function drawBatchChanges(container, changes, rule, total) {
    var lines = 0;
    var matches = 0;
    var fragment = document.createDocumentFragment();
    function address(label, parts, match, style) {
      var row = batchNode('div', '', 'batch-value ' + style);
      var code = document.createElement('code');
      parts.forEach(function (part, index) {
        if (index) { code.append(batchNode('mark', match)); }
        code.append(part);
      });
      row.append(batchNode('span', label), code);
      return row;
    }
    function categories(label, list, other, style) {
      var row = batchNode('div', '', 'batch-value ' + style);
      var values = batchNode('div', list.length ? '' : '未分类');
      var retained = new Set(other.map(function (item) { return item.id; }));
      list.forEach(function (item, index) {
        if (index) { values.append('、'); }
        values.append(batchNode(retained.has(item.id) ? 'span' : 'mark', item.name));
      });
      row.append(batchNode('span', label), values);
      return row;
    }
    changes.forEach(function (item) {
      var diff = item.difference;
      function detail(suffix) {
        var row = batchNode('div', '', 'batch-change');
        var code = item.code ? ' /' + item.code : '';
        row.append(batchNode('strong', item.name), batchNode('span', ' #' + item.id + code + suffix));
        fragment.append(row);
        return row;
      }
      if (rule.kind === 'categories') {
        detail('').append(categories('原分类', diff.before, diff.after, 'before'),
          categories('新分类', diff.after, diff.before, 'after'));
        return;
      }
      diff.lines.forEach(function (line) {
        var parts = line.before.split(rule.find);
        if (parts.join(rule.replacement) !== line.after) { throw new Error('预览已变化，请重新预览'); }
        matches += parts.length - 1;
        lines++;
        detail(' · 线路 ' + line.number).append(address('原址', parts, rule.find, 'before'),
          address('新址', parts, rule.replacement, 'after'));
      });
    });
    container.replaceChildren(fragment);
    var counts = rule.kind === 'targets' ? ' · ' + lines + ' 条线路 · ' + matches + ' 处匹配' : '';
    return changes.length + ' 条短链' + counts + ' · 跳过 ' + (total - changes.length) + ' 条短链';
  }

  function initUrlBatch(editor, ids, categories) {
    var root = editor.view;
    root.append($('#url-batch-template').content.cloneNode(true));
    var steps = $('.batch-steps', root);
    $('#batch-selection', root).textContent = '已选 ' + ids.length + ' 条短链';
    $('#batch-title', root).focus({ preventScroll: true });
    var options = $('#batch-options', root);
    var operation = $('#batch-operation', root);
    var choices = $('#batch-choices', root);
    var find = $('#batch-find', root);
    var replace = $('#batch-replace', root);
    var hint = $('#batch-hint', root);
    var summary = $('#batch-summary', root);
    var issues = $('#batch-issues', root);
    var changes = $('#batch-changes', root);
    var retry = $('#batch-retry', root);
    var apply = $('#batch-apply', root);
    var drafts = { keyword: ['', ''], exact: ['', ''] };
    var match = 'keyword';
    var confirmation = null;
    var timer, pending;
    function step(index) {
      $('[aria-current]', steps).removeAttribute('aria-current');
      steps.children[index].setAttribute('aria-current', 'step');
    }
    var hints = {
      add: '保留原分类，已属于所选分类的短链会自动跳过。',
      remove: '只移出勾选的分类，其余分类保留。',
      replace: '每条选中短链的原分类都会替换为本次选择。',
      empty: '移除所选短链的全部分类，短链仍可使用。'
    };
    Array.from(categories).forEach(function (option) {
      if (!option.value) { return; }
      var label = batchNode('label', option.textContent);
      var check = document.createElement('input');
      check.type = 'checkbox';
      check.className = 'form-check-input';
      check.value = option.value;
      label.prepend(check);
      choices.append(label);
    });
    if (!choices.children.length) { choices.textContent = '还没有分类，请先到分类页新建。'; }

    function readRule() {
      if (!$('#batch-categories', root).hidden) {
        var empty = operation.value === 'empty';
        $('#batch-picker', root).hidden = empty;
        hint.textContent = hints[operation.value];
        var picked = empty ? [] : $$('input:checked', choices).map(function (c) { return Number(c.value); });
        if (!empty && !picked.length) { summary.textContent = '请选择分类'; return; }
        return { kind: 'categories', operation: operation.value, picked: picked };
      }
      var exact = match === 'exact';
      hint.textContent = exact ? '手动输入两条完整网址。原网址须逐字相同，包括路径、参数和片段。' :
        '按原文区分大小写，替换网址中每一处匹配。可输入域名、路径或参数。';
      if (!find.value.trim() || !replace.value.trim()) {
        summary.textContent = exact ? '请填写原网址和新网址' : '请填写查找内容和替换内容';
        return;
      }
      if (find.value === replace.value) { issues.textContent = '两项内容相同，请修改替换内容'; return; }
      if (exact) {
        [find, replace].forEach(function (input) {
          var error = targetLinkError(input.value);
          if (error) {
            input.setAttribute('aria-invalid', 'true');
            issues.textContent = error;
          }
        });
        if (issues.textContent) { return; }
      }
      return { kind: 'targets', exact: exact, find: find.value, replacement: replace.value };
    }

    function stopPreview() {
      step(1);
      clearTimeout(timer);
      if (pending) { pending.abort(); }
      confirmation = null;
      apply.disabled = true;
      apply.textContent = '应用修改';
    }
    editor.controller.signal.addEventListener('abort', stopPreview);

    function preview() {
      stopPreview();
      changes.replaceChildren();
      issues.textContent = summary.textContent = '';
      retry.hidden = true;
      find.removeAttribute('aria-invalid');
      replace.removeAttribute('aria-invalid');
      var rule = readRule();
      if (!rule) { return; }
      summary.textContent = '正在核对变更…';
      timer = setTimeout(function () {
        pending = new AbortController();
        var signal = pending.signal;
        api('POST', '/admin/api/urls/batch/preview', { ids: ids, rule: rule }, signal, true).then(function (result) {
          if (signal.aborted) { return; }
          summary.textContent = drawBatchChanges(changes, result.changes, rule, ids.length);
          issues.textContent = result.issues.join('\n');
          if (!result.token || !result.changes.length || result.issues.length) { return; }
          var affected = result.changes.map(function (item) { return item.id; });
          confirmation = { batch: { ids: affected, rule: rule }, token: result.token };
          step(2);
          apply.textContent = '应用到 ' + affected.length + ' 条短链';
          apply.disabled = false;
        }).catch(function (error) {
          if (signal.aborted) { return; }
          summary.textContent = '';
          issues.textContent = error.message;
          retry.hidden = false;
        });
      }, rule.kind === 'targets' ? 180 : 0);
    }

    function setMatch(next) {
      drafts[match] = [find.value, replace.value];
      match = next;
      var exact = match === 'exact';
      $('label[for=batch-find]', root).textContent = exact ? '原目标网址' : '查找关键词';
      $('label[for=batch-replace]', root).textContent = exact ? '新目标网址' : '替换为';
      find.placeholder = exact ? 'https://docs.example/start' : '例如 docs.example';
      replace.placeholder = exact ? 'https://new.example/welcome' : '例如 new.example';
      find.value = drafts[match][0];
      replace.value = drafts[match][1];
      preview();
    }
    var tabs = $$('.batch-tabs button', root);
    tabs.forEach(function (button) {
      button.addEventListener('click', function () {
        tabs.forEach(function (tab) {
          tab.setAttribute('aria-pressed', String(tab === button));
          $('#' + tab.getAttribute('aria-controls'), root).hidden = tab !== button;
        });
        preview();
      });
    });
    $('#batch-categories', root).addEventListener('change', preview);
    $$('input[name=batch-match]', root).forEach(function (radio) {
      radio.addEventListener('change', function () { setMatch(radio.value); });
    });
    find.addEventListener('input', preview);
    replace.addEventListener('input', preview);
    retry.addEventListener('click', preview);
    setMatch('keyword');

    function saving(on) {
      editor.saving = options.disabled = on;
      $$('[data-url-cancel]', root).forEach(function (button) { button.disabled = on; });
      busy(apply, on);
    }
    apply.addEventListener('click', function () {
      if (!confirmation || editor.saving) { return; }
      if (JSON.stringify(readRule()) !== JSON.stringify(confirmation.batch.rule)) { preview(); return; }
      saving(true);
      step(3);
      api('POST', '/admin/api/urls/batch/apply', confirmation, undefined, true).then(function (result) {
        if (!result || result.updated !== confirmation.batch.ids.length) {
          throw new Error('无法确认保存结果，请刷新列表核对');
        }
        editor.finish('已更新 ' + result.updated + ' 条短链，跳过 ' + (ids.length - result.updated) + ' 条。');
      }).catch(function (error) {
        saving(false);
        stopPreview();
        issues.textContent = error.uncertain ? '无法确认保存结果，请刷新列表核对' : error.message;
        retry.hidden = !!error.uncertain;
        issues.focus();
      });
    });
  }

  // ---------- 目标网址：校验与判定 ----------
  // 逐行校验：必须以 http:// 或 https:// 开头并含完整域名。不做自动纠错。
  function targetLinkError(value) {
    var v = String(value == null ? '' : value).trim();
    if (!v) { return '请填写目标网址'; }
    if (/\s/.test(v)) { return '目标网址不能含空格，请删掉后重试'; }
    var m = /^(https?):\/\/([^\/?#]+)([\/?#].*)?$/i.exec(v);
    if (!m) { return '格式不正确：应以 http:// 或 https:// 开头，并包含完整域名'; }
    var host = m[2].replace(/^.*@/, '');
    var hostname = host.replace(/:\d+$/, '');
    if (/^\[[0-9a-f:.]+\]$/i.test(hostname)) { return ''; }
    if (/^\d{1,3}(\.\d{1,3}){3}$/.test(hostname)) { return ''; }
    if (/^localhost$/i.test(hostname)) { return ''; }
    var labels = hostname.split('.');
    if (labels.length < 2) { return '要包含完整域名，例如 example.com'; }
    for (var i = 0; i < labels.length; i++) {
      if (!/^[a-z0-9]([a-z0-9-]*[a-z0-9])?$/i.test(labels[i])) { return '域名里有不合法的字符'; }
    }
    return '';
  }

  // 根域名：example.com 这种两段地址，没有端口、路径、查询和锚点
  function isRootDomain(value) {
    var m = /^https?:\/\/([^\/?#]+)([\/?#].*)?$/i.exec(String(value == null ? '' : value).trim());
    if (!m) { return false; }
    var tail = m[2] || '';
    if (tail && tail !== '/') { return false; }
    var host = m[1];
    if (host.indexOf(':') !== -1 || host.indexOf('@') !== -1) { return false; }
    return host.split('.').length === 2;
  }

  function targetRows(root) {
    return $$('.target-row', root);
  }

  function targetRowLink(row) {
    return $('.target-link', row);
  }

  function setTargetRowError(row, message, input) {
    var feedback = $('.target-feedback', row);
    row.classList.toggle('is-invalid', !!message);
    $$('input, textarea', row).forEach(function (field) {
      field.classList.remove('is-invalid');
      field.removeAttribute('aria-invalid');
    });
    if (message) {
      input = input || targetRowLink(row);
      input.classList.add('is-invalid');
      input.setAttribute('aria-invalid', 'true');
    }
    if (feedback) { feedback.textContent = message || ''; feedback.hidden = !message; }
  }

  // 有启用的线路不是根域名时，随机二级前缀不可选，并说明是哪几条挡住了
  function refreshPrefixOption(form) {
    var select = form.elements.open_mode;
    var prefixOption = select.querySelector('option[value="prefix"]');
    var note = $('#prefix-blocked', form);
    var lengthWrap = $('#prefix-length-wrap', form);
    var blockers = [];
    targetRows(form).forEach(function (row) {
      var input = targetRowLink(row);
      var toggle = $('.target-enabled', row);
      if (!input || !toggle || !toggle.checked) { return; }
      var value = input.value.trim();
      if (value && !isRootDomain(value)) { blockers.push(value); }
      domainLines(row).forEach(function (host) {
        if (host && host.split('.').length !== 2 && isRootDomain(value)) { blockers.push(host); }
      });
    });
    if (blockers.length) {
      if (prefixOption) { prefixOption.disabled = true; }
      if (note) {
        note.textContent = '这些启用的线路不是根域名，不能加二级前缀：' + blockers.join('、') + '。改成 example.com 这样的根域名，或改用直接打开。';
      }
    } else {
      if (prefixOption) { prefixOption.disabled = false; }
      if (note) { note.textContent = ''; }
    }
    if (lengthWrap) { lengthWrap.hidden = select.value !== 'prefix'; }
    var invalid = blockers.length > 0 && select.value === 'prefix';
    select.classList.toggle('is-invalid', invalid);
    if (!invalid) { select.removeAttribute('aria-invalid'); }
  }

  // ---------- 目标网址：同站多域名 ----------
  // 原文切片，避免 URL 序列化改写端口、转义、参数顺序或片段。
  function targetParts(value) {
    return /^(https?:\/\/(?:[^\/?#@]*@)*)(\[[^\]]+\]|[^\/?#:@]+)((?::\d+)?(?:[\/?#].*)?)$/.exec(value.trim());
  }

  function domainLines(row) {
    return $('.target-hosts', row).value.split(/\r?\n/).map(function (line) {
      return line.trim().toLowerCase();
    });
  }

  function showDomainCount(row) {
    var count = new Set(domainLines(row).filter(Boolean)).size;
    $('.target-domains summary span', row).textContent = count > 1 ? '（' + count + ' 个）' : '';
  }

  function syncMainHost(row) {
    var parts = targetParts(targetRowLink(row).value);
    if (!parts) { return; }
    var lines = domainLines(row);
    if (!row.dataset.mainHost && lines[0] && lines[0] !== parts[2].toLowerCase()) { lines.unshift(''); }
    lines[0] = row.dataset.mainHost = parts[2];
    $('.target-hosts', row).value = lines.join('\n');
    showDomainCount(row);
  }

  function validDomain(host) {
    var labels = host.split('.');
    if (host.length > 253 || labels.length < 2 || /^\d+$/.test(labels[labels.length - 1])) { return false; }
    if (!labels.every(function (label) { return /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(label); })) { return false; }
    try { return new URL('https://' + host).hostname === host; }
    catch (error) { return false; }
  }

  // 列表首行与完整目标双向同步，空列表回到当前主机名。
  function commitDomains(row) {
    var input = targetRowLink(row);
    var parts = targetParts(input.value);
    if (!parts) { return null; }
    var field = $('.target-hosts', row);
    var lines = domainLines(row);
    var hosts = new Set();
    for (var index = 0; index < lines.length; index++) {
      var host = lines[index];
      if (!host || hosts.has(host)) { continue; }
      // 旧单网址允许 IP 和 localhost，原有主机名可直接保留。
      if ((hosts.size || host !== parts[2].toLowerCase()) && !validDomain(host)) {
        setTargetRowError(row, '域名列表第 ' + (index + 1) + ' 行请只填完整域名，例如 b.example.net', field);
        return null;
      }
      hosts.add(host);
    }
    var ordered = Array.from(hosts);
    if (!ordered.length) { ordered.push(parts[2]); }
    if (ordered[0] !== parts[2].toLowerCase()) { input.value = parts[1] + ordered[0] + parts[3]; }
    row.dataset.mainHost = ordered[0];
    field.value = ordered.join('\n');
    showDomainCount(row);
    return ordered.slice(1);
  }

  // ---------- 目标网址：行的增删与拖动 ----------
  function initTargetRows(form, compact) {
    var rows = $('#target-rows', form);

    function refreshRows() {
      refreshPrefixOption(form);
      targetRows(form).forEach(function (row, index, list) {
        var parts = targetParts(targetRowLink(row).value);
        if (parts) { row.dataset.mainHost = parts[2]; }
        showDomainCount(row);
        var feedback = $('.target-feedback', row);
        feedback.id = 'route-error-' + index;
        $('.target-hosts', row).setAttribute('aria-describedby', feedback.id);
        targetRowLink(row).setAttribute('aria-describedby', feedback.id);
        $('.target-weight-input', row).setAttribute('aria-describedby', feedback.id);
        targetRowLink(row).setAttribute('aria-label', '第 ' + (index + 1) + ' 条目标网址');
        if (!compact) { return; }
        if (!$('.route-tools', row)) {
          var tools = $('#url-route-tools').content.firstElementChild.cloneNode(true);
          var weight = $('.target-weight', row);
          weight.prepend('权重');
          tools.append($('.target-grip', row), $('.target-remove', row));
          $('.target-grip', tools).tabIndex = -1;
          row.append(weight, tools);
        }
        $('.route-tools', row).hidden = list.length === 1;
        $('[data-move=up]', row).disabled = index === 0;
        $('[data-move=down]', row).disabled = index === list.length - 1;
      });
    }
    refreshRows();

    form.addEventListener('input', function (e) {
      if (e.target.matches('.target-link, .target-hosts, .target-weight-input')) {
        var row = e.target.closest('.target-row');
        setTargetRowError(row, '');
        if (e.target.matches('.target-link')) { syncMainHost(row); }
        if (e.target.matches('.target-hosts')) { showDomainCount(row); }
        refreshPrefixOption(form);
      }
    });
    form.addEventListener('change', function (e) {
      if (e.target.matches('.target-hosts')) { commitDomains(e.target.closest('.target-row')); }
      if (e.target.matches('.target-enabled, .target-hosts, #u-open-mode')) {
        refreshPrefixOption(form);
      }
    });
    form.addEventListener('click', function (e) {
      var add = e.target.closest('[data-action="target-add"]');
      if (add) {
        var row = $('#new-target-row', form).content.firstElementChild.cloneNode(true);
        rows.appendChild(row);
        refreshRows();
        $('.target-link', row).focus();
        return;
      }
      var move = e.target.closest('[data-move]');
      if (move) {
        var line = move.closest('.target-row');
        if (move.dataset.move === 'up') { line.previousElementSibling.before(line); }
        else { line.nextElementSibling.after(line); }
        refreshRows();
        targetRowLink(line).focus();
        return;
      }
      var remove = e.target.closest('.target-remove');
      if (remove) {
        var current = remove.closest('.target-row');
        if (!current) { return; }
        if (rows.children.length === 1) {
          // 至少留一行，清空内容而不是删掉
          $('.target-link', current).value = '';
          $('.target-hosts', current).value = '';
          $('.target-weight-input', current).value = '100';
          $('.target-enabled', current).checked = true;
          $('.target-vpn-required', current).checked = false;
          delete current.dataset.id;
          delete current.dataset.mainHost;
          setTargetRowError(current, '');
        } else {
          var neighbor = current.nextElementSibling || current.previousElementSibling;
          current.remove();
          targetRowLink(neighbor).focus();
        }
        refreshRows();
      }
    });

    // 拖动整行，保留目标编号、权重和开关。
    var dragged = null;
    rows.addEventListener('dragstart', function (e) {
      var grip = e.target.closest('.target-grip');
      if (!grip) { return; }
      dragged = grip.closest('.target-row');
      if (dragged) { dragged.classList.add('dragging'); }
      try { e.dataTransfer.effectAllowed = 'move'; e.dataTransfer.setData('text/plain', 'target'); } catch (err) { /* 忽略 */ }
    });
    rows.addEventListener('dragover', function (e) {
      if (!dragged) { return; }
      e.preventDefault();
      var over = e.target.closest('.target-row');
      if (!over || over === dragged) { return; }
      var rect = over.getBoundingClientRect();
      var after = e.clientY > rect.top + rect.height / 2;
      rows.insertBefore(dragged, after ? over.nextSibling : over);
    });
    function finishDrag() {
      if (!dragged) { return; }
      dragged.classList.remove('dragging');
      dragged = null;
      refreshRows();
    }
    rows.addEventListener('drop', function (e) {
      if (!dragged) { return; }
      e.preventDefault();
      finishDrag();
    });
    rows.addEventListener('dragend', finishDrag);
  }

  // 收集目标网址行，校验并拼成请求体
  function collectTargets(form) {
    var out = [];
    targetRows(form).forEach(function (row) {
      setTargetRowError(row, '');
      var input = targetRowLink(row);
      var value = input ? input.value.trim() : '';
      if (!value) {
        setTargetRowError(row, '请填写目标网址，或删掉这一行');
        return;
      }
      var message = targetLinkError(value);
      if (message) {
        setTargetRowError(row, message);
        return;
      }
      var mirrors = commitDomains(row);
      if (!mirrors) {
        if (!row.classList.contains('is-invalid')) { setTargetRowError(row, '请填写完整的目标网址'); }
        return;
      }
      var weightInput = $('.target-weight-input', row);
      var weight = Number(weightInput ? weightInput.value : 100);
      if (!Number.isInteger(weight) || weight < 1 || weight > 1000) {
        setTargetRowError(row, '权重只能是 1 到 1000 的整数', weightInput);
        return;
      }
      out.push({
        id: row.dataset.id ? Number(row.dataset.id) : null,
        link: input.value.trim(),
        mirrors: mirrors,
        weight: weight,
        enabled: !!($('.target-enabled', row) || {}).checked,
        vpn_required: ($('.target-vpn-required', row) || {}).checked
      });
    });
    return out;
  }

  function initTargetsPage() {
    var filter = $('#target-status-filter');
    if (filter) {
      filter.addEventListener('change', function () {
        location.href = '/admin/targets' + (filter.value ? '?status=' + encodeURIComponent(filter.value) : '');
      });
    }
    function updateRow(row, data) {
      if (!row || !data) { return; }
      $('.td-code', row).textContent = data.http_status == null ? '—' : String(data.http_status);
      var badge = $('.td-status .badge', row);
      if (badge) {
        badge.textContent = data.status_label || '';
        badge.className = 'badge ' + (data.status === 'available' ? 'bg-green-lt' : data.status === 'slow' ? 'bg-yellow-lt' : data.status === 'down' ? 'bg-red-lt' : 'bg-secondary-lt');
      }
      $('.td-latency', row).textContent = data.latency_ms == null ? '—' : (data.latency_ms >= 1000 ? (data.latency_ms / 1000).toFixed(1) + ' s' : data.latency_ms + ' ms');
      var error = $('.target-error', row);
      if (error) { error.textContent = data.error || '—'; error.title = data.error || ''; }
      row.classList.toggle('row-fail', data.status === 'down');
    }
    document.addEventListener('click', function (e) {
      var one = e.target.closest('[data-action="target-check"]');
      if (one) {
        var button = one;
        busy(button, true);
        api('POST', '/admin/api/targets/' + button.dataset.id + '/check?candidate=' + button.dataset.candidate)
          .then(function (data) {
            busy(button, false);
            updateRow(button.closest('tr'), data);
            toast('已重测：' + (data.status_label || '') + (data.latency_ms == null ? '' : '，' + (data.latency_ms >= 1000 ? (data.latency_ms / 1000).toFixed(1) + ' s' : data.latency_ms + ' ms')));
          }, function (err) { busy(button, false); fail(err); });
        return;
      }
      var all = e.target.closest('[data-action="target-check-all"]');
      if (all) {
        busy(all, true);
        api('POST', '/admin/api/targets/check-all')
          .then(function (data) {
            flash('已重测 ' + data.checked + ' 条线路，其中 ' + data.down + ' 条不可用');
            location.reload();
          }, function (err) { busy(all, false); fail(err); });
      }
    });
  }

  function focusUrlError(input) {
    var details = input.closest('details');
    if (details) { details.open = true; }
    input.setAttribute('aria-invalid', 'true');
    input.focus({ preventScroll: true });
    input.scrollIntoView({ block: 'center' });
  }

  // 保存接口的校验消息包含字段名或线路序号。其他错误留在表单内，方便原地重试。
  function showUrlSaveError(form, error) {
    var message = error.message || '保存失败，请重试';
    var route = /^第 (\d+) 条目标网址/.exec(message);
    if (route || message.startsWith('目标链接')) {
      var row = targetRows(form)[route ? Number(route[1]) - 1 : 0];
      if (row) {
        var field = message.includes('域名列表') ? $('.target-hosts', row) : targetRowLink(row);
        setTargetRowError(row, message, field);
        focusUrlError(field);
        return;
      }
    }
    var fieldNames = {
      '名称': 'name', '备注': 'note', '入口域名': 'entry_domain', '中转层数': 'transit_layers',
      '打开方式': 'target_mode', '跳转方式': 'open_mode', '随机二级前缀': 'open_mode',
      '二级前缀长度': 'prefix_length', '中转页面': 'transit_page_override',
      '出口页面': 'exit_page_override', '出口方式': 'exit_mode'
    };
    var label = Object.keys(fieldNames).find(function (name) { return message.startsWith(name); });
    if (label) {
      var input = form.elements[fieldNames[label]];
      setError(input, message);
      focusUrlError(input);
      return;
    }
    var feedback = $('[data-save-error]', form);
    feedback.textContent = message;
    feedback.focus();
  }

  function initUrlForm(editor) {
    var form = $('#url-form', editor && editor.view);
    if (!form) { return; }
    var compact = !!(editor && editor.modal);
    var controls = compact ? editor.view : form;
    initTargetRows(form, compact);
    var id = form.dataset.id;
    var cancel = $('[data-url-cancel]', controls);
    var button = $('button[type=submit]', controls);
    function saving(on) {
      busy(button, on);
      if (editor) { editor.saving = on; }
      if (compact) {
        if (on) { editor.view.focus({ preventScroll: true }); }
        form.inert = on;
        cancel.disabled = on;
        $('.btn-close', controls).disabled = on;
      } else if (on) { cancel.setAttribute('aria-disabled', 'true'); }
      else { cancel.removeAttribute('aria-disabled'); }
    }
    if (!editor && id) {
      cancel.addEventListener('click', function (event) {
        event.preventDefault();
        if (!button.disabled) { location.replace('/admin/urls'); }
      });
    }
    form.addEventListener('submit', function (e) {
      e.preventDefault();
      if (button.disabled) { return; }
      clearErrors(form);
      $$('[aria-invalid]', form).forEach(function (field) { field.removeAttribute('aria-invalid'); });
      refreshPrefixOption(form);
      var name = form.elements.name.value.trim();
      var layersText = form.elements.transit_layers.value.trim();
      if (!name) { setError(form.elements.name, '请填写名称'); }
      if (!form.elements.entry_domain.value) { setError(form.elements.entry_domain, '请选择入口域名'); }
      var layers = Number(layersText);
      if (layersText === '' || !Number.isInteger(layers) || layers < 0 || layers > 2147483647) {
        setError(form.elements.transit_layers, '中转层数必须是 0 到 2147483647 的整数');
      }

      var targets = collectTargets(form);
      var prefix = form.elements.prefix_length;
      var prefixLength = Number(prefix.value);
      if (!Number.isInteger(prefixLength) || prefixLength < 3 || prefixLength > 8) {
        if (compact && form.elements.open_mode.value === 'direct') {
          // 切回直接打开后，隐藏的无效草稿不覆盖原来的前缀长度。
          prefixLength = Number(prefix.defaultValue);
        } else {
          setError(prefix, '前缀长度只能是 3 到 8');
        }
      }
      var invalid = $('input.is-invalid, textarea.is-invalid, select.is-invalid', form);
      if (invalid) { focusUrlError(invalid); return; }
      if (!targets.length) { toast('至少填一条目标网址', 'err'); return; }

      var body = {
        name: name,
        // urls.link 跟着第一条目标走，旧代码路径和导出都读它
        link: targets[0].link,
        note: form.elements.note.value.trim() || null,
        entry_domain: form.elements.entry_domain.value,
        transit_layers: layers,
        exit_mode: form.elements.exit_mode.value,
        transit_page_override: form.elements.transit_page_override.value,
        exit_page_override: form.elements.exit_page_override.value,
        categories: $$('input[name=categories]:checked', form).map(function (c) { return Number(c.value); }),
        targets: targets,
        target_mode: form.elements.target_mode.value,
        open_mode: form.elements.open_mode.value,
        prefix_length: prefixLength
      };
      saving(true);
      api(id ? 'PUT' : 'POST', id ? '/admin/api/urls/' + id : '/admin/api/urls', body, undefined, compact).then(function (res) {
        if (compact && (!res || !res.success || String(res.id) !== id || !Array.isArray(res.categories))) {
          throw new Error('未能确认保存结果，请先核对这条短链');
        }
        var message = (id ? '已保存修改' : '已创建短链') + '，访问地址：' + res.short_url + (res.entry_pooled ? '' : '（请先在域名池完成入口域名的接入验证）');
        if (editor) { editor.finish(message, res); return; }
        flash(message);
        if (id) { location.replace('/admin/urls'); }
        else { location.href = '/admin/urls'; }
      }).catch(function (err) {
        saving(false);
        if (compact || /^第 \d+ 条目标网址/.test(err.message)) { showUrlSaveError(form, err); }
        else { fail(err); }
      });
    });
  }

  // ---------- 分类页 ----------
  function initCategories() {
    function validate(form) {
      clearErrors(form);
      if (!form.elements.name.value.trim()) { setError(form.elements.name, '请填写分类名称'); firstInvalid(form); return false; }
      return true;
    }
    var form = $('#category-form');
    if (form) {
      form.addEventListener('submit', function (e) {
        e.preventDefault();
        if (!validate(form)) { return; }
        var button = $('button[type=submit]', form);
        busy(button, true);
        api('POST', '/admin/api/categories', { name: form.elements.name.value.trim(), note: form.elements.note.value.trim() || null })
          .then(function () { flash('分类已创建'); location.reload(); }, function (err) { busy(button, false); fail(err); });
      });
    }
    var editModal = $('#category-modal');
    if (editModal) {
      editModal.addEventListener('shown.bs.modal', function () {
        var name = $('input[name=name]', editModal);
        name.focus();
        name.select();
      });
    }
    var edit = $('#category-edit-form');
    if (edit) {
      edit.addEventListener('submit', function (e) {
        e.preventDefault();
        if (!validate(edit)) { return; }
        api('PUT', '/admin/api/categories/' + edit.elements.id.value, { name: edit.elements.name.value.trim(), note: edit.elements.note.value.trim() || null })
          .then(function () { flash('分类已保存'); location.reload(); }, fail);
      });
    }
  }

  // ---------- 全局开关页 ----------
  function initSwitches() {
    $$('.switch-row').forEach(function (row) {
      row.addEventListener('click', function (e) {
        // 禁止点击 label 冒泡触发开关切换两次
        if (e.target.type === 'checkbox') { return; }
        var input = $('input[data-switch]', row);
        if (!input) { return; }
        var key = input.dataset.switch;
        var next = input.getAttribute('aria-checked') !== 'true';
        var body = {};
        body[key] = next;
        input.disabled = true;
        api('PUT', '/admin/api/switches', body).then(function (res) {
          input.disabled = false;
          input.setAttribute('aria-checked', String(res[key]));
          $('input.form-check-input', row).checked = res[key];
          $('.switch-state', row).textContent = res[key] ? '开启' : '关闭';
          toast((input.getAttribute('aria-label') || '开关') + '已' + (res[key] ? '开启' : '关闭'));
        }, function (err) { input.disabled = false; fail(err); });
      });
    });

    var form = $('#vpn-purchase-form');
    if (!form) { return; }
    var address = $('#vpn-purchase-url', form);
    var save = $('button[type="submit"]', form);
    var clear = $('button[type="button"]', form);
    var message = $('#vpn-purchase-message', form);
    function feedback(text, error) {
      message.textContent = text;
      message.className = error ? 'form-feedback' : 'form-hint';
      address.classList.toggle('is-invalid', !!error);
      address.setAttribute('aria-invalid', String(!!error));
    }
    function edited() {
      feedback(address.value.trim() ? '点「保存设置」后更新所有 VPN 提醒页。' : '点「保存设置」后隐藏「获取 VPN」按钮。');
    }
    address.addEventListener('input', edited);
    clear.addEventListener('click', function () {
      address.value = '';
      edited();
      address.focus();
    });
    form.addEventListener('submit', function (event) {
      event.preventDefault();
      if (save.disabled) { return; }
      var value = address.value.trim();
      busy(save, true);
      clear.disabled = true;
      address.readOnly = true;
      api('PUT', '/admin/api/switches', { vpn_purchase_url: value }).then(function (res) {
        if (!res || res.vpn_purchase_url !== value) {
          throw new Error('无法确认保存结果，请刷新页面核对 VPN 购买链接。');
        }
        address.value = res.vpn_purchase_url;
        feedback(value ? '已保存，所有 VPN 提醒页共用此链接。' : '已保存，所有 VPN 提醒页已隐藏「获取 VPN」按钮。');
      }).catch(function (err) {
        feedback(err.message, true);
        address.focus();
      }).finally(function () {
        busy(save, false);
        clear.disabled = false;
        address.readOnly = false;
      });
    });
    address.disabled = false;
    save.disabled = false;
    clear.disabled = false;
  }

  // ---------- 拨测监测页 ----------
  var pollTimer = null;
  function showJob(job) {
    var status = $('#run-status');
    var bar = $('#run-bar');
    if (!status) { return; }
    if (job.running) {
      status.textContent = '检测进行中：已完成 ' + job.done + ' / ' + job.total + (job.current ? '，正在检测 ' + job.current : '');
    } else if (job.finished_at) {
      status.textContent = '上一次检测已结束：共 ' + job.total + ' 个，成功 ' + (job.total - job.failed) + ' 个，失败 ' + job.failed + ' 个。';
    } else {
      status.textContent = '当前没有检测在运行。';
    }
    bar.style.width = (job.total ? Math.round(job.done * 100 / job.total) : 0) + '%';
  }
  function pollMonitor() {
    clearTimeout(pollTimer);
    api('GET', '/admin/api/plugins/monitor').then(function (res) {
      showJob(res.job);
      if (res.job.running) {
        pollTimer = setTimeout(pollMonitor, 2000);
      } else {
        flash('检测已结束：成功 ' + (res.job.total - res.job.failed) + ' 个，失败 ' + res.job.failed + ' 个', res.job.failed ? 'err' : 'ok');
        location.reload();
      }
    }, function (err) { fail(err); pollTimer = setTimeout(pollMonitor, 5000); });
  }
  function startMonitor(body, button) {
    busy(button, true);
    api('POST', '/admin/api/plugins/monitor/run', body).then(function (res) {
      busy(button, false);
      toast('已开始检测 ' + res.total + ' 个域名，结果出来后会自动刷新', 'info');
      pollMonitor();
    }, function (err) { busy(button, false); fail(err); });
  }
  function initMonitor() {
    if ($('#monitor-run') && $('#monitor-run').dataset.running === 'true') { pollMonitor(); }
  }

  // ---------- Cloudflare 页 ----------
  function cloudflareAdd(list, button) {
    if ($('#cf-card').dataset.ready !== 'true') {
      pluginOpenCloudflareSettings(button);
      return;
    }
    askConfirm({
      title: '接入 Cloudflare',
      icon: '#icon-cloud',
      subject: list.length === 1 ? list[0] : '已选 ' + list.length + ' 个域名',
      items: list.length === 1 ? null : list,
      message: '将写入 @ 和 * 解析记录，把 SSL 设为灵活模式并确认边缘证书。新接入的域名还会验证公网回源。',
      confirmText: '开始接入'
    }).then(function (yes) {
      if (yes) { runCloudflareAdd(list, button); }
    });
  }

  function cloudflareSslFlexible(domain, button) {
    askConfirm({
      title: '改为灵活模式',
      icon: '#icon-shield-check',
      subject: domain,
      message: '只会把这个域名的 SSL 模式改为灵活（flexible）并读回确认，不会重做 Zone、记录和证书步骤。改完后 Cloudflare 用 HTTP 的 80 端口回源，回源这一段没有加密。',
      confirmText: '改为灵活模式'
    }).then(function (yes) {
      if (!yes) { return; }
      busy(button, true);
      api('POST', '/admin/api/plugins/cloudflare/domains/' + encodeURIComponent(domain) + '/ssl-flexible').then(function (res) {
        busy(button, false);
        flash(res.message);
        location.reload();
      }, function (err) { busy(button, false); fail(err); });
    });
  }

  function runCloudflareAdd(list, button) {
    busy(button, true);
    var box = $('#cf-result');
    box.innerHTML = '<div class="result wait">正在接入，请不要关闭页面…</div>';
    api('POST', '/admin/api/plugins/cloudflare/add', { domains: list }).then(function (results) {
      busy(button, false);
      box.innerHTML = '';
      var pooled = 0;
      results.forEach(function (r) {
        if (r.pooled) { pooled += 1; }
        var item = document.createElement('div');
        item.className = 'result ' + (r.pooled ? 'ok' : (r.status === 'ns_not_switched' ? 'wait' : 'fail'));
        var title = document.createElement('div');
        title.textContent = (r.pooled ? '[OK] ' : '[FAIL] ') + r.root_domain + '：' + r.message;
        item.appendChild(title);
        if (r.ns_records && r.ns_records.length) {
          var ns = document.createElement('div');
          ns.className = 'sub';
          ns.textContent = '请把 NS 改成：' + r.ns_records.join('、');
          item.appendChild(ns);
        }
        if (r.detail) {
          var detail = document.createElement('div');
          detail.className = 'sub';
          detail.textContent = '详情：' + r.detail;
          item.appendChild(detail);
        }
        box.appendChild(item);
      });
      var refresh = document.createElement('button');
      refresh.type = 'button';
      refresh.className = 'btn btn-sm';
      refresh.textContent = '刷新状态表';
      refresh.addEventListener('click', function () { location.reload(); });
      box.appendChild(refresh);
      toast(pooled + ' 个已入池，' + (results.length - pooled) + ' 个未入池', pooled === results.length ? 'ok' : 'info');
    }, function (err) { busy(button, false); box.innerHTML = ''; fail(err); });
  }

  // ---------- 浏览统计页 ----------
  function initStats() {
    var root = $('#stats-root');
    if (!root) { return; }
    var buttons = $$('.seg-btn[data-mode]');
    function setMode(mode) {
      root.dataset.mode = mode;
      buttons.forEach(function (b) { b.setAttribute('aria-pressed', b.dataset.mode === mode ? 'true' : 'false'); });
      var body = $('#stats-urls tbody');
      if (!body) { return; }
      var rows = $$('tr', body);
      rows.sort(function (a, b) {
        var d = Number(b.dataset[mode + '30']) - Number(a.dataset[mode + '30']);
        return d || Number(a.dataset.i) - Number(b.dataset.i);
      });
      rows.forEach(function (r) { body.appendChild(r); });
    }
    buttons.forEach(function (b) { b.addEventListener('click', function () { setMode(b.dataset.mode); }); });
    var search = $('#stats-search');
    if (search) { initStatsSearch(search); }
    var filter = $('#stats-category');
    if (filter) {
      filter.addEventListener('change', function () {
        var params = [];
        if (filter.value) { params.push('category=' + encodeURIComponent(filter.value)); }
        if (search && search.value.trim() !== '') { params.push('q=' + encodeURIComponent(search.value)); }
        location.href = '/admin/stats' + (params.length ? '?' + params.join('&') : '');
      });
    }
  }

  // ---------- 浏览统计页：搜索短链 ----------
  // 短链表每一行用 data-name / data-code / data-entry / data-target 带着名称、短码、入口地址、目标网址的原文，搜索只在这四个字段里找。
  var STATS_SEARCH_FIELDS = ['name', 'code', 'entry', 'target'];

  // 不区分大小写的包含匹配，空查询匹配所有行。fields 可以是一行的 dataset，也可以是普通对象。
  function statsMatch(fields, query) {
    var q = String(query || '').trim().toLowerCase();
    if (!q) { return true; }
    return STATS_SEARCH_FIELDS.some(function (key) {
      return String(fields[key] || '').toLowerCase().indexOf(q) !== -1;
    });
  }

  function initStatsSearch(input) {
    var clear = $('#stats-search-clear');
    var count = $('#stats-count');
    var empty = $('#stats-empty');
    var wrap = $('#stats-urls .table-wrap');
    var rows = $$('#stats-urls tbody tr');
    function apply() {
      var shown = 0;
      rows.forEach(function (row) {
        var ok = statsMatch(row.dataset, input.value);
        row.hidden = !ok;
        if (ok) { shown += 1; }
      });
      if (clear) { clear.hidden = input.value === ''; }
      if (count) {
        count.textContent = (input.value.trim() === '' ? '' : '匹配 ' + shown + ' 条 / ') + '共 ' + rows.length + ' 条，按近 30 天倒序';
      }
      if (wrap) { wrap.hidden = shown === 0; }
      if (empty) { empty.hidden = shown !== 0; }
    }
    function reset() {
      input.value = '';
      apply();
    }
    // 换分类会重新载入页面，搜索词跟在地址的 q 参数里带过来
    try {
      var carried = new URLSearchParams(location.search).get('q');
      if (carried) { input.value = carried; }
    } catch (e) { /* 忽略 */ }
    input.addEventListener('input', apply);
    if (clear) {
      clear.addEventListener('click', function () {
        reset();
        input.focus();
      });
    }
    // / 聚焦搜索框，Esc 清空。别的输入框、下拉框、模态框有焦点时不抢键盘；输入法组字时的按键也不处理；在搜索框里 / 就是普通字符。
    document.addEventListener('keydown', function (e) {
      if (e.ctrlKey || e.metaKey || e.altKey || e.isComposing || e.keyCode === 229) { return; }
      if ($('.modal.show')) { return; }
      var t = e.target;
      var inSearch = t === input;
      var inOther = !inSearch && t && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName));
      if (inOther) { return; }
      if (e.key === '/' && !inSearch) {
        e.preventDefault();
        input.focus();
        input.select();
      } else if (e.key === 'Escape' && input.value !== '') {
        e.preventDefault();
        reset();
      }
    });
    apply();
  }

  // ---------- 插件管理与插件设置（这一段的函数名都带 plugin 前缀） ----------
  function pluginBusy(button, on) {
    if (!button) { return; }
    if (on) {
      button.dataset.html = button.innerHTML;
      button.disabled = true;
      button.textContent = '处理中…';
    } else {
      button.disabled = false;
      if (button.dataset.html) { button.innerHTML = button.dataset.html; }
    }
  }

  // 插件页的确认框和其他页共用同一套页内模态框（askConfirm），这里只保留原来的调用方式
  function pluginConfirm(opts) {
    return askConfirm({
      title: opts.title,
      message: opts.message,
      danger: opts.danger,
      confirmText: opts.okText || '确定',
      icon: opts.danger ? '#icon-alert-triangle' : '#icon-info-circle'
    });
  }

  function pluginShowResult(kind, text, box) {
    box.innerHTML = '';
    var alertEl = document.createElement('div');
    alertEl.className = 'alert alert-' + kind;
    var icon = kind === 'success' ? 'circle-check' : kind === 'danger' ? 'alert-circle' : 'info-circle';
    alertEl.innerHTML = '<svg class="icon alert-icon" aria-hidden="true"><use href="#icon-' + icon + '"/></svg>';
    var content = document.createElement('div');
    content.className = 'alert-content';
    content.textContent = text;
    alertEl.appendChild(content);
    box.appendChild(alertEl);
  }

  function pluginValidateForm(form) {
    clearErrors(form);
    var gap = form.elements.TIAOTIAOMAO_CLOUDFLARE_SYNC_SECS;
    if (gap && gap.value.trim()) {
      var text = gap.value.trim();
      if (!/^\d+$/.test(text)) { setError(gap, '同步间隔必须是整数（秒）'); }
      else if (Number(text) < 30) { setError(gap, '同步间隔至少 30 秒'); }
    }
    if ($('.form-group .is-invalid', form)) { firstInvalid(form); return false; }
    return true;
  }

  function pluginInitOriginIp(form, dialog) {
    var controls = $('[data-plugin-origin-auto]', form);
    if (!controls || !dialog) { return; }
    var input = $('input', controls);
    var detect = $('[data-plugin-origin-detect]', controls);
    var edit = $('[data-plugin-origin-edit]', controls);
    var status = $('#plugin-origin-status', form);
    var save = $('button[type=submit]', form);
    var auto = controls.dataset.pluginOriginAuto === 'true';
    var pending = null;

    function showStatus(text, failed) {
      status.textContent = text;
      status.classList.toggle('text-danger', failed);
    }

    function finish() {
      pending = null;
      detect.removeAttribute('aria-disabled');
    }

    function cancel() {
      if (!pending) { return; }
      finish();
      showStatus('', false);
    }

    function keepInput() {
      auto = false;
      cancel();
      showStatus('', false);
    }

    function requestIp() {
      if (pending || save.disabled) { return; }
      detect.setAttribute('aria-disabled', 'true');
      showStatus('正在获取服务器的公网出口地址…', false);
      var request = api('POST', '/admin/api/plugins/cloudflare/detect-source-ip', {});
      pending = request;
      request.then(function (result) {
        if (pending !== request) { return; }
        if (!result || typeof result.ip !== 'string') { throw new Error('服务器返回的地址无效'); }
        auto = false;
        finish();
        input.value = result.ip;
        showStatus('已填入公网出口地址。请核对并保存设置。', false);
      }).catch(function () {
        if (pending !== request) { return; }
        finish();
        showStatus('无法获取服务器的公网出口地址，请重试或手动填写。', true);
      });
    }

    input.addEventListener('input', keepInput);
    form.addEventListener('submit', keepInput);
    edit.addEventListener('click', function () {
      keepInput();
      input.focus();
      input.select();
    });
    detect.addEventListener('click', requestIp);
    dialog.addEventListener('shown.bs.modal', function () {
      if (auto) { requestIp(); }
    });
    dialog.addEventListener('hide.bs.modal', cancel);
  }

  function pluginOpenCloudflareSettings(opener) {
    var Modal = modalClass();
    if (!Modal) {
      toast('页面组件没有加载完整，请刷新页面后重试', 'err');
      return;
    }
    Modal.getOrCreateInstance($('#cloudflare-settings-dialog')).show(opener);
  }

  function pluginInitForm() {
    var form = $('#plugin-form');
    if (!form) { return; }
    var plugin = form.dataset.plugin;
    var saveResult = $('#plugin-save-result', form);
    var verifyResult = $('#plugin-verify-result', form);
    var dialog = $('#cloudflare-settings-dialog');
    var trigger = $('#plugin-settings-toggle');
    var opener = trigger;
    if (dialog) {
      trigger.addEventListener('click', function () { pluginOpenCloudflareSettings(trigger); });
      dialog.addEventListener('show.bs.modal', function (e) { opener = e.relatedTarget || trigger; });
      dialog.addEventListener('hidden.bs.modal', function () { opener.focus(); });
      pluginInitOriginIp(form, dialog);
      if (window.location.hash === '#plugin-settings') {
        window.history.replaceState(window.history.state, '', window.location.pathname + window.location.search);
        pluginOpenCloudflareSettings(trigger);
      }
    }

    function confirmClear(options, button) {
      if (!dialog) { return pluginConfirm(options); }
      var Modal = modalClass();
      var settings = Modal.getOrCreateInstance(dialog);
      var source = opener;
      // Tabler 一次只管理一个浮窗的焦点，确认后再回到设置表单。
      return new Promise(function (resolve) {
        dialog.addEventListener('hidden.bs.modal', function () {
          pluginConfirm(options).then(function (yes) {
            dialog.addEventListener('shown.bs.modal', function () { button.focus(); }, { once: true });
            settings.show(source);
            resolve(yes);
          });
        }, { once: true });
        settings.hide();
      });
    }

    form.addEventListener('submit', function (e) {
      e.preventDefault();
      var button = $('button[type=submit]', form);
      if (button.disabled) { return; }
      if (!pluginValidateForm(form)) { return; }
      var settings = {};
      var count = 0;
      $$('.plugin-field input', form).forEach(function (input) {
        var value = input.value.trim();
        if (value) { settings[input.name] = value; count += 1; }
      });
      if (!count) { pluginShowResult('danger', '没有填写要修改的内容。密钥框留空表示不修改。', saveResult); return; }
      saveResult.innerHTML = '';
      pluginBusy(button, true);
      api('PUT', '/admin/api/plugins/' + encodeURIComponent(plugin) + '/settings', { settings: settings }).then(function () {
        flash('设置已保存，不用重启，下一轮就会用新值');
        location.reload();
      }, function (err) {
        pluginBusy(button, false);
        pluginShowResult('danger', (err && err.message) || '保存失败', saveResult);
      });
    });

    form.addEventListener('click', function (e) {
      var clear = e.target.closest ? e.target.closest('[data-plugin-clear]') : null;
      if (clear) {
        var key = clear.dataset.pluginClear;
        var secret = clear.dataset.secret === 'true';
        confirmClear({
          title: '清除后台设置',
          message: '确定清除「' + clear.dataset.label + '」的后台设置吗？清除后插件改读环境变量' + (secret ? '，保存过的密钥会被删除，不能找回。' : '。'),
          okText: '清除',
          danger: true
        }, clear).then(function (yes) {
          if (!yes) { return; }
          api('DELETE', '/admin/api/plugins/' + encodeURIComponent(plugin) + '/settings/' + encodeURIComponent(key)).then(function () {
            flash('已清除后台设置，改读环境变量');
            location.reload();
          }, function (err) { pluginShowResult('danger', (err && err.message) || '清除设置失败', saveResult); });
        });
        return;
      }
      var verify = e.target.closest ? e.target.closest('[data-plugin-verify]') : null;
      if (verify) {
        pluginBusy(verify, true);
        pluginShowResult('info', '正在连接 Cloudflare…', verifyResult);
        api('POST', '/admin/api/plugins/cloudflare/verify').then(function (res) {
          pluginBusy(verify, false);
          pluginShowResult(res.ok ? 'success' : 'danger', res.message, verifyResult);
        }, function (err) {
          pluginBusy(verify, false);
          pluginShowResult('danger', (err && err.message) || '测试连接失败', verifyResult);
        });
      }
    });
  }

  function pluginInitCards() {
    $$('input[data-plugin-toggle]').forEach(function (input) {
      input.addEventListener('change', function () {
        var card = input.closest('.plugin-card');
        var name = card.dataset.plugin;
        var want = input.checked;
        function send() {
          input.disabled = true;
          api('PUT', '/admin/api/plugins/' + encodeURIComponent(name) + '/enabled', { enabled: want }).then(function (res) {
            input.disabled = false;
            var badge = $('[data-role="plugin-status"]', card);
            badge.textContent = res.status_label;
            badge.className = 'badge ' + (res.status === 'ready' ? 'bg-success-lt' : res.status === 'missing' ? 'bg-warning-lt' : 'bg-secondary-lt');
            toast(card.dataset.label + (want ? '已启用，下一轮定时任务开始工作' : '已停用，定时任务每一轮都会跳过'));
          }, function (err) { input.disabled = false; input.checked = !want; fail(err); });
        }
        if (want) { send(); return; }
        pluginConfirm({
          title: '停用插件',
          message: '确定停用「' + card.dataset.label + '」吗？停用后它的定时任务每一轮都跳过，随时可以再启用。',
          okText: '停用',
          danger: true
        }).then(function (yes) { if (yes) { send(); } else { input.checked = true; } });
      });
    });
  }

  // ---------- 折叠区块（插件设置、页面说明） ----------
  // 状态记在浏览器里：tiaotiaomao:collapsed:<名字>，1 是收起，0 是展开；没有记录就用页面上的默认值。
  // 旧键 multihop:collapsed: 还能读出来，写入一律用新键。
  var COLLAPSE_PREFIX = 'tiaotiaomao:collapsed:';
  var COLLAPSE_PREFIX_OLD = 'multihop:collapsed:';
  function collapseStored(key) {
    try {
      var value = window.localStorage.getItem(COLLAPSE_PREFIX + key);
      if (value === null) { value = window.localStorage.getItem(COLLAPSE_PREFIX_OLD + key); }
      return value;
    } catch (e) { return null; }
  }
  function collapseStore(key, open) {
    try { window.localStorage.setItem(COLLAPSE_PREFIX + key, open ? '0' : '1'); } catch (e) { /* 隐私模式下不记也不影响使用 */ }
  }
  function collapseSet(box, open) {
    box.dataset.open = open ? 'true' : 'false';
    var toggle = $('[data-collapse-toggle]', box);
    if (!toggle) { return; }
    toggle.setAttribute('aria-expanded', open ? 'true' : 'false');
    var label = $('[data-collapse-label]', toggle);
    var text = open ? toggle.dataset.labelOpen : toggle.dataset.labelClosed;
    if (label && text) { label.textContent = text; }
  }
  function initCollapse(box) {
    var key = box.dataset.collapseKey;
    var stored = key ? collapseStored(key) : null;
    var open = stored === '0' ? true : stored === '1' ? false : box.dataset.open === 'true';
    box.classList.add('no-anim');
    collapseSet(box, open);
    // 摆好位置之后的下一帧再放开过渡，这样刷新时不会看到展开或收起的动画
    window.requestAnimationFrame(function () {
      window.requestAnimationFrame(function () { box.classList.remove('no-anim'); });
    });
    var toggle = $('[data-collapse-toggle]', box);
    if (!toggle) { return; }
    toggle.addEventListener('click', function () {
      var next = box.dataset.open !== 'true';
      collapseSet(box, next);
      if (key) { collapseStore(key, next); }
    });
  }

  // ---------- 数据统计页（首页） ----------
  // 页面进来时六块内容已经由服务端渲染好；这里负责换日期范围、切换曲线、翻页和 30 秒自动刷新。
  // Chart.js 只在统计页加载（/admin/static/chart.js），其他页面没有 window.Chart。
  var DASH_COLORS = {
    human: { line: '#0d6efd', fill: 'rgba(13, 110, 253, 0.12)' },
    bot: { line: '#e8930c', fill: 'rgba(232, 147, 12, 0.12)' },
    visitors: { line: '#2fb344', fill: 'rgba(47, 179, 68, 0.12)' }
  };
  var DASH_REFRESH_MS = 30000;

  function dashNumber(value) {
    return String(value == null ? 0 : value).replace(/\B(?=(\d{3})+(?!\d))/g, ',');
  }

  function dashJson(id) {
    var el = document.getElementById(id);
    if (!el) { return null; }
    try { return JSON.parse(el.textContent); } catch (e) { return null; }
  }

  function dashChartOptions(maxTicks) {
    return {
      responsive: true,
      maintainAspectRatio: false,
      animation: { duration: 250 },
      interaction: { mode: 'index', intersect: false },
      plugins: {
        legend: { display: false },
        tooltip: {
          backgroundColor: 'rgba(43, 47, 54, 0.92)',
          padding: 10,
          callbacks: {
            label: function (item) { return item.dataset.label + '：' + dashNumber(item.parsed.y); }
          }
        }
      },
      scales: {
        x: { grid: { color: 'rgba(0, 0, 0, 0.04)' }, ticks: { color: '#6b7280', maxRotation: 0, autoSkip: true, maxTicksLimit: maxTicks || 12 } },
        y: { beginAtZero: true, grid: { color: 'rgba(0, 0, 0, 0.06)' }, ticks: { color: '#6b7280', precision: 0 } }
      }
    };
  }

  function dashLine(key, label, values, color, fill) {
    return {
      key: key,
      label: label,
      data: values,
      borderColor: color.line,
      backgroundColor: color.fill,
      fill: fill,
      tension: 0.3,
      borderWidth: 2,
      pointRadius: 2,
      pointHoverRadius: 5,
      pointBackgroundColor: color.line
    };
  }

  function dashMakeChart(canvas, labels, datasets, maxTicks) {
    if (!window.Chart || !canvas) { return null; }
    return new Chart(canvas, {
      type: 'line',
      data: { labels: labels, datasets: datasets },
      options: dashChartOptions(maxTicks)
    });
  }

  // 曲线开关：按下 = 显示，再按一次 = 隐藏
  function dashLegend(chart, root, shown) {
    if (!chart || !root) { return; }
    $$('.dash-legend-btn', root).forEach(function (btn) {
      btn.addEventListener('click', function () {
        var key = btn.dataset.series;
        var on = btn.getAttribute('aria-pressed') !== 'true';
        btn.setAttribute('aria-pressed', on ? 'true' : 'false');
        shown[key] = on;
        var index = chart.data.datasets.findIndex(function (d) { return d.key === key; });
        if (index !== -1) {
          chart.setDatasetVisibility(index, on);
          chart.update();
        }
      });
    });
  }

  function dashDate(date) {
    return date.getFullYear() + '-' + ('0' + (date.getMonth() + 1)).slice(-2) + '-' + ('0' + date.getDate()).slice(-2);
  }

  function initDashboard() {
    var root = $('#dash-visitors');
    if (!root) { return; }
    var fromInput = $('#dash-range-from');
    var toInput = $('#dash-range-to');
    var errorBox = $('#dash-range-error');
    var today = ($('#dash-hourly') && $('#dash-hourly').dataset.day) || '';

    function setError(message) {
      if (!errorBox) { return; }
      errorBox.textContent = message || '';
      errorBox.hidden = !message;
    }

    // 快捷按钮的按下状态跟着当前范围走
    function markQuick(from, to) {
      if (!today) { return; }
      $$('.dash-quick').forEach(function (btn) {
        var start = new Date(today + 'T00:00:00');
        start.setDate(start.getDate() - (Number(btn.dataset.days) - 1));
        var pressed = from === dashDate(start) && to === today;
        btn.setAttribute('aria-pressed', pressed ? 'true' : 'false');
      });
    }

    // ---------- 今日趋势 ----------
    var hourlyBox = $('#dash-hourly');
    var hourlyChart = null;
    var hourlyShown = { human: true, bot: true };
    (function drawHourly() {
      var data = dashJson('dash-hourly-data');
      if (!data) { return; }
      var labels = [];
      for (var i = 0; i < 24; i += 1) { labels.push(String(i)); }
      var any = data.human.concat(data.bot).some(function (v) { return v > 0; });
      var empty = hourlyBox ? $('.dash-chart-empty', hourlyBox) : null;
      if (empty) { empty.hidden = any; }
      hourlyChart = dashMakeChart($('#dash-hourly-canvas'), labels, [
        dashLine('human', '真人', data.human, DASH_COLORS.human, true),
        dashLine('bot', '蜘蛛', data.bot, DASH_COLORS.bot, false)
      ], 12);
      dashLegend(hourlyChart, hourlyBox, hourlyShown);
    })();

    // ---------- 日期趋势 ----------
    var dailyBox = $('#dash-daily');
    var dailyChart = null;
    var dailyShown = { human: true, bot: true, visitors: true };
    function drawDaily(data) {
      if (!data) { return; }
      var labels = data.labels;
      var series = [
        dashLine('human', '真人', data.human, DASH_COLORS.human, false),
        dashLine('bot', '蜘蛛', data.bot, DASH_COLORS.bot, false),
        dashLine('visitors', '独立访客', data.visitors, DASH_COLORS.visitors, false)
      ];
      var empty = dailyBox ? $('.dash-chart-empty', dailyBox) : null;
      if (empty) {
        empty.hidden = labels.length > 0 && data.human.concat(data.bot, data.visitors).some(function (v) { return v > 0; });
      }
      if (!dailyChart) {
        dailyChart = dashMakeChart($('#dash-daily-canvas'), labels, series);
        dashLegend(dailyChart, dailyBox, dailyShown);
      } else {
        dailyChart.data.labels = labels;
        dailyChart.data.datasets = series;
        // 已经隐藏的曲线保持隐藏
        Object.keys(dailyShown).forEach(function (key) {
          var index = series.findIndex(function (d) { return d.key === key; });
          if (index !== -1) { dailyChart.setDatasetVisibility(index, dailyShown[key]); }
        });
        dailyChart.update();
      }
    }
    drawDaily(dashJson('dash-daily-data'));

    // ---------- 明细表 ----------
    function drawDetail(detail) {
      var body = $('#dash-detail tbody');
      if (!body || !detail) { return; }
      body.innerHTML = detail.rows.map(function (row) {
        return '<tr><td class="nowrap">' + row.day + '</td><td class="num">' + row.human + '</td><td class="num">' + row.bot + '</td><td class="num">' + row.visitors + '</td><td class="num">' + row.total + '</td></tr>';
      }).join('');
      var set = function (id, value) { var el = $('#' + id); if (el) { el.textContent = value; } };
      set('dash-total-human', detail.total.human);
      set('dash-total-bot', detail.total.bot);
      set('dash-total-visitors', detail.total.visitors);
      set('dash-total-all', detail.total.total);
      var range = $('#dash-detail-range');
      if (range) { range.textContent = detail.from + ' 至 ' + detail.to + '，每天一行'; }
    }

    // ---------- 最近访客 ----------
    function visitorQuery(page) {
      var params = ['page=' + page, 'page_size=' + (root.dataset.pageSize || 10)];
      if (root.dataset.entry) { params.push('entry=' + encodeURIComponent(root.dataset.entry)); }
      if (root.dataset.kind) { params.push('kind=' + encodeURIComponent(root.dataset.kind)); }
      if (root.dataset.urlId) { params.push('url_id=' + encodeURIComponent(root.dataset.urlId)); }
      return params.join('&');
    }

    function drawVisitors(res, page) {
      var body = $('#dash-visitors-body');
      var empty = $('#dash-visitors-empty');
      if (!body || !res) { return; }
      body.innerHTML = res.rows.map(function (row) {
        var ip = row.ip ? '<code>' + row.ip + '</code>' : '<span class="sub">未记录</span>';
        var name = row.url_name ? '<span class="dash-source-name">' + row.url_name + '</span>' : (row.url_exists ? '<span class="sub">（未命名短链）</span>' : '<span class="sub">短链已删除</span>');
        var kind = row.kind === 'bot' ? '<span class="badge bg-yellow-lt">蜘蛛</span>' : '<span class="badge bg-green-lt">真人</span>';
        return '<tr><td class="nowrap">' + row.day + ' ' + row.time + '</td><td class="nowrap">' + ip + '</td><td class="nowrap">' + row.device + '</td><td class="nowrap">' + row.os + '</td><td class="nowrap">' + row.platform + '</td><td><code class="dash-source-entry">' + row.entry_root + '</code>' + name + '</td><td class="nowrap">' + kind + '</td></tr>';
      }).join('');
      if (empty) { empty.hidden = res.total !== 0; }
      root.dataset.pageNo = page;
      root.dataset.total = res.total;
      root.dataset.pages = res.pages;
      var count = $('#dash-visitors-count');
      if (count) { count.textContent = '共 ' + res.total + ' 条，每 30 秒自动刷新'; }
      var info = $('#dash-page-info');
      if (info) { info.textContent = '第 ' + (res.total === 0 ? 0 : page) + ' / ' + res.pages + ' 页'; }
      var prev = $('[data-page="prev"]', root);
      var next = $('[data-page="next"]', root);
      if (prev) { prev.disabled = page <= 1; }
      if (next) { next.disabled = page >= res.pages; }
    }

    function loadVisitors(page) {
      var target = page || Number(root.dataset.pageNo) || 1;
      return api('GET', '/admin/api/stats/visitors?' + visitorQuery(target)).then(function (res) {
        drawVisitors(res, target);
        return res;
      });
    }

    // ---------- 换日期范围（日期趋势 + 明细表） ----------
    function loadRange() {
      var from = fromInput ? fromInput.value : '';
      var to = toInput ? toInput.value : '';
      if (!from || !to) { setError('请选择开始和结束日期'); return; }
      var query = 'from=' + encodeURIComponent(from) + '&to=' + encodeURIComponent(to);
      setError('');
      var apply = $('#dash-apply');
      busy(apply, true);
      Promise.all([
        api('GET', '/admin/api/stats/daily?' + query),
        api('GET', '/admin/api/stats/detail?' + query)
      ]).then(function (results) {
        busy(apply, false);
        var daily = results[0];
        drawDaily({
          labels: daily.days.map(function (d) { return d.day; }),
          human: daily.days.map(function (d) { return d.human; }),
          bot: daily.days.map(function (d) { return d.bot; }),
          visitors: daily.days.map(function (d) { return d.visitors; })
        });
        drawDetail(results[1]);
        var range = $('#dash-daily-range');
        if (range) { range.textContent = daily.from + ' 至 ' + daily.to; }
        markQuick(daily.from, daily.to);
      }, function (err) {
        busy(apply, false);
        // 错误就写在两个日期框下面，不弹窗、不白屏，原来的图和数据不动
        setError(err && err.message ? err.message : '日期范围无效');
      });
    }

    $$('.dash-quick').forEach(function (btn) {
      btn.addEventListener('click', function () {
        if (!today) { return; }
        var start = new Date(today + 'T00:00:00');
        start.setDate(start.getDate() - (Number(btn.dataset.days) - 1));
        if (fromInput) { fromInput.value = dashDate(start); }
        if (toInput) { toInput.value = today; }
        loadRange();
      });
    });
    if (fromInput) { fromInput.addEventListener('change', function () { markQuick(fromInput.value, toInput ? toInput.value : ''); }); }
    if (toInput) { toInput.addEventListener('change', function () { markQuick(fromInput ? fromInput.value : '', toInput.value); }); }
    var apply = $('#dash-apply');
    if (apply) { apply.addEventListener('click', function () { loadRange(); }); }
    var refresh = $('#dash-refresh');
    if (refresh) { refresh.addEventListener('click', function () { location.reload(); }); }

    // ---------- 最近访客：筛选、翻页、30 秒刷新 ----------
    var entrySelect = $('#dash-filter-entry');
    var kindSelect = $('#dash-filter-kind');
    if (entrySelect) {
      entrySelect.addEventListener('change', function () {
        root.dataset.entry = entrySelect.value;
        loadVisitors(1).catch(fail);
      });
    }
    if (kindSelect) {
      kindSelect.addEventListener('change', function () {
        root.dataset.kind = kindSelect.value;
        loadVisitors(1).catch(fail);
      });
    }
    var visitorsRefresh = $('#dash-visitors-refresh');
    if (visitorsRefresh) {
      visitorsRefresh.addEventListener('click', function () {
        busy(visitorsRefresh, true);
        loadVisitors().then(function () { busy(visitorsRefresh, false); }, function (err) { busy(visitorsRefresh, false); fail(err); });
      });
    }
    root.addEventListener('click', function (e) {
      var btn = e.target.closest('[data-page]');
      if (!btn || btn.disabled) { return; }
      var page = Number(root.dataset.pageNo) || 1;
      var pages = Number(root.dataset.pages) || 0;
      var target = btn.dataset.page === 'prev' ? page - 1 : page + 1;
      if (target < 1 || target > pages) { return; }
      loadVisitors(target).catch(fail);
    });
    // 每 30 秒刷新当前页。每次先从两个下拉框重新读一遍筛选，翻到第几页就刷新第几页，
    // 输入框本身不重建，所以输入内容不会丢。
    window.setInterval(function () {
      if (document.hidden) { return; }
      if (entrySelect) { root.dataset.entry = entrySelect.value; }
      if (kindSelect) { root.dataset.kind = kindSelect.value; }
      loadVisitors().catch(function () { /* 自动刷新失败不打扰，下一次再试 */ });
    }, DASH_REFRESH_MS);
    markQuick(fromInput ? fromInput.value : '', toInput ? toInput.value : '');
  }

  // ---------- 检查更新 ----------
  // 入口在页头右上角。两种触发：
  //   手动：点「检查更新」，任何时候都真的去查一次，查完刷新时间戳；
  //   自动：每次打开后台页面时判断一次，距上次检查满 24 小时才查（时间戳在 localStorage），
  //         不轮询；没有新版本、没有 Release 或出错都不打扰。
  // 页面和服务启动本身不联网，是后端接口去问 GitHub。
  // 旧键 multihop:last-update-check 还能读，新值都写进 tiaotiaomao:last-update-check，
  // 这样升级的人不会被重新提示一次。
  var UPDATE_CHECK_KEY = 'tiaotiaomao:last-update-check';
  var UPDATE_CHECK_KEY_OLD = 'multihop:last-update-check';
  var UPDATE_CHECK_EVERY_MS = 24 * 60 * 60 * 1000;

  function updateCheckedAt() {
    try {
      var at = Number(localStorage.getItem(UPDATE_CHECK_KEY)) || 0;
      if (!at) { at = Number(localStorage.getItem(UPDATE_CHECK_KEY_OLD)) || 0; }
      return at;
    } catch (e) { return 0; }
  }
  function markUpdateChecked() {
    try { localStorage.setItem(UPDATE_CHECK_KEY, String(Date.now())); } catch (e) { /* 忽略 */ }
  }

  function initUpdate() {
    var btn = $('[data-action="check-update"]');
    if (!btn) { return; } // TIAOTIAOMAO_UPDATE_DISABLE=1（旧名 MULTIHOP_UPDATE_DISABLE）时页面里没有这个按钮，也就不会自动检查
    var label = $('[data-role="label"]', btn);
    function setBusy(on, text) {
      btn.disabled = on;
      btn.classList.toggle('is-busy', on);
      if (label) { label.textContent = text || '检查更新'; }
    }

    // 重启期间连不上是正常的：每 2 秒试一次，能打开了就刷新页面
    function waitForRestart(version) {
      var tries = 0;
      var timer = window.setInterval(function () {
        tries += 1;
        fetch('/admin/static/admin.css', { cache: 'no-store', credentials: 'same-origin' }).then(function (res) {
          if (res.ok) {
            window.clearInterval(timer);
            flash('已更新到 v' + version, 'ok');
            location.reload();
          }
        }, function () { /* 还在重启，继续等 */ });
        if (tries >= 30) {
          window.clearInterval(timer);
          setBusy(false);
          toast('等了一分钟还没有恢复。请手动刷新页面；仍打不开就到服务器上看日志（旧版本已保留为 .old 文件）', 'err');
        }
      }, 2000);
    }

    function apply() {
      setBusy(true, '正在下载并校验…');
      toast('正在下载并校验…', 'info');
      api('POST', '/admin/api/update/apply').then(function (out) {
        toast(out.message, 'info');
        if (!out.restarting) { setBusy(false); return; }
        setBusy(true, '正在重启…');
        // 服务在回复后约 1.5 秒重启，先等几秒再开始探测
        window.setTimeout(function () { waitForRestart(out.version); }, 4000);
      }).catch(function (err) {
        setBusy(false);
        toast('更新没有完成：' + (err && err.message ? err.message : '未知错误') + '。原来的程序没有被改动，仍在运行。', 'err');
      });
    }

    // 有新版本：页内模态框。这个平台不能自动更新时，不给「立即更新」，改成一句说明
    function showNewVersion(res) {
      var when = res.published_at ? '，发布于 ' + res.published_at.slice(0, 10) : '';
      var text = '当前 v' + res.current + '，最新 v' + res.latest + when + '。';
      var options = {
        title: '发现新版本 v' + res.latest,
        icon: '#icon-refresh',
        subjectLabel: '更新说明',
        subject: res.notes || '这个版本没有填写更新说明。',
        cancelText: '稍后'
      };
      if (res.can_apply) {
        options.message = text + '更新后程序会自动重启，后台几秒内暂时打不开。';
        options.confirmText = '立即更新';
      } else {
        options.message = text + res.message;
        options.hideConfirm = true;
        options.cancelText = '知道了';
        if (res.release_url) { options.items = ['下载地址：' + res.release_url]; }
      }
      return askConfirm(options).then(function (ok) { if (ok) { apply(); } });
    }

    function check(manual) {
      markUpdateChecked();
      if (manual) { setBusy(true, '检查中…'); }
      return api('GET', '/admin/api/update/check').then(function (res) {
        if (manual) { setBusy(false); }
        if (res.has_update && res.latest) { return showNewVersion(res); }
        if (!manual) { return; } // 自动检查：没有新版本就不打扰
        if (!res.latest) { toast(res.message || '暂时没有可用版本', 'info'); return; }
        toast('已是最新版本 v' + res.current, 'ok');
      }).catch(function (err) {
        if (manual) { setBusy(false); fail(err); }
      });
    }

    btn.addEventListener('click', function () {
      if (!btn.disabled) { check(true); }
    });

    // 自动：打开页面时判断一次，满一天才查。稍等一会儿，先让页面画完
    if (Date.now() - updateCheckedAt() >= UPDATE_CHECK_EVERY_MS) {
      window.setTimeout(function () { check(false); }, 1000);
    }
  }

  // ---------- API 与 MCP ----------
  function initPageTabs() {
    var picker = $('#guide-key');
    var switchGuide = $('#switch-guide');
    var fallback = 'keys';
    if (location.pathname === '/admin/api') {
      fallback = 'start';
      if (location.hash === '#calls') { $('#calls-channel').value = 'api'; }
    }
    if (location.pathname === '/admin/integrations') { fallback = 'connect'; }

    var rows = $$('.key-row');
    function selectKey(id) {
      var row = rows.find(function (item) { return item.dataset.id === id; }) || rows[0];
      picker.value = row.dataset.id;
      $('#guide-access').replaceChildren($('.key-access', row).cloneNode(true));
      // 历史记录只保存编号，接入说明从当前列表读取授权信息。
      history.replaceState({ keyId: picker.value }, '');
    }

    var guides = $$('[data-guide]');
    var tabs = ['keys', 'calls'].concat(guides.map(function (item) { return item.dataset.guide; }));
    function showPageTab() {
      var hash = location.hash.slice(1);
      var name = tabs.includes(hash) ? hash : fallback;
      var guide = guides.find(function (item) { return item.dataset.guide === name; });
      var section = guide ? guide.closest('[data-pane]').dataset.pane : name;
      $$('[data-pane]').forEach(function (pane) { pane.hidden = pane.dataset.pane !== section; });
      guides.forEach(function (item) { item.hidden = item !== guide; });
      $$('.mcp-tab, .guide-links a').forEach(function (link) {
        var active = link.dataset.section ? link.dataset.section === section : link.hash === '#' + name;
        link.classList.toggle('active', active);
        if (active) { link.setAttribute('aria-current', 'page'); }
        else { link.removeAttribute('aria-current'); }
      });
      $('#guide-identity').hidden = !guide;
      switchGuide.href = section === 'api' ? '#connect' : '#start';
      switchGuide.textContent = section === 'api' ? '查看 MCP 接入' : '查看 API 对接';
      if (picker) { selectKey((history.state && history.state.keyId) || picker.value); }
      if (name !== 'try') { clearTrial(); }
      if (name === 'calls') { loadCalls(); }
    }

    if (picker) {
      picker.addEventListener('change', function () {
        clearTrial();
        selectKey(picker.value);
      });
      $$('.key-actions a').forEach(function (link) {
        link.addEventListener('click', function (event) {
          if (event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) { return; }
          event.preventDefault();
          history.pushState({ keyId: link.closest('.key-row').dataset.id }, '', link.hash);
          showPageTab();
          picker.focus();
        });
      });
    }
    window.addEventListener('hashchange', showPageTab);
    window.addEventListener('pagehide', function () {
      clearTrial();
      $('#key-plain').value = '';
    });
    showPageTab();
  }

  var callsState = { page: 1, request: null };

  function callsQuery() {
    var q = ['page=' + callsState.page, 'page_size=20'];
    var key = $('#calls-key').value;
    var channel = $('#calls-channel').value;
    var result = $('#calls-result').value;
    if (key) { q.push('key_id=' + encodeURIComponent(key)); }
    if (channel) { q.push('channel=' + encodeURIComponent(channel)); }
    if (result) { q.push('result=' + encodeURIComponent(result)); }
    return '/admin/api/calls?' + q.join('&');
  }

  function fmtWhen(ts) {
    return new Date(Number(ts) * 1000).toLocaleString('zh-CN', { hour12: false });
  }

  function cell(text, cls) {
    var td = document.createElement('td');
    if (cls) { td.className = cls; }
    td.textContent = text;
    return td;
  }

  function callRow(item) {
    var tr = document.createElement('tr');
    tr.dataset.ts = item.at;
    var time = document.createElement('td');
    time.className = 'nowrap';
    var t = document.createElement('time');
    t.dataset.ts = item.at;
    t.textContent = fmtWhen(item.at);
    time.appendChild(t);
    tr.appendChild(time);
    tr.appendChild(cell(item.key_name + ' · #' + item.key_id));
    var channel = document.createElement('td');
    var badge = document.createElement('span');
    badge.className = 'badge ' + (item.channel === 'mcp' ? 'bg-purple-lt' : 'bg-blue-lt');
    badge.textContent = item.channel === 'mcp' ? 'MCP' : 'API';
    channel.appendChild(badge);
    tr.appendChild(channel);
    var op = document.createElement('td');
    op.className = 'nowrap';
    var code = document.createElement('code');
    code.textContent = item.operation;
    op.appendChild(code);
    tr.appendChild(op);
    tr.appendChild(cell(item.url_id == null ? '—' : '#' + item.url_id));
    var res = document.createElement('td');
    var ok = document.createElement('span');
    ok.className = 'badge ' + (item.ok ? 'bg-green-lt' : 'bg-red-lt');
    ok.textContent = item.ok ? '成功' : '失败';
    res.appendChild(ok);
    if (!item.ok && item.error) {
      var why = document.createElement('div');
      why.className = 'sub mt-1';
      why.textContent = item.error;
      res.appendChild(why);
    }
    tr.appendChild(res);
    tr.appendChild(cell(item.request_id || '—', 'nowrap'));
    tr.appendChild(cell(item.duration_ms + ' ms', 'text-end nowrap'));
    return tr;
  }

  function loadCalls() {
    var tbody = $('#calls-rows');
    if (!tbody) { return; }
    if (callsState.request) { callsState.request.abort(); }
    var request = new AbortController();
    callsState.request = request;
    var prev = $('[data-action="calls-prev"]');
    var next = $('[data-action="calls-next"]');
    prev.disabled = next.disabled = true;
    $('#calls-pager-text').textContent = '加载中…';
    tbody.textContent = '';
    api('GET', callsQuery(), undefined, request.signal).then(function (res) {
      if (request.signal.aborted) { return; }
      var items = res.items || [];
      if (!items.length) {
        var tr = document.createElement('tr');
        var td = document.createElement('td');
        td.colSpan = 8;
        td.className = 'text-center sub';
        td.textContent = '这个范围内还没有调用记录';
        tr.appendChild(td);
        tbody.appendChild(tr);
      } else {
        items.forEach(function (item) { tbody.appendChild(callRow(item)); });
        labelTableRows(tbody.closest('table'));
      }
      var pages = Math.max(1, Math.ceil(res.total / res.page_size));
      $('#calls-pager-text').textContent = '第 ' + res.page + ' / ' + pages + ' 页，共 ' + res.total + ' 条';
      prev.disabled = res.page <= 1;
      next.disabled = res.page >= pages;
    }, function (err) {
      if (request.signal.aborted) { return; }
      $('#calls-pager-text').textContent = '加载失败，请刷新重试';
      fail(err);
    });
  }

  // 窄屏下让每个值带上对应的列名，沿用表头文案。
  function labelTableRows(table) {
    var headings = $$('thead th', table);
    $$('tbody tr', table).forEach(function (row) {
      $$('td:not([colspan])', row).forEach(function (cell, index) {
        cell.dataset.label = headings[index].textContent;
      });
    });
  }

  function initIntegrations() {
    $$('.integrations table').forEach(labelTableRows);
    initPageTabs();
    initCodeTabs();
    initTry();

    // Cursor / Codex 配置片段的切换
    $$('.mcp-client-tab').forEach(function (b) {
      b.addEventListener('click', function () {
        var name = b.dataset.mcpClient;
        $$('.mcp-client-tab').forEach(function (x) {
          x.classList.toggle('active', x === b);
          x.setAttribute('aria-selected', String(x === b));
        });
        $$('.mcp-client-pane').forEach(function (p) { p.hidden = p.dataset.mcpClientPane !== name; });
      });
    });

    bindCallsFilters();
    initKeyCalls();
  }

  function bindCallsFilters() {
    // 调用记录的筛选与分页
    ['calls-key', 'calls-channel', 'calls-result'].forEach(function (id) {
      var el = document.getElementById(id);
      if (el) { el.addEventListener('change', function () { callsState.page = 1; loadCalls(); }); }
    });
  }

  // 创建密钥时锁定弹窗，避免响应返回前关闭导致一次性明文丢失。
  function initKeyCalls() {
    var Modal = modalClass();
    var form = $('#key-form');
    var modalEl = $('#key-modal');
    var created = $('#key-created-modal');
    if (!Modal || !form || !modalEl || !created) { return; }
    var editing = null;
    var originalPermissions = [];
    var expiry = $('#key-expires');
    var changeExpiry = $('#key-change-expiry');
    var checkboxes = $$('input[name="permissions"]', form);
    var keyModal = new Modal(modalEl);
    var createdModal = new Modal(created);
    var button = $('button[type=submit]', form);
    function updateExpiry() {
      expiry.disabled = Boolean(editing && !changeExpiry.checked);
      var hint = '不填表示不过期。';
      if (editing) {
        hint = expiry.disabled ? '保留原有效期。勾选「修改有效期」后可调整。' : '清空时间将改为长期有效。已过期的密钥续期后可再次使用，已禁用的密钥仍需单独启用。';
      }
      $('#key-expiry-hint').textContent = hint;
    }

    function openKeyForm(row) {
      form.reset();
      clearErrors(form);
      editing = row ? row.dataset : null;
      $('#key-mode').textContent = editing ? '编辑密钥 · #' + editing.id : '创建密钥';
      button.textContent = editing ? '保存修改' : '创建';
      $('#key-expiry-control').hidden = !editing;
      if (editing) {
        form.elements.name.value = editing.name;
        originalPermissions = editing.permissions.split(',');
        checkboxes.forEach(function (input) { input.checked = originalPermissions.includes(input.value); });
        if (editing.expires) {
          var date = new Date(Number(editing.expires) * 1000);
          if (Number.isFinite(date.getTime())) {
            expiry.value = new Date(date.getTime() - date.getTimezoneOffset() * 60000).toISOString().slice(0, 19);
          }
        }
      }
      updateExpiry();
      keyModal.show();
    }

    changeExpiry.addEventListener('change', updateExpiry);
    modalEl.addEventListener('hide.bs.modal', function (event) {
      if (button.disabled) { event.preventDefault(); }
    });
    var pendingKey = null;
    // 只有创建成功才显示一次性明文。
    created.addEventListener('hidden.bs.modal', function () {
      $('#key-plain').value = '';
      location.reload();
    });
    modalEl.addEventListener('shown.bs.modal', function () { $('#key-name').focus(); });
    modalEl.addEventListener('hidden.bs.modal', function () {
      form.reset();
      clearErrors(form);
      if (pendingKey) {
        $('#key-plain').value = pendingKey;
        pendingKey = null;
        createdModal.show();
      }
    });
    created.addEventListener('shown.bs.modal', function () {
      var plain = $('#key-plain');
      plain.focus();
      plain.select();
    });
    form.addEventListener('submit', function (e) {
      e.preventDefault();
      clearErrors(form);
      if (button.disabled) { return; }
      var name = form.elements.name.value.trim();
      if (!name || Array.from(name).length > 100) {
        setError(form.elements.name, name ? '密钥名称不能超过 100 个字' : '请填写密钥名称');
        firstInvalid(form);
        return;
      }
      var permissions = $$('input[name="permissions"]:checked', form).map(function (c) { return c.value; });
      if (!permissions.length) {
        setError(form.elements.permissions[0], '至少要选一项权限');
        firstInvalid(form);
        return;
      }
      var body = {};
      if (!editing || name !== editing.name) { body.name = name; }
      if (!editing || checkboxes.some(function (input) {
        return input.checked !== originalPermissions.includes(input.value);
      })) {
        body.permissions = permissions;
      }
      if (!expiry.disabled) {
        var at = expiry.value ? Math.floor(new Date(expiry.value).getTime() / 1000) : null;
        if (!expiry.validity.valid || (at !== null && !Number.isFinite(at))) {
          setError(expiry, '请填写完整的过期时间');
          expiry.focus();
          return;
        }
        if (at !== null && at <= Math.floor(Date.now() / 1000)) {
          setError(expiry, '过期时间必须晚于现在');
          expiry.focus();
          return;
        }
        body.expires_at = at;
      }
      if (!Object.keys(body).length) { keyModal.hide(); return; }
      busy(button, true);
      var url = editing ? '/admin/api/keys/' + editing.id : '/admin/api/keys';
      api(editing ? 'PATCH' : 'POST', url, body).then(function (res) {
        busy(button, false);
        if (editing) {
          flash('调用密钥已更新，API 和 MCP 共用新设置');
          location.reload();
          return;
        }
        history.replaceState({ keyId: String(res.id) }, '', '#keys');
        pendingKey = res.key;
        keyModal.hide();
      }, function (err) { busy(button, false); fail(err); });
    });
    $('[data-action="new-key"]').addEventListener('click', function () { openKeyForm(null); });
    $$('[data-action="edit-key"]').forEach(function (edit) {
      edit.addEventListener('click', function () { openKeyForm(edit.closest('.key-row')); });
    });
  }

  // ---------- API 对接：代码示例切换和在线试用 ----------
  function initCodeTabs() {
    $$('.code-tab').forEach(function (b) {
      b.addEventListener('click', function () {
        var box = b.closest('[data-code-tabs]');
        if (!box) { return; }
        $$('.code-tab', box).forEach(function (x) {
          var on = x === b;
          x.classList.toggle('active', on);
          x.setAttribute('aria-selected', on ? 'true' : 'false');
        });
        $$('.code-pane', box).forEach(function (p) {
          p.hidden = p.dataset.codePane !== b.dataset.codeTab;
        });
      });
    });
  }

  function tryShowForm(select) {
    var value = select.value;
    $$('[data-try-form]').forEach(function (f) { f.hidden = f.dataset.tryForm !== value; });
  }

  // 在线试用：密钥只在内存里，不写 localStorage、不写 URL；写接口先弹页内确认框。
  var trialVersion = 0;
  function clearTrial() {
    trialVersion += 1;
    $('#try-key').value = '';
    $('#try-error').textContent = '';
    $('#try-meta').hidden = true;
    $('#try-url').textContent = '发送后在这里显示请求地址、状态码、耗时和响应。';
    $('#try-response').hidden = true;
    $('#try-response').textContent = '';
  }

  function initTry() {
    var select = $('#try-endpoint');
    var send = $('#try-send');
    if (!select || !send) { return; }
    tryShowForm(select);
    select.addEventListener('change', function () { tryShowForm(select); });

    var keyInput = $('#try-key');
    var errorBox = $('#try-error');
    var response = $('#try-response');
    var meta = $('#try-meta');
    var statusEl = $('#try-status');
    var timeEl = $('#try-time');
    var urlEl = $('#try-url');

    function showError(message) {
      errorBox.textContent = message || '';
    }

    function showResult(status, text, ms, url) {
      meta.hidden = false;
      statusEl.textContent = 'HTTP ' + status;
      statusEl.className = 'badge ' + (status >= 200 && status < 300 ? 'bg-green-lt' : 'bg-red-lt');
      timeEl.textContent = ms + ' ms';
      urlEl.textContent = url;
      var pretty = text || '';
      try { pretty = JSON.stringify(JSON.parse(text), null, 2); } catch (e) { /* keep text */ }
      response.hidden = false;
      response.textContent = pretty;
    }

    send.addEventListener('click', function () {
      showError('');
      var form = $('[data-try-form="' + select.value + '"]');
      if (!form) { showError('请选择一个接口'); return; }
      var method = form.dataset.tryMethod;
      var needsKey = form.dataset.tryAuth === 'true';
      var key = keyInput.value.trim();
      if (needsKey && !key) {
        showError('请先粘贴 API 密钥');
        keyInput.focus();
        return;
      }
      var path = form.dataset.tryPath;
      var emptyPath = null;
      $$('[data-try-path]', form).forEach(function (input) {
        var v = input.value.trim();
        if (!v && !emptyPath) { emptyPath = input; }
        path = path.replace('{' + input.dataset.tryPath + '}', encodeURIComponent(v));
      });
      if (emptyPath) {
        showError('请填写路径参数');
        emptyPath.focus();
        return;
      }
      if (path.indexOf('{') >= 0) { showError('请填写路径参数'); return; }
      var query = [];
      $$('[data-try-query]', form).forEach(function (input) {
        var v = input.value.trim();
        if (v) { query.push(encodeURIComponent(input.dataset.tryQuery) + '=' + encodeURIComponent(v)); }
      });
      if (query.length) { path += (path.indexOf('?') >= 0 ? '&' : '?') + query.join('&'); }

      var headers = {};
      if (needsKey) { headers.Authorization = 'Bearer ' + key; }
      var body;
      var bodyInput = $('[data-try-body]', form);
      if (bodyInput) {
        try { body = JSON.stringify(JSON.parse(bodyInput.value)); }
        catch (e) {
          showError('请求体不是合法的 JSON');
          bodyInput.focus();
          return;
        }
        headers['Content-Type'] = 'application/json';
      }
      var idem = $('[data-try-idem]', form);
      if (idem && idem.value.trim()) { headers['Idempotency-Key'] = idem.value.trim(); }

      var version = trialVersion;
      function doSend() {
        if (version !== trialVersion) { return; }
        showError('');
        send.disabled = true;
        var started = performance.now();
        fetch(path, { method: method, headers: headers, body: body, credentials: 'same-origin' })
          .then(function (res) {
            return res.text().then(function (text) {
              return { status: res.status, text: text };
            });
          })
          .then(function (res) {
            send.disabled = false;
            if (version !== trialVersion) { return; }
            showResult(res.status, res.text, Math.round(performance.now() - started), location.origin + path);
          }, function () {
            send.disabled = false;
            if (version !== trialVersion) { return; }
            showError('无法连接服务器，请检查网络后重试');
          });
      }

      if (method !== 'GET') {
        askConfirm({
          title: '发送写请求',
          icon: '#icon-alert-triangle',
          message: '将向 ' + location.origin + path + ' 发送 ' + method + ' 请求，这会修改服务器上的数据。',
          confirmText: '发送'
        }).then(function (ok) { if (ok) { doSend(); } });
      } else {
        doSend();
      }
    });
  }

  // ---------- Tooltip ----------
  // 用 Tabler 自带的 tooltip（bootstrap.Tooltip）说明图标含义。鼠标悬停和键盘聚焦都显示，
  // 不依赖原生 title 弹窗。
  function disposeTooltips(root) {
    var Tooltip = (window.tabler && window.tabler.Tooltip) || (window.bootstrap && window.bootstrap.Tooltip);
    if (!Tooltip || !Tooltip.getInstance) { return; }
    $$('[data-bs-toggle="tooltip"]', root).forEach(function (el) {
      var tooltip = Tooltip.getInstance(el);
      if (tooltip) { tooltip.dispose(); }
    });
  }
  function initTooltips(root, signal) {
    var Tooltip = (window.tabler && window.tabler.Tooltip) || (window.bootstrap && window.bootstrap.Tooltip);
    if (!Tooltip) { return; }
    $$('[data-bs-toggle="tooltip"]', root).forEach(function (el) {
      if (Tooltip.getInstance && Tooltip.getInstance(el)) { return; }
      // 窄屏卡片里的链路图标带 data-bs-trigger，触屏点一下也能看到说明
      var tooltip = new Tooltip(el, { trigger: el.dataset.bsTrigger || 'hover focus' });
      if (signal) { signal.addEventListener('abort', function () { tooltip.dispose(); }); }
    });
  }

  // ---------- 启动 ----------
  $$('[data-collapse]').forEach(initCollapse);
  // 从插件管理页点「设置」进来：带 #plugin-settings，直接展开（不改记住的状态）
  if (window.location.hash === '#plugin-settings') {
    var settingsBox = $('#plugin-settings');
    if (settingsBox && settingsBox.hasAttribute('data-collapse')) {
      collapseSet(settingsBox, true);
      settingsBox.scrollIntoView();
    }
  }
  var inits = {
    account: initAccount,
    domains: initDomains,
    categories: function () { if ($('#category-form')) { initCategories(); } },
    monitor: initMonitor,
    stats: initStats,
    targets: initTargetsPage,
    dashboard: initDashboard,
    integrations: initIntegrations
  };
  if (inits[page]) { inits[page](); }
  if (page === 'urls' && !$('#url-form')) { initUrls(); }
  if (['categories', 'targets'].includes(page)) { initUrlEditors(); }
  if ($('#url-form')) { initUrlForm(); }
  if (page === 'switches') { initSwitches(); }
  if (page === 'plugins') { pluginInitCards(); }
  if ($('#plugin-form')) { pluginInitForm(); }
  initTooltips();
  initUpdate();
})();
