const api = '/api/themes';
const byId = id => document.getElementById(id);
const slugPattern = /^[a-z0-9]+(?:-[a-z0-9]+)*$/;
const sizeLimit = 2 * 1024 * 1024;

async function request(path, payload) {
  const options = payload ? {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(payload)
  } : { cache: 'no-store' };
  const response = await fetch(path, options);
  const data = await response.json().catch(() => null);
  if (!response.ok || !data) throw new Error(data?.error || 'Registry unavailable. Please try again.');
  return data;
}

async function run(button, status, task) {
  button.disabled = true;
  status.textContent = 'Working…';
  try {
    status.textContent = await task();
  } catch (error) {
    status.textContent = error.message || 'Request failed. Please try again.';
  } finally {
    button.disabled = false;
  }
}

function themeRow({slug, name, version}) {
  const row = document.createElement('li');
  const info = document.createElement('div');
  const title = document.createElement('h3');
  title.textContent = name;
  const detail = document.createElement('small');
  detail.textContent = slug + ' · v' + version;
  info.append(title, detail);
  const actions = document.createElement('div');
  const status = document.createElement('p');
  status.setAttribute('role', 'status');
  function action(label, task, confirmText) {
    const button = document.createElement('button');
    button.className = 'btn';
    button.textContent = label;
    button.setAttribute('aria-label', label + ' ' + name);
    button.onclick = () => {
      if (!confirmText || confirm(confirmText)) run(button, status, task);
    };
    actions.append(button);
  }
  action('Download', async () => {
    const bundle = await request(api + '?slug=' + encodeURIComponent(slug));
    if (!Array.isArray(bundle.files)) throw new Error('The registry returned an invalid theme file.');
    const url = URL.createObjectURL(new Blob([JSON.stringify({files: bundle.files})], {type: 'application/json'}));
    const link = document.createElement('a');
    link.href = url;
    link.download = slug + '.feathertheme';
    link.click();
    setTimeout(() => URL.revokeObjectURL(url), 30000);
    return 'Download started. In Feather, open Settings → Themes → Import .feathertheme.';
  });
  action('Report', async () => {
    await request(api, {action: 'report', slug, version});
    return 'Report submitted.';
  }, 'Report ' + name + ' v' + version + ' for review?');
  row.append(info, actions, status);
  return row;
}

let nextCursor;
let catalogRequest = 0;

async function loadThemes(after) {
  const current = ++catalogRequest;
  const more = byId('more');
  const list = byId('themes');
  const status = byId(after ? 'more-status' : 'catalog-status');
  if (!after) {
    nextCursor = undefined;
    more.hidden = true;
    byId('more-status').textContent = '';
    list.replaceChildren();
  }
  more.disabled = true;
  byId('refresh').disabled = !after;
  status.textContent = 'Loading themes…';
  try {
    const {themes, nextCursor: cursor} = await request(after ? api + '?after=' + encodeURIComponent(after) : api);
    if (current !== catalogRequest) return;
    if (!Array.isArray(themes)) throw new Error('Unable to read the directory.');
    const rows = themes.map(theme => {
      if (!slugPattern.test(theme.slug) || theme.slug.length > 64 || !Number.isSafeInteger(theme.version) || theme.version < 1)
        throw new Error('Invalid theme listing.');
      return themeRow(theme);
    });
    list.append(...rows);
    nextCursor = cursor;
    more.hidden = !cursor;
    status.textContent = after ? list.children.length + ' themes shown.' : rows.length ? '' : 'No themes published yet.';
  } catch (error) {
    if (current === catalogRequest) status.textContent = error.message + (after ? ' Select Load more themes to retry.' : ' Select Refresh to retry.');
  } finally {
    if (current === catalogRequest) {
      byId('refresh').disabled = false;
      more.disabled = false;
    }
  }
}

const refresh = () => loadThemes();
byId('more').onclick = () => loadThemes(nextCursor);

async function makeBundle(selected) {
  const files = Array.from(selected);
  if (files.length > 40 || files.reduce((sum, f) => sum + f.size, 0) > sizeLimit)
    throw new Error('Choose up to 40 files totaling 2 MiB or less.');
  const manifest = files.find(f => f.name === 'theme.toml');
  if (!manifest || manifest.size > 256 * 1024) throw new Error('Include theme.toml (up to 256 KiB).');
  const names = new Set();
  for (const {name} of files) {
    if (/^persona-(lobby|hover|activate|back)\./i.test(name))
      throw new Error('Remove private Persona music and sound overrides before publishing.');
    if (!/^[a-z0-9][a-z0-9._-]{0,127}$/i.test(name) || /^(con|prn|aux|nul|com[1-9]|lpt[1-9])\./i.test(name)
        || (name !== 'theme.toml' && !/\.(png|jpe?g|mp3|ogg|flac|wav)$/i.test(name)))
      throw new Error('Unsupported filename: ' + name);
    if (names.has(name.toLowerCase())) throw new Error('Duplicate filename: ' + name);
    names.add(name.toLowerCase());
  }
  return {files: await Promise.all(files.map(async file => {
    const bytes = new Uint8Array(await file.arrayBuffer());
    let binary = '';
    for (let i = 0; i < bytes.length; i += 8192)
      binary += String.fromCharCode(...bytes.subarray(i, i + 8192));
    return {name: file.name, data: btoa(binary)};
  }))};
}

byId('refresh').onclick = refresh;
byId('upload').onsubmit = event => {
  event.preventDefault();
  const form = event.currentTarget;
  const fields = form.elements;
  run(form.querySelector('button'), form.querySelector('[role=status]'), async () => {
    const slug = fields.slug.value;
    const token = fields.token.value.trim();
    const bundle = await makeBundle(fields.files.files);
    const result = await request(api, {action: 'publish', slug, bundle, rights: fields.rights.checked, ...(token && {token})});
    if (result.token) {
      byId('issued-token').value = result.token;
      byId('receipt').hidden = false;
      byId('receipt').querySelector('label').firstChild.textContent = 'Save the private edit token for ' + slug + ' to update or remove it. ';
    }
    form.reset();
    await refresh();
    return 'Published ' + slug + ' · v' + result.version + '.';
  });
};
byId('removal').onsubmit = event => {
  event.preventDefault();
  const form = event.currentTarget;
  const slug = form.elements.slug.value;
  const version = form.elements.version.valueAsNumber;
  const reviewed = Number.isNaN(version) ? '' : ' v' + version;
  if (!confirm('Remove ' + slug + reviewed + ' from the directory?')) return;
  run(form.querySelector('button'), form.querySelector('[role=status]'), async () => {
    const payload = {action: 'remove', slug, token: form.elements.token.value.trim()};
    if (reviewed) payload.version = version;
    await request(api, payload);
    form.reset();
    await refresh();
    return 'Removed ' + slug + '.';
  });
};
byId('upload').querySelector('button[type=submit]').disabled = false;
byId('removal').querySelector('button[type=submit]').disabled = false;
refresh();
