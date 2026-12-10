import { parse } from 'smol-toml';
import sharp from 'sharp';
import { parseBuffer } from 'music-metadata';

export class RegistryError extends Error {
  constructor(status, message) {
    super(message);
    this.status = status;
  }
}

const MAX_BYTES = 2 * 1024 * 1024;
const DEVICE = /^(?:con|prn|aux|nul|com[0-9]|lpt[0-9])(?:\.|$)/i;
const PRIVATE_AUDIO = /^persona-(?:lobby|hover|activate|back)\./i;
const IMAGE = /\.(?:png|jpe?g)$/i;
const AUDIO = /\.(?:mp3|wav|ogg|flac)$/i;
const plain = x => x != null && typeof x === 'object' &&
  [null, Object.prototype].includes(Object.getPrototypeOf(x));

function requireValue(ok, message) {
  if (!ok) throw new RegistryError(400, message);
}

export function checkSlug(slug) {
  requireValue(typeof slug === 'string' && slug.length <= 64 &&
    /^[a-z0-9]+(?:-[a-z0-9]+)*$/.test(slug) && !DEVICE.test(slug),
    'Use a slug of 1–64 lowercase letters or digits, with single hyphens between words.');
  return slug;
}

const numeric = (min, max) => x => Number.isFinite(x) && x >= min && x <= max;
const choice = (...values) => x => typeof x === 'string' && values.includes(x.trim().toLowerCase());
const flag = x => typeof x === 'boolean';
const string = x => typeof x === 'string';
const color = x => {
  if (!string(x)) return false;
  const s = x.trim().replace(/!important$/, '').trim();
  if (/^#(?:[\da-f]{3,4}|[\da-f]{6}|[\da-f]{8})$/i.test(s)) return true;
  const fn = /^(?:rgba?|hsla?|oklch)\(([^()]*)\)$/i.exec(s);
  const parts = (fn ? fn[1] : s).split('/')[0].trim().split(/[ ,]+/);
  return parts.length >= 3 && parts.slice(0, 3).every(v =>
    /^[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:e[+-]?\d+)?(?:%|deg)?$/i.test(v));
};
const palette = Object.fromEntries(('shell panel elevated input border border_strong text text_secondary ' +
  'text_muted text_faint accent green red yellow blue orange purple teal').split(' ').map(k => [k, color]));
palette.radius = numeric(0, 12);

const sections = {
  dark: palette, light: palette,
  panels: { opacity: numeric(0.5, 1) },
  character: { image: string, position: choice('left', 'center', 'right'), height: numeric(0.2, 1), opacity: numeric(0.1, 1) },
  background: { type: choice('none', 'image', 'water'), image: string, fit: choice('cover', 'contain'),
    scrim: numeric(0, 0.9), animate: flag, water_top: color, water_bottom: color, water_light: color },
  sound: { file: string, play: choice('once', 'loop', 'off'), volume: numeric(0, 1),
    fade_in: numeric(0, 30), fade_out: numeric(0, 30), delay: numeric(0, 60), pause_unfocused: flag },
  interaction: { row_highlight: color, title_menu: flag, hover: string, activate: string, back: string }
};

function manifest(bytes, files) {
  requireValue(bytes && bytes.length <= 256 * 1024, 'Include theme.toml (up to 256 KiB).');
  let doc;
  try {
    doc = parse(new TextDecoder('utf-8', { fatal: true }).decode(bytes));
  } catch {
    throw new RegistryError(400, 'theme.toml must be valid UTF-8 TOML.');
  }
  for (const [key, value] of Object.entries(doc)) {
    if (['name', 'description', 'author'].includes(key)) {
      requireValue(string(value), 'Theme metadata must be text.');
      continue;
    }
    requireValue(Object.hasOwn(sections, key) && plain(value), 'Unknown or invalid theme section.');
    for (const [k, v] of Object.entries(value)) {
      requireValue(Object.hasOwn(sections[key], k) && sections[key][k](v), 'Invalid setting in [' + key + '].');
    }
  }
  const name = doc.name?.trim();
  requireValue(name && [...name].length <= 120 && !/\p{Cc}/u.test(name), 'Provide a single-line theme name of 1–120 characters.');
  requireValue(doc.dark || doc.light, 'Include a [dark] or [light] palette.');
  for (const p of [doc.dark, doc.light].filter(Boolean)) {
    requireValue(p.panel && p.text, 'Each palette needs panel and text colors.');
  }

  const refs = new Set(['theme.toml']);
  function asset(filename, formats) {
    requireValue(files.has(filename) && formats.test(filename), 'A manifest asset is missing or uses an unsupported format.');
    refs.add(filename);
  }
  if (doc.background) {
    const type = doc.background.type?.trim().toLowerCase() ?? (doc.background.image ? 'image' : 'none');
    if (type === 'image') asset(doc.background.image, IMAGE);
    else requireValue(doc.background.image === undefined, 'Remove the unused background image reference.');
  }
  if (doc.character) asset(doc.character.image, IMAGE);
  if (doc.sound) asset(doc.sound.file, AUDIO);
  for (const k of ['hover', 'activate', 'back']) {
    if (doc.interaction?.[k] !== undefined) asset(doc.interaction[k], AUDIO);
  }
  requireValue(refs.size === files.size, 'Remove files that the theme does not use.');
  return name;
}

function flacHasFrame(bytes) {
  let offset = 4;
  let last = false;
  while (!last && offset + 4 <= bytes.length) {
    last = Boolean(bytes[offset] & 128);
    offset += 4 + bytes.readUIntBE(offset + 1, 3);
  }
  return last && bytes[offset] === 255 && (bytes[offset + 1] & 254) === 248;
}

async function media(name, bytes) {
  const ext = name.split('.').at(-1).toLowerCase();
  const header = bytes.subarray(0, 4).toString('latin1');
  try {
    if (IMAGE.test(name)) {
      const png = ext === 'png';
      if (png ? bytes.subarray(0, 8).toString('hex') !== '89504e470d0a1a0a' :
        bytes.subarray(0, 3).toString('hex') !== 'ffd8ff') throw Error();
      const img = sharp(bytes, { limitInputPixels: 8192 ** 2, failOn: 'warning' });
      const { width, height, format } = await img.metadata();
      if (format !== (png ? 'png' : 'jpeg') || width > 8192 || height > 8192) throw Error();
      // Decode the image without retaining a full uncompressed copy.
      await img.resize(1, 1).raw().toBuffer();
      return;
    }
    const signatures = {
      mp3: header.startsWith('ID3') || (bytes[0] === 255 && (bytes[1] & 224) === 224),
      wav: header === 'RIFF' && bytes.subarray(8, 12).toString() === 'WAVE' && bytes.readUInt32LE(4) === bytes.length - 8,
      flac: header === 'fLaC' && flacHasFrame(bytes),
      ogg: header === 'OggS'
    };
    if (!signatures[ext]) throw Error();
    const { format } = await parseBuffer(bytes, { size: bytes.length, path: name },
      { duration: true, skipCovers: true, maxMemoryAllocation: MAX_BYTES, maxMetadataEntries: 4096 });
    const codecs = { mp3: /Layer 3$/i, wav: /^(?:PCM|IEEE_FLOAT|IEEE Float|EXTENSIBLE)$/i, flac: /^FLAC$/, ogg: /^Vorbis I$/ };
    if (!codecs[ext].test(format.codec) || !format.sampleRate || !format.numberOfChannels ||
      !Number.isFinite(format.duration) || format.duration <= 0) throw Error();
  } catch {
    throw new RegistryError(400, name + ' must contain a supported image or audio stream matching its extension.');
  }
}

export async function validateBundle(bundle) {
  requireValue(plain(bundle) && Array.isArray(bundle.files) && bundle.files.length > 0 &&
    bundle.files.length <= 40, 'A theme bundle must contain 1–40 files.');
  const files = new Map();
  const seen = new Set();
  let total = 0;
  for (const entry of bundle.files) {
    requireValue(plain(entry), 'Invalid file entry.');
    const { name, data } = entry;
    requireValue(string(name) && /^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$/.test(name) &&
      !name.endsWith('.') && !DEVICE.test(name) && !PRIVATE_AUDIO.test(name) &&
      (name === 'theme.toml' || IMAGE.test(name) || AUDIO.test(name)), 'Invalid, private or unsupported filename.');
    requireValue(!seen.has(name.toLowerCase()), 'Duplicate filename.');
    seen.add(name.toLowerCase());
    requireValue(string(data) && data.length > 0 && data.length <= Math.ceil((MAX_BYTES - total) / 3) * 4,
      'Each theme can contain up to 2 MiB of decoded data.');
    const bytes = Buffer.from(data, 'base64');
    requireValue(bytes.toString('base64') === data, 'Use standard padded base64.');
    total += bytes.length;
    requireValue(total <= MAX_BYTES, 'Each theme can contain up to 2 MiB of decoded data.');
    files.set(name, bytes);
  }
  const name = manifest(files.get('theme.toml'), files);
  for (const [filename, bytes] of files) {
    if (filename !== 'theme.toml') await media(filename, bytes);
  }
  return { name, files };
}
