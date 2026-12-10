import { readFile } from 'node:fs/promises';
import { parentPort, workerData } from 'node:worker_threads';

// Only this bundled module is executable. Uploaded bytes enter its input buffer as data.
const bytes = await readFile(new URL('./theme-audio.wasm', import.meta.url));
const { instance } = await WebAssembly.instantiate(bytes);
const { memory, input_buffer, validate } = instance.exports;
const formats = { mp3: 1, ogg: 2, flac: 3, wav: 4 };
let invalid;
for (const { name, data } of workerData) {
  const format = formats[name.split('.').at(-1).toLowerCase()];
  try {
    const address = input_buffer(data.length);
    if (!address) throw Error();
    new Uint8Array(memory.buffer, address, data.length).set(data);
    if (!validate(format)) throw Error();
  } catch {
    invalid = name;
    break;
  }
}
parentPort.postMessage(invalid ?? null);
