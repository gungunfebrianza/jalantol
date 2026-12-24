'use strict';
const el = id => document.getElementById(id);
let key = '', current = '', request = 0;
let listing, page = 0, sorted = [];
const perPage = 100;
const names = new Intl.Collator(undefined, {numeric:true, sensitivity:'base'});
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
  const res = await fetch(url, {
    headers: {Authorization: 'Bearer ' + key},
    redirect: 'error'
  });
  if (!res.ok) throw new Error(await res.text() || 'Connection failed');
  return res;
}

function download(path) {
  const form = el('save');
  form.elements.key.value = key;
  form.elements.path.value = path;
  form.submit();
  form.reset();
}

function size(n) {
  let i = 0;
  while (n >= 1024 && i < 5) { n /= 1024; i++; }
  return n.toFixed(i ? 1 : 0) + ' ' + ['B','KB','MB','GB','TB','PB'][i];
}

function render(data) {
  listing = data;
  el('drop').hidden = !data.write;
  el('title').textContent = data.folder || 'Shared files';
  el('mode').textContent = data.write ? 'Read & write' : 'Read only';
  el('upload').hidden = !data.write;
  const nav = el('crumbs');
  nav.replaceChildren();
  const parts = current ? current.split('/') : [];
  ['Home', ...parts].forEach((part, index) => {
    const button = document.createElement('button');
    button.textContent = part;
    button.onclick = () => browse(parts.slice(0,index).join('/'));
    if (index) nav.append(' / ');
    nav.append(button);
  });
  sortFiles();
}

function sortFiles() {
  const field = el('sort').value;
  sorted = listing.entries.slice().sort((a,b) => Number(b.dir) - Number(a.dir) ||
    (field === 'name' || (field === 'size' && a.dir) ? 0 : (b[field] || 0) - (a[field] || 0)) ||
    names.compare(a.path,b.path));
  draw();
}

function draw() {
  const term = el('filter').value.trim().toLowerCase();
  const results = term ? sorted.filter(f => f.path.split('/').pop().toLowerCase().includes(term)) : sorted;
  const n = results.length;
  page = Math.max(0,Math.min(page,Math.ceil(n/perPage)-1));
  const start = page * perPage;
  const rows = document.createDocumentFragment();
  for (const file of results.slice(start,start+perPage)) {
    const row = document.createElement('button');
    row.className = 'row';
    const label = document.createElement('span');
    label.textContent = file.path.split('/').pop();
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
    row.title = file.dir ? 'Open folder' : 'Download file';
    row.append(icon(file.dir ? 'arrow' : 'down'));
    row.onclick = () => file.dir ? browse(file.path) : download(file.path);
    rows.append(row);
  }
  if (!n) {
    const empty = document.createElement('p');
    empty.textContent = term ? 'No matches in this folder.' : 'No files to show in this folder.';
    rows.append(empty);
  }
  el('rows').replaceChildren(rows);
  el('pages').hidden = n <= perPage;
  el('previous').disabled = page === 0;
  el('next').disabled = start + perPage >= n;
  const range = n > perPage ? (start+1) + '–' + Math.min(n,start+perPage) + ' of ' : '';
  el('count').textContent = range + n + (n === 1 ? ' item' : ' items') +
    (listing.skipped ? ' · ' + listing.skipped + ' hidden or unsupported' : '') +
    (listing.unreadable?.length ? ' · ' + listing.unreadable.length + ' unreadable' : '');
}
el('filter').oninput = () => { page=0; draw(); };
el('sort').onchange = () => { page=0; sortFiles(); };
el('next').onclick = () => { page++; draw(); el('filter').scrollIntoView(); };
el('previous').onclick = () => { page--; draw(); el('filter').scrollIntoView(); };

async function browse(path) {
  const seq = ++request;
  el('status').textContent = 'Loading folder…';
  try {
    const data = await (await api('/list?' + new URLSearchParams({path}))).json();
    if (seq !== request) return;
    if (current !== path) { page = 0; el('filter').value = ''; }
    current = path;
    render(data);
    el('gate').hidden = true;
    el('key').value = '';
    el('browser').hidden = el('leave').hidden = false;
    el('status').textContent = '';
  } catch (error) {
    if (seq === request) el(el('gate').hidden ? 'status' : 'error').textContent = error.message;
  }
}

