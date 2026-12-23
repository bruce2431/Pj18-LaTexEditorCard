/* Floria LaTeX v2 — 编译控制（从 viewer.js 拆出，2026-10-26）
   职责：编译五态（按钮文案）、发起 /api/compile、成功后重载 PDF。
   失败时：桥接态切到独立的「编译日志」卡；单开态只 toast（本页不再维护日志面板）。
   模型：mode='fast' 快速分章；mode='full' 明确整本模式（reason_code 说明原因，不再叫「回落」）。

   编译完成由服务端 SSE 推送。 */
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

  let tryId = 0, channel = null, latest = null, pending = null;
  let disconnected = true, watchdog = null, retry = null;
  function stopWatch() {
    ++tryId;
    if (pending) pending.finish({aborted:true});
    clearTimeout(watchdog);
    clearTimeout(retry);
    disconnected = true;
    stopClock();
    if (channel) channel.close();
    channel = latest = null;
    S.busy = false;
  }
  function accept(rec) {
    if (!rec || !rec.ts) return;
    if (!latest || latest.ts <= rec.ts) latest = rec;
    if (pending && (latest.started_at || latest.ts) >= pending.ts)
      pending.finish({ok: latest.ok === true, rec: latest});
  }
  function watch(book, refresh) {
    // No history or books requests on a healthy connection. Also recover if
    // the proxy delivers the first event and silently buffers later messages.
    function offline() {
      if (S.book !== book) return;
      disconnected = true;
      if (pending) pending.recover();
      else if (!S.busy) refresh();
      clearTimeout(watchdog);
      watchdog = setTimeout(offline, 4000);
    }
    if (!window.EventSource) { offline(); return; }
    clearTimeout(watchdog);
    watchdog = setTimeout(offline, 6500);
    const source = channel = new EventSource(F.apiUrl('api/events?book=' + encodeURIComponent(book)));
    source.onmessage = e => {
      if (channel !== source || S.book !== book) return;
      let data;
      try { data = JSON.parse(e.data); } catch (_) { offline(); return; }
      clearTimeout(watchdog);
      watchdog = setTimeout(offline, 6500);
      disconnected = false;
      accept(data.record);
      if (!S.busy && data.mtime && data.mtime !== S.pdfMtime) refresh(data.mtime);
    };
    source.onerror = () => {
      if (channel !== source) return;
      offline();
      // EventSource retries dropped sockets itself, but closes on e.g. HTTP 401.
      if (source.readyState === EventSource.CLOSED) {
        retry = setTimeout(() => {
          if (channel === source && S.book === book) watch(book, refresh);
        }, 4000);
      }
    };
  }
  function waitForResult(id, ts) {
    return new Promise(resolve => {
      let timer, recovery, checking = false;
      const entry = pending = {ts, finish(value) {
        if (pending !== entry) return;
        pending = null;
        clearTimeout(timer); clearTimeout(recovery);
        resolve(value);
      }, async recover() {
        if (pending !== entry || !disconnected || recovery || checking) return;
        checking = true;
        const st = await serverState();
        checking = false;
        if (id !== tryId || pending !== entry) return;
        if (st.busy === false) accept(st.rec);
        if (pending === entry) recovery = setTimeout(() => { recovery = null; entry.recover(); }, 1500);
      }};
      timer = setTimeout(() => entry.finish({error:'等待编译结果超时'}), 600000);
      accept(latest);
      // Only recover from a broken stream or a buffering reverse proxy.
      if (disconnected) entry.recover();
    });
  }
  document.addEventListener('visibilitychange', () => {
    if (document.hidden && S.busy) F.toast('编译在后台继续，回到本页会自动刷新');
    if (!document.hidden && pending) pending.recover();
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
               startedAt: (cp.books ? cp.books[S.book]?.started_at : cp.started_at) || null,
               rec: (d.records && d.records[0]) || null };
    } catch (e) {
      return { busy: null, rec: null, startedAt: null };
    }
  }

  // 编译失败 → 切到独立的「编译日志」卡（宿主顶栏随之落到日志 tab）。
  // 单开（没有 parent）时没有日志卡，只 toast 报错。
  function fail(r) {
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
      r = e.status === 409 && e.detail ? e.detail : { ok: false, error: e.message || String(e) };
    }
    if (myId !== tryId) return;

    let acceptedTs = 0;
    if (r && ((r.ok && r.accepted) || (r.busy && r.ts))) {
      acceptedTs = r.ts || 0;
    } else {
      // 网关丢失受理响应时，只接管本书正在编译的任务，不能误报上次成功。
      const st = await serverState();
      if (myId !== tryId) return;
      if (st.busy) {
        acceptedTs = st.startedAt || (Date.now() / 1000 - 1);
      } else {
        S.busy = false;
        fail(r);
        return;
      }
    }

    const res = await waitForResult(myId, acceptedTs);
    if (myId !== tryId || !res || res.aborted) return;
    if (!res.ok) {
      S.busy = false;
      fail(res.rec || { error: res.error || '编译失败' });
      return;
    }
    const rec = res.rec || {};
    const elapsed = rec.elapsed != null ? rec.elapsed : 0;
    // 事件使用与 /api/books 相同的毫秒时间戳。
    // 兼容没有在账本中提供 mtime 的旧后端。
    if (rec.mtime) {
      S.pdfMtime = rec.mtime;
    } else {
      try {
        const books = await F.api('api/books');
        if (myId !== tryId) return;
        const pdf = (books.find(b => b.name === S.book) || {}).pdf;
        if (pdf && pdf.mtime) S.pdfMtime = pdf.mtime;
      } catch (e) { /* 下次心跳可重新获取实际时间 */ }
    }
    if (myId !== tryId) return;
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
      if (myId === tryId) {
        S.busy = false;
        F.viewer.emitState();
      }
    }
  }

  F.compile = { watch, stopWatch, compile, setState, ST };
})();
