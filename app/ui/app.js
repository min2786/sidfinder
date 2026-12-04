// 메인 창: 거래처 → 작업 폴더 → 씬 카드 → 상세, 검색, 출력 보기
const S = {
  status: null,
  clients: [],
  client: null,
  folders: [],
  folderId: null,
  trackId: null,
  detail: null,
  view: 'browse', // browse | search | output
  query: '',
  hits: [],
  out: null, // { list: [summary], cur: id, data, frame, sel }
};
const body = $('#body');

// ───────────── 시작 ─────────────
$('#searchIcon').innerHTML = ICON.search;
$('#rescan').innerHTML = ICON.refresh;
$('#settings').innerHTML = ICON.gear;
$('#rescan').onclick = () => call('rescan');
$('#settings').onclick = openSettings;

listen('scan-state', async (e) => {
  await refreshStatus();
  if (e.payload === 'done') await reload();
});
listen('open-item', (e) => openItem(e.payload.kind, e.payload.id));

(async () => {
  await refreshStatus();
  if (S.status.stats) await reload();
  else renderBrowse();
})();

async function refreshStatus() {
  S.status = await call('status');
  const st = S.status;
  const el = $('#scan');
  if (st.scanning) el.innerHTML = `<span class="dot run"></span>스캔 중…`;
  else if (st.stats) {
    el.innerHTML = `<span class="dot"></span><span>스캔 ${ago(st.scanned_at)} · .max <span class="num">${st.stats.max_files}</span>개 · 출력 <span class="num">${st.stats.images}</span>장</span>`;
  } else el.textContent = '';
}

async function reload() {
  S.clients = await call('clients').catch(() => []);
  if (!S.client || !S.clients.some((c) => c.name === S.client)) S.client = S.clients[0]?.name ?? null;
  if (S.client) await loadClient(S.client, true);
  if (S.view === 'browse') renderBrowse();
  if (S.view === 'search') runSearch();
}

async function loadClient(name, keep) {
  S.client = name;
  S.folders = await call('client', { name });
  if (!keep || !S.folders.some((f) => f.id === S.folderId)) S.folderId = S.folders[0]?.id ?? null;
  const f = curFolder();
  if (!keep || !f?.tracks.some((t) => t.id === S.trackId)) S.trackId = f?.tracks[0]?.id ?? null;
  await loadDetail();
}
const curFolder = () => S.folders.find((f) => f.id === S.folderId);

async function loadDetail() {
  S.detail = S.trackId != null ? await call('track', { id: S.trackId }).catch(() => null) : null;
}

// ───────────── 둘러보기 ─────────────
function renderBrowse() {
  S.view = 'browse';
  const st = S.status;
  if (!st?.root_exists) {
    body.innerHTML = `<div class="empty" style="flex:1"><b>작업 폴더를 찾을 수 없습니다</b>${esc(st?.root ?? '')}<br><br><button class="btn primary" id="pick">작업 폴더 선택</button></div>`;
    $('#pick').onclick = pickRoot;
    return;
  }
  if (!S.clients.length) {
    body.innerHTML = `<div class="empty" style="flex:1"><b>${st.scanning ? '작업 폴더를 읽는 중입니다' : '거래처 폴더가 없습니다'}</b>${esc(st.root)}</div>`;
    return;
  }
  body.innerHTML = `<nav class="clients" aria-label="거래처" id="nav"></nav><main class="center" id="center"></main><aside class="detail" id="detail" aria-label="선택한 씬"></aside>`;
  renderNav();
  renderCenter();
  renderDetail();
}

function renderNav() {
  const nav = $('#nav');
  nav.innerHTML = `<div class="side-title">거래처 <span class="num">${S.clients.length}</span></div>` +
    S.clients.map((c) => `<button class="client ${c.name === S.client ? 'on' : ''}" data-c="${esc(c.name)}"><span>${esc(c.name)}</span><small>${day(c.mtime).slice(3)}</small></button>`).join('') +
    `<div class="side-note">검색 제외: hdri · IES · 맵/텍스처 · Phoenix·tyFlow 캐시 · AE 자동저장</div>`;
  nav.querySelectorAll('.client').forEach((b) => (b.onclick = async () => {
    await loadClient(b.dataset.c);
    renderBrowse();
  }));
}

