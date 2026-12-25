// Dựng assets/resources.json.gz từ mã nguồn uBlock Origin (GPL-3.0).
//   git clone --depth 1 https://github.com/gorhill/uBlock ubo
//   node tools-src/make-resources.mjs ubo assets/resources.json.gz
import { readFileSync, writeFileSync, existsSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { gzipSync } from 'node:zlib';
const [ubo, out] = process.argv.slice(2).map(p => resolve(p));
const load = f => import(pathToFileURL(`${ubo}/src/js/${f}`));
const b64 = s => Buffer.from(s).toString('base64');
const res = [];
const { builtinScriptlets } = await load('resources/scriptlets.js');
for (const s of builtinScriptlets) {
  const isFn = s.name.endsWith('.fn');
  res.push({
    name: s.name, aliases: s.aliases ?? [], kind: { mime: isFn ? 'fn/javascript' : 'application/javascript' },
    content: b64(s.fn.toString()), dependencies: s.dependencies ?? [], ...(s.requiresTrust ? { permission: 1 } : {}),
  });
}
const mimes = { js: 'application/javascript', gif: 'image/gif', png: 'image/png', html: 'text/html', txt: 'text/plain', css: 'text/css', json: 'application/json', mp3: 'audio/mp3', mp4: 'video/mp4', xml: 'text/xml', empty: 'text/plain' };
const map = (await load('redirect-resources.js')).default;
for (const [name, d] of map) {
  const f = `${ubo}/src/web_accessible_resources/${name}`;
  const mime = mimes[name.split('.').pop()] ?? 'text/plain';
  if (d.params || !existsSync(f) || res.some(r => r.name === name)) continue;
  res.push({ name, aliases: [].concat(d.alias ?? []), kind: { mime }, content: readFileSync(f).toString('base64') });
}
// bỏ bí danh trùng
const seen = new Set(res.map(r => r.name));
for (const r of res) r.aliases = r.aliases.filter(a => !seen.has(a) && seen.add(a));
writeFileSync(out, gzipSync(JSON.stringify(res), { level: 9 }));
console.log(res.length, 'resources');
