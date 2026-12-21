'use strict';
const el = id => document.getElementById(id);
let key = '', current = '', request = 0;
document.querySelectorAll('.host').forEach(node => node.textContent = location.host);

function icon(id) {
  const svg = document.createElementNS('http://www.w3.org/2000/svg','svg');
  svg.setAttribute('class','icon');
  const use = document.createElementNS(svg.namespaceURI,'use');
  use.setAttribute('href','#' + id);
  svg.append(use);
  return svg;
}

async function api(url, body) {
  const res = await fetch(url, {
    method: body ? 'PUT' : 'GET', body,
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
  const rows = el('rows');
  rows.replaceChildren();
  for (const file of data.entries) {
    const row = document.createElement('button');
    row.className = 'row';
    const label = document.createElement('span');
    label.textContent = file.path.split('/').pop();
    row.append(icon(file.dir ? 'folder' : 'file'),label);
    if (!file.dir) {
      const bytes = document.createElement('span');
      bytes.textContent = size(file.size);
      row.append(bytes);
    }
    row.title = file.dir ? 'Open folder' : 'Download file';
    row.append(icon(file.dir ? 'arrow' : 'down'));
    row.onclick = () => file.dir ? browse(file.path) : download(file.path);
    rows.append(row);
  }
  const n = data.entries.length;
  if (!n) {
    const empty = document.createElement('p');
    empty.textContent = 'No files to show in this folder.';
    rows.append(empty);
  }
  el('count').textContent = n + (n === 1 ? ' item' : ' items') +
    (data.skipped ? ' · ' + data.skipped + ' hidden or unsupported' : '');
}

async function browse(path) {
  const seq = ++request;
  try {
    const data = await (await api('/list?' + new URLSearchParams({path}))).json();
    if (seq !== request) return;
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
el('picker').onchange = async event => {
  const selected = Array.from(event.target.files);
  event.target.value = '';
  const dir = current;
  const failed = [];
  el('upload').disabled = true;
  for (const file of selected) {
    el('status').textContent = 'Uploading ' + file.name + '…';
    const path = dir ? dir + '/' + file.name : file.name;
    try { await api('/file?' + new URLSearchParams({path}), file); }
    catch (error) { failed.push(file.name + ' — ' + error.message); }
  }
  el('upload').disabled = false;
  await browse(current);
  el('status').textContent = 'Uploaded ' + (selected.length - failed.length) + ' of ' + selected.length + '. ' + failed.join(' · ');
};
