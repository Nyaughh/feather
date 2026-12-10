import assert from 'node:assert/strict';
import { randomBytes } from 'node:crypto';
import { execFileSync, spawn } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join, resolve, dirname } from 'node:path';
import test from 'node:test';
import pg from 'pg';
import sharp from 'sharp';
import { validateBundle } from '../registry/validate.js';

const file = (name, bytes) => ({ name, data: Buffer.from(bytes).toString('base64') });
const theme = 'name="Cloud"\n[dark]\npanel="#123"\ntext="#fff"\n';
const bundle = (manifest = theme, ...assets) => ({ files: [file('theme.toml', manifest), ...assets] });
const cue = readFileSync(new URL('../assets/themes/persona/hover.wav', import.meta.url));
function run(command, args, stdio = ['ignore', 'pipe', 'pipe']) {
  return execFileSync(command, args, { windowsHide: true, stdio, timeout: 60_000 });
}

test('bundle validation uses the manifest and inspects every referenced media format', async t => {
  const root = mkdtempSync(join(tmpdir(), 'feather-audio-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const src = join(root, 'tone.wav');
  writeFileSync(src, cue);
  for (const ext of ['wav', 'ogg', 'mp3', 'flac']) {
    const target = join(root, 'tone.' + ext);
    if (ext !== 'wav') run('ffmpeg', ['-v', 'error', '-i', src, target]);
    await validateBundle(bundle(theme + '\n[sound]\nfile="tone.' + ext + '"', file('tone.' + ext, readFileSync(target))));
  }
  for (const format of ['png', 'jpeg']) {
    const img = await sharp({ create: { width: 2, height: 3, channels: 3, background: 'green' } })[format]().toBuffer();
    const name = 'sky.' + format;
    await validateBundle(bundle(theme + '\n[background]\nimage="' + name + '"', file(name, img)));
  }
  const opus = join(root, 'opus.ogg');
  run('ffmpeg', ['-v', 'error', '-i', src, '-c:a', 'libopus', opus]);
  const invalid = [
    bundle('name="Cloud"'), bundle('name=\n'), bundle(theme.replace('#123', 'bad')),
    bundle(theme + '[background]\ntype="image"'), bundle(theme + '[panels]\nopacity="0.5"'),
    bundle(theme, file('private.mp3', cue)), bundle(theme, file('../x.wav', cue)),
    bundle(theme, file('x.js', 'code')), bundle(theme + '[interaction]\nhover="cue.wav"', file('cue.wav', 'fake')),
    bundle(theme + '[sound]\nfile="persona-lobby.mp3"', file('persona-lobby.mp3', cue)),
    bundle(theme + '[sound]\nfile="opus.ogg"', file('opus.ogg', readFileSync(opus))),
    bundle(theme + '[sound]\nfile="tone.mp3"', file('tone.mp3', cue)),
    bundle(theme + '[character]\nimage="c.png"', file('c.png', '<svg/>')),
    bundle(theme + '[background]\ntype="water"\nimage="x.png"', file('x.png', 'ignored')),
    bundle(theme, file('aux.wav', cue)), bundle(theme, file('x.wav', cue), file('X.wav', cue)),
    bundle(theme, file('x.wav', Buffer.alloc(2 ** 21))), bundle('#'.repeat(262145)),
    { files: Array(41).fill(file('theme.toml', theme)) }, { files: [{ name: 'theme.toml', data: 'abc$' }] }
  ];
  for (const bad of invalid) await assert.rejects(validateBundle(bad), { status: 400 });
});

async function listen(handler) {
  const server = createServer(handler);
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  return server;
}

async function freePort() {
  const bind = await listen();
  const port = bind.address().port;
  await new Promise(done => bind.close(done));
  return port;
}

test('HTTP handler against an isolated PostgreSQL cluster', async t => {
  const root = mkdtempSync(join(tmpdir(), 'feather-registry-'));
  const data = join(root, 'pgdata');
  const bin = process.env.PG_BIN || (process.platform === 'win32' ? 'C:/Program Files/PostgreSQL/16/bin' : '');
  const command = name => bin ? join(bin, name + (process.platform === 'win32' ? '.exe' : '')) : name;
  const port = await freePort();
  let proxy;
  const password = randomBytes(24).toString('hex');
  const pwfile = join(root, 'pwfile');
  writeFileSync(pwfile, password + '\n', { mode: 0o600 });
  t.after(() => {
    if (proxy) proxy.kill('SIGQUIT');
    if (existsSync(join(data, 'postmaster.pid'))) run(command('pg_ctl'), ['stop', '-D', data, '-m', 'fast', '-w']);
    if (dirname(resolve(root)) === resolve(tmpdir())) rmSync(root, { recursive: true, force: true });
  });
  run(command('initdb'), ['-D', data, '-U', 'registry', '-A', 'scram-sha-256', '--pwfile', pwfile, '--encoding=UTF8', '--no-locale']);
  run(command('pg_ctl'), ['start', '-D', data, '-l', join(root, 'postgres.log'), '-o',
    '-h 127.0.0.1 -p ' + port + (process.platform === 'win32' ? '' : ' -k "' + root + '"'), '-w'], 'ignore');
  let clientPort = port;
  if (process.env.PGBOUNCER_BIN) {
    clientPort = await freePort();
    const config = join(root, 'pgbouncer.ini');
    const users = join(root, 'users.txt');
    writeFileSync(users, '"registry" "' + password + '"\n', { mode: 0o600 });
    writeFileSync(config, [
      '[databases]', 'postgres = host=127.0.0.1 port=' + port + ' dbname=postgres',
      '[pgbouncer]', 'pool_mode = transaction', 'default_pool_size = 2', 'listen_addr = 127.0.0.1',
      'listen_port = ' + clientPort, 'auth_type = scram-sha-256', 'auth_file = ' + users,
      'unix_socket_dir = ' + root
    ].join('\n') + '\n');
    proxy = spawn(process.env.PGBOUNCER_BIN, [config], { windowsHide: true, stdio: ['ignore', 'ignore', 'pipe'] });
    await new Promise((ready, reject) => {
      const timer = setTimeout(() => reject(new Error('PgBouncer startup timed out.')), 10_000);
      let log = '';
      proxy.stderr.on('data', chunk => {
        log = (log + chunk).slice(-1024);
        if (log.includes('process up:')) { clearTimeout(timer); ready(); }
      });
      proxy.once('error', err => { clearTimeout(timer); reject(err); });
      proxy.once('exit', code => { clearTimeout(timer); reject(new Error('PgBouncer exited with status ' + code)); });
    });
  }
  const url = 'postgresql://registry:' + password + '@127.0.0.1:' + clientPort + '/postgres';
  const original = Object.fromEntries(['DATABASE_URL','REGISTRY_ADMIN_TOKEN','VERCEL'].map(k => [k, process.env[k]]));
  t.after(() => {
    for (const [k, v] of Object.entries(original)) {
      if (v === undefined) delete process.env[k];
      else process.env[k] = v;
    }
  });
  delete process.env.DATABASE_URL;
  process.env.REGISTRY_ADMIN_TOKEN = randomBytes(32).toString('hex');
  process.env.VERCEL = '1';
  async function instance(id) {
    const handler = (await import('../api/themes.js?instance=' + id)).default;
    const server = await listen(handler);
    t.after(() => server.close());
    return async (body, suffix = '', ip = '127.0.0.1') => {
      const resp = await fetch('http://127.0.0.1:' + server.address().port + '/api/themes' + suffix,
        body === undefined ? {} : { method: 'POST', headers: { 'content-type': 'application/json',
          'x-vercel-forwarded-for': ip }, body: JSON.stringify(body) });
      return { status: resp.status, ...await resp.json() };
    };
  }
  const offline = await instance('offline');
  assert.equal((await offline()).status, 503);
  process.env.DATABASE_URL = 'postgresql://registry@127.0.0.1:1/postgres';
  assert.equal((await offline()).status, 503);
  process.env.DATABASE_URL = url;
  const [a, b] = await Promise.all([instance(1), instance(2)]);
  assert.deepEqual(await Promise.all([a(), b()]), Array(2).fill({ status: 200, themes: [] }));
  const slug = 'cloud';
  const exts = ['flac', 'mp3', 'ogg'];
  const wavPath = join(root, 'tone.wav');
  writeFileSync(wavPath, cue);
  const soundFiles = exts.map(ext => {
    const target = join(root, 'tone.' + ext);
    run('ffmpeg', ['-v', 'error', '-i', wavPath, target]);
    return file('tone.' + ext, readFileSync(target));
  });
  const first = bundle(theme + '[sound]\nfile="tone.ogg"\n[interaction]\nhover="tone.wav"\nactivate="tone.mp3"\nback="tone.flac"',
    ...soundFiles, file('tone.wav', cue));
  const body = { slug, action: 'publish', rights: true, bundle: first };
  assert.equal((await a({ ...body, rights: false })).status, 400);
  assert.equal((await a({ ...body, slug: '../cloud' })).status, 400);
  // Valid stereo silence, small on disk but 134,400,000 interleaved samples.
  const longFlac = join(root, 'long.flac');
  run('ffmpeg', ['-v', 'error', '-f', 'lavfi', '-i', 'anullsrc=r=48000:cl=stereo',
    '-t', '1400', '-compression_level', '5', longFlac]);
  const longBytes = readFileSync(longFlac);
  assert.ok(longBytes.length < 2 ** 21 - 1024);
  const oversizedAudio = await a({ ...body, bundle: bundle(theme + '[sound]\nfile="long.flac"', file('long.flac', longBytes)) });
  assert.equal(oversizedAudio.status, 400);
  assert.match(oversizedAudio.error, /samples/);
  const attempts = await Promise.all([a(body), b(body)]);
  assert.deepEqual(attempts.map(x => x.status).sort(), [201, 409]);
  const token = attempts.find(x => x.status === 201).token;
  assert.ok(token.length >= 40);
  const downloaded = await a(undefined, '?slug=cloud');
  assert.equal(downloaded.status, 200);
  assert.deepEqual(downloaded.files, first.files.toSorted((x, y) => x.name.localeCompare(y.name)));
  assert.deepEqual(await b(), { status: 200, themes: [{ name: 'Cloud', slug, version: 1 }] });
  assert.equal((await a({ ...body, token: process.env.REGISTRY_ADMIN_TOKEN })).status, 403);
  const update = { ...body, bundle: bundle(), token };
  const updated = await Promise.all([a(update), b(update)]);
  assert.deepEqual(updated.map(x => x.version).sort(), [2, 3]);
  assert.ok(updated.every(x => !x.token));
  assert.deepEqual(await a(undefined, '?slug=cloud'), { status: 200, ...bundle() });
  assert.equal((await b({ action: 'report', slug })).status, 400);
  assert.equal((await b({ action: 'report', slug, version: 1 })).status, 409);
  assert.equal((await b({ action: 'report', slug, version: 3 })).reported, true);
  assert.equal((await a({ action: 'remove', slug, token: 'bad' })).status, 403);
  const sql = new pg.Client({ connectionString: url });
  await sql.connect();
  try {
    assert.deepEqual((await sql.query('SELECT version, reports::int FROM feather_theme_reports')).rows, [{ version: 3, reports: 1 }]);
    assert.equal((await sql.query('SELECT octet_length(edit_hash) AS n FROM feather_themes')).rows[0].n, 32);
  } finally { await sql.end(); }
  const moderation = { action: 'remove', slug, token: process.env.REGISTRY_ADMIN_TOKEN };
  assert.equal((await a(moderation)).status, 400);
  assert.equal((await a({ ...moderation, version: 2 })).status, 409);
  assert.equal((await a({ ...moderation, version: 3 })).removed, true);
  assert.equal((await a(undefined, '?slug=cloud')).status, 404);
  assert.deepEqual(await b(), { status: 200, themes: [] });
  assert.equal((await a(body)).status, 409);
  const owner = await a({ ...body, slug: 'mist' });
  assert.equal((await b({ action: 'remove', slug: 'mist', token: owner.token, version: 2 })).status, 409);
  assert.equal((await b({ action: 'remove', slug: 'mist', token: owner.token })).removed, true);
  const burst = await Promise.all(Array.from({ length: 31 }, (_, i) =>
    (i % 2 ? a : b)({ action: 'report', slug: 'missing' }, '', '192.0.2.4')));
  assert.equal(burst.filter(x => x.status === 404).length, 30);
  assert.equal(burst.filter(x => x.status === 429).length, 1);
  assert.equal((await a({ action: 'report', slug: 'missing' }, '', '192.0.2.5')).status, 404);

  const seed = new pg.Client({ connectionString: url });
  await seed.connect();
  try {
    await seed.query(`INSERT INTO feather_themes (slug, name, version, rights_acknowledged_at)
      SELECT 'theme-' || lpad(i::text, 3, '0'), 'Theme ' || i, 1, now() FROM generate_series(1, 205) i`);
  } finally { await seed.end(); }
  const pages = [];
  let after = '';
  do {
    const page = await a(undefined, after ? '?after=' + after : '');
    assert.equal(page.status, 200);
    pages.push(page.themes.map(t => t.slug));
    after = page.nextCursor;
    if (after) assert.equal(after, pages.at(-1).at(-1));
  } while (after && pages.length <= 3);
  assert.deepEqual(pages.map(p => p.length), [100, 100, 5]);
  assert.deepEqual(pages.flat(), Array.from({ length: 205 }, (_, i) => 'theme-' + String(i + 1).padStart(3, '0')));
  assert.deepEqual(await a(undefined, '?after=theme-205'), { status: 200, themes: [] });
  assert.equal((await a(undefined, '?after=bad_cursor')).status, 400);
  assert.equal((await a(undefined, '?after=cloud&slug=cloud')).status, 400);
});