function renderCenter() {
  const c = $('#center');
  const f = curFolder();
  const last = S.folders.reduce((m, x) => Math.max(m, x.mtime), 0);
  c.innerHTML = `
    <div class="title-row"><h1>${esc(S.client)}</h1><span class="dim">작업 폴더 <span class="num">${S.folders.length}</span> · 마지막 작업 <span class="num">${day(last)}</span></span></div>
    <div class="tabs" role="tablist" aria-label="작업 폴더">${S.folders.map((x) =>
      `<button class="tab ${x.id === S.folderId ? 'on' : ''}" role="tab" aria-selected="${x.id === S.folderId}" data-f="${x.id}">${esc(x.name)}<span class="num">${x.tracks.length ? x.tracks.length + '씬' : x.image_count ? x.image_count + '장' : ''}</span></button>`).join('')}</div>
    <div id="folderBody"></div>`;
  c.querySelectorAll('.tab').forEach((b) => (b.onclick = async () => {
    S.folderId = Number(b.dataset.f);
    S.trackId = curFolder()?.tracks[0]?.id ?? null;
    await loadDetail();
    renderCenter();
    renderDetail();
  }));
  if (!f) return;
  const fb = $('#folderBody');
  const info = [];
  if (f.received.length) info.push(`<button class="chip" data-list="received">받은 설계 파일 <span class="num">${f.received.length}</span></button>`);
  if (f.references.length) info.push(`<button class="chip" data-list="references">참고 이미지 <span class="num">${f.references.length}</span></button>`);
  if (f.archives.length) info.push(`<button class="chip" data-list="archives">압축 파일 <span class="num">${f.archives.length}</span></button>`);
  info.push(`<button class="chip" id="openFolder">폴더 열기</button>`);
  const linked = new Set();
  f.tracks.forEach((t) => t.outputs && linked.add(t.id));
  fb.innerHTML = `<div class="folder-info">${info.join('')}</div>` +
    (f.tracks.length ? `<div class="cards">${f.tracks.map(cardHtml).join('')}</div>` : `<div class="empty"><b>이 폴더에는 작업 파일이 없습니다</b>출력물만 있는 폴더일 수 있어요.</div>`) +
    (f.outputs.length ? `<div class="section-title">이 폴더의 출력물</div><div id="folderOuts" class="cards"></div>` : '');
  fb.querySelectorAll('.card[data-t]').forEach((b) => (b.onclick = async () => {
    S.trackId = Number(b.dataset.t);
    await loadDetail();
    fb.querySelectorAll('.card[data-t]').forEach((x) => x.classList.toggle('on', Number(x.dataset.t) === S.trackId));
    renderDetail();
  }));
  fb.querySelectorAll('[data-list]').forEach((b) => (b.onclick = () => listModal(b.textContent.replace(/\d+$/, '').trim(), f[b.dataset.list])));
  $('#openFolder').onclick = () => call('reveal', { rel: f.rel });
  if (f.outputs.length) {
    call('folder_outputs', { id: f.id }).then((outs) => {
      const el = $('#folderOuts');
      if (!el) return;
      el.innerHTML = outs.map((o) => outCardHtml(o)).join('');
      el.querySelectorAll('[data-o]').forEach((b) => (b.onclick = () => openOutput(outs, Number(b.dataset.o))));
      watchThumbs(el);
    });
  }
  watchThumbs(fb);
}

function cardHtml(t) {
  const on = t.id === S.trackId ? 'on' : '';
  const scene = t.scene ? `${esc(t.scene)}${t.desc ? ` <small>${esc(t.desc)}</small>` : ''}` : `<small style="font-size:15px;color:var(--text)">${esc(t.desc || t.key || t.latest.name)}</small>`;
  const badge = t.warn && t.latest.warn ? `<span class="badge warn">이름 확인</span>` : t.kind === 'ae' ? `<span class="badge mute">AE</span>` : `<span class="badge ok">최신</span>`;
  const cov = t.cover ? `<div class="cov stripe" data-thumb="${esc(t.cover)}"></div>` : `<div class="cov stripe"></div>`;
  return `<button class="card ${on}" data-t="${t.id}">${cov.replace('</div>', `${t.frames ? `<span class="tag">${t.frames}장</span>` : ''}</div>`)}
    <div class="meta"><div class="row"><span class="scene">${scene}</span>${badge}</div>
    <div class="file">${esc(t.latest.name)}</div>
    <div class="sub">${t.prev_count ? `이전 ${t.prev_count}개 · ` : ''}${bytes(t.total_size)} · ${day(t.latest.mtime)}</div></div></button>`;
}

