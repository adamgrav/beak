// Writes Pierre's file icons, and which file gets which, to crates/beak/src/icons/pierre.rs.
// Run it after updating @pierre/trees or @pierre/diffs: `just icons`.
import { readFileSync, writeFileSync } from 'node:fs';

const root = new URL('../../', import.meta.url);
const pkg = new URL('node_modules/@pierre/', import.meta.url);
const read = (path) => readFileSync(new URL(path, pkg), 'utf8');

const icons = read('trees/dist/builtInIcons.js');
const { getBuiltInSpriteSheet } = await import(new URL('trees/dist/builtInIcons.js', pkg));
const css = Object.values(await import(new URL('trees/dist/style.js', pkg))).find((v) => typeof v === 'string');
const { SVGSpriteSheet } = await import(new URL('diffs/dist/sprite.js', pkg));

const symbols = (sheet, prefix) =>
  [...sheet.matchAll(/<symbol id="([^"]+)" viewBox="([^"]+)">([\s\S]*?)<\/symbol>/g)]
    .filter(([, id]) => id.startsWith(prefix))
    .map(([, id, box, body]) => ({ id: id.slice(prefix.length), box, body: body.trim() }));

const table = (name) => {
  const source = icons.match(new RegExp(`const ${name} = (\\{[\\s\\S]*?\\n\\});`));
  if (!source) throw new Error(`${name} is not in @pierre/trees`);
  return new Function(`return ${source[1]}`)();
};

// The dark colour of a token: a palette name's, or one written out.
const palette = Object.fromEntries(
  [...css.matchAll(/--trees-icon-(\w+): light-dark\(#\w+, (#\w+)\)/g)].map(([, name, dark]) => [name, dark]),
);
const color = (token) => {
  const value = css.match(new RegExp(`--trees-file-icon-color-${token}: var\\([^,]+, ([^;]+)\\);`))?.[1] ?? '';
  return value.match(/^#\w+/)?.[0] ?? palette[value.match(/--trees-icon-(\w+)/)?.[1]] ?? palette.gray;
};

const ident = (id) => id.replaceAll('-', '_').toUpperCase();
const fragment = ({ id, box, body }, name) => {
  if (box !== '0 0 16 16') throw new Error(`${id} has the view box ${box}`);
  return `pub static ${name}: Icon = Icon {\n    name: "pierre-${id}",\n    view: 16.0,\n    body: r##"${body}"##,\n};\n`;
};

const files = symbols(getBuiltInSpriteSheet('complete'), 'file-tree-builtin-');
const known = new Set(files.map((f) => f.id));
const used = new Set(['default', 'text', 'bash', ...Object.values({ ...table('BUILT_IN_FILE_NAME_TOKENS'), ...table('BUILT_IN_FILE_EXTENSION_TOKENS'), ...table('COMPLETE_EXTENSION_OVERRIDES') })]);
const arms = (entries) =>
  Object.entries(entries)
    .filter(([, token]) => known.has(token))
    .sort(([a], [b]) => (a < b ? -1 : 1))
    .map(([key, token]) => `        "${key}" => (&${ident(token)}, "${color(token)}"),\n`)
    .join('');
const lookup = (name, entries) =>
  `pub fn ${name}(name: &str) -> Option<FileIcon> {\n    Some(match name {\n${arms(entries)}        _ => return None,\n    })\n}\n`;

const statuses = symbols(SVGSpriteSheet, 'diffs-icon-');
const status = (id) => {
  const symbol = statuses.find((s) => s.id === id);
  if (!symbol) throw new Error(`${id} is not in @pierre/diffs`);
  return fragment(symbol, ident(id));
};

const chevron = symbols(getBuiltInSpriteSheet('complete'), 'file-tree-icon-').find((s) => s.id === 'chevron');

writeFileSync(
  new URL('crates/beak/src/icons/pierre.rs', root),
  `//! Pierre's icons, written by scripts/icons. See LICENSES.md beside this file.
use rune::Icon;

/// Its artwork and its colour.
pub type FileIcon = (&'static Icon, &'static str);

${lookup('by_name', table('BUILT_IN_FILE_NAME_TOKENS'))}
${lookup('by_extension', { ...table('BUILT_IN_FILE_EXTENSION_TOKENS'), ...table('COMPLETE_EXTENSION_OVERRIDES') })}
${fragment({ ...chevron, id: 'tree-chevron' }, 'TREE_CHEVRON')}
${['symbol-added', 'symbol-deleted', 'symbol-modified', 'symbol-moved', 'expand', 'expand-all'].map(status).join('\n')}
${files.filter((f) => used.has(f.id)).map((f) => fragment(f, ident(f.id))).join('\n')}`,
);
console.log(`${files.length} file icons`);
