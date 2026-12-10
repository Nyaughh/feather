import { createHash, randomBytes, timingSafeEqual } from 'node:crypto';
import pg from 'pg';
import { RegistryError } from './validate.js';

const schema = `
  CREATE TABLE IF NOT EXISTS feather_themes (
    slug text PRIMARY KEY,
    name text,
    edit_hash bytea,
    version integer NOT NULL CHECK (version >= 1),
    rights_acknowledged_at timestamptz NOT NULL,
    removed_at timestamptz
  );
  CREATE TABLE IF NOT EXISTS feather_theme_files (
    slug text REFERENCES feather_themes ON DELETE CASCADE,
    name text NOT NULL,
    data bytea NOT NULL CHECK (octet_length(data) BETWEEN 1 AND 2097152),
    PRIMARY KEY (slug, name)
  );
  CREATE INDEX IF NOT EXISTS feather_theme_directory ON feather_themes (slug COLLATE "C") WHERE removed_at IS NULL;
  CREATE TABLE IF NOT EXISTS feather_theme_reports (
    slug text REFERENCES feather_themes ON DELETE CASCADE,
    version integer NOT NULL,
    reports bigint NOT NULL DEFAULT 1,
    last_report_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (slug, version)
  );
  CREATE TABLE IF NOT EXISTS feather_rate_limits (
    address_hash bytea PRIMARY KEY,
    starts_at timestamptz NOT NULL,
    requests integer NOT NULL
  );`;

async function transaction(pool, fn) {
  const client = await pool.connect();
  let broken;
  try {
    await client.query('BEGIN');
    const result = await fn(client);
    await client.query('COMMIT');
    return result;
  } catch (err) {
    try { await client.query('ROLLBACK'); } catch (rollbackError) { broken = rollbackError; }
    throw err;
  } finally {
    client.release(broken);
  }
}

export function openDatabase(url) {
  const pool = new pg.Pool({ connectionString: url, max: 4, connectionTimeoutMillis: 4000,
    idleTimeoutMillis: 10_000, allowExitOnIdle: true, query_timeout: 8000 });
  pool.on('error', () => console.error('Registry database connection interrupted.'));
  let ready;
  return {
    async connect() {
      ready ??= transaction(pool, async client => {
        // Multiple Vercel instances can handle the first request concurrently.
        await client.query('SELECT pg_advisory_xact_lock(17348211, 1)');
        await client.query(schema);
      }).catch(err => { ready = undefined; throw err; });
      await ready;
      return pool;
    },
    close: () => pool.end()
  };
}

const digest = s => createHash('sha256').update(s).digest();
function matches(token, hash) {
  return typeof token === 'string' && token.length > 0 && hash && timingSafeEqual(digest(token), hash);
}

export async function consumeWrite(pool, address) {
  // A single row per address, shared by all instances. Count failed attempts too.
  const { rowCount } = await pool.query(`
    INSERT INTO feather_rate_limits AS r VALUES ($1, now(), 1)
    ON CONFLICT (address_hash) DO UPDATE SET
      starts_at = CASE WHEN r.starts_at <= now() - interval '1 hour' THEN now() ELSE r.starts_at END,
      requests = CASE WHEN r.starts_at <= now() - interval '1 hour' THEN 1 ELSE r.requests + 1 END
    WHERE r.starts_at <= now() - interval '1 hour' OR r.requests < 30
    RETURNING 1`, [digest(address)]);
  if (!rowCount) throw new RegistryError(429, 'Hourly write limit reached. Try again later.');
  await pool.query("DELETE FROM feather_rate_limits WHERE starts_at < now() - interval '1 day'");
}

export async function publish(pool, slug, token, { name, files }) {
  return transaction(pool, async client => {
    let issued;
    let version;
    if (token === undefined) {
      issued = randomBytes(32).toString('base64url');
      const inserted = await client.query(`
        INSERT INTO feather_themes (slug, name, edit_hash, version, rights_acknowledged_at)
        VALUES ($1, $2, $3, 1, now()) ON CONFLICT (slug) DO NOTHING`, [slug, name, digest(issued)]);
      if (!inserted.rowCount) throw new RegistryError(409, 'This slug is taken. An update needs its edit token.');
      version = 1;
    } else {
      const { rows } = await client.query('SELECT edit_hash FROM feather_themes WHERE slug=$1 AND removed_at IS NULL FOR UPDATE', [slug]);
      if (!matches(token, rows[0]?.edit_hash)) throw new RegistryError(403, 'Invalid theme edit token.');
      const updated = await client.query(`UPDATE feather_themes SET version=version+1, name=$2, rights_acknowledged_at=now()
        WHERE slug=$1 RETURNING version`, [slug, name]);
      version = updated.rows[0].version;
      await client.query('DELETE FROM feather_theme_files WHERE slug=$1', [slug]);
    }
    for (const [filename, data] of files) {
      await client.query('INSERT INTO feather_theme_files (slug, name, data) VALUES ($1,$2,$3)', [slug, filename, data]);
    }
    return { slug, version, ...(issued ? { token: issued } : {}) };
  });
}

export async function readThemes(pool, slug, after) {
  if (slug === null) {
    const { rows } = await pool.query(`SELECT slug, name, version FROM feather_themes
      WHERE removed_at IS NULL AND slug COLLATE "C" > $1 ORDER BY slug COLLATE "C" LIMIT 101`, [after]);
    if (rows.length > 100) return { themes: rows.slice(0, 100), nextCursor: rows[99].slug };
    return { themes: rows };
  }
  const { rows } = await pool.query('SELECT name, data FROM feather_theme_files WHERE slug=$1 ORDER BY name', [slug]);
  if (!rows.length) throw new RegistryError(404, 'Theme not found.');
  return { files: rows.map(({ name, data }) => ({ name, data: data.toString('base64') })) };
}

function checkReviewedVersion(version, current) {
  if (!Number.isSafeInteger(version) || version < 1) throw new RegistryError(400, 'Provide the reviewed version number.');
  if (version !== current) throw new RegistryError(409, 'This theme has changed. Refresh and review the current version.');
}

export async function report(pool, slug, version) {
  return transaction(pool, async client => {
    const { rows } = await client.query('SELECT version FROM feather_themes WHERE slug=$1 AND removed_at IS NULL FOR SHARE', [slug]);
    if (!rows.length) throw new RegistryError(404, 'Theme not found.');
    checkReviewedVersion(version, rows[0].version);
    await client.query(`INSERT INTO feather_theme_reports (slug, version) VALUES ($1, $2)
      ON CONFLICT (slug, version) DO UPDATE SET reports=feather_theme_reports.reports+1, last_report_at=now()`, [slug, version]);
    return { slug, reported: true };
  });
}

export async function remove(pool, slug, token, adminToken, version) {
  return transaction(pool, async client => {
    const { rows } = await client.query('SELECT edit_hash, version FROM feather_themes WHERE slug=$1 AND removed_at IS NULL FOR UPDATE', [slug]);
    if (!rows.length) throw new RegistryError(404, 'Theme not found.');
    const owner = matches(token, rows[0].edit_hash);
    if (!owner && !(adminToken && matches(token, digest(adminToken)))) {
      throw new RegistryError(403, 'Invalid removal token.');
    }
    if (!owner || version !== undefined) checkReviewedVersion(version, rows[0].version);
    await client.query('DELETE FROM feather_theme_files WHERE slug=$1', [slug]);
    await client.query('UPDATE feather_themes SET removed_at=now(), edit_hash=NULL, name=NULL WHERE slug=$1', [slug]);
    return { slug, removed: true };
  });
}