function outCardHtml(o) {
  const n = o.frames + o.stills;
  return `<button class="card" data-o="${o.id}"><div class="cov stripe" ${o.cover ? `data-thumb="${esc(o.cover)}"` : ''}></div>
    <div class="meta"><div class="file">${esc(o.dir.split('/').slice(1).join('/') || o.dir)}</div>
    <div class="sub">${o.sequences ? `시퀀스 ${o.frames}프레임` : `이미지 ${n}장`} · ${day(o.mtime)}</div></div></button>`;
}

function renderDetail() {
  const el = $('#detail');
  if (!el) return;
  const d = S.detail;
  if (!d) {
    el.innerHTML = `<div class="empty">씬을 고르면<br>버전 기록과 출력물이 보입니다</div>`;
    return;
  }
  const t = d.track;
  const latest = t.versions[0];
  const head = t.scene ? `${esc(t.scene)} <small>${esc(t.desc)}</small>` : `<small style="font-size:20px;color:var(--text)">${esc(t.desc || t.key)}</small>`;
  const warns = t.versions.filter((v) => v.warn);
  const old = t.versions.slice(3);
  el.innerHTML = `
    <div><div class="dim" style="font-size:12px">${esc(t.dir.replaceAll('/', ' › '))}</div><div class="big">${head}</div></div>
    <div class="actions">
      <button class="btn primary lg" id="openMax">${t.kind === 'ae' ? 'AE로 열기' : 'Max로 열기'}</button>
      <button class="btn lg" id="revealMax">폴더</button>
      <button class="btn lg" id="viewOut" ${d.outputs.length ? '' : 'disabled'}>출력 보기</button>
    </div>
    <section><div class="section-title" style="margin-top:0">버전 기록</div><div class="timeline">${t.versions.map((v, i) => `
      <div class="ver ${i === 0 ? 'latest' : ''}"><span class="n">${esc(v.name)}</span><span class="s">${bytes(v.size)}</span><button class="btn go" data-open="${esc(v.rel)}">열기</button></div>`).join('')}</div></section>
    <section class="box"><h3>연결된 출력</h3>${d.outputs.length ? d.outputs.slice().reverse().map((o) => `
      <button class="out-row" data-o="${o.id}"><div class="t stripe" ${o.cover ? `data-thumb="${esc(o.cover)}" data-size="160"` : ''}></div><div><div class="num" style="font-size:13px;word-break:break-all">${esc(o.dir.split('/').slice(1).join('/'))}</div><div class="dim" style="font-size:12px">${o.sequences ? `시퀀스 ${o.frames}프레임` : `이미지 ${o.stills}장`} · ${day(o.mtime)}</div></div></button>`).join('') : `<div class="dim" style="font-size:13px">아직 연결된 출력이 없습니다</div>`}</section>
    ${warns.length ? `<section class="box warn"><h3>이름 확인 필요</h3>${warns.map((v) => `<div style="font-size:13px"><span class="num">${esc(v.name)}</span> — ${esc(v.warn)}</div>`).join('')}</section>` : ''}
    ${old.length ? `<section class="box warn"><h3>정리 제안</h3><div style="font-size:13px;line-height:1.6">오래된 버전 ${old.length}개 (${bytes(old.reduce((s, v) => s + v.size, 0))})를 보관하면 공간이 생깁니다. 최신 3개는 항상 남깁니다.</div><button class="btn" style="margin-top:10px" id="showOld">파일 위치 보기</button></section>` : ''}`;
  $('#openMax').onclick = () => call('open_file', { rel: latest.rel }).catch(toast);
  $('#revealMax').onclick = () => call('reveal', { rel: latest.rel });
  $('#viewOut').onclick = () => openOutput(d.outputs, d.outputs[d.outputs.length - 1].id);
  el.querySelectorAll('[data-open]').forEach((b) => (b.onclick = () => call('open_file', { rel: b.dataset.open }).catch(toast)));
  el.querySelectorAll('.out-row').forEach((b) => (b.onclick = () => openOutput(d.outputs, Number(b.dataset.o))));
  if ($('#showOld')) $('#showOld').onclick = () => call('reveal', { rel: old[0].rel });
  watchThumbs(el);
}

