import { openDatabase, consumeWrite, publish, readThemes, remove, report } from '../registry/database.js';
import { RegistryError, checkSlug, validateBundle } from '../registry/validate.js';

const BODY_LIMIT = 3 * 1024 * 1024;

async function readBody(req) {
  if (req.headers['content-type']?.split(';')[0].trim().toLowerCase() !== 'application/json') {
    throw new RegistryError(415, 'Send an application/json request.');
  }
  const tooLarge = () => new RegistryError(413, 'Request exceeds 3 MiB.');
  if (Number(req.headers['content-length']) > BODY_LIMIT) throw tooLarge();
  try {
    // Vercel supplies a parsed body. Plain Node HTTP supplies a stream.
    let body = req.body;
    if (body === undefined) {
      const chunks = [];
      let size = 0;
      for await (const chunk of req) {
        size += chunk.length;
        if (size > BODY_LIMIT) throw tooLarge();
        chunks.push(chunk);
      }
      body = Buffer.concat(chunks);
    }
    if (Buffer.isBuffer(body) || typeof body === 'string') {
      if (Buffer.byteLength(body) > BODY_LIMIT) throw tooLarge();
      body = JSON.parse(body.toString());
    } else if (Buffer.byteLength(JSON.stringify(body)) > BODY_LIMIT) {
      throw tooLarge();
    }
    if (!body || typeof body !== 'object' || Array.isArray(body)) throw Error();
    return body;
  } catch (err) {
    if (err instanceof RegistryError) throw err;
    throw new RegistryError(400, 'Invalid JSON request.');
  }
}

let database;
export default async function themes(req, res) {
  res.setHeader('Content-Type', 'application/json; charset=utf-8');
  res.setHeader('Cache-Control', 'no-store');
  res.setHeader('X-Content-Type-Options', 'nosniff');
  try {
    if (!['GET', 'POST'].includes(req.method)) {
      res.setHeader('Allow', 'GET, POST');
      throw new RegistryError(405, 'Use GET or POST.');
    }
    if (!process.env.DATABASE_URL) throw new RegistryError(503, 'Theme directory unavailable.');
    database ??= openDatabase(process.env.DATABASE_URL);
    const pool = await database.connect();
    let result;
    if (req.method === 'GET') {
      const params = new URL(req.url, 'https://localhost').searchParams;
      const slugs = params.getAll('slug');
      const cursors = params.getAll('after');
      if (slugs.length + cursors.length > 1) throw new RegistryError(400, 'Provide a single slug or directory cursor.');
      result = await readThemes(pool, slugs.length ? checkSlug(slugs[0]) : null, cursors.length ? checkSlug(cursors[0]) : '');
    } else {
      const address = process.env.VERCEL === '1' ? req.headers['x-vercel-forwarded-for'] : req.socket.remoteAddress;
      await consumeWrite(pool, String(address || 'unknown'));
      const body = await readBody(req);
      const slug = checkSlug(body.slug);
      switch (body.action) {
        case 'publish':
          if (body.rights !== true) throw new RegistryError(400, 'Confirm distribution rights for every file and exclude commercial recordings and private music.');
          result = await publish(pool, slug, body.token, await validateBundle(body.bundle));
          res.statusCode = result.token ? 201 : 200;
          break;
        case 'report':
          result = await report(pool, slug, body.version);
          break;
        case 'remove':
          result = await remove(pool, slug, body.token, process.env.REGISTRY_ADMIN_TOKEN, body.version);
          break;
        default:
          throw new RegistryError(400, 'Unknown registry action.');
      }
    }
    res.end(JSON.stringify(result));
  } catch (err) {
    res.statusCode = err instanceof RegistryError ? err.status : 503;
    if (res.statusCode === 429) res.setHeader('Retry-After', '3600');
    if (!(err instanceof RegistryError)) console.error('Theme registry operation unavailable.');
    res.end(JSON.stringify({ error: err instanceof RegistryError ? err.message : 'Theme directory unavailable.' }));
  }
}
