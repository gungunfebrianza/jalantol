'use strict';
const el = id => document.getElementById(id);
let key = sessionStorage.getItem('jtKey') || '', current = '', request = 0;
// What this key may do, as the host says: {role, folder, ask, path, size, once}.
let me = null;
// A link or QR code carries the key after the #, which browsers never send.
// Take it out of the address bar and history at once.
if (location.hash.startsWith('#k=')) {
  key = location.hash.slice(3);
  history.replaceState(null, '', location.pathname);
}
let listing, page = 0;
const perPage = 100;
// Paths ticked in the current folder or search, for one ZIP download.
const picked = new Map();
let statusTimer = null, countdownTimer = null, catFilter = 'all', renderedFolder = null;
let shareView = localStorage.jtShareView === 'grid' ? 'grid' : 'list';
let lastPickIdx = -1, kbIdx = -1;
let lastListEtag = { query: '', etag: '' };
let lastRenderedQuery = '';
const waveCache = new Map();
let sseAbort = null, dirtyWhileHidden = false, arrivedPath = '', arrivedTimer = null;
const prefersReducedMotion = () => !!window.matchMedia?.('(prefers-reduced-motion: reduce)')?.matches;
const canRecordVoice = () => !!(navigator.mediaDevices?.getUserMedia && window.MediaRecorder);
const SPEEDS = [0.75, 1, 1.25, 1.5, 2];
const WAVE_MAX_BYTES = 4 * 1024 * 1024;
const SUBTLE_HASH_MAX = 32 * 1024 * 1024;
const SMALL_UPLOAD_BYTES = 256 * 1024;
const SMALL_UPLOAD_CONC = 4;
const LARGE_UPLOAD_CONC = 3;
const POS_KEY = 'jtAudioPos';
const BASE_TITLE = document.title;
function applyShareAppearance() {
  const theme = localStorage.jtShareTheme || 'system';
  document.documentElement.dataset.theme = theme === 'system' ? '' : theme;
  if (el('themeBtn')) {
    const name = theme === 'dark' ? 'Dark' : theme === 'light' ? 'Light' : 'Auto';
    el('themeBtn').textContent = name;
    // Says what it is now, and that pressing it changes it.
    el('themeBtn').setAttribute('aria-label', `Theme: ${name}. Switch theme`);
  }
  const compact = localStorage.jtShareCompact === '1';
  document.body.classList.toggle('compact', compact);
  if (el('compactBtn')) el('compactBtn').setAttribute('aria-pressed', String(compact));
  window.dispatchEvent(new Event('jt-theme'));
}
applyShareAppearance();
for (const [button, box] of [['menuBtn', document.querySelector('header')], ['moreBtn', el('browser')], ['previewMoreBtn', el('previewModal')]]) {
  if (el(button) && box) el(button).onclick = () => {
    const open = box.classList.toggle(button === 'menuBtn' ? 'open' : 'more');
    el(button).setAttribute('aria-expanded', String(open));
  };
}
if (el('themeBtn')) {
  el('themeBtn').onclick = () => {
    const order = ['system', 'dark', 'light'];
    const cur = localStorage.jtShareTheme || 'system';
    try { localStorage.jtShareTheme = order[(order.indexOf(cur) + 1) % order.length]; } catch {}
    applyShareAppearance();
  };
}
if (el('compactBtn')) {
  el('compactBtn').onclick = () => {
    try { localStorage.jtShareCompact = localStorage.jtShareCompact === '1' ? '0' : '1'; } catch {}
    applyShareAppearance();
  };
}
function fmtClock(sec) {
  const s = Math.max(0, Math.floor(sec || 0));
  const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), r = s % 60;
  const pad = n => String(n).padStart(2, '0');
  return h ? `${h}:${pad(m)}:${pad(r)}` : `${pad(m)}:${pad(r)}`;
}
function loadAudioPositions() {
  try { return JSON.parse(sessionStorage.getItem(POS_KEY) || '{}'); } catch { return {}; }
}
function saveAudioPosition(path, time, dur) {
  if (!key || !path || !Number.isFinite(dur) || dur < 120) return;
  try {
    const map = loadAudioPositions();
    if (time < 5 || time > dur - 8) delete map[path];
    else map[path] = { t: Math.floor(time), at: Date.now() };
    const keys = Object.keys(map);
    if (keys.length > 50) {
      keys.sort((a, b) => (map[a].at || 0) - (map[b].at || 0));
      for (const k of keys.slice(0, keys.length - 50)) delete map[k];
    }
    sessionStorage.setItem(POS_KEY, JSON.stringify(map));
  } catch {}
}
async function copyText(text) {
  try { await navigator.clipboard.writeText(text); return true; }
  catch {
    const ta = document.createElement('textarea');
    ta.value = text;
    ta.style.cssText = 'position:fixed;opacity:0;pointer-events:none';
    // Append inside an open top-layer <dialog> so document.body being inert never blocks selection.
    (document.querySelector('dialog[open]') || document.body).append(ta);
    ta.select();
    const ok = document.execCommand('copy');
    ta.remove();
    return ok;
  }
}
function stopShareEvents() {
  sseAbort?.abort();
  sseAbort = null;
  clearTimeout(eventTimer);
  eventTimer = null;
  arrivals.length = 0;
}
// Paths this tab is sending or sent in the last two minutes.
const ownUploads = new Map();
function sentFromHere(path) {
  const now = Date.now();
  for (const [p, at] of ownUploads) if (now - at > 120000) ownUploads.delete(p);
  return ownUploads.has(path);
}
// A thousand files arriving make a few refreshes and one message, not a
// thousand: wait for a quiet moment, but never more than 3 seconds.
let eventTimer = null, eventFirstAt = 0;
const arrivals = [];
function scheduleEventRefresh() {
  const now = Date.now();
  if (!eventTimer) eventFirstAt = now;
  clearTimeout(eventTimer);
  eventTimer = setTimeout(flushEvents, Math.max(0, Math.min(800, eventFirstAt + 3000 - now)));
}
function flushEvents() {
  eventTimer = null;
  if (!key) { arrivals.length = 0; return; }
  if (document.hidden) {
    dirtyWhileHidden = true;
    if (arrivals.length) arrivedPath = arrivals[arrivals.length - 1];
    arrivals.length = 0;
    return;
  }
  const busyUi = uploadBusy() || listing?.drop_only
    || el('previewModal')?.open || el('noteModal')?.open || el('voiceModal')?.open
    || picked.size > 0 || document.activeElement === el('filter');
  const came = arrivals.splice(0);
  if (came.length) {
    const last = came[came.length - 1];
    arrivedPath = last;
    clearTimeout(arrivedTimer);
    arrivedTimer = setTimeout(() => { arrivedPath = ''; }, 6000);
    const what = came.length === 1
      ? 'New file arrived: ' + last.split('/').pop()
      : `${came.length} new files arrived`;
    const openLast = () => {
      const hit = listing?.entries?.find(e => e.path === last);
      const k = hit && previewKind(hit);
      if (hit && k) openPreview(hit, k);
    };
    if (busyUi) flashStatus(what + ' — click Refresh to update.', 5500);
    else flashStatus(came.length === 1 ? what + ' — click to preview' : what + '.', 5500, came.length === 1 ? openLast : null);
  }
  if (!busyUi) load(current, true);
}
// Somebody downloaded a file: the count of downloads left goes down.
function noteDownloadCount(downloads) {
  if (!listing || listing.max_downloads == null || !Number.isFinite(downloads)) return;
  listing.downloads_remaining = Math.max(0, listing.max_downloads - downloads);
  updateModeText();
}
function startShareEvents() {
  if (!key || sseAbort) return;
  const ctrl = sseAbort = new AbortController();
  (async () => {
    let backoff = 1500;
    while (!ctrl.signal.aborted && key) {
      if (document.hidden) {
        await new Promise(done => {
          const cleanup = () => {
            document.removeEventListener('visibilitychange', onVis);
            ctrl.signal.removeEventListener('abort', onAbort);
          };
          const onVis = () => { if (!document.hidden) { cleanup(); done(); } };
          const onAbort = () => { cleanup(); done(); };
          document.addEventListener('visibilitychange', onVis);
          ctrl.signal.addEventListener('abort', onAbort, { once: true });
        });
        if (ctrl.signal.aborted || !key) break;
      }
      let reader;
      try {
        const res = await fetch('/events', {
          headers: { Authorization: 'Bearer ' + key },
          redirect: 'error',
          signal: ctrl.signal,
        });
        if (res.status === 401) {
          const why = (await res.text().catch(() => '')) || 'Invalid access key';
          forget();
          el('error').textContent = why + ' — the share may have restarted with a new key, or this key was turned off.';
          return;
        }
        if (!res.ok || !res.body) throw new Error('events unavailable');
        backoff = 1500;
        reader = res.body.getReader();
        const dec = new TextDecoder();
        let buf = '';
        for (;;) {
          const { value, done } = await reader.read();
          if (done) break;
          buf += dec.decode(value, { stream: true });
          const parts = buf.split('\n\n');
          buf = parts.pop() || '';
          for (const frame of parts) {
            const line = frame.split('\n').find(l => l.startsWith('data:'));
            if (!line) continue;
            let ev;
            try { ev = JSON.parse(line.slice(5).trim()); } catch { continue; }
            if (ev.kind === 'download') {
              noteDownloadCount(ev.downloads);
              continue;
            }
            if (ev.kind === 'upload' || ev.kind === 'trash' || ev.kind === 'refresh') {
              lastListEtag = { query: '', etag: '' };
              // What this tab sends itself is no news.
              const news = ev.kind === 'upload' && ev.path && !sentFromHere(ev.path);
              if (document.hidden) {
                dirtyWhileHidden = true;
                if (news) arrivedPath = ev.path;
                continue;
              }
              if (news) arrivals.push(ev.path);
              scheduleEventRefresh();
            }
          }
        }
      } catch {
        if (ctrl.signal.aborted || !key) break;
        await pause(backoff, ctrl.signal);
        backoff = Math.min(backoff * 2, 30000);
      } finally {
        reader?.cancel().catch(() => {});
      }
    }
  })();
}
addEventListener('pagehide', () => {
  stopShareEvents();
  stopVoiceRecording(true);
  clearPreviewMedia();
  clearMiniSleep();
  clearTimeout(idleTimer); idleTimer = null;
  clearTimeout(typing); typing = null;
  clearTimeout(statusTimer); statusTimer = null;
  clearTimeout(arrivedTimer); arrivedTimer = null;
  clearTimeout(hashWorkerIdle); hashWorkerIdle = null;
  clearInterval(countdownTimer); countdownTimer = null;
  const mini = el('miniAudio');
  if (mini && miniCurrentPath) saveAudioPosition(miniCurrentPath, mini.currentTime, mini.duration);
  if (hashWorker) { hashWorker.terminate(); hashWorker = null; }
});
addEventListener('pageshow', e => {
  if (e.persisted && key) {
    bumpIdle();
    startShareEvents();
  }
});
const isTouchDevice = () =>
  !!(window.matchMedia?.('(pointer: coarse)')?.matches || navigator.maxTouchPoints > 0);
function fmtCountdown(expiresAt) {
  const left = Math.max(0, Math.floor(expiresAt - Date.now() / 1000));
  if (left <= 0) return 'Stopping soon';
  if (left < 60) return 'Stops in <1m';
  if (left < 3600) return 'Stops in ' + Math.ceil(left / 60) + 'm';
  const h = Math.floor(left / 3600), m = Math.ceil((left % 3600) / 60);
  return m ? `Stops in ${h}h ${m}m` : `Stops in ${h}h`;
}
function updateModeText() {
  if (!listing) return;
  const parts = [listing.drop_only ? 'Drop-only inbox' : listing.write ? 'Read & write' : 'Read only'];
  if (listing.downloads_remaining != null) {
    const rem = Number(listing.downloads_remaining) || 0;
    parts.push(`${rem} ${rem === 1 ? 'download' : 'downloads'} left`);
  } else if (listing.once) {
    parts.push('1 download left');
  }
  if (listing.expires_at) {
    parts.push(fmtCountdown(listing.expires_at));
    if (listing.expires_at <= Date.now() / 1000) {
      clearInterval(countdownTimer);
      countdownTimer = null;
    }
  }
  el('mode').textContent = parts.join(' · ');
}
function flashStatus(text, ms = 3500, onClick = null) {
  clearTimeout(statusTimer);
  const node = el('status');
  node.onclick = null;
  node.classList.toggle('clickable', !!onClick);
  if (onClick) {
    // A button, so a keyboard reaches it as well as a mouse.
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'status-link';
    button.textContent = text;
    button.onclick = () => { node.classList.remove('clickable'); node.textContent = ''; onClick(); };
    node.replaceChildren(button);
  } else {
    node.textContent = text;
  }
  statusTimer = setTimeout(() => {
    if (node.textContent === text) {
      node.textContent = '';
      node.classList.remove('clickable');
    }
  }, ms);
}
const dates = new Intl.DateTimeFormat(undefined, {dateStyle:'medium',timeStyle:'short'});
document.querySelectorAll('.host').forEach(node => node.textContent = location.host);

function icon(id) {
  const svg = document.createElementNS('http://www.w3.org/2000/svg','svg');
  svg.setAttribute('class','icon');
  const use = document.createElementNS(svg.namespaceURI,'use');
  use.setAttribute('href','#' + id);
  svg.append(use);
  return svg;
}

async function api(url) {
  let res;
  try {
    res = await fetch(url, {
      headers: {Authorization: 'Bearer ' + key},
      redirect: 'error'
    });
  } catch {
    const error = new Error('Cannot reach ' + location.host + ' — check that Tailscale is connected and jalantol serve is still running.');
    error.offline = true;
    throw error;
  }
  if (res.status === 401) forget();
  if (!res.ok) throw new Error(await res.text() || 'Connection failed');
  return res;
}

function hideKey() {
  const input = el('key');
  if (input) input.type = 'password';
  const toggle = el('toggleKey');
  if (toggle) {
    toggle.textContent = 'Show';
    toggle.setAttribute('aria-label', 'Show access key');
  }
}
addEventListener('blur', hideKey);
document.addEventListener('visibilitychange', () => { if (document.hidden) hideKey(); });