// ───────────── 검색 ─────────────
let searchTimer;
$('#q').addEventListener('input', () => {
  clearTimeout(searchTimer);
  searchTimer = setTimeout(runSearch, 140);
});
$('#q').addEventListener('keydown', (e) => {
  if (e.key === 'Escape') { $('#q').value = ''; S.query = ''; renderBrowse(); }
  if (e.key === 'Enter' && S.hits[0]) activateHit(S.hits[0], e.ctrlKey);
});

async function runSearch() {
  S.query = $('#q').value.trim();
  if (!S.query) { if (S.view === 'search') renderBrowse(); return; }
  S.view = 'search';
  S.hits = await call('search', { q: S.query, client: null }).catch(() => []);
  const groups = { file: [], folder: [], output: [] };
  S.hits.forEach((h, i) => groups[h.hit.type].push([h, i]));
  const row = ([h, i]) => {
    const x = h.hit;
    const ic = x.type === 'file' ? ICON.file : x.type === 'folder' ? ICON.folder : ICON.image;
    const name = x.type === 'file' ? x.name : x.type === 'folder' ? x.name : x.rel.split('/').slice(1).join('/');
    const badge = x.type === 'file' && x.latest ? '<span class="badge ok">최신</span>' : x.type === 'file' ? '<span class="badge mute">이전</span>' : x.type === 'output' ? `<span class="badge mute">${x.count}장</span>` : '';
    return `<button class="hit" data-i="${i}"><span class="ic">${ic}</span><span class="main"><div class="nm">${esc(name)}</div><div class="pt">${esc(h.client)} › ${esc(x.rel.split('/').slice(1, -1).join(' › ') || h.folder_name)}</div></span>${badge}<span class="dt">${day(x.mtime)}</span></button>`;
  };
  body.innerHTML = `<main class="center" style="max-width:1100px;margin:0 auto">
    <div class="title-row"><h1>"${esc(S.query)}"</h1><span class="dim">결과 <span class="num">${S.hits.length}</span> · Enter 첫 결과 열기 · Esc 닫기</span></div>
    ${!S.hits.length ? `<div class="empty"><b>찾은 것이 없습니다</b>다른 이름이나 씬 번호로 찾아보세요.</div>` : ''}
    ${groups.file.length ? `<div class="section-title">작업 파일</div><div class="hits">${groups.file.map(row).join('')}</div>` : ''}
    ${groups.folder.length ? `<div class="section-title">작업 폴더</div><div class="hits">${groups.folder.map(row).join('')}</div>` : ''}
    ${groups.output.length ? `<div class="section-title">출력물</div><div class="hits">${groups.output.map(row).join('')}</div>` : ''}
  </main>`;
  body.querySelectorAll('.hit').forEach((b) => (b.onclick = () => activateHit(S.hits[Number(b.dataset.i)], false)));
}

function activateHit(h, folderOnly) {
  const x = h.hit;
  if (x.type === 'file') return folderOnly ? call('reveal', { rel: x.rel }) : openItem('track', x.track);
  if (x.type === 'folder') return openItem('folder', x.folder);
  return openItem('output', x.output);
}

async function openItem(kind, id) {
  $('#q').value = '';
  if (kind === 'track') {
    const d = await call('track', { id });
    await loadClient(d.track.client);
    S.folderId = d.track.folder;
    S.trackId = id;
    S.detail = d;
    renderBrowse();
    document.querySelector(`.card[data-t="${id}"]`)?.scrollIntoView({ block: 'center' });
  } else if (kind === 'folder') {
    const hit = S.hits.find((h) => h.hit.type === 'folder' && h.hit.folder === id);
    await loadClient(hit ? hit.client : S.client);
    S.folderId = id;
    S.trackId = curFolder()?.tracks[0]?.id ?? null;
    await loadDetail();
    renderBrowse();
  } else if (kind === 'output') {
    const o = await call('output', { id });
    await loadClient(o.set.client);
    S.folderId = o.set.folder;
    const outs = await call('folder_outputs', { id: o.set.folder });
    openOutput(outs, id);
  }
}

// ───────────── 출력 보기 ─────────────
async function openOutput(list, id) {
  S.view = 'output';
  S.out = { list: list.slice().sort((a, b) => a.mtime - b.mtime), cur: id, data: null, frame: null, sel: null, seq: 0 };
  await loadOutput(id);
}

