// Builds the website into dist/ for Vercel. The site is plain files, so this
// is only a copy, plus the instructions for AI agents to make a theme, which
// live in docs/ (the app has the same text built in) and are copied from there
// so the two can't differ.
//   node tools/build-site.mjs

import { cp, rm } from 'node:fs/promises';

await rm('dist', { recursive: true, force: true });
await cp('site', 'dist', { recursive: true });
await cp('docs/theme-agent-prompt.md', 'dist/theme-agent-prompt.md');
console.log('Built dist/');
