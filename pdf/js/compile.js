/* Floria LaTeX v2 — 编译控制（从 viewer.js 拆出，2026-10-26）
   职责：编译五态（按钮文案）、发起 /api/compile、成功后重载 PDF。
   失败时：桥接态切到独立的「编译日志」卡；单开态只 toast（本页不再维护日志面板）。
   模型：mode='fast' 快速分章；mode='full' 明确整本模式（reason_code 说明原因，不再叫「回落」）。

   2026-12-17：POST /api/compile 带 async:true，只受理不等待；结果靠 /api/history
   轮询账本（网关代理对响应约 10s 超时，长连接会被掐断且拿不到结果）。 */
(function () {
  'use strict';
  const F = window.Floria;
  const $ = F.$;
  const S = F.state;

  const ST = { none: '编译', busy: '编译中…', ok: '编译', stale: '重新编译', err: '重试编译' };

  /* ---- 编译计时器（2026-10-28 待办）----
     busy 态按钮文案改成「编译中 3.4s」，每 0.1s 刷新。计时起点是 setState('busy')
     那一刻，不看单条请求活多久：iPad 挂起时请求会丢、服务端还在编，用 Date.now()
     差值取整段经过时间才对得上真实耗时。切后台期间定时器被冻结也无所谓，
     回前台下一次 tick 直接算总差值。 */
  let clockTimer = null;
  let clockStart = 0;

  function busyLabel(ms) {
    return '编译中 ' + (ms / 1000).toFixed(1) + 's';
  }

  function stopClock() {
    if (clockTimer) { clearInterval(clockTimer); clockTimer = null; }
  }

  function startClock() {
    stopClock();
    clockStart = Date.now();
    const b = $('v-compile');
    if (b) b.textContent = busyLabel(0);
    clockTimer = setInterval(function () {
      const btn = $('v-compile');
      if (!btn || S.state !== 'busy') { stopClock(); return; }
      btn.textContent = busyLabel(Date.now() - clockStart);
    }, 100);
  }

  function setState(st) {
    const prev = S.state;
    S.state = st;
    // 只在进入 busy 时起表；busy 期间重复调用不重置计时
    if (st === 'busy') {
      if (prev !== 'busy' || !clockTimer) startClock();
    } else {
      stopClock();
    }
    const b = $('v-compile');
    if (!b) return;
    b.textContent = st === 'busy' ? busyLabel(Date.now() - clockStart) : (ST[st] || ST.none);
    b.className = 'vt-btn primary st-' + st;
    b.disabled = st === 'busy';
  }

  /* ---- 结果轮询（异步受理）----
     每 350ms 查一次 /api/history：服务端 compile 状态回到 idle 且账本最新一条
     ts 不早于本次受理时刻，才算本轮结束。后台标签页不查，回前台立刻补一次。 */
  let pollTimer = null;
  let pollTick = null;
  let tryId = 0;
  const POLL_MS = 350;
  const WAIT_MAX_MS = 600000;

  function stopPoll() {
    if (pollTimer) { clearInterval(pollTimer); pollTimer = null; }
    pollTick = null;
  }

  document.addEventListener('visibilitychange', function () {
    if (document.hidden) {
      if (S.busy) F.toast('编译在后台继续，回到本页会自动刷新');
      return;
    }
    if (pollTick) pollTick();
  });

  // 服务端状态 + 最新一条账本记录（records[0] 最新）。
  // busy 为 null = 查不到（网络/网关抖动），调用方不断言、继续等。
  async function serverState() {
    try {
      const d = await F.api('api/history?limit=1&book=' + encodeURIComponent(S.book));
      if (!d) return { busy: null, rec: null, startedAt: null };
      // 编译锁按书稿独立：先看本书是否在 books 表里，老后端无表时退回全局 status
      const cp = d.compile || {};
      return { busy: !!(cp.books ? cp.books[S.book] : cp.status === 'busy'),
               startedAt: (d.compile && d.compile.started_at) || null,
               rec: (d.records && d.records[0]) || null };
    } catch (e) {
      return { busy: null, rec: null, startedAt: null };
    }
  }

  function startPoll(id, acceptedTs) {
    stopPoll();
    return new Promise(function (resolve) {
      let done = false;
      const deadline = Date.now() + WAIT_MAX_MS;
      const finish = function (v) {
        if (done) return;
        done = true;
        stopPoll();
        resolve(v);
      };
      const tick = async function () {
        if (id !== tryId) return finish({ aborted: true });
        if (document.hidden) return;            // 后台先不查，回前台立刻补
        if (Date.now() > deadline) return finish({ error: '等待编译结果超时' });
        const st = await serverState();
        if (id !== tryId) return finish({ aborted: true });
        if (st.busy === null) return;           // 查不到，继续等
        if (st.busy) return;                    // 还在编
        const rec = st.rec;
        if (!rec || (rec.ts || 0) < acceptedTs) return;   // 本轮记录尚未落地
        finish({ ok: rec.ok === true, rec: rec });
      };
      pollTick = tick;
      pollTimer = setInterval(tick, POLL_MS);
      tick();
    });
  }

  // 编译失败 → 切到独立的「编译日志」卡（宿主顶栏随之落到日志 tab）。
  // 单开（没有 parent）时没有日志卡，只 toast 报错。
  function fail(r) {
    stopPoll();
    S.busy = false;
    setState('err');
    const why = r.error || '编译失败';
    F.bridge.switchCard('log', {
      book: S.book,
      path: S.book + '/' + (S.texName || 'main.tex'),
      error: why,
      ts: r.ts || Date.now() / 1000,
    });
    F.toast('编译失败：' + (r.error || '见日志'));
    F.viewer.emitState();
  }

  async function compile() {
    if (S.busy || !S.book) return;
    S.busy = true;
    setState('busy');
    // 新一轮编译开始：先撤掉上一轮在原文里打的报错标红（日志卡可能不在场，故由发起编译的这里清）。
    F.bridge.emit('src-mark', {
      path: S.book + '/' + (S.texName || 'main.tex'),
      marks: [],
    });
    const myId = ++tryId;
    let r;
    try {
      r = await F.post('api/compile', { book: S.book, async: true });
    } catch (e) {
      r = { ok: false, error: e.message || String(e) };
    }
    if (myId !== tryId) return;

    let acceptedTs = 0;
    if (r && r.ok && r.accepted) {
      acceptedTs = r.ts || 0;
    } else {
      // 受理失败：若服务端其实正在编（409/网关抖动），接上轮询等它结束
      const st = await serverState();
      if (myId !== tryId) return;
      if (st.busy) {
        acceptedTs = st.startedAt || (Date.now() / 1000 - 1);
      } else if (st.rec && st.rec.ts) {
        acceptedTs = st.rec.ts;           // 受理撞上刚结束的编译：认账本该条结果
      } else {
        S.busy = false;
        fail(r);
        return;
      }
    }

    const res = await startPoll(myId, acceptedTs);
    if (!res || res.aborted) return;
    if (!res.ok) {
      S.busy = false;
      fail(res.rec || { error: res.error || '编译失败' });
      return;
    }
    const rec = res.rec || {};
    const elapsed = rec.elapsed != null ? rec.elapsed : 0;
    // 轮询比较的是文件修改时间，必须与 /api/books 的值一致。
    // 兼容没有在账本中提供 mtime 的旧后端。
    if (rec.mtime) {
      S.pdfMtime = rec.mtime;
    } else {
      try {
        const books = await F.api('api/books');
        const pdf = (books.find(b => b.name === S.book) || {}).pdf;
        if (pdf && pdf.mtime) S.pdfMtime = pdf.mtime;
      } catch (e) { /* 下次轮询可重新获取实际时间 */ }
    }
    setState('ok');
    const btn = $('v-compile');
    if (rec.mode === 'full') {
      const why = rec.reason || rec.reason_code || '快速路径不适用';
      F.toast('整本编译完成（' + why + '，' + elapsed + 's）');
      if (btn) btn.title = '本次整本模式原因：' + why;
    } else {
      F.toast('编译完成（' + elapsed + 's）');
      if (btn) btn.title = '本机重新编译这篇论文';
    }
    try {
      await F.viewer.loadPdf(false, true);   // 保持当前页码/缩放
    } finally {
      S.busy = false;
      F.viewer.emitState();
    }
  }

  F.compile = { compile, setState, ST };
})();