async function loadOutput(id) {
  const o = S.out;
  o.cur = id;
  o.data = await call('output', { id });
  o.seq = 0;
  const sq = o.data.set.sequences[0];
  o.frame = sq ? sq.last : null;
  o.sel = sq ? null : (o.data.set.stills[0]?.rel ?? null);
  renderOutput();
}

const seqName = (sq) => sq.prefix.replace(/[\s_.\-(]+$/, '') || '프레임';
function frameRel(set, sq, n) {
  const num = sq.digits ? String(n).padStart(sq.digits, '0') : String(n) + ')';
  return `${set.dir}/${sq.prefix}${num}.${sq.ext}`;
}

function linkText(l) {
  if (l.how.type === 'sure') return { cls: 'ok', label: '연결됨', title: '연결 근거 · 확정', why: l.how.reason };
  if (l.how.type === 'guess') return { cls: 'warn', label: `추정 ${l.how.score}%`, title: `연결 근거 · 추정 (${l.how.score}%)`, why: l.how.reasons.join('\n') };
  return { cls: 'mute', label: '미연결', title: '연결 안 됨', why: '근거가 부족해 원본을 정하지 못했습니다.' };
}

function renderOutput() {
  const o = S.out;
  const set = o.data.set;
  const title = (s) => s.dir.split('/').slice(1).join(' › ') || s.dir;
  body.innerHTML = `<div class="viewer">
    <nav class="hist" aria-label="작업 이력">
      <button class="btn" id="back" style="margin-bottom:14px">${ICON.back} 돌아가기</button>
      <div class="side-title" style="padding-left:6px">작업 이력</div>
      ${o.list.map((s) => `<button class="step ${s.id === o.cur ? 'on' : ''}" data-o="${s.id}"><b>${s.folder_date ? ymd(s.folder_date) : day(s.mtime)}</b><span>${esc(title(s))}</span><small>${s.sequences ? `시퀀스 ${s.frames}프레임` : `이미지 ${s.stills}장`} · ${day(s.mtime)}</small></button>`).join('')}
      <div class="side-note" style="margin:10px 6px 0">이미지만 담긴 수정 폴더도 원본 작업에 묶어서 보여줍니다.</div>
    </nav>
    <main id="omain"></main>
    <aside id="oside" aria-label="선택한 출력"></aside>
  </div>`;
  $('#back').onclick = () => { S.view = 'browse'; renderBrowse(); };
  body.querySelectorAll('.step').forEach((b) => (b.onclick = () => loadOutput(Number(b.dataset.o))));
  renderOutMain();
  renderOutSide();
}

function renderOutMain() {
  const o = S.out;
  const set = o.data.set;
  const m = $('#omain');
  let html = `<div class="title-row" style="margin:0"><h1 style="font-size:17px">${esc(set.dir.split('/').slice(1).join(' › '))}</h1><span class="dim">${esc(o.data.folder_name)}</span>
    <button class="btn" id="revealOut" style="margin-left:auto">탐색기에서 열기</button></div>`;
  if (set.sequences.length) {
    const sq = set.sequences[o.seq];
    const rel = frameRel(set, sq, o.frame);
    const missing = new Set(sq.missing);
    const isMissing = missing.has(o.frame);
    html += `${set.sequences.length > 1 ? `<div class="tabs">${set.sequences.map((s, i) => `<button class="tab ${i === o.seq ? 'on' : ''}" data-sq="${i}">${esc(seqName(s))}<span class="num">${s.count}</span></button>`).join('')}</div>` : ''}
      <div class="stage" id="stage" ${isMissing ? '' : `data-thumb="${esc(rel)}" data-size="1400"`}>${isMissing ? '<span class="dim">이 프레임은 렌더되지 않았습니다</span>' : ''}</div>
      <div class="strip"><div style="display:flex;align-items:center;gap:10px">
        <button class="btn icon-btn" id="fp" aria-label="이전 프레임" style="width:32px;height:32px">${ICON.prev}</button>
        <span class="num" style="font-size:18px;font-weight:700">${String(o.frame).padStart(sq.digits || 1, '0')}</span><span class="num dim">/ ${sq.last}</span>
        <button class="btn icon-btn" id="fn" aria-label="다음 프레임" style="width:32px;height:32px">${ICON.next}</button>
        <span style="margin-left:auto;font-size:12px" class="dim"><span class="dot"></span> 렌더됨 ${sq.count}${sq.missing.length ? ` &nbsp; <span style="color:var(--warn)"><span class="dot" style="background:var(--warn-fill)"></span> 빠진 프레임 ${sq.missing.length}</span>` : ''}</span></div>
        <canvas id="strip" height="26" aria-label="프레임 막대"></canvas></div>`;
  }
  if (set.stills.length) {
    const shown = set.stills.slice(0, o.limit || 240);
    html += `${set.sequences.length ? '<div class="section-title">낱장 이미지</div>' : ''}<div class="grid3">${shown.map((s) => {
      const lt = linkText(s.link);
      return `<button class="card ${s.rel === o.sel ? 'on' : ''}" data-s="${esc(s.rel)}"><div class="cov stripe" style="height:130px" data-thumb="${esc(s.rel)}"></div>
        <div class="meta"><div class="row"><span class="file" style="font-weight:600">${esc(s.name)}</span><span class="badge ${lt.cls}">${lt.label}</span></div>
        <div class="sub num">${bytes(s.size)} · ${dayTime(s.mtime)}</div></div></button>`;
    }).join('')}</div>${set.stills.length > shown.length ? `<button class="btn" id="more">${set.stills.length - shown.length}장 더 보기</button>` : ''}`;
  }
  m.innerHTML = html;
  if ($('#more')) $('#more').onclick = () => { o.limit = (o.limit || 240) + 480; renderOutMain(); };
  $('#revealOut').onclick = () => call('reveal', { rel: set.dir });
  m.querySelectorAll('[data-sq]').forEach((b) => (b.onclick = () => { o.seq = Number(b.dataset.sq); o.frame = set.sequences[o.seq].last; renderOutMain(); renderOutSide(); }));
  m.querySelectorAll('[data-s]').forEach((b) => (b.onclick = () => { o.sel = b.dataset.s; m.querySelectorAll('[data-s]').forEach((x) => x.classList.toggle('on', x.dataset.s === o.sel)); renderOutSide(); }));
  if (set.sequences.length) {
    const sq = set.sequences[o.seq];
    const go = (n) => { o.sel = null; o.frame = Math.max(sq.first, Math.min(sq.last, n)); renderOutMain(); renderOutSide(); };
    $('#fp').onclick = () => go(o.frame - 1);
    $('#fn').onclick = () => go(o.frame + 1);
    drawStrip(sq, go);
  }
  watchThumbs(m);
}

function drawStrip(sq, go) {
  const cv = $('#strip');
  const w = cv.clientWidth;
  cv.width = w * devicePixelRatio;
  cv.height = 26 * devicePixelRatio;
  const g = cv.getContext('2d');
  g.scale(devicePixelRatio, devicePixelRatio);
  const total = sq.last - sq.first + 1;
  const miss = new Set(sq.missing);
  const cw = w / total;
  for (let i = 0; i < total; i++) {
    const n = sq.first + i;
    g.fillStyle = n === S.out.frame ? '#1E1E1E' : miss.has(n) ? '#F5A524' : '#B5D334';
    g.fillRect(i * cw, 0, Math.max(cw - (cw > 3 ? 1 : 0), 1), 26);
  }
  cv.onclick = (e) => go(sq.first + Math.floor((e.offsetX / w) * total));
}

document.addEventListener('keydown', (e) => {
  if (S.view !== 'output' || !S.out?.data?.set.sequences.length || e.target.tagName === 'INPUT') return;
  if (e.key === 'ArrowLeft') $('#fp')?.click();
  if (e.key === 'ArrowRight') $('#fn')?.click();
});

function renderOutSide() {
  const o = S.out;
  const set = o.data.set;
  const el = $('#oside');
  const sentZip = o.data.archives.length ? `<section class="box lime"><h3>거래처 전달</h3><div style="font-size:13px">같은 작업 폴더에 압축 파일이 있습니다<br><span class="num">${o.data.archives.map((a) => esc(baseName(a))).join('<br>')}</span></div></section>` : '';
  if (set.sequences.length && !o.sel) {
    const sq = set.sequences[o.seq];
    const lt = linkText(sq.link);
    const rel = frameRel(set, sq, o.frame);
    el.innerHTML = `<div><div class="dim" style="font-size:12px">시퀀스</div><div class="num" style="font-size:20px;font-weight:700">${esc(seqName(sq))}</div></div>
      <dl class="kv"><dt>프레임</dt><dd>${sq.first} – ${sq.last}</dd><dt>렌더됨</dt><dd>${sq.count}</dd><dt>형식</dt><dd>${esc(sq.ext.toUpperCase())}</dd></dl>
      ${linkBox(sq.link, lt, set.dir)}
      ${sq.missing.length ? `<section class="box warn"><h3>빠진 프레임</h3><div class="num" style="font-size:13px;line-height:1.6">${ranges(sq.missing)}</div><div style="font-size:12px" class="dim">렌더가 중간에 멈췄을 수 있어요.</div></section>` : ''}
      ${sentZip}
      <div style="margin-top:auto;display:flex;flex-direction:column;gap:8px">
        <button class="btn primary lg" id="copyImg">이미지 복사 (카톡에 붙여넣기)</button>
        <button class="btn lg" id="revealImg">탐색기에서 열기</button></div>`;
    bindSide(rel, sq.link, set.dir);
    return;
  }
  const s = set.stills.find((x) => x.rel === o.sel);
  if (!s) { el.innerHTML = ''; return; }
  const lt = linkText(s.link);
  el.innerHTML = `<div><div class="dim" style="font-size:12px">선택한 이미지</div><div class="num" style="font-size:20px;font-weight:700;word-break:break-all">${esc(s.name)}</div><div class="num dim" style="font-size:12px;word-break:break-all">${esc(winPath(s.rel))}</div></div>
    ${linkBox(s.link, lt, s.rel)}
    ${sentZip}
    <div style="margin-top:auto;display:flex;flex-direction:column;gap:8px">
      <button class="btn primary lg" id="copyImg">이미지 복사 (카톡에 붙여넣기)</button>
      <button class="btn lg" id="openImg">이미지 열기</button>
      <button class="btn lg" id="revealImg">탐색기에서 열기</button></div>`;
  bindSide(s.rel, s.link, s.rel);
}

function linkBox(link, lt, target) {
  const maxName = link.max ? baseName(link.max) : '—';
  const cls = lt.cls === 'ok' ? 'lime' : lt.cls === 'warn' ? 'warn' : '';
  return `<section class="box"><h3>만든 원본</h3><div class="num" style="font-size:14px;font-weight:600;color:var(--lime-ink);word-break:break-all">${esc(maxName)}</div>
      <div class="dim" style="font-size:12px;word-break:break-all">${link.max ? esc(winPath(dirOf(link.max))) : ''}</div>
      ${link.max ? `<button class="btn" id="openSrc" style="margin-top:10px;width:100%">원본 Max로 열기</button>` : ''}</section>
    <section class="box ${cls}"><h3>${esc(lt.title)}</h3><div class="why">${esc(lt.why)}</div>
      ${lt.cls !== 'ok' || link.how.reason === '직접 확인함' ? `<div style="display:flex;gap:8px;margin-top:10px">
        ${link.max && lt.cls !== 'ok' ? `<button class="btn primary" id="confirm" style="flex:1">연결 맞음</button>` : ''}
        <button class="btn" id="choose" style="flex:1">${link.how.reason === '직접 확인함' ? '연결 바꾸기' : '다른 .max 선택'}</button></div>` : ''}</section>`;
}

function bindSide(imgRel, link, target) {
  const on = (id, fn) => { const b = $('#' + id); if (b) b.onclick = fn; };
  on('copyImg', () => call('copy_image', { rel: imgRel }).then(() => toast('이미지를 복사했습니다')).catch(toast));
  on('openImg', () => call('open_file', { rel: imgRel }).catch(toast));
  on('revealImg', () => call('reveal', { rel: imgRel }));
  on('openSrc', () => call('open_file', { rel: link.max }).catch(toast));
  on('confirm', async () => {
    // 같은 폴더 전체에 적용할지 묻지 않고: 낱장은 그 이미지, 시퀀스는 폴더
    await call('confirm_link', { target, max: link.max });
    toast('연결을 저장했습니다');
  });
  on('choose', () => chooseMax(target, link));
}

function ranges(list) {
  const out = [];
  let a = list[0], b = list[0];
  for (const n of list.slice(1).concat([null])) {
    if (n === b + 1) { b = n; continue; }
    out.push(a === b ? `${a}` : `${a}–${b}`);
    a = b = n;
  }
  return out.join(', ');
}

// ───────────── 대화상자 ─────────────
function modal(html) {
  const bg = document.createElement('div');
  bg.className = 'modal-bg';
  bg.innerHTML = `<div class="modal" role="dialog" aria-modal="true">${html}</div>`;
  bg.onclick = (e) => { if (e.target === bg) bg.remove(); };
  document.body.appendChild(bg);
  const close = () => bg.remove();
  bg.addEventListener('keydown', (e) => { if (e.key === 'Escape') close(); });
  return { el: bg, close };
}

function listModal(title, list) {
  const m = modal(`<h2>${esc(title)}</h2><div class="hits">${list.map((r) => `<button class="hit" data-r="${esc(r)}"><span class="ic">${ICON.file}</span><span class="main"><div class="nm">${esc(baseName(r))}</div><div class="pt">${esc(winPath(dirOf(r)))}</div></span></button>`).join('')}</div><button class="btn" id="mclose">닫기</button>`);
  m.el.querySelectorAll('[data-r]').forEach((b) => (b.onclick = () => call('reveal', { rel: b.dataset.r })));
  $('#mclose', m.el).onclick = m.close;
}

async function chooseMax(target, link) {
  // 후보 + 같은 거래처의 최근 .max
  const client = target.split('/')[0];
  const folders = await call('client', { name: client });
  const all = folders.flatMap((f) => f.tracks.filter((t) => t.kind === 'max').map((t) => t.latest)).sort((a, b) => b.mtime - a.mtime);
  const cands = [link.max, ...(link.candidates || [])].filter(Boolean);
  const rest = all.filter((v) => !cands.includes(v.rel)).slice(0, 40);
  const row = (rel, sub) => `<button class="hit" data-m="${esc(rel)}"><span class="ic">${ICON.file}</span><span class="main"><div class="nm">${esc(baseName(rel))}</div><div class="pt">${esc(winPath(dirOf(rel)))}${sub ? ' · ' + sub : ''}</div></span></button>`;
  const m = modal(`<h2>원본 .max 선택</h2>
    ${cands.length ? `<div class="section-title" style="margin:0">추천</div><div class="hits">${cands.map((r) => row(r, '')).join('')}</div>` : ''}
    <div class="section-title" style="margin:6px 0 0">${esc(client)} 최근 파일</div><div class="hits">${rest.map((v) => row(v.rel, day(v.mtime))).join('')}</div>
    <div style="display:flex;gap:8px">${link.how.reason === '직접 확인함' ? '<button class="btn" id="unlink">확정 취소</button>' : ''}<button class="btn" id="mclose" style="margin-left:auto">닫기</button></div>`);
  m.el.querySelectorAll('[data-m]').forEach((b) => (b.onclick = async () => {
    await call('confirm_link', { target, max: b.dataset.m });
    m.close();
    toast('연결을 저장했습니다');
  }));
  if ($('#unlink', m.el)) $('#unlink', m.el).onclick = async () => { await call('confirm_link', { target, max: null }); m.close(); };
  $('#mclose', m.el).onclick = m.close;
}

function openSettings() {
  const st = S.status;
  const m = modal(`<h2>설정</h2>
    <div><div class="section-title" style="margin:0 0 6px">작업 폴더</div><div class="num" style="word-break:break-all">${esc(st.root)}</div></div>
    <button class="btn" id="pick2">다른 폴더 선택</button>
    <div class="dim" style="font-size:12px;line-height:1.6">거래처별 폴더가 들어 있는 폴더를 고르세요. 파일은 읽기만 하고 옮기거나 바꾸지 않습니다.<br>빠른 검색: 어디서든 <span class="num">Ctrl+Alt+F</span></div>
    <button class="btn" id="mclose">닫기</button>`);
  $('#pick2', m.el).onclick = async () => { m.close(); await pickRoot(); };
  $('#mclose', m.el).onclick = m.close;
}

async function pickRoot() {
  const dir = await T.dialog.open({ directory: true, multiple: false, title: '작업 폴더 선택' });
  if (dir) await call('set_root', { root: dir });
}

// 출력 보기 중 다시 스캔되면 화면 유지
listen('scan-state', async (e) => {
  if (e.payload === 'done' && S.view === 'output' && S.out) {
    const list = S.out.list;
    const id = S.out.cur;
    const keep = { frame: S.out.frame, sel: S.out.sel, seq: S.out.seq };
    S.out.data = await call('output', { id }).catch(() => null);
    if (!S.out.data) return renderBrowse();
    Object.assign(S.out, keep, { list });
    renderOutput();
  }
});