function sanitizeKey(raw) {
  return raw.trim().replace(/^access key:\s*/i, '').trim().replace(/^["']|["']$/g, '').trim();
}
// The key lives in this tab only, so a refresh does not ask for it again.
function forget() {
  key = '';
  me = null;
  request++;
  current = '';
  page = 0;
  sessionStorage.removeItem('jtKey');
  if (location.hash) {
    try { history.replaceState(null, '', location.pathname + location.search); } catch {}
  }
  clearTimeout(idleTimer);
  idleTimer = null;
  clearTimeout(typing);
  typing = null;
  clearTimeout(statusTimer);
  statusTimer = null;
  clearTimeout(arrivedTimer);
  arrivedTimer = null;
  arrivedPath = '';
  dirtyWhileHidden = false;
  clearTimeout(hashWorkerIdle);
  hashWorkerIdle = null;
  clearInterval(countdownTimer);
  countdownTimer = null;
  catFilter = 'all';
  renderedFolder = null;
  cancelled = true;
  uploadQueue.length = 0;
  ownUploads.clear();
  releaseUploadWake();
  uploadAbort?.abort();
  uploadAbort = null;
  voiceStarting = false;
  stopHashing?.();
  if (hashWorker) { hashWorker.terminate(); hashWorker = null; }
  stopShareEvents();
  lastListEtag = { query: '', etag: '' };
  lastRenderedQuery = '';
  lastServerFilter = '';
  waveCache.clear();
  for (const x of activeXhrs) { try { x.abort(); } catch {} }
  activeXhrs.clear();
  active?.abort();
  closePreview();
  closeMiniPlayer();
  stopVoiceRecording(true);
  if (el('voiceMeter')) {
    const vc = el('voiceMeter');
    vc.getContext('2d')?.clearRect(0, 0, vc.width, vc.height);
  }
  if (el('voiceTimer')) el('voiceTimer').textContent = '00:00';
  if (el('voiceHint')) el('voiceHint').textContent = '';
  clearThumbs();
  try { sessionStorage.removeItem(POS_KEY); localStorage.removeItem(POS_KEY); } catch {}
  document.title = BASE_TITLE;
  if (el('noteModal')?.open) el('noteModal').close();
  if (el('helpModal')?.open) el('helpModal').close();
  if (el('phoneQrModal')?.open) el('phoneQrModal').close();
  if (el('phoneQrBtn')) el('phoneQrBtn').hidden = true;
  if (el('optPhotosWrap')) el('optPhotosWrap').hidden = true;
  picked.clear();
  sentThisSession.length = 0;
  sentTotal = 0;
  listing = null;
  for (const id of ['key', 'noteName', 'noteText', 'dropPrefix', 'filter', 'voiceName']) {
    if (el(id)) el(id).value = '';
  }
  if (el('deep')) el('deep').checked = false;
  for (const id of ['title', 'mode', 'count', 'status', 'progressLabel', 'rate', 'miniTitle', 'previewTitle', 'dropTarget', 'selected', 'error']) {
    if (el(id)) el(id).textContent = '';
  }
  if (el('subTarget')) el('subTarget').setAttribute('aria-expanded', 'false');
  if (el('dropInbox')) el('dropInbox').hidden = true;
  if (el('crumbs')) el('crumbs').replaceChildren();
  if (el('catBar')) { el('catBar').replaceChildren(); el('catBar').hidden = true; }
  if (el('compBar')) { el('compBar').replaceChildren(); el('compBar').hidden = true; }
  if (el('retry')) { el('retry').hidden = true; el('retry').onclick = null; }
  if (el('rows')) el('rows').replaceChildren();
  if (el('failures')) el('failures').replaceChildren();
  if (el('transfers')) el('transfers').hidden = true;
  setUploadButtons(false);
  hideKey();
  el('gate').hidden = false;
  el('browser').hidden = el('leave').hidden = el('link').hidden = true;
}

// A download is a form the browser follows, so an error from the host would
// replace this page, and any upload with it. Ask first what would go wrong.
// Taking a ticket opens the file on the host but counts no download.
let downloadAt = 0;
async function downloadProblem(file) {
  if (listing && limited() && Number(listing.downloads_remaining ?? 1) <= 0) {
    return 'This share has no downloads left.';
  }
  // A link may ask only who it is, and says there whether its file is still there.
  const link = me?.path != null;
  let res;
  try {
    res = file && !link
      ? await fetch('/media-ticket', {
          method: 'POST',
          headers: { Authorization: 'Bearer ' + key, 'Content-Type': 'application/json' },
          redirect: 'error',
          body: JSON.stringify({ path: file }),
        })
      : await fetch('/whoami', { headers: { Authorization: 'Bearer ' + key }, redirect: 'error' });
  } catch {
    return 'Cannot reach ' + location.host + ' — check that Tailscale is connected and jalantol serve is still running.';
  }
  if (res.status === 401) {
    const why = (await res.text().catch(() => '')) || 'Invalid access key';
    forget();
    el('error').textContent = why;
    return '';
  }
  if (res.ok) {
    if (!link) return null;
    const who = await res.json().catch(() => ({}));
    return who.size == null ? 'This file is no longer there.' : null;
  }
  const text = await res.text().catch(() => '');
  if (res.status === 404 || res.status === 400) return 'This file is no longer on the host. Refresh the folder.';
  return text || 'The host cannot send this now. Try again in a moment.';
}
function submitDownload(form) {
  downloadAt = Date.now();
  form.submit();
  form.reset();
}
// Says whether the download started; `say` shows why not.
async function download(path, say = text => flashStatus(text, 6000)) {
  flashStatus('Starting download…');
  const problem = await downloadProblem(path);
  if (problem !== null) {
    if (problem) say(problem);
    return false;
  }
  const form = el('save');
  form.elements.key.value = key;
  form.elements.path.value = path;
  submitDownload(form);
  return true;
}

function size(n) {
  let i = 0;
  while (n >= 1024 && i < 5) { n /= 1024; i++; }
  return n.toFixed(i ? 1 : 0) + ' ' + ['B','KB','MB','GB','TB','PB'][i];
}

const sentThisSession = [];
let sentTotal = 0;
function recordSent(path, sizeBytes) {
  sentTotal++;
  sentThisSession.unshift({path, size: sizeBytes});
  if (sentThisSession.length > 200) sentThisSession.length = 200;
}
function render(data) {
  listing = data;
  // A refresh or another page of the same folder keeps the type filter.
  if (renderedFolder !== current) {
    catFilter = 'all';
    renderedFolder = current;
  }
  const dropOnly = !!data.drop_only;
  el('drop').hidden = !data.write;
  if (el('subTarget')) {
    el('subTarget').hidden = !(data.write && !dropOnly);
    if (!data.write || dropOnly) el('subTarget').setAttribute('aria-expanded', 'false');
  }
  if (el('dropInbox')) {
    el('dropInbox').hidden = dropOnly ? false : !(data.write && el('subTarget')?.getAttribute('aria-expanded') === 'true');
  }
  el('title').textContent = data.folder || 'Shared files';
  el('title').translate = !data.folder;
  updateModeText();
  clearInterval(countdownTimer);
  countdownTimer = data.expires_at ? setInterval(updateModeText, 15000) : null;
  el('upload').hidden = !data.write;
  if (el('takePhoto')) el('takePhoto').hidden = !(data.write && isTouchDevice());
  if (el('uploadFolder')) el('uploadFolder').hidden = !data.write;
  if (el('sendNote')) el('sendNote').hidden = !data.write;
  if (el('recordVoice')) el('recordVoice').hidden = !(data.write && canRecordVoice());
  if (el('viewMode')) {
    el('viewMode').hidden = dropOnly;
    el('viewMode').textContent = shareView === 'grid' ? 'List' : 'Grid';
    el('viewMode').setAttribute('aria-label', shareView === 'grid' ? 'Show as list' : 'Show as grid');
  }
  if (el('catBar') && dropOnly) el('catBar').hidden = true;
  document.querySelector('.tools').hidden = dropOnly;
  document.querySelector('.deep').hidden = dropOnly;
  if (el('panelHead')) el('panelHead').hidden = dropOnly;
  if (el('panelFoot')) el('panelFoot').hidden = dropOnly;
  const nav = el('crumbs');
  nav.replaceChildren();
  const parts = current ? current.split('/') : [];
  const crumbs = ['Home', ...parts];
  crumbs.forEach((part, index) => {
    const button = document.createElement('button');
    button.textContent = part;
    const targetPath = parts.slice(0, index).join('/');
    if (index) button.translate = false;
    if (index === crumbs.length - 1) button.setAttribute('aria-current', 'page');
    button.onclick = () => browse(targetPath);
    if (data.write) bindDropTarget(button, targetPath);
    if (index) nav.append(' / ');
    nav.append(button);
  });
  draw();
}

const PREVIEW_IMG = /\.(png|jpe?g|webp|gif|svg)$/i;
const PREVIEW_TXT = /\.(txt|md|json|csv|tsv|log|ya?ml|toml|ini|conf|sh|ps1|py|rs|js|ts|css|html?)$/i;
const PREVIEW_PDF = /\.pdf$/i;
const PREVIEW_AUD = /\.(mp3|wav|m4a|ogg|opus|flac|aac)$/i;
const PREVIEW_VID = /\.(mp4|webm|mov)$/i;
const VOICE_WEBM = /(?:^|\/)voice-[^/]+\.webm$/i;
function previewMime(path, kind) {
  if (kind === 'pdf') return 'application/pdf';
  const ext = (path.match(/\.([a-z0-9]+)$/i)?.[1] || '').toLowerCase();
  const map = {
    svg: 'image/svg+xml', png: 'image/png', webp: 'image/webp', gif: 'image/gif',
    jpg: 'image/jpeg', jpeg: 'image/jpeg',
    mp3: 'audio/mpeg', wav: 'audio/wav', m4a: 'audio/mp4', ogg: 'audio/ogg',
    opus: 'audio/ogg', flac: 'audio/flac', aac: 'audio/aac',
    mp4: 'video/mp4', webm: kind === 'audio' ? 'audio/webm' : 'video/webm', mov: 'video/quicktime'
  };
  return map[ext] || (kind === 'audio' ? 'audio/mpeg' : kind === 'video' ? 'video/mp4' : 'image/jpeg');
}
function previewKind(file) {
  if (file.dir) return null;
  if (PREVIEW_IMG.test(file.path) && file.size <= 25 * 1024 * 1024) return 'image';
  if (PREVIEW_PDF.test(file.path) && file.size <= 50 * 1024 * 1024) return 'pdf';
  if (PREVIEW_TXT.test(file.path) && file.size <= 1024 * 1024) return 'text';
  // Audio & video stream via scoped Range tickets with zero browser RAM buffering.
  if (PREVIEW_AUD.test(file.path) || VOICE_WEBM.test(file.path)) return 'audio';
  if (PREVIEW_VID.test(file.path)) return 'video';
  return null;
}

const ticketCache = new Map();
const ticketPending = new Map();
// On a share with a download limit, looking at a file uses up a download, so
// nothing is opened there that was not asked for.
const limited = () => !!listing && (listing.once || listing.max_downloads != null);
function askBeforeOpening(open) {
  const left = Number(listing.downloads_remaining ?? 1);
  const box = document.createElement('div');
  box.className = 'preview-ask';
  const text = document.createElement('p');
  text.textContent = left === 1
    ? 'This share allows 1 more download, and opening a file counts as one. The share ends after it.'
    : `This share allows ${left} more downloads, and opening a file counts as one.`;
  const button = document.createElement('button');
  button.type = 'button';
  button.textContent = 'Open anyway';
  button.onclick = open;
  box.append(text, button);
  el('previewBody').replaceChildren(box);
}
async function issueMediaUrl(path, signal) {
  const cached = ticketCache.get(path);
  if (cached && cached.exp > Date.now() + 30000) return cached.url;
  if (!signal && ticketPending.has(path)) return ticketPending.get(path);
  const task = (async () => {
    const res = await fetch('/media-ticket', {
      method: 'POST',
      headers: { Authorization: 'Bearer ' + key, 'Content-Type': 'application/json' },
      redirect: 'error',
      body: JSON.stringify({ path }),
      signal,
    });
    if (res.status === 401) { forget(); return null; }
    if (!res.ok) return null;
    const data = await res.json();
    if (!key || !data.ticket) return null;
    const url = '/stream/' + data.ticket;
    if (ticketCache.size >= 128) ticketCache.delete(ticketCache.keys().next().value);
    ticketCache.set(path, { url, exp: Date.now() + ((data.ttl_secs || 900) * 1000) });
    return url;
  })();
  if (!signal) {
    ticketPending.set(path, task);
    task.finally(() => { if (ticketPending.get(path) === task) ticketPending.delete(path); });
  }
  return task;
}
// A ticket stops working 15 minutes after its last use, when the host
// restarts, or when the host keeps too many. Playback that breaks then takes a
// new one and goes on from the same place.
function renewTicketOnError(media, pathOf) {
  let lastTime = 0, wanted = false, tries = 0;
  media.addEventListener('timeupdate', () => { if (media.currentTime > 0) lastTime = media.currentTime; });
  media.addEventListener('play', () => { wanted = true; });
  media.addEventListener('pause', () => { if (!media.error) wanted = false; });
  media.addEventListener('playing', () => { tries = 0; });
  media.addEventListener('emptied', () => { lastTime = 0; });
  media.addEventListener('error', async () => {
    const path = pathOf();
    if (!key || !path || !media.isConnected || tries >= 2) return;
    if (media.error?.code === 1 || !String(media.currentSrc || media.src).includes('/stream/')) return;
    tries++;
    const at = lastTime, play = wanted, rate = media.playbackRate;
    ticketCache.delete(path);
    const url = await issueMediaUrl(path).catch(() => null);
    if (!url || !media.isConnected || pathOf() !== path) return;
    media.addEventListener('loadedmetadata', () => {
      try { if (at > 0) media.currentTime = at; } catch {}
      media.playbackRate = rate;
      if (play) media.play().catch(() => {});
    }, { once: true });
    media.src = url;
  });
}

let previewUrl = null, previewSeq = 0, previewAbort = null, previewCurrentPath = null;
let previewVizStop = null, slideshowTimer = null, slideshowActive = false;
function syncSlideshowBtn() {
  const btn = el('previewBody')?.querySelector('[data-slideshow]');
  if (!btn) return;
  btn.classList.toggle('active', slideshowActive);
  btn.textContent = slideshowActive ? 'Stop show' : 'Slideshow';
  btn.setAttribute('aria-pressed', String(slideshowActive));
}
function stopSlideshow() {
  slideshowActive = false;
  clearTimeout(slideshowTimer);
  slideshowTimer = null;
  syncSlideshowBtn();
}
function scheduleNextSlide(seq) {
  clearTimeout(slideshowTimer);
  slideshowTimer = null;
  if (!slideshowActive || seq !== previewSeq || !el('previewModal')?.open) return;
  slideshowTimer = setTimeout(() => {
    slideshowTimer = null;
    if (!slideshowActive || seq !== previewSeq || !el('previewModal')?.open) return;
    if (document.hidden) { scheduleNextSlide(seq); return; }
    const imgs = previewableList().filter(x => x.kind === 'image');
    const i = imgs.findIndex(x => x.file.path === previewCurrentPath);
    if (i < 0 || imgs.length < 2) { stopSlideshow(); return; }
    const next = imgs[(i + 1) % imgs.length];
    openPreview(next.file, 'image', { keepSlideshow: true });
  }, 4000);
}
let currentGuestTicket = null;
function clearGuestQr() {
  currentGuestTicket = null;
  const box = el('guestQrBox');
  if (box) { box.replaceChildren(); box.hidden = true; }
}
function clearPreviewMedia(keepSlideshow = false) {
  if (keepSlideshow) {
    clearTimeout(slideshowTimer);
    slideshowTimer = null;
  } else {
    stopSlideshow();
  }
  previewVizStop?.();
  previewVizStop = null;
  previewAbort?.abort();
  previewAbort = null;
  clearGuestQr();
  if (previewUrl) { URL.revokeObjectURL(previewUrl); previewUrl = null; }
  const body = el('previewBody');
  if (body) {
    body.querySelectorAll('audio,video').forEach(m => { try { m.pause(); m.removeAttribute('src'); m.load(); } catch {} });
    body.replaceChildren();
  }
  if (el('previewCopy')) { el('previewCopy').hidden = true; el('previewCopy').onclick = null; }
  if (el('previewDownload')) el('previewDownload').onclick = null;
  if (el('previewGuest')) el('previewGuest').onclick = null;
}
function syncMediaSessionAfterPreview() {
  if (!el('miniPlayer')?.hidden && miniCurrentPath && el('miniAudio')) {
    attachMediaSession(el('miniTitle')?.textContent || miniCurrentPath.split('/').pop(), el('miniAudio'), stepMini);
  } else {
    clearMediaSession();
  }
}
function closePreview() {
  previewSeq++;
  previewCurrentPath = null;
  clearPreviewMedia();
  syncMediaSessionAfterPreview();
  const dlg = el('previewModal');
  if (dlg?.open) dlg.close();
}
let miniCurrentPath = null, miniSeq = 0, miniQueue = [];
function clearMediaSession() {
  if (!('mediaSession' in navigator)) return;
  try {
    navigator.mediaSession.metadata = null;
    for (const a of ['play', 'pause', 'previoustrack', 'nexttrack']) {
      navigator.mediaSession.setActionHandler(a, null);
    }
  } catch {}
}
let miniSleepTimer = null, miniSleepMode = 0; // 0=Off, 1=15m, 2=30m, 3=End of track
const SLEEP_LABELS = ['Sleep', 'Sleep 15m', 'Sleep 30m', 'Sleep: end'];
function clearMiniSleep() {
  clearTimeout(miniSleepTimer);
  miniSleepTimer = null;
  miniSleepMode = 0;
  if (el('miniSleep')) {
    el('miniSleep').textContent = SLEEP_LABELS[0];
    el('miniSleep').classList.remove('active');
  }
}
function closeMiniPlayer() {
  miniSeq++;
  clearMiniSleep();
  const bar = el('miniPlayer'), audio = el('miniAudio');
  if (audio && miniCurrentPath) saveAudioPosition(miniCurrentPath, audio.currentTime, audio.duration);
  miniCurrentPath = null;
  miniQueue = [];
  if (audio) {
    audio.onloadedmetadata = null;
    try { audio.pause(); audio.removeAttribute('src'); audio.load(); } catch {}
  }
  if (el('miniPrev')) el('miniPrev').hidden = true;
  if (el('miniNext')) el('miniNext').hidden = true;
  if (bar) bar.hidden = true;
  document.body.classList.remove('has-mini');
  clearMediaSession();
}
function startMiniTrack(filePath, fileName, streamUrl, pos = 0, rate = 1, playing = true) {
  const mini = el('miniAudio');
  if (!mini || !el('miniPlayer')) return;
  miniSeq++;
  miniCurrentPath = filePath;
  el('miniTitle').textContent = fileName;
  el('miniPlayer').hidden = false;
  document.body.classList.add('has-mini');
  const multi = miniQueue.length > 1;
  if (el('miniPrev')) el('miniPrev').hidden = !multi;
  if (el('miniNext')) el('miniNext').hidden = !multi;
  const resumePos = pos > 0 ? pos : (loadAudioPositions()[filePath]?.t || 0);
  mini.onloadedmetadata = () => {
    mini.onloadedmetadata = null;
    if (resumePos > 0 && (!Number.isFinite(mini.duration) || resumePos < mini.duration - 8)) {
      try { mini.currentTime = resumePos; } catch {}
    }
    if (playing) mini.play().catch(() => {});
  };
  mini.src = streamUrl;
  mini.playbackRate = rate;
  if (el('miniSpeed')) el('miniSpeed').textContent = rate + '×';
  attachMediaSession(fileName, mini, stepMini);
}
async function stepMini(delta, wrap = true) {
  const tracks = miniQueue.length
    ? miniQueue
    : previewableList().filter(x => x.kind === 'audio').map(x => x.file.path);
  const idx = tracks.indexOf(miniCurrentPath);
  if (idx < 0 || tracks.length < 2 || limited()) return;
  const raw = idx + delta;
  if (!wrap && (raw < 0 || raw >= tracks.length)) return;
  const nextPath = tracks[(raw + tracks.length) % tracks.length];
  const seq = ++miniSeq;
  const rate = el('miniAudio')?.playbackRate || 1;
  const url = await issueMediaUrl(nextPath).catch(() => null);
  if (!url || seq !== miniSeq || el('miniPlayer')?.hidden) return;
  startMiniTrack(nextPath, nextPath.split('/').pop(), url, 0, rate, true);
}
if (el('miniAudio')) {
  renewTicketOnError(el('miniAudio'), () => miniCurrentPath);
  let lastMiniSave = 0;
  el('miniAudio').addEventListener('play', () => {
    el('previewBody')?.querySelectorAll('audio,video').forEach(m => { try { m.pause(); } catch {} });
  });
  el('miniAudio').addEventListener('timeupdate', () => {
    const a = el('miniAudio');
    const now = Date.now();
    if (!miniCurrentPath || now - lastMiniSave < 3000) return;
    lastMiniSave = now;
    saveAudioPosition(miniCurrentPath, a.currentTime, a.duration);
  });
  el('miniAudio').addEventListener('pause', () => {
    const a = el('miniAudio');
    if (miniCurrentPath) saveAudioPosition(miniCurrentPath, a.currentTime, a.duration);
  });
  el('miniAudio').addEventListener('ended', () => {
    const a = el('miniAudio');
    if (miniCurrentPath) saveAudioPosition(miniCurrentPath, 0, a.duration);
    if (miniSleepMode === 3) {
      clearMiniSleep();
      flashStatus('Sleep timer: stopped at end of track.', 3500);
      return;
    }
    if (miniQueue.length > 1) stepMini(1, false);
  });
}
if (el('miniSleep')) {
  el('miniSleep').onclick = () => {
    clearTimeout(miniSleepTimer);
    miniSleepTimer = null;
    miniSleepMode = (miniSleepMode + 1) % SLEEP_LABELS.length;
    el('miniSleep').textContent = SLEEP_LABELS[miniSleepMode];
    el('miniSleep').classList.toggle('active', miniSleepMode > 0);
    if (miniSleepMode === 1 || miniSleepMode === 2) {
      const mins = miniSleepMode === 1 ? 15 : 30;
      miniSleepTimer = setTimeout(() => {
        try { el('miniAudio')?.pause(); } catch {}
        clearMiniSleep();
        flashStatus(`Sleep timer: paused after ${mins} minutes.`, 4000);
      }, mins * 60 * 1000);
      flashStatus(`Sleep timer set for ${mins} minutes.`);
    } else if (miniSleepMode === 3) {
      flashStatus('Sleep timer: will stop at end of current track.');
    }
  };
}
if (el('miniTitle')) {
  const title = el('miniTitle');
  title.title = 'Click to open full audio preview';
  title.tabIndex = 0;
  title.setAttribute('role', 'button');
  title.onclick = () => {
    if (!miniCurrentPath || !listing?.entries) return;
    const f = listing.entries.find(e => e.path === miniCurrentPath);
    if (f) openPreview(f, 'audio');
  };
  title.onkeydown = e => {
    if (e.key !== 'Enter' && e.key !== ' ') return;
    e.preventDefault();
    title.onclick();
  };
}
if (el('miniPrev')) el('miniPrev').onclick = () => stepMini(-1);
if (el('miniNext')) el('miniNext').onclick = () => stepMini(1);
if (el('miniClose')) el('miniClose').onclick = closeMiniPlayer;
if (el('miniBack')) el('miniBack').onclick = () => { const a = el('miniAudio'); if (a) a.currentTime = Math.max(0, a.currentTime - 10); };
if (el('miniFwd')) el('miniFwd').onclick = () => { const a = el('miniAudio'); if (a) a.currentTime = Math.min(a.duration || a.currentTime + 10, a.currentTime + 10); };
if (el('miniSpeed')) el('miniSpeed').onclick = () => {
  const a = el('miniAudio');
  if (!a) return;
  const next = SPEEDS[(SPEEDS.indexOf(a.playbackRate) + 1) % SPEEDS.length];
  a.playbackRate = next;
  el('miniSpeed').textContent = next + '×';
};
function attachMediaSession(title, mediaEl, stepper = stepPreview) {
  if (!('mediaSession' in navigator)) return;
  try {
    navigator.mediaSession.metadata = new MediaMetadata({ title, artist: listing?.folder || 'Jalantol Share' });
    navigator.mediaSession.setActionHandler('play', () => mediaEl.play().catch(() => {}));
    navigator.mediaSession.setActionHandler('pause', () => mediaEl.pause());
    navigator.mediaSession.setActionHandler('previoustrack', () => stepper(-1));
    navigator.mediaSession.setActionHandler('nexttrack', () => stepper(1));
  } catch {}
}
function buildMediaControls(mediaEl, fileName, streamUrl, allowMini, filePath = '', onBoost = null) {
  const bar = document.createElement('div');
  bar.className = 'audio-toolbar';
  const mk = (text, fn) => {
    const b = document.createElement('button');
    b.type = 'button';
    b.textContent = text;
    b.onclick = fn;
    return b;
  };
  const back = mk('−10s', () => { mediaEl.currentTime = Math.max(0, mediaEl.currentTime - 10); });
  const fwd = mk('+10s', () => { mediaEl.currentTime = Math.min(mediaEl.duration || mediaEl.currentTime + 10, mediaEl.currentTime + 10); });
  const spd = mk('1×', () => {
    const next = SPEEDS[(SPEEDS.indexOf(mediaEl.playbackRate) + 1) % SPEEDS.length];
    mediaEl.playbackRate = next;
    spd.textContent = next + '×';
  });
  bar.append(back, fwd, spd);
  if (onBoost) {
    let boosted = false;
    const boostBtn = mk('Voice boost', () => {
      boosted = !boosted;
      boostBtn.classList.toggle('active', boosted);
      boostBtn.setAttribute('aria-pressed', String(boosted));
      onBoost(boosted);
    });
    boostBtn.title = 'Speech clarity EQ (100 Hz cut + 2.8 kHz presence)';
    boostBtn.setAttribute('aria-pressed', 'false');
    bar.append(boostBtn);
  }
  const tsBtn = mk('@ 00:00', async () => {
    const stamp = `[${fmtClock(mediaEl.currentTime)}]`;
    await copyText(`${fileName} ${stamp}`);
    flashStatus(`Copied timestamp ${stamp}`);
  });
  tsBtn.title = 'Copy current timestamp';
  mediaEl.addEventListener('timeupdate', () => { tsBtn.textContent = '@ ' + fmtClock(mediaEl.currentTime); });
  bar.append(tsBtn);
  if (listing?.write && el('noteModal')) {
    bar.append(mk('Note @ time', () => {
      const stamp = `[${fmtClock(mediaEl.currentTime)}] `;
      closePreview();
      el('noteName').value = stampName('note', 'txt');
      el('noteText').value = `${fileName} ${stamp}\n`;
      el('noteModal').showModal();
      el('noteText').focus();
    }));
  }
  if (allowMini) {
    let loopA = null, loopB = null;
    const abBtn = mk('A–B', () => {
      if (loopA === null) {
        loopA = mediaEl.currentTime || 0;
        abBtn.textContent = `A ${fmtClock(loopA)}–…`;
        abBtn.classList.add('active');
        flashStatus(`Loop start A set at ${fmtClock(loopA)} — click again to set B.`);
      } else if (loopB === null) {
        const cur = mediaEl.currentTime || 0;
        if (cur <= loopA + 0.5) {
          flashStatus('Move past point A before setting point B.', 3000);
          return;
        }
        loopB = cur;
        abBtn.textContent = `${fmtClock(loopA)}–${fmtClock(loopB)}`;
        mediaEl.currentTime = loopA;
        flashStatus(`Looping ${fmtClock(loopA)} → ${fmtClock(loopB)}.`);
      } else {
        loopA = loopB = null;
        abBtn.textContent = 'A–B';
        abBtn.classList.remove('active');
        flashStatus('A–B loop cleared.');
      }
    });
    abBtn.title = 'Set an A–B repeat loop for transcription or practice';
    mediaEl.addEventListener('timeupdate', () => {
      if (loopA !== null && loopB !== null && mediaEl.currentTime >= loopB) {
        mediaEl.currentTime = loopA;
      }
    });
    bar.append(abBtn);
  } else {
    const grabBtn = mk('Grab frame', async () => {
      const vw = mediaEl.videoWidth, vh = mediaEl.videoHeight;
      if (!vw || !vh) { flashStatus('Wait for video frame to load first.', 3000); return; }
      try {
        const c = document.createElement('canvas');
        c.width = vw; c.height = vh;
        c.getContext('2d').drawImage(mediaEl, 0, 0, vw, vh);
        const blob = await new Promise(res => c.toBlob(res, 'image/png'));
        if (!blob) throw new Error('encode failed');
        let copied = false;
        if (navigator.clipboard?.write && window.ClipboardItem) {
          try {
            await navigator.clipboard.write([new ClipboardItem({ 'image/png': blob })]);
            copied = true;
          } catch {}
        }
        if (copied) {
          flashStatus(`Frame at ${fmtClock(mediaEl.currentTime)} copied to clipboard.`);
        } else {
          const url = URL.createObjectURL(blob);
          const a = document.createElement('a');
          a.href = url;
          a.download = `frame-${fmtClock(mediaEl.currentTime).replace(/:/g, '')}.png`;
          document.body.append(a); a.click(); a.remove();
          setTimeout(() => URL.revokeObjectURL(url), 15000);
          flashStatus('Saved video frame PNG.');
        }
      } catch {
        flashStatus('Could not capture frame from this video.', 3500);
      }
    });
    grabBtn.title = 'Copy or save the current video frame as PNG';
    bar.append(grabBtn);
    if (document.pictureInPictureEnabled && !mediaEl.disablePictureInPicture) {
      const pipBtn = mk('PiP', async () => {
        try {
          if (document.pictureInPictureElement === mediaEl) {
            await document.exitPictureInPicture();
          } else {
            await mediaEl.requestPictureInPicture();
          }
        } catch {
          flashStatus('Picture-in-Picture is not available for this video.', 3000);
        }
      });
      pipBtn.title = 'Pop video out into Picture-in-Picture';
      bar.append(pipBtn);
    }
  }
  if (allowMini && streamUrl && el('miniPlayer') && el('miniAudio')) {
    bar.append(mk('Play in bar', () => {
      const pos = mediaEl.currentTime || 0;
      const rate = mediaEl.playbackRate || 1;
      const playing = !mediaEl.paused;
      miniQueue = previewableList().filter(x => x.kind === 'audio').map(x => x.file.path);
      closePreview();
      startMiniTrack(filePath, fileName, streamUrl, pos, rate, playing);
    }));
  }
  return bar;
}
function wirePlaybackResume(audioEl, filePath) {
  if (!filePath) return;
  const saved = loadAudioPositions()[filePath];
  if (saved?.t > 5) {
    audioEl.addEventListener('loadedmetadata', () => {
      if (audioEl.duration >= 120 && saved.t < audioEl.duration - 8) {
        try { audioEl.currentTime = saved.t; } catch {}
        flashStatus(`Resumed at ${fmtClock(saved.t)}`, 3000);
      }
    }, { once: true });
  }
  let lastSaved = 0;
  audioEl.addEventListener('timeupdate', () => {
    const now = Date.now();
    if (now - lastSaved < 3000) return;
    lastSaved = now;
    saveAudioPosition(filePath, audioEl.currentTime, audioEl.duration);
  });
  audioEl.addEventListener('pause', () => saveAudioPosition(filePath, audioEl.currentTime, audioEl.duration));
  audioEl.addEventListener('ended', () => saveAudioPosition(filePath, 0, audioEl.duration));
}
const themeKey = () =>
  `${document.documentElement.dataset.theme || 'auto'}:${window.matchMedia?.('(prefers-color-scheme: dark)').matches ? 1 : 0}`;
function attachAudioWaveform(audioEl, container, streamUrl, fileSize, filePath, signal) {
  if (!window.AudioContext || !streamUrl || !fileSize || fileSize > WAVE_MAX_BYTES) return null;
  if (navigator.connection?.saveData || (navigator.deviceMemory && navigator.deviceMemory <= 2)) return null;
  const cacheKey = `${filePath}:${fileSize}`;
  const canvas = document.createElement('canvas');
  canvas.className = 'audio-wave';
  const dpr = Math.min(window.devicePixelRatio || 1, 2);
  const cssW = 540, cssH = 58;
  canvas.width = Math.round(cssW * dpr);
  canvas.height = Math.round(cssH * dpr);
  canvas.tabIndex = 0;
  canvas.setAttribute('role', 'slider');
  canvas.setAttribute('aria-label', 'Audio seek bar');
  canvas.setAttribute('aria-valuemin', '0');
  canvas.setAttribute('aria-valuemax', '100');
  canvas.setAttribute('aria-valuenow', '0');
  canvas.title = 'Click, drag, or use Left/Right arrows to seek';
  canvas.hidden = true;
  const waveWrap = document.createElement('div');
  waveWrap.className = 'wave-wrap';
  const waveTip = document.createElement('span');
  waveTip.className = 'wave-tip';
  waveTip.hidden = true;
  waveWrap.append(canvas, waveTip);
  container.append(waveWrap);
  const g = canvas.getContext('2d');
  g.scale(dpr, dpr);
  let peaks = waveCache.get(cacheKey) || null;
  let lastDrawPx = -1, lastTheme = null, cachedAccent = '#096848', cachedTrack = '#cdd7d2';
  const renderWave = (force = false) => {
    if (!peaks || !canvas.isConnected) return;
    const pct = audioEl.duration ? Math.min(1, Math.max(0, audioEl.currentTime / audioEl.duration)) : 0;
    const px = Math.round(pct * cssW);
    const theme = themeKey();
    if (!force && px === lastDrawPx && theme === lastTheme) return;
    lastDrawPx = px;
    if (theme !== lastTheme) {
      lastTheme = theme;
      const cs = getComputedStyle(document.documentElement);
      cachedAccent = cs.getPropertyValue('--accent').trim() || '#096848';
      cachedTrack = cs.getPropertyValue('--line').trim() || '#cdd7d2';
    }
    canvas.hidden = false;
    g.clearRect(0, 0, cssW, cssH);
    canvas.setAttribute('aria-valuenow', String(Math.round(pct * 100)));
    const w = cssW / peaks.length;
    for (let i = 0; i < peaks.length; i++) {
      const h = Math.max(4, peaks[i] * (cssH - 8));
      g.fillStyle = (i / peaks.length) <= pct ? cachedAccent : cachedTrack;
      g.fillRect(i * w + 1, (cssH - h) / 2, Math.max(2, w - 2), h);
    }
  };
  const seekAt = e => {
    if (!audioEl.duration) return;
    const rect = canvas.getBoundingClientRect();
    const frac = Math.min(1, Math.max(0, (e.clientX - rect.left) / rect.width));
    audioEl.currentTime = frac * audioEl.duration;
    renderWave(true);
    waveTip.textContent = fmtClock(frac * audioEl.duration);
    waveTip.style.left = `${Math.round(frac * 100)}%`;
    waveTip.hidden = false;
  };
  let scrubbing = false;
  canvas.addEventListener('pointerdown', e => {
    if (!audioEl.duration) return;
    scrubbing = true;
    canvas.setPointerCapture?.(e.pointerId);
    seekAt(e);
  });
  canvas.addEventListener('pointermove', e => {
    if (!audioEl.duration) return;
    const rect = canvas.getBoundingClientRect();
    const frac = Math.min(1, Math.max(0, (e.clientX - rect.left) / rect.width));
    waveTip.textContent = fmtClock(frac * audioEl.duration);
    waveTip.style.left = `${Math.round(frac * 100)}%`;
    waveTip.hidden = false;
    if (scrubbing) seekAt(e);
  });
  const endScrub = () => { scrubbing = false; };
  canvas.addEventListener('pointerup', endScrub);
  canvas.addEventListener('pointercancel', endScrub);
  canvas.addEventListener('pointerleave', () => { if (!scrubbing) waveTip.hidden = true; });
  canvas.addEventListener('keydown', e => {
    if (!audioEl.duration) return;
    if (e.key === 'ArrowLeft') { e.preventDefault(); e.stopPropagation(); audioEl.currentTime = Math.max(0, audioEl.currentTime - 5); renderWave(true); }
    else if (e.key === 'ArrowRight') { e.preventDefault(); e.stopPropagation(); audioEl.currentTime = Math.min(audioEl.duration, audioEl.currentTime + 5); renderWave(true); }
    else if (e.key === 'Home') { e.preventDefault(); audioEl.currentTime = 0; renderWave(true); }
    else if (e.key === 'End') { e.preventDefault(); audioEl.currentTime = audioEl.duration; renderWave(true); }
  });
  audioEl.addEventListener('timeupdate', () => renderWave(false));
  audioEl.addEventListener('loadedmetadata', () => renderWave(true));
  if (signal) {
    const onTheme = () => renderWave(true);
    window.addEventListener('jt-theme', onTheme, { signal });
    window.matchMedia?.('(prefers-color-scheme: dark)')?.addEventListener?.('change', onTheme, { signal });
  }
  if (peaks) {
    renderWave(true);
    return canvas;
  }
  (async () => {
    // Let <audio> buffer first so waveform decode does not compete with playback startup.
    if (audioEl.readyState < 3) {
      await new Promise(done => {
        let settled = false;
        const finish = () => {
          if (settled) return;
          settled = true;
          clearTimeout(t);
          audioEl.removeEventListener('canplay', finish);
          signal?.removeEventListener('abort', finish);
          done();
        };
        const t = setTimeout(finish, 800);
        audioEl.addEventListener('canplay', finish, { once: true });
        signal?.addEventListener('abort', finish, { once: true });
      });
    }
    if (signal?.aborted || !canvas.isConnected) { waveWrap.remove(); return; }
    try {
      const res = await fetch(streamUrl, { signal });
      if (!res.ok || signal?.aborted) { waveWrap.remove(); return; }
      const arr = await res.arrayBuffer();
      if (signal?.aborted) { waveWrap.remove(); return; }
      const tmpCtx = new AudioContext();
      try {
        const decoded = await tmpCtx.decodeAudioData(arr);
        if (signal?.aborted || !canvas.isConnected) { waveWrap.remove(); return; }
        const ch = decoded.getChannelData(0);
        const bars = 120, step = Math.max(1, Math.floor(ch.length / bars));
        const raw = new Float32Array(bars);
        let peakMax = 0.01;
        for (let i = 0; i < bars; i++) {
          let sum = 0;
          const base = i * step;
          const end = Math.min(ch.length, base + step);
          for (let j = base; j < end; j += Math.max(1, Math.floor((end - base) / 128))) {
            sum += ch[j] * ch[j];
          }
          const rms = Math.sqrt(sum / Math.max(1, Math.min(128, end - base)));
          raw[i] = rms;
          if (rms > peakMax) peakMax = rms;
        }
        peaks = Array.from(raw, v => Math.min(1, v / peakMax));
        if (waveCache.size >= 16) waveCache.delete(waveCache.keys().next().value);
        waveCache.set(cacheKey, peaks);
        renderWave();
      } finally {
        tmpCtx.close().catch(() => {});
      }
    } catch {
      canvas.remove();
    }
  })();
  return canvas;
}
function attachAudioVisualizer(audioEl, container) {
  if (!window.AudioContext) return null;
  const reduced = prefersReducedMotion();
  const canvas = document.createElement('canvas');
  canvas.className = 'audio-viz';
  const dpr = Math.min(window.devicePixelRatio || 1, 2);
  const cssW = 480, cssH = 48;
  canvas.width = Math.round(cssW * dpr);
  canvas.height = Math.round(cssH * dpr);
  if (reduced) canvas.hidden = true;
  container.append(canvas);
  const g = canvas.getContext('2d');
  g.scale(dpr, dpr);
  let vizTheme = null, accent = '#096848';
  let ctx = null, analyser = null, data = null, hp = null, presence = null, comp = null, raf = 0, alive = true, boostWanted = false;
  const applyBoost = () => {
    if (!ctx || !hp || !presence || !comp) return;
    const t = ctx.currentTime;
    hp.frequency.setTargetAtTime(boostWanted ? 110 : 20, t, 0.02);
    presence.gain.setTargetAtTime(boostWanted ? 4.5 : 0, t, 0.02);
    comp.threshold.setTargetAtTime(boostWanted ? -20 : 0, t, 0.02);
    comp.ratio.setTargetAtTime(boostWanted ? 4 : 1, t, 0.02);
  };
  const ensureChain = () => {
    if (ctx || !alive) return;
    try {
      ctx = new AudioContext();
      const src = ctx.createMediaElementSource(audioEl);
      hp = ctx.createBiquadFilter();
      hp.type = 'highpass';
      hp.frequency.value = 20;
      presence = ctx.createBiquadFilter();
      presence.type = 'peaking';
      presence.frequency.value = 2800;
      presence.Q.value = 1.1;
      presence.gain.value = 0;
      comp = ctx.createDynamicsCompressor();
      comp.threshold.value = 0;
      comp.ratio.value = 1;
      analyser = ctx.createAnalyser();
      analyser.fftSize = 128;
      data = new Uint8Array(analyser.frequencyBinCount);
      src.connect(hp).connect(presence).connect(comp).connect(analyser).connect(ctx.destination);
      applyBoost();
    } catch { ctx = null; }
  };
  const paintBars = () => {
    if (!data || reduced) return;
    const curTheme = themeKey();
    if (curTheme !== vizTheme) {
      vizTheme = curTheme;
      accent = getComputedStyle(document.documentElement).getPropertyValue('--accent').trim() || '#096848';
    }
    g.clearRect(0, 0, cssW, cssH);
    const bars = 40, step = Math.max(1, Math.floor(data.length / bars));
    const w = cssW / bars;
    g.fillStyle = accent;
    for (let i = 0; i < bars; i++) {
      const v = data[i * step] / 255;
      const h = Math.max(3, v * (cssH - 6));
      g.fillRect(i * w + 2, (cssH - h) / 2, Math.max(2, w - 4), h);
    }
  };
  const drawFrame = () => {
    if (reduced || !alive || !analyser || !data || audioEl.paused || document.hidden) { raf = 0; return; }
    analyser.getByteFrequencyData(data);
    paintBars();
    raf = requestAnimationFrame(drawFrame);
  };
  audioEl.addEventListener('play', () => {
    if (!alive) return;
    if (reduced && !boostWanted) return;
    ensureChain();
    if (!ctx) return;
    if (ctx.state === 'suspended') ctx.resume().catch(() => {});
    if (!reduced && !raf) raf = requestAnimationFrame(drawFrame);
  });
  const onVis = () => {
    if (alive && analyser && !audioEl.paused && !document.hidden && !raf) {
      raf = requestAnimationFrame(drawFrame);
    }
  };
  const onTheme = () => { if (alive && data) paintBars(); };
  const mqDark = window.matchMedia?.('(prefers-color-scheme: dark)');
  document.addEventListener('visibilitychange', onVis);
  window.addEventListener('jt-theme', onTheme);
  mqDark?.addEventListener?.('change', onTheme);
  previewVizStop = () => {
    alive = false;
    document.removeEventListener('visibilitychange', onVis);
    window.removeEventListener('jt-theme', onTheme);
    mqDark?.removeEventListener?.('change', onTheme);
    if (raf) cancelAnimationFrame(raf);
    if (ctx) { ctx.close().catch(() => {}); ctx = null; }
  };
  return (on) => {
    boostWanted = !!on;
    ensureChain();
    applyBoost();
  };
}
if (el('previewClose')) el('previewClose').onclick = closePreview;
if (el('previewModal')) {
  el('previewModal').addEventListener('click', e => { if (e.target === el('previewModal')) closePreview(); });
  el('previewModal').addEventListener('close', () => {
    if (el('previewModal').open) return;
    previewSeq++;
    previewCurrentPath = null;
    clearPreviewMedia();
    syncMediaSessionAfterPreview();
    el('previewModal').classList.remove('more');
    el('previewMoreBtn')?.setAttribute('aria-expanded', 'false');
    // Closed by a button or Esc: take back the entry that opening it added.
    if (key && history.state?.preview) history.back();
  });
  addEventListener('popstate', () => { if (!history.state?.preview) closePreview(); });
  // Reloaded while a preview was open.
  if (history.state?.preview) history.replaceState(null, '', location.href);
}
function visibleEntries() {
  const entries = listing?.entries || [];
  let out = catFilter === 'all'
    ? entries
    : entries.filter(f => !f.dir && fileCategory(f) === catFilter);
  const term = el('filter')?.value?.trim().toLowerCase() || '';
  if (term && listing && listing.total <= perPage && !el('deep')?.checked && !lastServerFilter) {
    // By name, as the host searches: in Photos/ every path contains "photo".
    out = out.filter(f => f.path.split('/').pop().toLowerCase().includes(term));
  }
  return out;
}
function previewableList() {
  return visibleEntries().map(f => ({file: f, kind: previewKind(f)})).filter(x => x.kind);
}
function stepPreview(delta) {
  const list = previewableList();
  const idx = list.findIndex(x => x.file.path === previewCurrentPath);
  if (idx < 0 || list.length < 2) return;
  const next = list[(idx + delta + list.length) % list.length];
  openPreview(next.file, next.kind);
}
if (el('previewPrev')) el('previewPrev').onclick = () => stepPreview(-1);
if (el('previewNext')) el('previewNext').onclick = () => stepPreview(1);

function detectCsvDelim(text) {
  const firstLine = (text.split(/\r?\n/, 1)[0] || '').replace(/^\uFEFF/, '');
  let inQ = false;
  const counts = { ',': 0, ';': 0, '\t': 0 };
  for (let i = 0; i < firstLine.length; i++) {
    const c = firstLine[i];
    if (c === '"') inQ = !inQ;
    else if (!inQ && c in counts) counts[c]++;
  }
  if (counts[';'] > counts[','] && counts[';'] >= counts['\t']) return ';';
  if (counts['\t'] > counts[','] && counts['\t'] > counts[';']) return '\t';
  return ',';
}
function parseCsvRows(text, maxRows = 500) {
  const src = text.startsWith('\uFEFF') ? text.slice(1) : text;
  const delim = detectCsvDelim(src);
  const rows = [];
  let row = [], cell = '', inQuotes = false, truncated = false;
  for (let i = 0; i < src.length; i++) {
    const c = src[i];
    if (inQuotes) {
      if (c === '"' && src[i + 1] === '"') { cell += '"'; i++; }
      else if (c === '"') inQuotes = false;
      else cell += c;
    } else if (c === '"') {
      inQuotes = true;
    } else if (c === delim) {
      row.push(cell); cell = '';
    } else if (c === '\r' || c === '\n') {
      if (c === '\r' && src[i + 1] === '\n') i++;
      row.push(cell); cell = '';
      if (row.some(x => x !== '')) {
        if (rows.length >= maxRows) { truncated = true; break; }
        rows.push(row);
      }
      row = [];
    } else {
      cell += c;
    }
  }
  if (!truncated && (cell !== '' || row.length)) {
    row.push(cell);
    if (row.some(x => x !== '')) {
      if (rows.length >= maxRows) truncated = true;
      else rows.push(row);
    }
  }
  return { rows, truncated };
}
function renderImagePreview(container, src, file) {
  const meta = document.createElement('div');
  meta.className = 'preview-meta';
  const info = document.createElement('span');
  info.textContent = size(file.size);
  const actions = document.createElement('div');
  actions.className = 'preview-meta-actions';
  let rot = 0;
  const stage = document.createElement('div');
  stage.className = 'img-stage';
  const img = document.createElement('img');
  img.src = src;
  img.alt = file.path;
  img.title = 'Click to toggle 1:1 zoom';
  img.onclick = () => img.classList.toggle('zoomed');
  img.onload = () => {
    if (img.naturalWidth && img.naturalHeight) {
      info.textContent = `${img.naturalWidth} × ${img.naturalHeight} · ${size(file.size)}`;
    }
  };
  const rotBtn = document.createElement('button');
  rotBtn.type = 'button';
  rotBtn.dataset.rotateBtn = '1';
  rotBtn.textContent = 'Rotate 90°';
  rotBtn.title = 'Rotate 90° (R)';
  rotBtn.onclick = () => {
    rot = (rot + 90) % 360;
    img.style.transform = rot ? `rotate(${rot}deg)` : '';
    img.classList.toggle('rot-sideways', rot % 180 !== 0);
  };
  actions.append(rotBtn);
  const galleryImgs = previewableList().filter(x => x.kind === 'image');
  if (galleryImgs.length > 1) {
    const slideBtn = document.createElement('button');
    slideBtn.type = 'button';
    slideBtn.dataset.slideshow = '1';
    slideBtn.textContent = slideshowActive ? 'Stop show' : 'Slideshow';
    slideBtn.classList.toggle('active', slideshowActive);
    slideBtn.setAttribute('aria-pressed', String(slideshowActive));
    slideBtn.onclick = () => {
      if (slideshowActive) {
        stopSlideshow();
      } else {
        slideshowActive = true;
        syncSlideshowBtn();
        scheduleNextSlide(previewSeq);
      }
    };
    actions.append(slideBtn);
  }
  if (navigator.clipboard?.write && window.ClipboardItem && !/\.svg$/i.test(file.path)) {
    const cpBtn = document.createElement('button');
    cpBtn.type = 'button';
    cpBtn.textContent = 'Copy image';
    cpBtn.onclick = async () => {
      try {
        const w = img.naturalWidth, h = img.naturalHeight;
        if (!w || !h) return;
        const sideways = rot % 180 !== 0;
        const c = document.createElement('canvas');
        c.width = sideways ? h : w;
        c.height = sideways ? w : h;
        const ctx = c.getContext('2d');
        ctx.translate(c.width / 2, c.height / 2);
        if (rot) ctx.rotate((rot * Math.PI) / 180);
        ctx.drawImage(img, -w / 2, -h / 2);
        const blob = await new Promise(res => c.toBlob(res, 'image/png'));
        if (!blob) throw new Error('encode failed');
        await navigator.clipboard.write([new ClipboardItem({ 'image/png': blob })]);
        flashStatus('Image copied to clipboard.');
      } catch {
        flashStatus('Could not copy image to clipboard.', 3500);
      }
    };
    actions.append(cpBtn);
  }
  stage.append(img);
  meta.append(info, actions);
  const nodes = [meta, stage];
  if (galleryImgs.length > 1) {
    const curPos = galleryImgs.findIndex(x => x.file.path === file.path);
    const startIdx = Math.max(0, Math.min(galleryImgs.length - 20, curPos - 9));
    const slice = galleryImgs.slice(startIdx, startIdx + 20);
    const strip = document.createElement('div');
    strip.className = 'img-strip';
    strip.setAttribute('aria-label', 'Album photos');
    for (let i = 0; i < slice.length; i++) {
      const entry = slice[i];
      const idx = startIdx + i;
      const b = document.createElement('button');
      b.type = 'button';
      const leaf = entry.file.path.split('/').pop();
      b.textContent = `${idx + 1}. ${leaf}`;
      b.title = leaf;
      if (entry.file.path === file.path) {
        b.className = 'active';
        b.setAttribute('aria-current', 'true');
      }
      b.onclick = () => openPreview(entry.file, 'image');
      strip.append(b);
    }
    nodes.push(strip);
  }
  container.replaceChildren(...nodes);
}
async function revokeGuestTicket(ticket) {
  if (!ticket || !key) return;
  await fetch('/guest-link/' + encodeURIComponent(ticket), {
    method: 'DELETE',
    headers: { Authorization: 'Bearer ' + key },
    redirect: 'error',
  }).catch(() => {});
}
let guestBusy = false;
async function createGuestLink(file, fileName, maxDownloads = null, replacePrev = false) {
  if (guestBusy) return;
  guestBusy = true;
  const seq = previewSeq;
  const guestBtn = el('previewGuest');
  if (guestBtn) guestBtn.disabled = true;
  el('guestQrBox')?.querySelectorAll('button').forEach(b => { b.disabled = true; });
  const prevTicket = replacePrev ? currentGuestTicket : null;
  try {
    const body = maxDownloads ? { path: file.path, ttl_secs: 3600, max_downloads: maxDownloads } : { path: file.path, ttl_secs: 3600 };
    const res = await fetch('/guest-link', {
      method: 'POST',
      headers: { Authorization: 'Bearer ' + key, 'Content-Type': 'application/json' },
      redirect: 'error',
      body: JSON.stringify(body),
    });
    if (res.status === 401) { forget(); return; }
    if (!res.ok) throw new Error(await res.text() || 'Could not create link');
    const info = await res.json();
    const ticket = (info.url || '').split('/').pop() || '';
    if (!key || seq !== previewSeq || !el('previewModal')?.open) {
      // Modal closed or user stepped to another file while minting: revoke orphan ticket.
      if (ticket) revokeGuestTicket(ticket);
      return;
    }
    if (prevTicket && prevTicket !== ticket) revokeGuestTicket(prevTicket);
    currentGuestTicket = ticket;
    const link = location.origin + info.url;
    await copyText(link);
    const modeNote = maxDownloads === 1 ? '1-time link (1 hour)' : '1-hour single-file link';
    flashStatus(`Copied ${modeNote} for ${fileName} (folder key stays private).`, 4500);
    const box = el('guestQrBox');
    if (!box) return;
    box.replaceChildren();
    const svg = typeof window.qrSvg === 'function' ? window.qrSvg(link, 'QR code for single-file share link') : '';
    if (svg) {
      const qrWrap = document.createElement('div');
      qrWrap.className = 'qr-svg';
      qrWrap.setAttribute('aria-label', 'QR code for single-file link');
      qrWrap.innerHTML = svg;
      box.append(qrWrap);
    }
    const col = document.createElement('div');
    col.className = 'qr-info';
    const caption = document.createElement('small');
    caption.textContent = maxDownloads === 1
      ? 'Scan or share — expires after 1 download or 1 hour (folder key stays private).'
      : 'Scan or share — valid for 1 hour for this file only (folder key stays private).';
    const input = document.createElement('input');
    input.type = 'text';
    input.readOnly = true;
    input.className = 'qr-url';
    input.value = link;
    input.setAttribute('aria-label', 'Single-file share URL');
    input.onclick = () => input.select();
    const acts = document.createElement('div');
    acts.className = 'qr-actions';
    const copyBtn = document.createElement('button');
    copyBtn.type = 'button';
    copyBtn.textContent = 'Copy link';
    copyBtn.onclick = async () => { await copyText(link); flashStatus('Link copied.'); };
    if (typeof navigator.share === 'function') {
      const shareBtn = document.createElement('button');
      shareBtn.type = 'button';
      shareBtn.textContent = 'Share…';
      shareBtn.onclick = () => navigator.share({ title: fileName, url: link }).catch(() => {});
      acts.append(shareBtn);
    }
    const onceBtn = document.createElement('button');
    onceBtn.type = 'button';
    onceBtn.textContent = maxDownloads === 1 ? 'Multi-use (1h)' : '1-time link';
    onceBtn.onclick = () => createGuestLink(file, fileName, maxDownloads === 1 ? null : 1, true).catch(e => flashStatus(e?.message || 'Could not create link', 4000));
    const revokeBtn = document.createElement('button');
    revokeBtn.type = 'button';
    revokeBtn.textContent = 'Revoke';
    revokeBtn.onclick = async () => {
      if (!ticket) return;
      try {
        const r = await fetch('/guest-link/' + encodeURIComponent(ticket), {
          method: 'DELETE',
          headers: { Authorization: 'Bearer ' + key },
          redirect: 'error',
        });
        if (r.status === 401) { forget(); return; }
        clearGuestQr();
        flashStatus('Share link revoked.');
      } catch {
        flashStatus('Could not revoke link.', 3500);
      }
    };
    const closeBtn = document.createElement('button');
    closeBtn.type = 'button';
    closeBtn.textContent = 'Hide';
    closeBtn.onclick = clearGuestQr;
    acts.append(copyBtn, onceBtn, revokeBtn, closeBtn);
    col.append(caption, input, acts);
    box.append(col);
    box.hidden = false;
  } finally {
    guestBusy = false;
    if (guestBtn) guestBtn.disabled = false;
    el('guestQrBox')?.querySelectorAll('button').forEach(b => { b.disabled = false; });
  }
}
async function openPreview(file, kind, { keepSlideshow = false, agreed = false } = {}) {
  const dlg = el('previewModal');
  if (!dlg) return download(file.path);
  const seq = ++previewSeq;
  clearPreviewMedia(keepSlideshow && kind === 'image');
  previewCurrentPath = file.path;
  const list = previewableList();
  const pos = list.findIndex(x => x.file.path === file.path);
  const multi = list.length > 1;
  if (el('previewPrev')) el('previewPrev').hidden = !multi;
  if (el('previewNext')) el('previewNext').hidden = !multi;
  const fileName = file.path.split('/').pop();
  el('previewTitle').textContent = multi && pos >= 0 ? `${fileName} · ${pos + 1} of ${list.length}` : fileName;
  el('previewDownload').onclick = () => download(file.path);
  if (el('previewGuest')) {
    el('previewGuest').hidden = !!listing?.drop_only;
    el('previewGuest').onclick = async () => {
      try {
        await createGuestLink(file, fileName, null, true);
      } catch (err) {
        flashStatus(err?.message || 'Could not create share link', 4000);
      }
    };
  }
  el('previewBody').textContent = 'Loading preview…';
  if (!dlg.open) {
    dlg.showModal();
    // Back closes the preview instead of leaving the folder behind it.
    history.pushState({ preview: true }, '', location.href);
  }
  if (limited() && !agreed) {
    if (el('previewCopy')) el('previewCopy').hidden = true;
    askBeforeOpening(() => openPreview(file, kind, { agreed: true }));
    return;
  }
  const controller = previewAbort = new AbortController();
  try {
    // Prefer scoped Range streaming for audio/video/pdf/raster images (instant start, 0 MB JS RAM).
    // SVGs stay on the safe Blob <img> fallback since the server serves them as application/octet-stream.
    const isSvg = /\.svg$/i.test(file.path);
    if (kind !== 'text' && !isSvg) {
      const streamUrl = await issueMediaUrl(file.path, controller.signal).catch(() => null);
      if (seq !== previewSeq || !dlg.open) return;
      if (streamUrl) {
        if (kind === 'pdf') {
          const frame = document.createElement('iframe');
          frame.src = streamUrl;
          frame.title = file.path;
          el('previewBody').replaceChildren(frame);
        } else if (kind === 'audio') {
          const audio = document.createElement('audio');
          audio.src = streamUrl;
          audio.controls = true;
          audio.preload = 'metadata';
          audio.addEventListener('play', () => { try { el('miniAudio')?.pause(); } catch {} });
          renewTicketOnError(audio, () => file.path);
          wirePlaybackResume(audio, file.path);
          el('previewBody').replaceChildren(audio);
          const setBoost = attachAudioVisualizer(audio, el('previewBody'));
          el('previewBody').insertBefore(
            buildMediaControls(audio, fileName, streamUrl, true, file.path, setBoost),
            audio.nextSibling,
          );
          attachAudioWaveform(audio, el('previewBody'), streamUrl, file.size, file.path, controller.signal);
          attachMediaSession(fileName, audio);
        } else if (kind === 'video') {
          const video = document.createElement('video');
          video.src = streamUrl;
          video.controls = true;
          video.preload = 'metadata';
          video.addEventListener('play', () => { try { el('miniAudio')?.pause(); } catch {} });
          renewTicketOnError(video, () => file.path);
          el('previewBody').replaceChildren(video, buildMediaControls(video, fileName, streamUrl, false, file.path));
          attachMediaSession(fileName, video);
        } else {
          renderImagePreview(el('previewBody'), streamUrl, file);
          if (slideshowActive) scheduleNextSlide(seq);
          // Prefetch the next raster image's ticket so stepping right is instantaneous.
          if (multi && pos >= 0) {
            const next = list[(pos + 1) % list.length];
            if (next.kind === 'image' && !limited() && !/\.svg$/i.test(next.file.path)) issueMediaUrl(next.file.path).catch(() => {});
          }
        }
        el('previewDownload').onclick = () => download(file.path);
        return;
      }
    }
    const res = await fetch('/file?' + new URLSearchParams({path: file.path}), {
      headers: {Authorization: 'Bearer ' + key},
      redirect: 'error',
      signal: controller.signal
    });
    if (res.status === 401) { forget(); return; }
    if (!res.ok) throw new Error(await res.text() || 'Preview failed');
    if (seq !== previewSeq || !dlg.open) return;
// Pure DOM-node Markdown renderer (zero innerHTML, safe links only).
function appendInlineMd(parent, text) {
  const re = /(`[^`]+`|\*\*[^*]+\*\*|\*[^*]+\*|\[([^\]]+)\]\((https?:\/\/[^)\s]+)\))/g;
  let last = 0, m;
  while ((m = re.exec(text)) !== null) {
    if (m.index > last) parent.append(text.slice(last, m.index));
    const tok = m[0];
    if (tok.startsWith('`')) {
      const c = document.createElement('code'); c.textContent = tok.slice(1, -1); parent.append(c);
    } else if (tok.startsWith('**')) {
      const s = document.createElement('strong'); s.textContent = tok.slice(2, -2); parent.append(s);
    } else if (tok.startsWith('*')) {
      const em = document.createElement('em'); em.textContent = tok.slice(1, -1); parent.append(em);
    } else if (m[2] && m[3]) {
      const a = document.createElement('a');
      a.textContent = m[2]; a.href = m[3]; a.target = '_blank'; a.rel = 'noopener noreferrer';
      parent.append(a);
    }
    last = re.lastIndex;
  }
  if (last < text.length) parent.append(text.slice(last));
}
function renderMarkdownDom(text) {
  const wrap = document.createElement('div');
  wrap.className = 'md-view';
  const lines = text.split(/\r?\n/);
  let i = 0;
  while (i < lines.length) {
    const line = lines[i];
    if (/^\s*```/.test(line)) {
      const codeLines = [];
      i++;
      while (i < lines.length && !/^\s*```/.test(lines[i])) { codeLines.push(lines[i]); i++; }
      i++;
      const pre = document.createElement('pre');
      const code = document.createElement('code');
      code.textContent = codeLines.join('\n');
      pre.append(code);
      wrap.append(pre);
      continue;
    }
    const hm = line.match(/^(#{1,3})\s+(.+)$/);
    if (hm) {
      const h = document.createElement('h' + hm[1].length);
      appendInlineMd(h, hm[2]);
      wrap.append(h);
      i++; continue;
    }
    if (/^\s*>\s?/.test(line)) {
      const bq = document.createElement('blockquote');
      const parts = [];
      while (i < lines.length && /^\s*>\s?/.test(lines[i])) { parts.push(lines[i].replace(/^\s*>\s?/, '')); i++; }
      appendInlineMd(bq, parts.join(' '));
      wrap.append(bq);
      continue;
    }
    if (/^\s*[-*]\s+/.test(line)) {
      const ul = document.createElement('ul');
      while (i < lines.length && /^\s*[-*]\s+/.test(lines[i])) {
        const li = document.createElement('li');
        appendInlineMd(li, lines[i].replace(/^\s*[-*]\s+/, ''));
        ul.append(li); i++;
      }
      wrap.append(ul); continue;
    }
    if (/^\s*\d+\.\s+/.test(line)) {
      const ol = document.createElement('ol');
      while (i < lines.length && /^\s*\d+\.\s+/.test(lines[i])) {
        const li = document.createElement('li');
        appendInlineMd(li, lines[i].replace(/^\s*\d+\.\s+/, ''));
        ol.append(li); i++;
      }
      wrap.append(ol); continue;
    }
    if (!line.trim()) { i++; continue; }
    const p = document.createElement('p');
    const para = [];
    while (i < lines.length && lines[i].trim() && !/^\s*(```|#{1,3}\s|>\s?|[-*]\s|\d+\.\s)/.test(lines[i])) {
      para.push(lines[i]); i++;
    }
    appendInlineMd(p, para.join(' '));
    wrap.append(p);
  }
  return wrap;
}
function attachFindInPre(pre, rawText, actions) {
  let currentText = rawText, currentLower = rawText.toLowerCase();
  const bar = document.createElement('span');
  bar.className = 'find-bar';
  const input = document.createElement('input');
  input.type = 'search';
  input.placeholder = 'Find in file…';
  input.setAttribute('aria-label', 'Find in file');
  const count = document.createElement('small');
  const prevBtn = document.createElement('button');
  prevBtn.type = 'button'; prevBtn.textContent = '‹'; prevBtn.title = 'Previous match'; prevBtn.hidden = true;
  const nextBtn = document.createElement('button');
  nextBtn.type = 'button'; nextBtn.textContent = '›'; nextBtn.title = 'Next match'; nextBtn.hidden = true;
  let marks = [], curIdx = -1;
  const jump = (delta) => {
    if (!marks.length) return;
    if (curIdx >= 0 && marks[curIdx]) marks[curIdx].classList.remove('cur');
    curIdx = (curIdx + delta + marks.length) % marks.length;
    marks[curIdx].classList.add('cur');
    marks[curIdx].scrollIntoView({ block: 'center', behavior: 'smooth' });
    count.textContent = `${curIdx + 1}/${marks.length}`;
  };
  const apply = () => {
    if (!pre.isConnected) return;
    const q = input.value;
    marks = []; curIdx = -1;
    if (!q || q.length < 1) {
      pre.textContent = currentText;
      count.textContent = '';
      prevBtn.hidden = nextBtn.hidden = true;
      return;
    }
    const ql = q.toLowerCase();
    const frag = document.createDocumentFragment();
    let pos = 0, idx, found = 0;
    while ((idx = currentLower.indexOf(ql, pos)) !== -1 && found < 500) {
      if (idx > pos) frag.append(currentText.slice(pos, idx));
      const m = document.createElement('mark');
      m.className = 'hit';
      m.textContent = currentText.slice(idx, idx + q.length);
      frag.append(m);
      marks.push(m);
      found++;
      pos = idx + q.length;
    }
    if (pos < currentText.length) frag.append(currentText.slice(pos));
    pre.replaceChildren(frag);
    prevBtn.hidden = nextBtn.hidden = !marks.length;
    if (marks.length) jump(1);
    else count.textContent = '0/0';
  };
  let findTimer;
  input.oninput = () => { clearTimeout(findTimer); findTimer = setTimeout(apply, currentText.length > 100000 ? 220 : 120); };
  input.onkeydown = e => {
    if (e.key === 'Enter') { e.preventDefault(); e.stopPropagation(); jump(e.shiftKey ? -1 : 1); }
  };
  prevBtn.onclick = () => jump(-1);
  nextBtn.onclick = () => jump(1);
  bar.append(input, count, prevBtn, nextBtn);
  actions.prepend(bar);
  return {
    bar,
    reset: () => { clearTimeout(findTimer); input.value = ''; apply(); },
    setText: (nextText) => { clearTimeout(findTimer); currentText = nextText; currentLower = nextText.toLowerCase(); apply(); },
  };
}
    if (kind === 'text') {
      const text = await res.text();
      if (seq !== previewSeq || !dlg.open) return;
      const lineCount = text ? text.split(/\r?\n/).length : 0;
      const meta = document.createElement('div');
      meta.className = 'preview-meta';
      const info = document.createElement('span');
      info.textContent = `${lineCount} ${lineCount === 1 ? 'line' : 'lines'} · ${size(file.size)}`;
      const actions = document.createElement('div');
      actions.className = 'preview-meta-actions';
      meta.append(info, actions);
      const pre = document.createElement('pre');
      pre.textContent = text;
      const isCsv = /\.(csv|tsv)$/i.test(file.path);
      const isMd = /\.md$/i.test(file.path);
      const isJson = /\.json$/i.test(file.path);
      let finder = null;
      if (isCsv) {
        const { rows: csvRows, truncated: csvTruncated } = parseCsvRows(text, 500);
        if (csvRows.length > 0) {
          if (csvTruncated) info.textContent += ' · showing first 500 rows';
          let tableMode = true;
          const wrap = document.createElement('div');
          wrap.className = 'csv-wrap';
          const tbl = document.createElement('table');
          tbl.className = 'csv-table';
          const thead = document.createElement('thead');
          const hr = document.createElement('tr');
          const tbody = document.createElement('tbody');
          const colCount = Math.max(...csvRows.map(r => r.length));
          let rowItems = csvRows.slice(1).map(row => {
            const tr = document.createElement('tr');
            for (let c = 0; c < colCount; c++) {
              const td = document.createElement('td');
              td.textContent = row[c] ?? '';
              tr.append(td);
            }
            return { row, tr };
          });
          let sortCol = -1, sortAsc = true;
          const renderBody = () => {
            const frag = document.createDocumentFragment();
            for (const item of rowItems) frag.append(item.tr);
            tbody.replaceChildren(frag);
          };
          const headers = csvRows[0].map((h, colIdx) => {
            const th = document.createElement('th');
            th.dataset.sort = '1';
            th.title = 'Click to sort by ' + (h || `column ${colIdx + 1}`);
            th.textContent = h;
            th.onclick = () => {
              sortAsc = sortCol === colIdx ? !sortAsc : true;
              sortCol = colIdx;
              rowItems = rowItems.slice().sort((x, y) => {
                const va = (x.row[colIdx] ?? '').trim(), vb = (y.row[colIdx] ?? '').trim();
                const na = Number(va), nb = Number(vb);
                const cmp = (va !== '' && vb !== '' && !Number.isNaN(na) && !Number.isNaN(nb))
                  ? na - nb
                  : va.localeCompare(vb, undefined, { numeric: true, sensitivity: 'base' });
                return sortAsc ? cmp : -cmp;
              });
              headers.forEach((node, i) => {
                node.textContent = csvRows[0][i] + (i === sortCol ? (sortAsc ? ' ▲' : ' ▼') : '');
              });
              renderBody();
            };
            hr.append(th);
            return th;
          });
          thead.append(hr);
          renderBody();
          tbl.append(thead, tbody);
          wrap.append(tbl);
          const toggle = document.createElement('button');
          toggle.type = 'button';
          toggle.className = 'active';
          toggle.textContent = 'Table view';
          toggle.setAttribute('aria-pressed', 'true');
          toggle.onclick = () => {
            tableMode = !tableMode;
            toggle.classList.toggle('active', tableMode);
            toggle.textContent = tableMode ? 'Table view' : 'Raw text';
            toggle.setAttribute('aria-pressed', String(tableMode));
            if (finder) finder.bar.hidden = tableMode;
            el('previewBody').replaceChildren(meta, tableMode ? wrap : pre);
          };
          actions.append(toggle);
          finder = attachFindInPre(pre, text, actions);
          finder.bar.hidden = true;
          el('previewBody').replaceChildren(meta, wrap);
        } else {
          attachFindInPre(pre, text, actions);
          el('previewBody').replaceChildren(meta, pre);
        }
      } else if (isMd) {
        const mdDom = renderMarkdownDom(text);
        let fmt = true;
        const toggle = document.createElement('button');
        toggle.type = 'button';
        toggle.className = 'active';
        toggle.textContent = 'Formatted';
        toggle.setAttribute('aria-pressed', 'true');
        toggle.onclick = () => {
          fmt = !fmt;
          toggle.classList.toggle('active', fmt);
          toggle.textContent = fmt ? 'Formatted' : 'Raw text';
          toggle.setAttribute('aria-pressed', String(fmt));
          if (finder) finder.bar.hidden = fmt;
          el('previewBody').replaceChildren(meta, fmt ? mdDom : pre);
        };
        actions.append(toggle);
        finder = attachFindInPre(pre, text, actions);
        finder.bar.hidden = true;
        el('previewBody').replaceChildren(meta, mdDom);
      } else if (isJson) {
        let prettyText = null;
        try { prettyText = JSON.stringify(JSON.parse(text), null, 2); } catch {}
        if (prettyText && prettyText !== text) {
          let pretty = true;
          pre.textContent = prettyText;
          const toggle = document.createElement('button');
          toggle.type = 'button';
          toggle.className = 'active';
          toggle.textContent = 'Pretty JSON';
          toggle.setAttribute('aria-pressed', 'true');
          actions.append(toggle);
          finder = attachFindInPre(pre, prettyText, actions);
          toggle.onclick = () => {
            pretty = !pretty;
            toggle.classList.toggle('active', pretty);
            toggle.textContent = pretty ? 'Pretty JSON' : 'Raw text';
            toggle.setAttribute('aria-pressed', String(pretty));
            finder.setText(pretty ? prettyText : text);
          };
        } else {
          attachFindInPre(pre, text, actions);
        }
        el('previewBody').replaceChildren(meta, pre);
      } else {
        attachFindInPre(pre, text, actions);
        el('previewBody').replaceChildren(meta, pre);
      }
      previewUrl = URL.createObjectURL(new Blob([text], {type: 'text/plain;charset=utf-8'}));
      if (el('previewCopy')) {
        el('previewCopy').hidden = false;
        el('previewCopy').onclick = async () => {
          if (await copyText(text)) flashStatus('Text copied to clipboard.');
          else flashStatus('Could not access clipboard.');
        };
      }
    } else {
      const raw = await res.blob();
      if (seq !== previewSeq || !dlg.open) return;
      const mime = previewMime(file.path, kind);
      previewUrl = URL.createObjectURL(new Blob([raw], {type: mime}));
      if (kind === 'pdf') {
        const frame = document.createElement('iframe');
        frame.src = previewUrl;
        frame.title = file.path;
        el('previewBody').replaceChildren(frame);
      } else if (kind === 'audio') {
        const audio = document.createElement('audio');
        audio.src = previewUrl;
        audio.controls = true;
        audio.addEventListener('play', () => { try { el('miniAudio')?.pause(); } catch {} });
        const box = document.createElement('div');
        box.append(audio);
        el('previewBody').replaceChildren(box);
        box.append(buildMediaControls(audio, fileName, null, false, file.path));
        attachMediaSession(fileName, audio);
      } else if (kind === 'video') {
        const video = document.createElement('video');
        video.src = previewUrl;
        video.controls = true;
        video.addEventListener('play', () => { try { el('miniAudio')?.pause(); } catch {} });
        el('previewBody').replaceChildren(video, buildMediaControls(video, fileName, null, false, file.path));
        attachMediaSession(fileName, video);
      } else {
        renderImagePreview(el('previewBody'), previewUrl, file);
        if (slideshowActive) scheduleNextSlide(seq);
      }
    }
    el('previewDownload').onclick = () => {
      if (!previewUrl) return download(file.path);
      const a = document.createElement('a');
      a.href = previewUrl;
      a.download = fileName;
      document.body.append(a);
      a.click();
      a.remove();
    };
  } catch (e) {
    if (e?.name === 'AbortError' || seq !== previewSeq) return;
    stopSlideshow();
    el('previewBody').textContent = 'Preview unavailable: ' + e.message;
  }
}

async function downloadZipPaths(paths) {
  if (!paths.length) return;
  flashStatus('Preparing ZIP download…', 5000);
  const problem = await downloadProblem(null);
  if (problem !== null) {
    if (problem) flashStatus(problem, 6000);
    return;
  }
  const form = el('archive');
  form.elements.key.value = key;
  form.elements.paths.value = JSON.stringify(paths);
  submitDownload(form);
}

const CAT_IMG = /\.(png|jpe?g|webp|gif|svg|heic|heif|bmp|tiff?)$/i;
const CAT_DOC = /\.(pdf|docx?|xlsx?|pptx?|odt|ods|odp|txt|md|csv|tsv|json|ya?ml|toml|rtf|epub)$/i;
const CAT_MEDIA = /\.(mp3|wav|m4a|ogg|opus|flac|aac|mp4|webm|mov|mkv|avi)$/i;
function fileCategory(file) {
  if (file.dir) return 'dir';
  if (CAT_IMG.test(file.path)) return 'images';
  if (CAT_DOC.test(file.path)) return 'docs';
  if (CAT_MEDIA.test(file.path)) return 'media';
  return 'other';
}
function renderCategories() {
  const bar = el('catBar');
  if (!bar) return;
  if (!listing || listing.drop_only) { bar.hidden = true; return; }
  const counts = { images: 0, docs: 0, media: 0, other: 0 };
  const bytes = { images: 0, docs: 0, media: 0, other: 0 };
  for (const f of listing.entries) {
    if (!f.dir) {
      const cat = fileCategory(f);
      counts[cat]++;
      bytes[cat] += f.size || 0;
    }
  }
  const present = Object.entries(counts).filter(([, c]) => c > 0);
  const audioFiles = listing.entries.filter(f => !f.dir && previewKind(f) === 'audio');
  if (present.length < 2 && audioFiles.length < 2) {
    catFilter = 'all';
    bar.hidden = true;
    return;
  }
  if (catFilter !== 'all' && !counts[catFilter]) catFilter = 'all';
  const labels = { images: 'Images', docs: 'Docs', media: 'Media', other: 'Other' };
  const pills = present.length >= 2
    ? [
        ['all', 'All (' + listing.entries.length + ')'],
        ...present.map(([k, c]) => [k, `${labels[k]} (${c} · ${size(bytes[k])})`]),
      ]
    : [];
  const nodes = pills.map(([id, text]) => {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'cat-pill' + (catFilter === id ? ' active' : '');
    b.textContent = text;
    b.setAttribute('aria-pressed', String(catFilter === id));
    b.onclick = () => { catFilter = id; draw(); };
    return b;
  });
  if (audioFiles.length >= 2 && !limited() && el('miniPlayer') && el('miniAudio')) {
    const playAll = document.createElement('button');
    playAll.type = 'button';
    playAll.className = 'cat-pill play-all';
    playAll.textContent = `▶ Play audio (${audioFiles.length})`;
    playAll.title = 'Queue all audio tracks in the bottom mini-player';
    playAll.onclick = async () => {
      miniQueue = audioFiles.map(f => f.path);
      const first = audioFiles[0];
      const url = await issueMediaUrl(first.path).catch(() => null);
      if (url) startMiniTrack(first.path, first.path.split('/').pop(), url, 0, el('miniAudio')?.playbackRate || 1, true);
    };
    nodes.push(playAll);
  }
  bar.replaceChildren(...nodes);
  bar.hidden = !nodes.length;
}
let thumbObserver = null, thumbAbort = null;
const thumbQueue = [];
const activeThumbImgs = new Set();
const thumbBlobUrls = new Set();
const thumbCache = new Map();
const THUMB_CACHE_MAX = 120;
let thumbActive = 0;
const THUMB_MAX = 4;
const THUMB_MAX_BYTES = 8 * 1024 * 1024;
const THUMB_DOWNSCALE_MIN = 128 * 1024;
function rememberThumb(cacheKey, objUrl) {
  if (!cacheKey || !objUrl || !objUrl.startsWith('blob:')) return;
  if (thumbCache.has(cacheKey)) {
    const prev = thumbCache.get(cacheKey);
    thumbCache.delete(cacheKey);
    if (prev !== objUrl) URL.revokeObjectURL(prev);
  }
  thumbCache.set(cacheKey, objUrl);
  thumbBlobUrls.delete(objUrl);
  while (thumbCache.size > THUMB_CACHE_MAX) {
    const oldest = thumbCache.keys().next().value;
    const oldUrl = thumbCache.get(oldest);
    thumbCache.delete(oldest);
    if (oldUrl) URL.revokeObjectURL(oldUrl);
  }
}
async function downscaleThumb(url, filePath, signal) {
  if (typeof createImageBitmap !== 'function') return url;
  const res = await fetch(url, { signal });
  if (!res.ok || signal?.aborted) return url;
  const blob = await res.blob();
  if (signal?.aborted) return url;
  const trackBlob = b => {
    const objUrl = URL.createObjectURL(b);
    thumbBlobUrls.add(objUrl);
    return objUrl;
  };
  let bmp = null;
  try {
    bmp = await createImageBitmap(blob);
    const maxDim = Math.max(bmp.width, bmp.height);
    if (maxDim <= 360) return signal?.aborted ? url : trackBlob(blob);
    const scale = 360 / maxDim;
    const w = Math.max(1, Math.round(bmp.width * scale));
    const h = Math.max(1, Math.round(bmp.height * scale));
    const c = document.createElement('canvas');
    c.width = w; c.height = h;
    const ctx = c.getContext('2d');
    if (!ctx) return signal?.aborted ? url : trackBlob(blob);
    ctx.imageSmoothingQuality = 'medium';
    ctx.drawImage(bmp, 0, 0, w, h);
    // Preserve alpha transparency on PNG/WebP by encoding to WebP (fallback PNG) instead of JPEG.
    const alpha = /\.(png|webp)$/i.test(filePath || '');
    let small = await new Promise(r => c.toBlob(r, alpha ? 'image/webp' : 'image/jpeg', 0.82));
    if (alpha && (!small || small.type !== 'image/webp')) {
      small = await new Promise(r => c.toBlob(r, 'image/png'));
    }
    if (signal?.aborted) return url;
    return trackBlob(small && small.size < blob.size ? small : blob);
  } catch {
    return signal?.aborted ? url : trackBlob(blob);
  } finally {
    bmp?.close?.();
  }
}
function pumpThumbs() {
  while (thumbActive < THUMB_MAX && thumbQueue.length) {
    const job = thumbQueue.shift();
    if (!key || !job.img.isConnected) continue;
    const ctrl = thumbAbort;
    thumbActive++;
    issueMediaUrl(job.path, ctrl?.signal)
      .then(async url => {
        if (!url || !job.img.isConnected || ctrl?.signal.aborted) return;
        const srcUrl = job.size >= THUMB_DOWNSCALE_MIN && !/\.gif$/i.test(job.path)
          ? await downscaleThumb(url, job.path, ctrl?.signal).catch(() => url)
          : url;
        if (srcUrl !== url && job.cacheKey && !ctrl?.signal.aborted) {
          rememberThumb(job.cacheKey, srcUrl);
        }
        if (!job.img.isConnected || ctrl?.signal.aborted) {
          if (srcUrl !== url && thumbBlobUrls.delete(srcUrl)) URL.revokeObjectURL(srcUrl);
          return;
        }
        return new Promise(done => {
          let settled = false;
          const finish = () => {
            if (settled) return;
            settled = true;
            clearTimeout(guard);
            activeThumbImgs.delete(job.img);
            ctrl?.signal.removeEventListener('abort', onAbort);
            job.img.removeEventListener('load', finish);
            job.img.removeEventListener('error', finish);
            done();
          };
          const onAbort = () => { job.img.removeAttribute('src'); finish(); };
          const guard = setTimeout(finish, 8000);
          activeThumbImgs.add(job.img);
          ctrl?.signal.addEventListener('abort', onAbort, { once: true });
          job.img.addEventListener('load', finish, { once: true });
          job.img.addEventListener('error', finish, { once: true });
          job.img.src = srcUrl;
        });
      })
      .catch(() => {})
      .finally(() => { thumbActive--; pumpThumbs(); });
  }
}
function resetThumbQueue() {
  thumbAbort?.abort();
  thumbAbort = new AbortController();
  for (const img of activeThumbImgs) img.removeAttribute('src');
  activeThumbImgs.clear();
  for (const u of thumbBlobUrls) URL.revokeObjectURL(u);
  thumbBlobUrls.clear();
  thumbObserver?.disconnect();
  thumbObserver = null;
  thumbQueue.length = 0;
}
function clearThumbs() {
  resetThumbQueue();
  for (const u of thumbCache.values()) URL.revokeObjectURL(u);
  thumbCache.clear();
  ticketCache.clear();
  ticketPending.clear();
}
function observeThumb(img, path, fileSize = 0, modified = 0) {
  const cacheKey = `${path}:${fileSize || 0}:${modified || 0}`;
  const hit = thumbCache.get(cacheKey);
  if (hit) {
    thumbCache.delete(cacheKey);
    thumbCache.set(cacheKey, hit);
    img.src = hit;
    return;
  }
  img.onerror = () => { ticketCache.delete(path); };
  if (!thumbObserver && window.IntersectionObserver) {
    thumbObserver = new IntersectionObserver(entries => {
      for (const e of entries) {
        if (!e.isIntersecting) continue;
        thumbObserver.unobserve(e.target);
        const p = e.target.dataset.thumb;
        const sz = Number(e.target.dataset.thumbSize || 0);
        const ck = e.target.dataset.thumbKey || '';
        if (!p || !key) continue;
        const cached = ck ? thumbCache.get(ck) : null;
        if (cached) { e.target.src = cached; continue; }
        thumbQueue.push({ img: e.target, path: p, size: sz, cacheKey: ck });
      }
      pumpThumbs();
    }, { rootMargin: '200px' });
  }
  img.dataset.thumb = path;
  img.dataset.thumbSize = String(fileSize || 0);
  img.dataset.thumbKey = cacheKey;
  if (thumbObserver) thumbObserver.observe(img);
  else { thumbQueue.push({ img, path, size: fileSize || 0, cacheKey }); pumpThumbs(); }
}
function renderCompBar() {
  const bar = el('compBar');
  if (!bar) return;
  if (!listing || listing.drop_only) { bar.hidden = true; return; }
  const totals = { images: 0, media: 0, docs: 0, other: 0 };
  let sum = 0;
  for (const f of listing.entries) {
    if (f.dir || !f.size) continue;
    totals[fileCategory(f)] += f.size;
    sum += f.size;
  }
  if (sum <= 0) { bar.hidden = true; return; }
  const defs = [
    ['images', 'seg-img', 'Images'],
    ['media', 'seg-media', 'Media'],
    ['docs', 'seg-doc', 'Docs'],
    ['other', 'seg-other', 'Other'],
  ];
  bar.replaceChildren(...defs.filter(([k]) => totals[k] > 0).map(([k, cls, label]) => {
    const seg = document.createElement('button');
    seg.type = 'button';
    seg.className = 'comp-seg ' + cls + (catFilter !== 'all' && catFilter !== k ? ' dim' : '');
    const pct = (totals[k] / sum) * 100;
    seg.style.flex = `${Math.max(1.5, pct)} 0 0`;
    const tip = `${label}: ${size(totals[k])} (${Math.round(pct)}%) — click to filter`;
    seg.title = tip;
    seg.setAttribute('aria-label', tip);
    seg.setAttribute('aria-pressed', String(catFilter === k));
    seg.onclick = () => { catFilter = catFilter === k ? 'all' : k; draw(); };
    return seg;
  }));
  bar.hidden = false;
}
function bindDropTarget(node, targetDir) {
  node.addEventListener('dragover', e => {
    if (!listing?.write) return;
    e.preventDefault();
    e.stopPropagation();
    node.classList.add('drop-hover');
    if (el('dropOverlay')) el('dropOverlay').hidden = true;
  });
  node.addEventListener('dragleave', () => node.classList.remove('drop-hover'));
  node.addEventListener('drop', async e => {
    if (!listing?.write) return;
    e.preventDefault();
    e.stopPropagation();
    node.classList.remove('drop-hover');
    if (el('dropOverlay')) el('dropOverlay').hidden = true;
    try {
      const items = e.dataTransfer.items ? Array.from(e.dataTransfer.items) : [];
      const files = items.length ? await collectDropped(items) : Array.from(e.dataTransfer.files);
      upload(files, targetDir);
    } catch (err) {
      flashStatus('Could not read dropped files: ' + (err?.message || err), 5000);
    }
  });
}
function draw() {
  resetThumbQueue();
  renderCategories();
  renderCompBar();
  lastPickIdx = -1;
  kbIdx = -1;
  const term = el('filter').value.trim();
  const n = listing.total;
  const start = page * perPage;
  const visible = visibleEntries();
  const grid = shareView === 'grid' && !listing.drop_only;
  el('rows').classList.toggle('grid-view', grid);
  const rows = document.createDocumentFragment();
  visible.forEach((file, idx) => {
    // Search results from subfolders show where they are.
    const name = current ? file.path.slice(current.length + 1) : file.path;
    const item = document.createElement('div');
    item.className = 'item' + (arrivedPath && file.path === arrivedPath ? ' just-arrived' : '');
    item.dataset.dir = file.dir ? '1' : '0';
    if (file.dir && listing.write) bindDropTarget(item, file.path);
    const pick = document.createElement('input');
    pick.type = 'checkbox';
    pick.dataset.path = file.path;
    pick.checked = picked.has(file.path);
    pick.setAttribute('aria-label', 'Select ' + name);
    pick.addEventListener('click', ev => {
      if (ev.shiftKey && lastPickIdx >= 0 && lastPickIdx !== idx) {
        const lo = Math.min(lastPickIdx, idx), hi = Math.max(lastPickIdx, idx);
        const on = pick.checked;
        for (let k = lo; k <= hi; k++) {
          const f = visible[k];
          if (on) picked.set(f.path, { dir: !!f.dir, size: f.size || 0 });
          else picked.delete(f.path);
        }
        lastPickIdx = idx;
        syncCheckboxes();
        return;
      }
      lastPickIdx = idx;
    });
    pick.onchange = () => {
      pick.checked ? picked.set(file.path, {dir: !!file.dir, size: file.size || 0}) : picked.delete(file.path);
      selection();
    };
    const row = document.createElement('button');
    row.className = 'row';
    const label = document.createElement('span');
    label.textContent = name;
    label.translate = false;
    row.append(icon(file.dir ? 'folder' : 'file'),label);
    const modified = document.createElement('time');
    modified.textContent = file.modified ? dates.format(file.modified * 1000) : '';
    row.append(modified);
    if (!file.dir) {
      const bytes = document.createElement('span');
      bytes.className = 'bytes';
      bytes.textContent = size(file.size);
      row.append(bytes);
    }
    const kind = file.dir ? null : previewKind(file);
    row.title = file.dir ? 'Open folder' : kind ? 'Preview file' : 'Download file';
    row.append(icon(file.dir || kind ? 'arrow' : 'down'));
    row.onclick = () => file.dir ? browse(file.path) : kind ? openPreview(file, kind) : download(file.path);
    if (grid) {
      const top = document.createElement('div');
      top.className = 'tile-top';
      top.append(pick);
      const thumb = document.createElement('button');
      thumb.type = 'button';
      thumb.className = 'tile-thumb';
      if (!file.dir && kind === 'image' && !limited() && !/\.svg$/i.test(file.path) && file.size <= THUMB_MAX_BYTES && !navigator.connection?.saveData) {
        const img = document.createElement('img');
        img.alt = name;
        img.loading = 'lazy';
        img.decoding = 'async';
        observeThumb(img, file.path, file.size, file.modified);
        thumb.append(img);
        thumb.onclick = () => openPreview(file, 'image');
      } else {
        const b = document.createElement('span');
        const cat = fileCategory(file);
        b.className = 'type-badge ' + (cat === 'dir' ? 'b-dir' : cat === 'images' ? 'b-img' : cat === 'media' ? 'b-media' : cat === 'docs' ? 'b-doc' : 'b-other');
        const ext = file.dir ? 'DIR' : (file.path.match(/\.([a-z0-9]{1,5})$/i)?.[1] || 'FILE');
        b.textContent = ext.slice(0, 4);
        thumb.append(b);
        thumb.onclick = () => file.dir ? browse(file.path) : kind ? openPreview(file, kind) : download(file.path);
      }
      item.append(top, thumb, row);
    } else {
      item.append(pick, row);
    }
    if (file.dir) {
      const zipBtn = document.createElement('button');
      zipBtn.type = 'button';
      zipBtn.className = 'row-action';
      zipBtn.textContent = 'ZIP';
      zipBtn.title = 'Download folder as ZIP';
      zipBtn.setAttribute('aria-label', `Download ${name} as ZIP`);
      zipBtn.onclick = () => downloadZipPaths([file.path]);
      item.append(zipBtn);
    } else if (kind) {
      const dl = document.createElement('button');
      dl.type = 'button';
      dl.className = 'row-action';
      dl.textContent = 'Download';
      dl.title = 'Download file';
      dl.setAttribute('aria-label', `Download ${name}`);
      dl.onclick = () => download(file.path);
      item.append(dl);
    }
    rows.append(item);
  });
  const localSearch = !!term && n <= perPage && !el('deep')?.checked && !lastServerFilter;
  if (!n || (!visible.length && !listing.drop_only)) {
    if (listing.drop_only && sentThisSession.length) {
      const hdr = document.createElement('div');
      hdr.className = 'sent-item';
      const extra = sentTotal > sentThisSession.length ? ` (showing newest ${sentThisSession.length})` : '';
      hdr.innerHTML = '<strong>Sent this session (' + sentTotal + extra + ')</strong><span>Existing inbox files stay private</span>';
      rows.append(hdr);
      for (const s of sentThisSession) {
        const row = document.createElement('div');
        row.className = 'sent-item';
        const left = document.createElement('span');
        left.textContent = '✓ ' + s.path;
        const right = document.createElement('span');
        right.textContent = size(s.size);
        row.append(left, right);
        rows.append(row);
      }
    } else {
      const box = document.createElement('div');
      box.className = 'empty-box';
      const empty = document.createElement('p');
      empty.className = 'empty';
      empty.textContent = listing.drop_only
        ? 'Drop-only inbox — upload files, folders, or a text note above. Existing files stay private.'
        : term ? (el('deep').checked ? 'No matches here or in subfolders.' : 'No matches in this folder.')
        : catFilter !== 'all' ? `No ${catFilter} items on this page.`
        : 'No files to show in this folder.';
      box.append(empty);
      if (catFilter !== 'all' && !listing.drop_only) {
        const allBtn = document.createElement('button');
        allBtn.type = 'button';
        allBtn.textContent = 'Show all types';
        allBtn.onclick = () => { catFilter = 'all'; draw(); };
        box.append(allBtn);
      }
      if (term && !el('deep').checked && !listing.drop_only) {
        const deepBtn = document.createElement('button');
        deepBtn.type = 'button';
        deepBtn.textContent = 'Search subfolders too →';
        deepBtn.onclick = () => { el('deep').checked = true; restart(); };
        box.append(deepBtn);
      }
      if (!term && catFilter === 'all' && listing.write && !listing.drop_only) {
        const upBtn = document.createElement('button');
        upBtn.type = 'button';
        upBtn.className = 'primary';
        upBtn.textContent = 'Upload files';
        upBtn.onclick = () => el('picker').click();
        box.append(upBtn);
      }
      rows.append(box);
    }
  }
  el('rows').replaceChildren(rows);
  el('all').hidden = !visible.length;
  el('all').textContent = visible.length && visible.every(f => picked.has(f.path))
    ? 'Unselect page' : 'Select page';
  el('pages').hidden = n <= perPage;
  el('previous').disabled = page === 0;
  el('next').disabled = start + perPage >= n;
  const isFiltered = localSearch || catFilter !== 'all';
  const countText = n > perPage
    ? `${start + 1}–${Math.min(n, start + perPage)} of ${n} items${isFiltered ? ` (${visible.length} shown on this page)` : ''}`
    : isFiltered
      ? `${visible.length} of ${n} ${n === 1 ? 'item' : 'items'}`
      : `${n} ${n === 1 ? 'item' : 'items'}`;
  el('count').textContent = countText +
    (listing.truncated ? ' · search stopped early, narrow it' : '') +
    (listing.skipped ? ' · ' + listing.skipped + ' hidden or unsupported' : '') +
    (listing.unreadable?.length ? ' · ' + listing.unreadable.length + ' unreadable' : '');
  selection();
}

function selection() {
  el('selection').hidden = !picked.size;
  let bytes = 0, dirs = 0;
  for (const meta of picked.values()) {
    if (meta.dir) dirs++;
    else bytes += meta.size;
  }
  const extra = [];
  if (bytes > 0) extra.push(size(bytes));
  if (dirs > 0) extra.push((bytes > 0 ? '+ ' : '') + dirs + (dirs === 1 ? ' folder' : ' folders'));
  el('selected').textContent = picked.size + ' selected' + (extra.length ? ' · ' + extra.join(' ') : '');
  if (listing) {
    const visible = visibleEntries();
    el('all').textContent = visible.length && visible.every(f => picked.has(f.path))
      ? 'Unselect page' : 'Select page';
  }
}

function syncCheckboxes() {
  el('rows')?.querySelectorAll('input[type="checkbox"][data-path]').forEach(cb => {
    cb.checked = picked.has(cb.dataset.path);
  });
  selection();
}
function clearSelection() {
  picked.clear();
  if (listing) syncCheckboxes();
}

el('clear').onclick = clearSelection;
el('all').onclick = () => {
  const visible = visibleEntries();
  const every = visible.every(f => picked.has(f.path));
  for (const f of visible) every ? picked.delete(f.path) : picked.set(f.path, {dir: !!f.dir, size: f.size || 0});
  syncCheckboxes();
};
el('zip').onclick = () => downloadZipPaths([...picked.keys()]);

let typing, lastServerFilter = '';
const restart = () => { page = 0; load(current); };
el('filter').oninput = () => {
  clearTimeout(typing);
  if (listing && listing.total <= perPage && !el('deep')?.checked && !lastServerFilter) {
    draw();
    return;
  }
  typing = setTimeout(restart, 250);
};
el('sort').onchange = restart;
el('deep').onchange = () => { if (el('filter').value.trim()) restart(); };
el('next').onclick = async () => { page++; await load(current); el('filter').scrollIntoView(); };
el('previous').onclick = async () => { page--; await load(current); el('filter').scrollIntoView(); };

// The folder is part of the address, so Back and refresh keep their place:
// #/Photos/2024?p=3&s=modified&q=beach. Names are encoded, so a ? in one
// never reads as the start of the rest.
function folderFromAddress() {
  try {
    const raw = location.hash.slice(2);
    const at = raw.indexOf('?');
    return (at >= 0 ? raw.slice(0, at) : raw).split('/').map(decodeURIComponent).join('/');
  } catch { return ''; }
}
function viewFromAddress() {
  const at = location.hash.indexOf('?');
  const q = new URLSearchParams(at >= 0 ? location.hash.slice(at + 1) : '');
  return {
    page: Math.max(0, (parseInt(q.get('p'), 10) || 1) - 1),
    sort: q.get('s') || '',
    q: q.get('q') || '',
    deep: q.get('d') === '1',
  };
}
function applyView(view) {
  page = view.page;
  // An address without a sort keeps the one chosen, also in a subfolder.
  const sort = el('sort');
  if ([...sort.options].some(o => o.value === view.sort)) sort.value = view.sort;
  el('filter').value = view.q;
  el('deep').checked = view.deep;
}
function rememberView(path) {
  const params = new URLSearchParams();
  if (page) params.set('p', String(page + 1));
  const sort = el('sort');
  if (sort.value !== sort.options[0].value) params.set('s', sort.value);
  const term = el('filter').value.trim();
  if (term) params.set('q', term);
  if (term && el('deep').checked) params.set('d', '1');
  const extra = params.toString();
  let next = path ? '#/' + path.split('/').map(encodeURIComponent).join('/') : (location.hash ? '#/' : '');
  if (extra) next = (next || '#/') + '?' + extra;
  if (next === location.hash) return;
  try { history.replaceState(history.state, '', location.pathname + location.search + next); } catch {}
}
function browse(path) {
  const hash = '#/' + path.split('/').map(encodeURIComponent).join('/');
  if (location.hash === hash || (!path && !location.hash)) return load(path);
  location.hash = hash;
}
addEventListener('hashchange', () => { if (key) load(folderFromAddress(), false, viewFromAddress()); });

// Asks once what the key may do. A link opens one file and shows only that.
async function enter() {
  if (!me) {
    me = await (await api('/whoami')).json();
    sessionStorage.setItem('jtKey', key);
    el('key').value = '';
  }
  if (me.path === null) return true;
  el('gate').hidden = true;
  el('link').hidden = false;
  el('linkName').textContent = me.path.split('/').pop();
  el('linkInfo').textContent = me.size === null ? 'This file is no longer there.' : size(me.size);
  el('linkGet').disabled = me.size === null;
  el('linkNote').textContent = me.once ? 'This link works for one download.' : me.left ? `This link works for ${me.left} more downloads.` : '';
  return false;
}
el('linkGet').onclick = async () => {
  if (!me?.path) return;
  el('linkGet').disabled = true;
  const started = await download(me.path, text => { if (me) el('linkNote').textContent = text; });
  if (!me) return;
  if (started && me.once) {
    el('linkNote').textContent = 'Downloading. This link is used up when the download finishes.';
    return;
  }
  el('linkGet').disabled = false;
};

let listAbort = null;
async function load(path, silent = false, view = null) {
  const seq = ++request;
  if (current !== path) {
    page = 0; el('filter').value = ''; picked.clear();
    if (!uploadBusy()) {
      el('transfers').hidden = true;
      el('failures').replaceChildren();
      el('retry').hidden = true;
      el('retry').onclick = null;
    }
  }
  if (view) applyView(view);
  current = path;
  if (!silent) el('status').textContent = 'Loading folder…';
  try {
    try { if (!await enter()) return; }
    catch (error) {
      // A refused key was forgotten already, with every text of the page.
      if (key) throw error;
      el('error').textContent = error.message;
      return;
    }
    if (seq !== request) return;
    const query = new URLSearchParams({
      path, limit: perPage, offset: page * perPage, sort: el('sort').value,
      q: el('filter').value.trim(), deep: el('deep').checked
    });
    const qKey = query.toString();
    const hdrs = { Authorization: 'Bearer ' + key };
    const cachedTag = qKey === lastRenderedQuery && lastListEtag.query === qKey ? lastListEtag.etag : null;
    if (cachedTag && listing && !el('browser').hidden) hdrs['If-None-Match'] = cachedTag;
    // Only the newest listing matters: a slow deep search before it stops.
    listAbort?.abort();
    const ctrl = listAbort = new AbortController();
    let res;
    try {
      res = await fetch('/list?' + qKey, { headers: hdrs, redirect: 'error', signal: ctrl.signal });
    } catch (error) {
      if (ctrl.signal.aborted) return;
      throw new Error('Cannot reach ' + location.host + ' — check that Tailscale is connected and jalantol serve is still running.');
    }
    if (res.status === 401) {
      const msg = (await res.text().catch(() => '')) || 'Invalid access key';
      forget();
      el('error').textContent = msg;
      return;
    }
    if (res.status === 304) {
      if (seq === request && !silent) el('status').textContent = '';
      return;
    }
    // The key works, but this folder went away (renamed or deleted on the
    // host): show the nearest folder that is still there.
    if ((res.status === 404 || res.status === 400) && path && seq === request) {
      const parent = path.split('/').slice(0, -1).join('/');
      const gone = path.split('/').pop();
      const next = parent ? '#/' + parent.split('/').map(encodeURIComponent).join('/') : '#/';
      try { history.replaceState(history.state, '', location.pathname + location.search + next); } catch {}
      await load(parent, silent);
      if (key) flashStatus(`“${gone}” is no longer on the host — showing ${parent ? '“' + parent.split('/').pop() + '”' : 'the shared folder'} instead.`, 6000);
      return;
    }
    if (!res.ok) throw new Error(await res.text() || 'Connection failed');
    const etag = res.headers.get('etag');
    const data = await res.json();
    if (seq !== request || !key) return;
    if (etag) lastListEtag = { query: qKey, etag };
    // The folder shrank under us: show its last page instead of an empty one.
    if (page && !data.entries.length) {
      page = Math.max(0, Math.ceil(data.total / perPage) - 1);
      return load(path, silent);
    }
    sessionStorage.setItem('jtKey', key);
    bumpIdle();
    lastRenderedQuery = qKey;
    lastServerFilter = el('filter').value.trim();
    render(data);
    rememberView(path);
    startShareEvents();
    el('gate').hidden = true;
    el('key').value = '';
    setUploadButtons(uploadBusy());
    hideKey();
    el('browser').hidden = el('leave').hidden = false;
    if (el('phoneQrBtn')) el('phoneQrBtn').hidden = false;
    if (el('optPhotosWrap')) el('optPhotosWrap').hidden = !data.write;
    if (!silent) el('status').textContent = '';
  } catch (error) {
    if (seq === request && !silent) el(el('gate').hidden ? 'status' : 'error').textContent = error.message;
  }
}

if (el('pasteKey') && navigator.clipboard?.readText) {
  el('pasteKey').hidden = false;
  el('pasteKey').onclick = async () => {
    try {
      const text = await navigator.clipboard.readText();
      if (text) {
        el('key').value = sanitizeKey(text);
        el('key').focus();
      }
    } catch {
      flashStatus('Clipboard paste not allowed — press Ctrl+V instead.', 3000);
    }
  };
}
if (el('toggleKey')) {
  el('toggleKey').onclick = () => {
    const input = el('key');
    const show = input.type === 'password';
    input.type = show ? 'text' : 'password';
    el('toggleKey').textContent = show ? 'Hide' : 'Show';
    el('toggleKey').setAttribute('aria-label', show ? 'Hide access key' : 'Show access key');
  };
}
el('connect').onsubmit = async event => {
  event.preventDefault();
  const btn = el('connect').querySelector('button.primary');
  if (btn?.disabled) return;
  const origHtml = btn ? btn.innerHTML : '';
  if (btn) { btn.disabled = true; btn.textContent = 'Connecting…'; }
  try {
    key = sanitizeKey(el('key').value);
    me = null;
    el('error').textContent = '';
    await load(folderFromAddress(), false, viewFromAddress());
  } finally {
    if (btn) { btn.disabled = false; btn.innerHTML = origHtml; }
  }
};
if (el('subTarget')) {
  el('subTarget').onclick = () => {
    const show = el('dropInbox').hidden;
    el('dropInbox').hidden = !show;
    el('subTarget').setAttribute('aria-expanded', String(show));
    if (show) el('dropPrefix')?.focus();
  };
}
el('leave').onclick = () => { forget(); location.replace(location.pathname); };
if (el('phoneQrBtn') && el('phoneQrModal')) {
  el('phoneQrBtn').onclick = () => {
    const svg = typeof window.qrSvg === 'function' ? window.qrSvg(location.href, 'QR code for current folder URL') : '';
    if (el('phoneQrSvg')) el('phoneQrSvg').innerHTML = svg || '<small>QR generator unavailable.</small>';
    if (!el('phoneQrModal').open) el('phoneQrModal').showModal();
  };
  if (el('phoneQrClose')) el('phoneQrClose').onclick = () => el('phoneQrModal').close();
  el('phoneQrModal').addEventListener('click', e => { if (e.target === el('phoneQrModal')) el('phoneQrModal').close(); });
}
el('reload').onclick = () => load(current);
if (el('viewMode')) {
  el('viewMode').onclick = () => {
    shareView = shareView === 'grid' ? 'list' : 'grid';
    try { localStorage.jtShareView = shareView; } catch {}
    el('viewMode').textContent = shareView === 'grid' ? 'List' : 'Grid';
    el('viewMode').setAttribute('aria-label', shareView === 'grid' ? 'Show as list' : 'Show as grid');
    if (listing) draw();
  };
}
if (el('drop')) {
  el('drop').onclick = () => { if (!el('upload').disabled) el('picker').click(); };
  el('drop').onkeydown = e => {
    if ((e.key === 'Enter' || e.key === ' ') && !el('upload').disabled) {
      e.preventDefault();
      el('picker').click();
    }
  };
}
el('upload').onclick = () => el('picker').click();
el('picker').onchange = event => {
  const selected = Array.from(event.target.files);
  event.target.value = '';
  upload(selected, current);
};
if (el('takePhoto') && el('cameraPicker')) {
  el('takePhoto').onclick = () => el('cameraPicker').click();
  el('cameraPicker').onchange = event => {
    const selected = Array.from(event.target.files);
    event.target.value = '';
    upload(selected, current);
  };
}
if (el('uploadFolder') && el('folderPicker')) {
  el('uploadFolder').onclick = () => el('folderPicker').click();
  el('folderPicker').onchange = event => {
    const selected = Array.from(event.target.files);
    event.target.value = '';
    upload(selected, current);
  };
}
function stampName(prefix, ext) {
  const now = new Date();
  const pad = n => String(n).padStart(2, '0');
  return `${prefix}-${now.getFullYear()}${pad(now.getMonth() + 1)}${pad(now.getDate())}-${pad(now.getHours())}${pad(now.getMinutes())}${pad(now.getSeconds())}.${ext}`;
}
if (el('sendNote') && el('noteModal')) {
  el('sendNote').onclick = () => {
    el('noteName').value = stampName('note', 'txt');
    el('noteText').value = '';
    el('noteModal').showModal();
    el('noteText').focus();
  };
  el('noteClose').onclick = () => el('noteModal').close();
  el('noteForm').onsubmit = async e => {
    e.preventDefault();
    let name = el('noteName').value.trim().replace(/[\\/]/g, '-');
    if (!name) return;
    if (!/\.[a-z0-9]{1,8}$/i.test(name)) name += '.txt';
    const text = el('noteText').value;
    el('noteModal').close();
    const f = new File([text], name, {type: 'text/plain;charset=utf-8'});
    await upload([f], current);
  };
}
// Studio-clean private Voice Note recorder (80 Hz rumble cut + compressor, Pause/Resume & Review).
let voiceRec = null, voiceStream = null, voiceCtx = null, voiceRaf = 0, voiceClock = null, voiceStarting = false;
let voiceCancelled = false, voiceElapsedMs = 0, voiceSegStart = 0, voiceBlob = null, voiceBlobUrl = null, voiceMime = 'audio/webm';
function clearVoiceReview() {
  if (voiceBlobUrl) { URL.revokeObjectURL(voiceBlobUrl); voiceBlobUrl = null; }
  voiceBlob = null;
  if (el('voicePlayback')) {
    try { el('voicePlayback').pause(); el('voicePlayback').removeAttribute('src'); el('voicePlayback').load(); } catch {}
  }
  if (el('voiceReview')) el('voiceReview').hidden = true;
  if (el('voiceRecActions')) el('voiceRecActions').hidden = false;
}
let voiceStopGuard = null, voiceVisCleanup = null;
function stopVoiceHardware() {
  clearTimeout(voiceStopGuard);
  voiceStopGuard = null;
  clearInterval(voiceClock);
  voiceClock = null;
  if (voiceRaf) { cancelAnimationFrame(voiceRaf); voiceRaf = 0; }
  voiceVisCleanup?.();
  voiceVisCleanup = null;
  if (el('voiceMeter')) el('voiceMeter')._kickMeter = null;
  if (voiceCtx) { voiceCtx.close().catch(() => {}); voiceCtx = null; }
  if (voiceStream) {
    voiceStream.getTracks().forEach(t => t.stop());
    voiceStream = null;
  }
}
function stopVoiceRecording(discard = false) {
  voiceCancelled = discard;
  if (voiceRec && voiceRec.state !== 'inactive') {
    try { voiceRec.stop(); } catch {}
    if (!discard) {
      // Wait for MediaRecorder.onstop to flush the final Opus packet before
      // releasing AudioContext/tracks, with a 1.5 s fallback guard.
      clearInterval(voiceClock);
      voiceClock = null;
      clearTimeout(voiceStopGuard);
      voiceStopGuard = setTimeout(stopVoiceHardware, 1500);
      return;
    }
  }
  stopVoiceHardware();
  if (discard) {
    clearVoiceReview();
    if (el('voiceModal')?.open) el('voiceModal').close();
  }
}
async function beginVoiceCapture() {
  // Redo works during an upload too: the recording waits its turn.
  if (!canRecordVoice() || voiceStarting || voiceRec) return;
  voiceStarting = true;
  const vBtn = el('recordVoice');
  if (vBtn) { vBtn.disabled = true; vBtn.textContent = 'Starting mic…'; }
  clearVoiceReview();
  stopVoiceHardware();
  let stream;
  try {
    stream = await navigator.mediaDevices.getUserMedia({ audio: true });
  } catch {
    voiceStarting = false;
    if (vBtn) { vBtn.disabled = false; vBtn.textContent = 'Voice note'; }
    flashStatus('Microphone permission denied or unavailable.', 4000);
    return;
  }
  if (vBtn) { vBtn.disabled = false; vBtn.textContent = 'Voice note'; }
  if (!key || !voiceStarting) {
    stream.getTracks().forEach(t => t.stop());
    voiceStarting = false;
    return;
  }
  voiceStream = stream;
  voiceStarting = false;
  const mime = ['audio/webm;codecs=opus', 'audio/webm', 'audio/mp4']
    .find(t => MediaRecorder.isTypeSupported?.(t)) || '';
  const chunks = [];
  voiceCancelled = false;
  voiceElapsedMs = 0;
  voiceSegStart = Date.now();
  let recordStream = voiceStream;
  if (window.AudioContext) {
    try {
      const localStream = voiceStream;
      const localCtx = voiceCtx = new AudioContext();
      if (localCtx.state === 'suspended') {
        await localCtx.resume().catch(() => {});
      }
      if (!key || voiceCancelled || voiceStream !== localStream || voiceCtx !== localCtx) {
        localCtx.close().catch(() => {});
        return;
      }
      if (localCtx.state !== 'running') {
        localCtx.close().catch(() => {});
        voiceCtx = null;
        recordStream = localStream;
      } else {
        const src = localCtx.createMediaStreamSource(localStream);
        const hp = localCtx.createBiquadFilter();
        hp.type = 'highpass';
        hp.frequency.value = 80;
        const comp = localCtx.createDynamicsCompressor();
        comp.threshold.value = -24;
        comp.ratio.value = 4;
        const analyser = localCtx.createAnalyser();
        analyser.fftSize = 64;
        const dest = localCtx.createMediaStreamDestination();
        src.connect(hp).connect(comp);
        comp.connect(analyser);
        comp.connect(dest);
        recordStream = dest.stream;
        if (el('voiceMeter')) {
          const data = new Uint8Array(analyser.frequencyBinCount);
          const canvas = el('voiceMeter'), g = canvas.getContext('2d');
          const accent = getComputedStyle(document.documentElement).getPropertyValue('--accent').trim() || '#096848';
          let silentSince = Date.now(), silentWarned = false;
          const normalHint = 'Noise-filtered Opus audio (80 Hz cut + auto level)';
          const drawMeter = () => {
            if (!voiceCtx || voiceCtx !== localCtx) { voiceRaf = 0; return; }
            if (document.hidden || voiceRec?.state === 'paused') {
              silentSince = Date.now();
              voiceRaf = 0;
              return;
            }
            if (voiceRec?.state === 'recording') {
              analyser.getByteFrequencyData(data);
              let peak = 0;
              for (let i = 0; i < data.length; i++) if (data[i] > peak) peak = data[i];
              if (peak >= 6) {
                silentSince = Date.now();
                if (silentWarned && el('voiceHint')) {
                  silentWarned = false;
                  el('voiceHint').textContent = normalHint;
                }
              } else if (!silentWarned && Date.now() - silentSince >= 3000 && el('voiceHint')) {
                silentWarned = true;
                el('voiceHint').textContent = 'No sound detected — check if your microphone is muted or another input is selected.';
              }
              g.clearRect(0, 0, canvas.width, canvas.height);
              g.fillStyle = accent;
              const bars = 24, w = canvas.width / bars;
              for (let i = 0; i < bars; i++) {
                const h = Math.max(4, (data[i % data.length] / 255) * (canvas.height - 6));
                g.fillRect(i * w + 3, (canvas.height - h) / 2, Math.max(3, w - 6), h);
              }
            }
            voiceRaf = requestAnimationFrame(drawMeter);
          };
          const kickMeter = () => {
            if (voiceCtx === localCtx && !document.hidden && voiceRec?.state === 'recording' && !voiceRaf) {
              voiceRaf = requestAnimationFrame(drawMeter);
            }
          };
          document.addEventListener('visibilitychange', kickMeter);
          voiceVisCleanup = () => document.removeEventListener('visibilitychange', kickMeter);
          canvas._kickMeter = kickMeter;
          voiceRaf = requestAnimationFrame(drawMeter);
        }
      }
    } catch {
      if (voiceRaf) { cancelAnimationFrame(voiceRaf); voiceRaf = 0; }
      voiceVisCleanup?.();
      voiceVisCleanup = null;
      if (el('voiceMeter')) el('voiceMeter')._kickMeter = null;
      if (voiceCtx) { voiceCtx.close().catch(() => {}); voiceCtx = null; }
      recordStream = voiceStream;
    }
  }
  if (!key || voiceCancelled || !recordStream) {
    stopVoiceHardware();
    return;
  }
  try {
    voiceRec = new MediaRecorder(recordStream, mime ? { mimeType: mime, audioBitsPerSecond: 48000 } : undefined);
  } catch {
    stopVoiceRecording(true);
    flashStatus('Voice recording is not supported in this browser.', 4000);
    return;
  }
  voiceRec.ondataavailable = e => { if (e.data?.size) chunks.push(e.data); };
  voiceRec.onstop = () => {
    voiceMime = voiceRec?.mimeType || mime || 'audio/webm';
    voiceRec = null;
    stopVoiceHardware();
    if (voiceCancelled || !chunks.length || !key) return;
    const ext = voiceMime.includes('mp4') ? 'm4a' : 'webm';
    voiceBlob = new Blob(chunks, { type: voiceMime });
    voiceBlobUrl = URL.createObjectURL(voiceBlob);
    if (el('voicePlayback')) el('voicePlayback').src = voiceBlobUrl;
    if (el('voiceName')) el('voiceName').value = stampName('voice', ext);
    if (el('voiceRecActions')) el('voiceRecActions').hidden = true;
    if (el('voiceReview')) el('voiceReview').hidden = false;
    if (el('voiceHint')) el('voiceHint').textContent = 'Review your voice note, rename if desired, then send.';
    if (el('voiceDot')) el('voiceDot').classList.add('paused');
  };
  el('voiceTimer').textContent = '00:00';
  if (el('voicePause')) el('voicePause').textContent = 'Pause';
  if (el('voiceDot')) el('voiceDot').classList.remove('paused');
  if (el('voiceHint')) el('voiceHint').textContent = 'Noise-filtered Opus audio (80 Hz cut + auto level)';
  voiceClock = setInterval(() => {
    const ms = voiceElapsedMs + (voiceRec?.state === 'recording' ? Date.now() - voiceSegStart : 0);
    el('voiceTimer').textContent = fmtClock(ms / 1000);
  }, 300);
  voiceRec.start(250);
  if (!el('voiceModal').open) el('voiceModal').showModal();
}
if (el('recordVoice') && el('voiceModal')) {
  el('recordVoice').onclick = () => beginVoiceCapture();
  if (el('voicePause')) {
    el('voicePause').onclick = () => {
      if (!voiceRec) return;
      if (voiceRec.state === 'recording') {
        voiceElapsedMs += Date.now() - voiceSegStart;
        try { voiceRec.pause(); } catch {}
        el('voicePause').textContent = 'Resume';
        if (el('voiceDot')) el('voiceDot').classList.add('paused');
      } else if (voiceRec.state === 'paused') {
        voiceSegStart = Date.now();
        try { voiceRec.resume(); } catch {}
        el('voicePause').textContent = 'Pause';
        if (el('voiceDot')) el('voiceDot').classList.remove('paused');
        el('voiceMeter')?._kickMeter?.();
      }
    };
  }
  el('voiceStop').onclick = () => stopVoiceRecording(false);
  el('voiceCancel').onclick = () => stopVoiceRecording(true);
  if (el('voiceRedo')) el('voiceRedo').onclick = () => beginVoiceCapture();
  if (el('voiceSend')) {
    el('voiceSend').onclick = async () => {
      if (!voiceBlob || !key) return;
      const ext = voiceMime.includes('mp4') ? 'm4a' : 'webm';
      let name = (el('voiceName')?.value || '').trim().replace(/[\\/]/g, '-') || stampName('voice', ext);
      if (!/\.[a-z0-9]{1,8}$/i.test(name)) name += '.' + ext;
      const f = new File([voiceBlob], name, { type: voiceMime });
      clearVoiceReview();
      if (el('voiceModal').open) el('voiceModal').close();
      await upload([f], current);
    };
  }
  el('voiceModal').addEventListener('cancel', e => { e.preventDefault(); stopVoiceRecording(true); });
}
// Touch swipe left/right inside the preview lightbox to step gallery files.
if (el('previewModal')) {
  let swipeX = null, swipeY = null;
  el('previewModal').addEventListener('touchstart', e => {
    if (e.touches.length !== 1) return;
    if (e.target.closest?.('audio, video, canvas.audio-wave, .csv-wrap, pre, input, textarea')
        || el('previewBody')?.querySelector('img.zoomed')) {
      swipeX = swipeY = null;
      return;
    }
    swipeX = e.touches[0].clientX; swipeY = e.touches[0].clientY;
  }, { passive: true });
  el('previewModal').addEventListener('touchend', e => {
    if (swipeX == null || !e.changedTouches.length) return;
    const dx = e.changedTouches[0].clientX - swipeX;
    const dy = e.changedTouches[0].clientY - swipeY;
    swipeX = swipeY = null;
    if (Math.abs(dx) > 55 && Math.abs(dx) > Math.abs(dy) * 1.4) stepPreview(dx < 0 ? 1 : -1);
  }, { passive: true });
}
// Paste screenshots directly to upload, or paste text to open the Quick Note modal.
addEventListener('paste', event => {
  // During an upload a pasted file waits its turn.
  if (el('browser').hidden || !listing?.write) return;
  const tag = document.activeElement?.tagName;
  if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return;
  if (document.querySelector('dialog[open]')) return;
  const cd = event.clipboardData;
  if (!cd) return;
  const pastedFiles = [];
  for (const item of Array.from(cd.items || [])) {
    if (item.kind !== 'file') continue;
    const raw = item.getAsFile();
    if (!raw) continue;
    const ext = (raw.type.split('/')[1] || 'bin').replace(/[^a-z0-9]/gi, '').replace('jpeg', 'jpg') || 'png';
    const generic = !raw.name || /^image\.(png|jpe?g|webp|gif)$/i.test(raw.name);
    const f = generic ? new File([raw], stampName('clipboard', ext), {type: raw.type}) : raw;
    pastedFiles.push(f);
  }
  if (pastedFiles.length) {
    event.preventDefault();
    upload(pastedFiles, current);
    return;
  }
  const text = cd.getData('text/plain');
  if (text && el('noteModal')) {
    event.preventDefault();
    el('noteName').value = stampName('clip', 'txt');
    el('noteText').value = text;
    el('noteModal').showModal();
    el('noteText').focus();
  }
});

// The host verifies uploads against this hash. Reuse one Web Worker across
// batches instead of spawning a new thread per file; Cancel terminates it.
let hashWorker = null, stopHashing = null, hashWorkerIdle = null;
function scheduleHashWorkerIdle() {
  clearTimeout(hashWorkerIdle);
  hashWorkerIdle = setTimeout(() => {
    if (hashWorker && !stopHashing) {
      hashWorker.terminate();
      hashWorker = null;
    }
  }, 30000);
}
function digest(file, progress) {
  // Never sent unchecked: without a hash the host could only compare the size.
  const unchecked = () => new Error('This browser could not check the file, so it was not sent. Try again.');
  if (!globalThis.Worker) return Promise.reject(unchecked());
  clearTimeout(hashWorkerIdle);
  hashWorkerIdle = null;
  return new Promise((resolve, reject) => {
    const worker = hashWorker || (hashWorker = new Worker('/hash-worker.js'));
    let done = false;
    const finish = (hash, kill = false, failed = !hash) => {
      if (done) return;
      done = true;
      stopHashing = null;
      worker.onmessage = worker.onerror = null;
      if (kill) { worker.terminate(); hashWorker = null; }
      else scheduleHashWorkerIdle();
      if (failed) reject(unchecked());
      else resolve(hash);
    };
    stopHashing = () => finish(null, true, false);
    worker.onmessage = ({data}) => 'done' in data ? progress(data.done / file.size) : finish(data.hash);
    worker.onerror = () => finish(null, true);
    worker.postMessage(file);
  });
}
async function hashFile(file, onProg = () => {}) {
  if (crypto?.subtle?.digest && file.size <= SUBTLE_HASH_MAX) {
    const buf = await file.arrayBuffer();
    const sum = await crypto.subtle.digest('SHA-256', buf);
    return Array.from(new Uint8Array(sum), b => b.toString(16).padStart(2, '0')).join('');
  }
  return digest(file, onProg);
}

function duration(s) {
  return s >= 3600 ? Math.ceil(s / 3600) + ' h' : s >= 60 ? Math.ceil(s / 60) + ' min' : Math.ceil(s) + ' sec';
}

let active = null, cancelled = false, uploadAbort = null, offerId = null;
const activeXhrs = new Set();
// One batch uploads at a time. Files picked, dropped or pasted, and notes or
// voice notes sent meanwhile, wait their turn instead of being thrown away.
let uploadRunning = false;
const uploadQueue = [];
const uploadBusy = () => uploadRunning || resolvingConflict || bulkResolving;
function setUploadButtons(disabled) {
  for (const id of ['upload', 'takePhoto', 'uploadFolder', 'sendNote', 'recordVoice']) {
    if (el(id)) el(id).disabled = disabled;
  }
}
function upload(files, dir, continuing = false) {
  if (!listing?.write) return Promise.resolve();
  if (!files.length) { flashStatus('No files found in the dropped selection.'); return Promise.resolve(); }
  if (uploadBusy()) {
    uploadQueue.push({ files, dir });
    const n = uploadQueue.reduce((sum, q) => sum + q.files.length, 0);
    flashStatus(`${n} ${n === 1 ? 'file waits' : 'files wait'} for the upload in progress, then ${n === 1 ? 'goes' : 'go'} next.`, 4500);
    return Promise.resolve();
  }
  uploadRunning = true;
  holdUploadWake();
  return runUpload(files, dir, continuing).finally(() => {
    uploadRunning = false;
    if (key) setUploadButtons(uploadBusy());
    nextUpload();
  });
}
function nextUpload() {
  if (uploadBusy()) return;
  if (!key || !listing?.write || !uploadQueue.length) {
    uploadQueue.length = 0;
    releaseUploadWake();
    return;
  }
  const { files, dir } = uploadQueue.shift();
  upload(files, dir, true);
}
// Keep a phone's screen on while files go out: a sleeping phone stops them.
let uploadWake = null;
async function holdUploadWake() {
  if (uploadWake || !navigator.wakeLock?.request || document.hidden) return;
  try {
    const lock = await navigator.wakeLock.request('screen');
    if (!uploadBusy()) { lock.release().catch(() => {}); return; }
    uploadWake = lock;
    lock.addEventListener('release', () => { if (uploadWake === lock) uploadWake = null; });
  } catch {}
}
function releaseUploadWake() {
  uploadWake?.release().catch(() => {});
  uploadWake = null;
}
// The browser lets go of the lock when the tab is hidden: take it again.
document.addEventListener('visibilitychange', () => { if (!document.hidden && uploadBusy()) holdUploadWake(); });
// Leaving or reloading the page stops every transfer. A download is a form
// the browser follows too, so it asks nothing then.
addEventListener('beforeunload', event => {
  if (!key || !(uploadBusy() || activeXhrs.size) || Date.now() - downloadAt < 2000) return;
  event.preventDefault();
  event.returnValue = '';
});
const pause = (ms, signal) => new Promise(done => {
  const t = setTimeout(() => { signal?.removeEventListener('abort', onAbort); done(); }, ms);
  const onAbort = () => { clearTimeout(t); done(); };
  if (signal?.aborted) { clearTimeout(t); done(); return; }
  signal?.addEventListener('abort', onAbort, { once: true });
});
// An inbox may want its owner to accept the files first.
async function offer(files) {
  if (!me?.ask) return null;
  const ask = async (url, options) => {
    const res = await fetch(url, {...options, headers: {Authorization: 'Bearer ' + key, 'Content-Type': 'application/json'}, redirect: 'error'});
    if (!res.ok) throw new Error(await res.text() || 'Connection failed');
    return res.json();
  };
  el('progressLabel').textContent = 'Waiting for someone on the other device to accept…';
  let made = await ask('/offer', {method: 'POST', body: JSON.stringify({
    files: files.length, bytes: files.reduce((n, f) => n + f.size, 0), names: files.slice(0, 5).map(f => f.name)
  })});
  while (made.state === 'waiting' && !cancelled) made = await ask('/offer?offer=' + made.id);
  if (cancelled) throw new Error('Cancelled');
  if (made.state !== 'accepted') throw new Error('The other device did not accept these files');
  return made.id;
}
const RESUME_MIN = 4 * 1024 * 1024;
function sendChunk(blob, query, offset, totalSize, sending, updateBar = true) {
  return new Promise((resolve, reject) => {
    const xhr = active = new XMLHttpRequest();
    activeXhrs.add(xhr);
    movedAt = performance.now();
    const doneXhr = () => { activeXhrs.delete(xhr); if (active === xhr) active = null; };
    xhr.open('PUT', '/file?' + new URLSearchParams(offerId ? { ...query, offer: offerId } : query));
    xhr.setRequestHeader('Authorization', 'Bearer ' + key);
    xhr.upload.onprogress = e => {
      if (!e.lengthComputable || !totalSize) return;
      movedAt = performance.now();
      const done = offset + e.loaded;
      if (updateBar) el('progress').value = Math.min(1, done / totalSize);
      sending(e.loaded, done);
    };
    xhr.onload = () => {
      doneXhr();
      if (xhr.status === 201) return resolve();
      const error = new Error(xhr.responseText || 'Upload failed');
      error.status = xhr.status;
      error.retry = [423, 429, 503].includes(xhr.status);
      reject(error);
    };
    xhr.onerror = () => { doneXhr(); const err = new Error('Connection lost'); err.retry = true; reject(err); };
    xhr.onabort = () => { doneXhr(); reject(new Error('Cancelled')); };
    xhr.send(blob);
  });
}
// Bytes that nobody confirmed for a while are no speed worth showing.
let movedAt = 0;
setInterval(() => {
  if (activeXhrs.size && performance.now() - movedAt > 3000) el('rate').textContent = 'Waiting for the other device…';
}, 1000);
// How long an upload waits for a share that went away: restarting, or back
// from sleep or another network.
const RECONNECT_MS = 60000;
async function sendFile(file, path, hash, sending, onAttempt, updateBar = true) {
  // In flight until it ends, then remembered for two minutes.
  ownUploads.set(path, Infinity);
  try { return await sendFileOnce(file, path, hash, sending, onAttempt, updateBar); }
  finally { if (key) ownUploads.set(path, Date.now()); }
}
async function sendFileOnce(file, path, hash, sending, onAttempt, updateBar) {
  let lost = 0, best = -1, refused = 0, busySince = 0;
  for (let attempt = 0; ; attempt++) {
    if (cancelled) throw new Error('Cancelled');
    onAttempt?.();
    let offset = 0;
    const resumable = !!(hash && file.size >= RESUME_MIN);
    if (resumable) {
      try {
        const r = await api('/resume?' + new URLSearchParams({ path, hash }));
        const data = await r.json();
        if (data.offset > 0 && data.offset <= file.size) offset = data.offset;
      } catch (error) {
        // Still away. Sending from the start now would throw away what is there.
        if (error.offline && lost) {
          if (cancelled || performance.now() - lost > RECONNECT_MS) throw new Error('Connection lost');
          await pause(2000, uploadAbort?.signal);
          continue;
        }
      }
      if (offset > 0 && attempt === 0) {
        flashStatus(`Resuming ${file.name} from ${size(offset)}…`, 3000);
      }
    }
    const slice = offset > 0 ? file.slice(offset) : file;
    const query = resumable
      ? { path, hash, size: file.size, offset }
      : (hash ? { path, hash } : { path });
    try {
      await sendChunk(slice, query, offset, file.size, sending, updateBar);
      return;
    } catch (err) {
      if (!err.retry || cancelled) throw err;
      if (err.status === 429 || err.status === 503) {
        // The host takes a few uploads at a time and says "retry shortly":
        // wait for a free slot as long as for a host that went away.
        busySince ||= performance.now();
        if (performance.now() - busySince > RECONNECT_MS) throw err;
        el('rate').textContent = 'Waiting for a free upload slot on the host…';
      } else if (err.status) {
        if (++refused > 3) throw err;
      } else {
        // Counted from the last time this file got further.
        if (offset > best) { best = offset; lost = 0; }
        lost ||= performance.now();
        if (performance.now() - lost > RECONNECT_MS) throw err;
        el('rate').textContent = 'Reconnecting…';
      }
      await pause(Math.min(1000 * 2 ** attempt, 4000), uploadAbort?.signal);
    }
  }
}

function numberedName(rel) {
  const i = rel.lastIndexOf('/');
  const dir = i >= 0 ? rel.slice(0, i + 1) : '';
  const name = i >= 0 ? rel.slice(i + 1) : rel;
  const dot = name.lastIndexOf('.');
  const stem = dot > 0 ? name.slice(0, dot) : name;
  const ext = dot > 0 ? name.slice(dot) : '';
  const m = stem.match(/^(.*) \((\d+)\)$/);
  const nextStem = m ? `${m[1]} (${Number(m[2]) + 1})` : `${stem} (2)`;
  return dir + nextStem + ext;
}

const RESERVED_WIN = /^(CON|PRN|AUX|NUL|CONIN\$|CONOUT\$|COM[0-9]|LPT[0-9])$/i;
function dropPrefix() {
  if (!listing?.write || !el('dropPrefix') || el('dropInbox')?.hidden) return '';
  const clean = el('dropPrefix').value.trim().replace(/[\\/:*?"<>|]/g, '-').replace(/^\.+|\.+$/g, '').trim();
  if (!clean) return '';
  const stem = clean.split('.')[0].trim();
  if (RESERVED_WIN.test(stem)) {
    flashStatus(`"${clean}" is a reserved folder name — choose another name.`, 5000);
    return null;
  }
  return clean;
}
let resolvingConflict = false, bulkResolving = false;
async function resolveConflict(c, nextName, row, targetDir, baseDir, opts = {}) {
  // The bulk button sends its conflicts through here one by one.
  if (resolvingConflict || uploadRunning || (bulkResolving && !opts.deferReload)) return;
  resolvingConflict = true;
  cancelled = false;
  uploadAbort = new AbortController();
  const conflictBtns = Array.from(el('failures').querySelectorAll('button'));
  conflictBtns.forEach(b => b.disabled = true);
  el('cancel').hidden = el('progress').hidden = false;
  el('progress').value = 0;
  el('progressLabel').textContent = 'Checking ' + nextName + '…';
  const fullPath = targetDir ? targetDir + '/' + nextName : nextName;
  try {
    const hash = await hashFile(c.file, done => { el('progress').value = done; });
    if (cancelled) throw new Error('Cancelled');
    el('progressLabel').textContent = 'Uploading ' + nextName + '…';
    el('progress').value = 0;
    await sendFile(c.file, fullPath, hash, () => {});
    recordSent(fullPath, c.file.size);
    row.remove();
    opts.onResolved?.();
    if (!el('failures').querySelector('.conflict-row') && !el('failures').children.length && el('retry').hidden) {
      el('progressLabel').textContent = 'All conflicts resolved.';
    }
    flashStatus('Uploaded as ' + nextName);
    if (!opts.deferReload) {
      if (listing?.drop_only) draw();
      else if (current === baseDir && key) await load(current);
    }
  } catch (err) {
    if (err.status === 401) { forget(); return; }
    if (err.status === 409) {
      const again = numberedName(nextName);
      opts.onBump?.(again);
      const btn = row.querySelector('button');
      if (btn) {
        const singleOpts = { ...opts, deferReload: false };
        btn.textContent = 'Upload as ' + again.split('/').pop();
        btn.onclick = () => resolveConflict(c, again, row, targetDir, baseDir, singleOpts);
      }
      flashStatus(nextName + ' also exists — click again to try ' + again.split('/').pop());
    } else {
      flashStatus(nextName + ' — ' + err.message, 5000);
    }
  } finally {
    active = null;
    resolvingConflict = false;
    el('cancel').hidden = el('progress').hidden = true;
    if (!opts.deferReload) {
      el('failures').querySelectorAll('button').forEach(b => b.disabled = false);
      nextUpload();
    }
  }
}
// Photo formats a canvas can write back, which leaves every tag behind.
function photoMime(file) {
  const name = file.name || '';
  if (/\.(jpe?g|jpe|jfif)$/i.test(name)) return 'image/jpeg';
  if (/\.png$/i.test(name)) return 'image/png';
  if (/\.webp$/i.test(name)) return 'image/webp';
  return !/\.[^.]+$/.test(name) && /^image\/(jpeg|png|webp)$/.test(file.type) ? file.type : '';
}
// Photo formats that often carry GPS and that no browser writes.
function photoUncleanable(file) {
  return /\.(hei[cf]|hif|avif|jxl|tiff?|dng|cr[23]|nef|arw|raf|orf|rw2)$/i.test(file.name || '')
    || (!photoMime(file) && /^image\/(hei[cf]|avif|jxl|tiff)/.test(file.type || ''));
}
// What an untouched photo holds: `tagged` unless it is surely free of metadata.
async function inspectPhoto(file, mime) {
  const text = new TextDecoder('latin1').decode(await file.arrayBuffer());
  const genuine = mime === 'image/jpeg' ? text.startsWith('ÿØÿ')
    : mime === 'image/png' ? text.slice(1, 4) === 'PNG'
    : text.startsWith('RIFF') && text.slice(8, 12) === 'WEBP';
  return {
    tagged: !genuine || /Exif\0|eXIf|EXIF|XMP |ns\.adobe\.com\/|Photoshop 3\.0|MPF\0|tEXt|iTXt|zTXt/.test(text),
    animated: mime === 'image/png' ? text.includes('acTL') : mime === 'image/webp' && text.includes('ANIM'),
  };
}
// Shrinks a photo and leaves its metadata, GPS included, behind. Throws when
// that cannot be promised: the person asked for it, so nothing is sent instead.
async function optimizePhoto(file) {
  if (!el('optPhotos')?.checked) return file;
  const mime = photoMime(file);
  if (!mime) {
    if (photoUncleanable(file)) throw new Error('not sent: location cannot be removed from this photo format');
    return file;
  }
  const { tagged, animated } = await inspectPhoto(file, mime);
  // An original without metadata is safe to send as it is.
  const original = () => {
    if (tagged) throw new Error('not sent: its location data could not be removed');
    return file;
  };
  // A canvas keeps only the first frame.
  if (animated || typeof createImageBitmap !== 'function') return original();
  let bmp = null, blob = null;
  try {
    bmp = await createImageBitmap(file);
    const maxDim = Math.max(bmp.width, bmp.height);
    const scale = maxDim > 1920 ? 1920 / maxDim : 1;
    const w = Math.max(1, Math.round(bmp.width * scale));
    const h = Math.max(1, Math.round(bmp.height * scale));
    const c = document.createElement('canvas');
    c.width = w; c.height = h;
    const ctx = c.getContext('2d');
    if (ctx) {
      ctx.imageSmoothingQuality = 'high';
      ctx.drawImage(bmp, 0, 0, w, h);
      // Same format as the name says, so magic bytes never mismatch.
      blob = await new Promise(r => c.toBlob(r, mime, mime === 'image/png' ? undefined : 0.85));
    }
  } catch {
    blob = null;
  } finally {
    bmp?.close?.();
  }
  if (!blob || blob.type !== mime) return original();
  // Larger is fine when it is the price of removing the tags.
  if (blob.size >= file.size && !tagged) return file;
  const out = new File([blob], file.name, { type: mime, lastModified: file.lastModified });
  // A picked folder keeps its path in webkitRelativePath, which a new File lacks.
  const rel = file._rel || file.webkitRelativePath;
  if (rel) out._rel = rel;
  return out;
}
// What failed in this run of uploads, waiting ones included, for one Retry.
const retryGroups = [];
function offerRetry(files, dir) {
  retryGroups.push({ files, dir });
  el('retry').hidden = false;
  el('retry').onclick = () => {
    const groups = retryGroups.splice(0);
    el('retry').hidden = true;
    for (const g of groups) upload(g.files, g.dir);
  };
}
// `continuing`: a batch that waited for the one before, whose results stay.
async function runUpload(files, dir, continuing = false) {
  const prefix = dropPrefix();
  if (prefix === null) return;
  cancelled = false;
  uploadAbort = new AbortController();
  const setUploadDisabled = setUploadButtons;
  setUploadDisabled(true);
  el('transfers').hidden = el('cancel').hidden = el('progress').hidden = false;
  el('progress').value = 0;
  if (!continuing) {
    el('failures').replaceChildren();
    el('retry').hidden = true;
    el('retry').onclick = null;
    retryGroups.length = 0;
  }
  offerId = null;
  try { offerId = await offer(files); }
  catch (error) {
    if (!key) return;
    el('cancel').hidden = el('progress').hidden = true;
    el('progressLabel').textContent = cancelled ? 'Upload cancelled.' : 'Nothing was sent.';
    if (!cancelled) {
      const p = document.createElement('div');
      p.textContent = error.message;
      el('failures').append(p);
    }
    offerRetry(files, dir);
    setUploadDisabled(false);
    return;
  }
  // Photos that could not be cleaned: reported with the failed uploads.
  const refused = [], refusals = [];
  if (el('optPhotos')?.checked) {
    const isPhoto = f => photoMime(f) || photoUncleanable(f);
    const candidates = files.filter(isPhoto);
    if (candidates.length) {
      let optIdx = 0;
      const next = [];
      for (const f of files) {
        if (cancelled || !key) {
          el('cancel').hidden = el('progress').hidden = true;
          el('progressLabel').textContent = 'Upload cancelled.';
          setUploadDisabled(false);
          return;
        }
        if (isPhoto(f)) {
          optIdx++;
          el('progressLabel').textContent = `Optimizing photo ${optIdx} of ${candidates.length}…`;
          el('progress').value = optIdx / candidates.length;
          try {
            next.push(await optimizePhoto(f));
          } catch (error) {
            refused.push(f);
            refusals.push((f._rel || f.webkitRelativePath || f.name) + ' — ' + error.message);
          }
        } else {
          next.push(f);
        }
      }
      if (cancelled || !key) {
        el('cancel').hidden = el('progress').hidden = true;
        el('progressLabel').textContent = 'Upload cancelled.';
        setUploadDisabled(false);
        return;
      }
      files = next;
      el('progress').value = 0;
    }
  }
  const failed = [], errors = [], conflicts = [];
  let sent = 0;
  const targetDir = prefix ? (dir ? dir + '/' + prefix : prefix) : dir;
  const totalBytes = files.reduce((n, f) => n + f.size, 0);
  let doneBytes = 0, lastTitleAt = 0;
  // Bytes on their way, per file: several files travel at once.
  const underWay = new Map();
  // Bytes the host had already from an earlier try: they took no time now.
  const resumedFrom = new Map();
  const batchStart = performance.now();
  const updateBatchBar = () => {
    let moved = doneBytes;
    for (const n of underWay.values()) moved += n;
    const frac = totalBytes > 0
      ? Math.min(1, moved / totalBytes)
      : Math.min(1, (sent + failed.length + conflicts.length) / files.length);
    el('progress').value = frac;
    const nowMs = performance.now();
    if (frac < 1 && nowMs - lastTitleAt < 200) return;
    lastTitleAt = nowMs;
    document.title = `${Math.round(frac * 100)}% · Uploading · ${BASE_TITLE}`;
    const secs = (nowMs - batchStart) / 1000;
    let travelled = moved;
    for (const n of resumedFrom.values()) travelled -= n;
    if (secs >= 0.5 && travelled > 0) {
      const rate = travelled / secs;
      el('rate').textContent = size(rate) + '/s · ' + duration(Math.max(0, totalBytes - moved) / rate) + ' left';
    }
  };
  const smallQueue = [];
  const largeQueue = [];
  for (const file of files) {
    if (file.size < SMALL_UPLOAD_BYTES) smallQueue.push(file);
    else largeQueue.push(file);
  }
  let authFailed = false;
  // Parallel small-file uploads (up to 4 concurrent) match the server's 32 small-file slots.
  if (smallQueue.length) {
    let cursor = 0;
    // On plain-HTTP Tailscale origins, crypto.subtle is unavailable; serialize fallback through hashWorker.
    let workerChain = Promise.resolve();
    const hashSmall = async (f) => {
      if (crypto?.subtle?.digest) {
        const buf = await f.arrayBuffer();
        const sum = await crypto.subtle.digest('SHA-256', buf);
        return Array.from(new Uint8Array(sum), b => b.toString(16).padStart(2, '0')).join('');
      }
      const next = workerChain.then(() => cancelled ? null : digest(f, () => {}));
      workerChain = next.catch(() => {});
      return next;
    };
    const workers = Math.min(SMALL_UPLOAD_CONC, smallQueue.length);
    await Promise.all(Array.from({ length: workers }, async () => {
      while (!cancelled && !authFailed) {
        const idx = cursor++;
        if (idx >= smallQueue.length) break;
        const file = smallQueue[idx];
        const relName = (file._rel || file.webkitRelativePath || file.name).replace(/\\/g, '/').replace(/^\/+/, '');
        const path = targetDir ? targetDir + '/' + relName : relName;
        const doneCount = sent + failed.length + conflicts.length + 1;
        el('progressLabel').textContent = `${doneCount} of ${files.length} · ${path}`;
        try {
          const hash = await hashSmall(file);
          if (cancelled) { failed.push(file); break; }
          await sendFile(file, path, hash, () => {}, null, false);
          sent++;
          doneBytes += file.size;
          recordSent(path, file.size);
          updateBatchBar();
        } catch (error) {
          if (error.status === 401) { authFailed = true; forget(); return; }
          if (error.status === 409) conflicts.push({ file, relName, message: error.message });
          else { failed.push(file); errors.push(relName + ' — ' + error.message); }
          doneBytes += file.size;
          updateBatchBar();
        }
      }
    }));
    if (authFailed) return;
    if (cancelled) {
      for (const f of smallQueue.slice(cursor)) failed.push(f);
    }
  }
  // Large files: up to three travel at once, and the next one is checked
  // meanwhile. The checking worker reads one file at a time.
  let nextLarge = 0, checking = Promise.resolve();
  const check = (file, onProg) => {
    const turn = checking.then(() => cancelled ? null : hashFile(file, onProg));
    checking = turn.catch(() => {});
    return turn;
  };
  await Promise.all(Array.from({ length: Math.min(LARGE_UPLOAD_CONC, largeQueue.length) }, async () => {
    while (!authFailed && nextLarge < largeQueue.length) {
      const file = largeQueue[nextLarge++];
      if (cancelled) { failed.push(file); continue; }
      const relName = (file._rel || file.webkitRelativePath || file.name).replace(/\\/g, '/').replace(/^\/+/, '');
      const path = targetDir ? targetDir + '/' + relName : relName;
      const label = () => (sent + failed.length + conflicts.length + 1) + ' of ' + files.length + ' · ' + path;
      if (!underWay.size) el('progressLabel').textContent = label() + ' · checking';
      try {
        // Checking a big file over plain HTTP takes a while: show how far.
        let shown = -1;
        const hash = await check(file, frac => {
          const pct = Math.floor(frac * 100);
          if (pct === shown || underWay.size) return;
          shown = pct;
          el('progressLabel').textContent = label() + ` · checking ${pct}%`;
        });
        if (cancelled) { failed.push(file); continue; }
        el('progressLabel').textContent = label();
        await sendFile(file, path, hash, (loaded, done) => {
          if (!resumedFrom.has(file)) resumedFrom.set(file, done - loaded);
          underWay.set(file, done);
          updateBatchBar();
        }, null, false);
        sent++;
        recordSent(path, file.size);
      } catch (error) {
        if (error.status === 401) { authFailed = true; forget(); return; }
        if (error.status === 409) conflicts.push({file, relName, message: error.message});
        else { failed.push(file); errors.push(relName + ' — ' + error.message); }
      }
      underWay.delete(file);
      doneBytes += file.size;
      updateBatchBar();
    }
  }));
  active = null;
  el('rate').textContent = '';
  document.title = BASE_TITLE;
  if (!key) return;
  el('cancel').hidden = el('progress').hidden = true;
  el('progressLabel').textContent = (cancelled ? 'Cancelled. ' : '') + 'Uploaded ' + sent + ' of ' + (files.length + refused.length) + ' to ' + (listing?.drop_only ? listing.folder : '/' + targetDir);
  failed.push(...refused);
  errors.push(...refusals);
  const failBox = el('failures');
  if (!continuing) failBox.replaceChildren();
  if (errors.length) {
    const p = document.createElement('div');
    p.textContent = errors.join('\n');
    failBox.append(p);
  }
  if (refused.length) {
    const p = document.createElement('div');
    p.textContent = 'To send these photos as they are, untick the box above and retry.';
    failBox.append(p);
  }
  const conflictRows = [];
  let bulkRow = null, bulkBtn = null;
  const syncBulkBar = () => {
    if (!bulkRow || !bulkBtn) return;
    const remaining = conflictRows.filter(item => item.row.isConnected).length;
    if (remaining < 2) {
      bulkRow.remove();
      bulkRow = bulkBtn = null;
      if (!remaining && !failBox.children.length && el('retry').hidden) {
        el('progressLabel').textContent = 'All conflicts resolved.';
      }
    } else {
      bulkBtn.textContent = `Upload all ${remaining} as numbered copies`;
    }
  };
  if (conflicts.length >= 2) {
    bulkRow = document.createElement('div');
    bulkRow.className = 'conflict-bulk';
    bulkBtn = document.createElement('button');
    bulkBtn.type = 'button';
    bulkBtn.textContent = `Upload all ${conflicts.length} as numbered copies`;
    bulkBtn.onclick = async () => {
      if (uploadBusy()) return;
      bulkResolving = true;
      bulkBtn.disabled = true;
      try {
        for (const item of conflictRows.slice()) {
          if (!item.row.isConnected || !key) continue;
          await resolveConflict(item.c, item.nextName, item.row, targetDir, dir, {
            deferReload: true,
            onBump: again => { item.nextName = again; },
            onResolved: syncBulkBar,
          });
          if (cancelled) break;
        }
        syncBulkBar();
        const left = conflictRows.filter(item => item.row.isConnected).length;
        if (left > 0) {
          el('progressLabel').textContent = (cancelled ? 'Cancelled. ' : '') + left + (left === 1 ? ' conflict remaining.' : ' conflicts remaining.');
        }
        if (listing?.drop_only) draw();
        else if (current === dir && key) await load(current);
      } finally {
        bulkResolving = false;
        el('failures').querySelectorAll('button').forEach(b => b.disabled = false);
        nextUpload();
      }
    };
    bulkRow.append(bulkBtn);
    failBox.append(bulkRow);
  }
  for (const c of conflicts) {
    const row = document.createElement('div');
    row.className = 'conflict-row';
    const item = { c, nextName: numberedName(c.relName), row };
    const msg = document.createElement('span');
    msg.textContent = c.relName + ' already exists.';
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.textContent = 'Upload as ' + item.nextName.split('/').pop();
    const rowOpts = {
      onBump: again => { item.nextName = again; },
      onResolved: syncBulkBar,
    };
    btn.onclick = () => resolveConflict(c, item.nextName, row, targetDir, dir, rowOpts);
    row.append(msg, btn);
    failBox.append(row);
    conflictRows.push(item);
  }
  if (failed.length) offerRetry(failed, dir);
  if (current === dir && key) await load(current);
}
el('cancel').onclick = () => {
  cancelled = true;
  // Cancel stops what waits as well, and says so.
  const waiting = uploadQueue.splice(0).reduce((n, q) => n + q.files.length, 0);
  if (waiting) flashStatus(`Cancelled. ${waiting} waiting ${waiting === 1 ? 'file was' : 'files were'} not sent either.`, 6000);
  uploadAbort?.abort();
  stopHashing?.();
  for (const x of activeXhrs) { try { x.abort(); } catch {} }
  activeXhrs.clear();
  active?.abort();
};
async function collectDropped(items) {
  // Snapshot all entries/files synchronously before the first await so the
  // browser does not clear DataTransferItemList after the event turn ends.
  const handles = items.map(item => {
    const entry = item.webkitGetAsEntry?.();
    return entry ? { entry } : { file: item.getAsFile?.() || null };
  });
  const out = [];
  async function walk(entry, prefix) {
    if (entry.isFile) {
      const f = await new Promise((res, rej) => entry.file(res, rej));
      f._rel = prefix ? prefix + '/' + f.name : f.name;
      out.push(f);
    } else if (entry.isDirectory) {
      const reader = entry.createReader();
      let batch;
      do {
        batch = await new Promise((res, rej) => reader.readEntries(res, rej));
        for (const child of batch) await walk(child, prefix ? prefix + '/' + entry.name : entry.name);
      } while (batch.length);
    }
  }
  for (const h of handles) {
    if (h.entry) await walk(h.entry, '');
    else if (h.file) out.push(h.file);
  }
  return out;
}
document.ondragover = event => {
  event.preventDefault();
  if (listing?.write) {
    el('drop').classList.add('active');
    if (el('dropOverlay')) {
      el('dropTarget').textContent = (uploadBusy() ? 'Sent after the upload in progress, into /' : 'Uploading into /')
        + (current || (listing.folder || ''));
      el('dropOverlay').hidden = false;
    }
  }
};
document.ondragleave = event => {
  if (!event.relatedTarget) {
    el('drop').classList.remove('active');
    if (el('dropOverlay')) el('dropOverlay').hidden = true;
  }
};
document.ondrop = async event => {
  event.preventDefault();
  el('drop').classList.remove('active');
  if (el('dropOverlay')) el('dropOverlay').hidden = true;
  try {
    const items = event.dataTransfer.items ? Array.from(event.dataTransfer.items) : [];
    const files = items.length ? await collectDropped(items) : Array.from(event.dataTransfer.files);
    upload(files, current);
  } catch (e) {
    flashStatus('Could not read dropped files: ' + (e?.message || e), 5000);
  }
};
// Keyboard shortcuts: / focuses search, Backspace goes up, Left/Right steps preview, Space plays/pauses, Esc closes.
addEventListener('keydown', event => {
  if (el('browser').hidden) return;
  if (el('previewModal')?.open) {
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'f') {
      const bar = el('previewBody')?.querySelector('.find-bar');
      if (bar) {
        event.preventDefault();
        if (bar.hidden) {
          el('previewBody')?.querySelector('.preview-meta-actions button.active')?.click();
        }
        bar.querySelector('input')?.focus();
        bar.querySelector('input')?.select();
        return;
      }
    }
    const focused = document.activeElement?.tagName;
    const inField = focused === 'INPUT' || focused === 'TEXTAREA' || focused === 'SELECT';
    // A player's own controls seek with the arrows.
    const onMedia = focused === 'AUDIO' || focused === 'VIDEO';
    if (!inField && !onMedia && event.key === 'ArrowLeft') { event.preventDefault(); stepPreview(-1); return; }
    if (!inField && !onMedia && event.key === 'ArrowRight') { event.preventDefault(); stepPreview(1); return; }
    if (!inField && (event.key === 'r' || event.key === 'R')) {
      const rb = el('previewBody')?.querySelector('[data-rotate-btn]');
      if (rb) { event.preventDefault(); rb.click(); return; }
    }
    if (!inField && (event.key === '+' || event.key === '=' || event.key === '-' || event.key === '0')) {
      const im = el('previewBody')?.querySelector('img');
      if (im) {
        event.preventDefault();
        im.classList.toggle('zoomed', event.key === '+' || event.key === '=');
        return;
      }
    }
    if (event.key === ' ') {
      if (focused === 'BUTTON' || focused === 'A' || inField) return;
      const m = el('previewBody')?.querySelector('audio,video');
      if (m) { event.preventDefault(); m.paused ? m.play().catch(() => {}) : m.pause(); return; }
    }
    if (event.key === 'Escape') { closePreview(); return; }
    return;
  }
  if (el('noteModal')?.open || el('voiceModal')?.open) return;
  const tag = document.activeElement?.tagName;
  const typing = tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT';
  if (event.key === '/' && !typing && !listing?.drop_only) {
    event.preventDefault();
    el('filter').focus();
  } else if ((event.key === 'j' || event.key === 'k') && !typing && !listing?.drop_only) {
    const items = el('rows')?.querySelectorAll('.item');
    if (!items?.length) return;
    event.preventDefault();
    if (kbIdx >= 0 && items[kbIdx]) items[kbIdx].classList.remove('kb-focus');
    kbIdx = event.key === 'j'
      ? Math.min(items.length - 1, kbIdx + 1)
      : Math.max(0, kbIdx <= 0 ? 0 : kbIdx - 1);
    items[kbIdx].classList.add('kb-focus');
    items[kbIdx].querySelector('.row')?.focus();
    items[kbIdx].scrollIntoView({ block: 'nearest' });
  } else if (event.key === 'Enter' && !typing && kbIdx >= 0 && !listing?.drop_only) {
    const items = Array.from(el('rows')?.querySelectorAll('.item') || []);
    const node = items[kbIdx];
    const activeEl = document.activeElement;
    // On another button of the row (ZIP, Download), Enter is that button's.
    const row = node?.querySelector('.row');
    if (node && (activeEl === document.body || activeEl === node || activeEl === row)) {
      event.preventDefault();
      row?.click();
    }
  } else if (event.key === '?' && !typing) {
    event.preventDefault();
    if (el('helpModal') && !el('helpModal').open) el('helpModal').showModal();
  } else if (event.key === 'Backspace' && !typing && current) {
    event.preventDefault();
    const parts = current.split('/');
    parts.pop();
    browse(parts.join('/'));
  } else if (event.key === 'Escape') {
    if (el('helpModal')?.open) el('helpModal').close();
    else if (el('noteModal')?.open) el('noteModal').close();
    else if (picked.size) clearSelection();
  }
});
if (el('helpBtn') && el('helpModal')) {
  el('helpBtn').onclick = () => { if (!el('helpModal').open) el('helpModal').showModal(); };
  el('helpClose').onclick = () => el('helpModal').close();
  el('helpModal').addEventListener('click', e => { if (e.target === el('helpModal')) el('helpModal').close(); });
}

// Lock the share tab automatically after 30 minutes of wall-clock inactivity
// (paused while uploads are actively running or audio/video is playing).
const IDLE_MS = 30 * 60 * 1000;
let idleTimer = null, lastActivity = Date.now();
function isSessionBusy() {
  // Checking a big file sends nothing yet, and what waits is not sent at all.
  if (activeXhrs.size > 0 || uploadBusy() || uploadQueue.length) return true;
  const mini = el('miniAudio');
  if (mini && !mini.paused && !mini.ended) return true;
  const media = el('previewBody')?.querySelector('audio,video');
  return !!(media && !media.paused && !media.ended);
}
function lockIfIdle() {
  if (!key) return false;
  if (isSessionBusy()) {
    lastActivity = Date.now();
    clearTimeout(idleTimer);
    idleTimer = setTimeout(lockIfIdle, IDLE_MS);
    return false;
  }
  if (Date.now() - lastActivity >= IDLE_MS) {
    forget();
    el('error').textContent = 'Session locked after 30 minutes of inactivity.';
    return true;
  }
  return false;
}
function bumpIdle() {
  if (lockIfIdle()) return;
  lastActivity = Date.now();
  clearTimeout(idleTimer);
  if (key) idleTimer = setTimeout(lockIfIdle, IDLE_MS);
}
for (const ev of ['pointerdown', 'keydown']) addEventListener(ev, bumpIdle, {passive: true});
// Reading by scrolling counts too, checked a few times a minute at most.
const bumpIdleSoftly = () => { if (Date.now() - lastActivity > 15000) bumpIdle(); };
for (const ev of ['wheel', 'scroll', 'touchmove']) addEventListener(ev, bumpIdleSoftly, {passive: true, capture: true});
document.addEventListener('visibilitychange', () => {
  if (!document.hidden) {
    if (!lockIfIdle() && dirtyWhileHidden && key) {
      dirtyWhileHidden = false;
      load(current, true);
    }
  }
});

if (key) { bumpIdle(); load(folderFromAddress(), false, viewFromAddress()); }
