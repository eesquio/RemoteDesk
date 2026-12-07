// Gera o arquivo de licenças dos componentes Rust incluídos nos binários.
// (As licenças de Dart/Flutter já vão em data/flutter_assets/NOTICES.Z e no APK.)
// Uso: node scripts/gen-licenses.mjs <arquivo-de-saida>
import { execFileSync } from 'node:child_process';
import { readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const out = process.argv[2];
if (!out) throw new Error('informe o arquivo de saída');

const meta = JSON.parse(
  execFileSync('cargo', ['metadata', '--format-version', '1', '--locked'], {
    cwd: root,
    maxBuffer: 256 * 1024 * 1024,
  }).toString(),
);
const packages = new Map(meta.packages.map((p) => [p.id, p]));
const nodes = new Map(meta.resolve.nodes.map((n) => [n.id, n]));
const workspace = new Set(meta.workspace_members);

// Somente o que entra na biblioteca do aplicativo (sem dependências de teste).
const start = meta.packages.find((p) => p.name === 'rust_lib_remotedesk').id;
const seen = new Set();
const queue = [start];
while (queue.length) {
  const id = queue.pop();
  if (seen.has(id)) continue;
  seen.add(id);
  for (const d of nodes.get(id).deps) {
    if (d.dep_kinds.some((k) => k.kind !== 'dev')) queue.push(d.pkg);
  }
}

const deps = [...seen]
  .filter((id) => !workspace.has(id))
  .map((id) => packages.get(id))
  .sort((a, b) => a.name.localeCompare(b.name));

const texts = new Map(); // texto -> pacotes que o usam
const withoutFile = [];
for (const p of deps) {
  const dir = dirname(p.manifest_path);
  const files = readdirSync(dir, { withFileTypes: true })
    .filter((f) => f.isFile() && /^(license|licence|copying|notice)/i.test(f.name))
    .map((f) => f.name)
    .sort();
  if (!files.length) withoutFile.push(p);
  for (const f of files) {
    const text = readFileSync(join(dir, f), 'utf8').replace(/\r\n/g, '\n').trim();
    if (!texts.has(text)) texts.set(text, new Set());
    texts.get(text).add(`${p.name} ${p.version}`);
  }
}

const line = '-'.repeat(78);
let s = `RemoteDesk — componentes de terceiros (Rust)\n\n`;
for (const p of deps) s += `${p.name} ${p.version} — ${p.license ?? 'ver arquivo'}\n`;
if (withoutFile.length) {
  s += `\nSem arquivo de licença no pacote (vale a licença SPDX declarada acima):\n`;
  s += withoutFile.map((p) => `  ${p.name} ${p.version}`).join('\n') + '\n';
}
for (const [text, users] of texts) {
  s += `\n${line}\nUsada por: ${[...users].join(', ')}\n${line}\n${text}\n`;
}
writeFileSync(out, s, 'utf8');
console.log(`${deps.length} componentes, ${texts.size} textos de licença -> ${out}`);