el('connect').onsubmit = async event => {
  event.preventDefault();
  key = el('key').value.trim();
  el('error').textContent = '';
  await browse('');
};
el('leave').onclick = () => location.reload();
el('reload').onclick = () => browse(current);
el('upload').onclick = () => el('picker').click();
el('picker').onchange = event => {
  const selected = Array.from(event.target.files);
  event.target.value = '';
  upload(selected, current);
};

// The host verifies uploads against this hash. WebCrypto cannot hash a stream,
// so large files (and pages outside a secure context) are sent without one.
const hashLimit = 256 * 1024 * 1024;
async function digest(file) {
  if (!globalThis.crypto?.subtle || file.size > hashLimit) return null;
  try {
    const bytes = new Uint8Array(await crypto.subtle.digest('SHA-256', await file.arrayBuffer()));
    return Array.from(bytes, b => b.toString(16).padStart(2, '0')).join('');
  } catch { return null; }
}

let active = null, cancelled = false;
const pause = ms => new Promise(done => setTimeout(done, ms));
function sendFile(file, path, hash) {
  return new Promise((resolve, reject) => {
    const xhr = active = new XMLHttpRequest();
    const query = hash ? {path, hash} : {path};
    xhr.open('PUT','/file?' + new URLSearchParams(query));
    xhr.setRequestHeader('Authorization','Bearer ' + key);
    xhr.upload.onprogress = e => { if (e.lengthComputable && e.total) el('progress').value = e.loaded/e.total; };
    xhr.onload = () => {
      if (xhr.status === 201) return resolve();
      const error = new Error(xhr.responseText || 'Upload failed');
      error.retry = [423, 429, 503].includes(xhr.status);
      reject(error);
    };
    xhr.onerror = () => reject(new Error('Connection lost'));
    xhr.onabort = () => reject(new Error('Cancelled'));
    xhr.send(file);
  });
}

async function upload(files, dir) {
  if (!files.length || !listing?.write || el('upload').disabled) return;
  const failed = [], errors = [];
  let sent = 0;
  cancelled = false;
  el('upload').disabled = true;
  el('transfers').hidden = el('cancel').hidden = el('progress').hidden = false;
  el('failures').textContent = '';
  el('retry').hidden = true;
  el('retry').onclick = null;
  for (const file of files) {
    if (cancelled) { failed.push(file); continue; }
    const path = dir ? dir + '/' + file.name : file.name;
    const label = (sent + failed.length + 1) + ' of ' + files.length + ' · ' + path;
    el('progressLabel').textContent = label + ' · checking';
    el('progress').value = 0;
    const hash = await digest(file);
    el('progressLabel').textContent = label;
    try {
      // The host may be busy with other uploads; wait a little and try again.
      for (let attempt = 0; ; attempt++) {
        try { await sendFile(file,path,hash); break; }
        catch (error) {
          if (!error.retry || attempt >= 3 || cancelled) throw error;
          await pause(1000 * 2 ** attempt);
        }
      }
      sent++;
    }
    catch (error) { failed.push(file); errors.push(file.name + ' — ' + error.message); }
    finally { active = null; }
  }
  el('cancel').hidden = el('progress').hidden = true;
  el('progressLabel').textContent = (cancelled ? 'Cancelled. ' : '') + 'Uploaded ' + sent + ' of ' + files.length + ' to /' + dir;
  el('failures').textContent = errors.join('\n');
  if (failed.length) {
    el('retry').hidden = false;
    el('retry').onclick = () => upload(failed,dir);
  }
  el('upload').disabled = false;
  if (current === dir) await browse(current);
}
el('cancel').onclick = () => { cancelled = true; active?.abort(); };
document.ondragover = event => {
  event.preventDefault();
  if (listing?.write && !el('upload').disabled) el('drop').classList.add('active');
};
document.ondragleave = event => { if (!event.relatedTarget) el('drop').classList.remove('active'); };
document.ondrop = event => {
  event.preventDefault();
  el('drop').classList.remove('active');
  upload(Array.from(event.dataTransfer.files), current);
};
