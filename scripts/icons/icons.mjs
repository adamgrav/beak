// Writes Pierre's icons into packages/kit/src/icons/art.blood, and which file gets which into
// files.blood beside it. Our own icons and rules, which come first in both, stay as they are.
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

const artFile = new URL('packages/kit/src/icons/art.blood', root);
const filesFile = new URL('packages/kit/src/icons/files.blood', root);
const art = readFileSync(artFile, 'utf8');
const rules = readFileSync(filesFile, 'utf8');

const ident = (id) => id.split('-').map((word) => word[0].toUpperCase() + word.slice(1)).join('');
const fail = (why) => {
  throw new Error(why);
};

// The filled paths that a symbol is made of.
const shapes = ({ id, box, body }) => {
  if (box !== '0 0 16 16') fail(`${id} has the view box ${box}`);
  const other = body.match(/<(?!\/?path\b)[^>]*>|\b(?:transform|stroke[\w-]*)=/);
  if (other) fail(`${id} has ${other[0]}, which only an SVG can draw`);
  return [...body.matchAll(/<path\b([^>]*)>/g)].map(([, attributes]) => {
    const get = (name) => attributes.match(new RegExp(`(?:^|\\s)${name}="([^"]*)"`))?.[1];
    const alpha = Number(get('opacity') ?? 1);
    const ink = get('fill-rule') === 'evenodd' ? 'EvenOdd' : 'Fill';
    return { line: `Shape { ink: .${ink}, alpha: ${Number.isInteger(alpha) ? alpha.toFixed(1) : alpha}, d: "${get('d')}" }`, d: get('d') };
  });
};

const files = symbols(getBuiltInSpriteSheet('complete'), 'file-tree-builtin-');
const known = new Set(files.map((f) => f.id));
const names = table('BUILT_IN_FILE_NAME_TOKENS');
const extensions = { ...table('BUILT_IN_FILE_EXTENSION_TOKENS'), ...table('COMPLETE_EXTENSION_OVERRIDES') };
const used = new Set(['default', 'text', 'bash', ...Object.values({ ...names, ...extensions })]);

const statuses = symbols(SVGSpriteSheet, 'diffs-icon-');
const status = (id) => statuses.find((s) => s.id === id) ?? fail(`${id} is not in @pierre/diffs`);
const chevron = symbols(getBuiltInSpriteSheet('complete'), 'file-tree-icon-').find((s) => s.id === 'chevron');

// What the file has now: the names, and the shapes of each.
const listed = [...art.matchAll(/^ {4}Shape \{.*\}$/gm)].map(([line]) => line.trim());
const now = [...art.matchAll(/^ {8}\.(\w+) => Span \{ at: (\d+), len: (\d+) \}$/gm)].map(([, name, at, len]) => ({
  name,
  shapes: listed.slice(+at, +at + +len),
}));
const own = now.slice(0, now.findIndex((i) => i.name === 'TreeChevron'));

// Turned by hand, so they stay for as long as what they were turned from does.
const turned = (name, from, symbol) => {
  const shapesOf = (name) => now.find((i) => i.name === name).shapes;
  if (shapesOf(from).join() !== shapes(symbol).map((s) => s.line).join()) fail(`${from} changed: turn it again for ${name}`);
  return { name, shapes: shapesOf(name) };
};
// Shapes here have one colour, so those that fade were cut into bands by hand.
const FADES = new Set(['nextjs']);
const taken = (name, symbol) => {
  if (!FADES.has(symbol.id)) return { name, shapes: shapes(symbol).map((s) => s.line) };
  console.log(`${name} stays as it is: compare it with ${symbol.id}`);
  return now.find((i) => i.name === name);
};
// The horizontal arrows are rotations of the same symbol as ExpandUp.
for (const name of ['ExpandLeft', 'ExpandRight']) turned(name, 'Expand', status('expand'));
const icons16 = [
  ...own,
  taken('TreeChevron', chevron),
  turned('TreeChevronRight', 'TreeChevron', chevron),
  ...['symbol-added', 'symbol-deleted', 'symbol-modified', 'symbol-moved', 'expand'].map((id) => taken(ident(id), status(id))),
  turned('ExpandUp', 'Expand', status('expand')),
  taken('ExpandAll', status('expand-all')),
  ...files.filter((f) => used.has(f.id)).map((f) => taken(ident(f.id), f)),
];

let at = 0;
const spans = icons16.map(({ name, shapes }) => {
  const line = `        .${name} => Span { at: ${at}, len: ${shapes.length} }\n`;
  at += shapes.length;
  return line;
});
// The first of Pierre's in the list of icons.
const variants = icons16.slice(own.length + 2).map(({ name }) => `    ${name},\n`).join('');
const between = (text, start, end, fresh) => {
  const from = text.indexOf(start);
  const to = text.indexOf(end, from + start.length);
  if (from < 0 || to < 0) fail(`${start.trim()} is not in the file`);
  return text.slice(0, from + start.length) + fresh + text.slice(to);
};
let out = between(art, '    TreeChevronRight,\n', '}\n', variants);
out = between(out, 'priv fn shapes_of(icon: Icon) -> Span {\n    match icon {\n', '    }\n}\n', spans.join(''));
const all = icons16.flatMap((i) => i.shapes);
out = out.slice(0, out.indexOf('priv const ART:')) +
  `priv const ART: [Shape; ${all.length}] = [\n${all.map((line) => `    ${line}\n`).join('')}]\n`;
writeFileSync(artFile, out);

// Names that share an icon share a line, unless one of our own rules has them.
const arms = (entries, ours) => {
  const groups = new Map();
  for (const [key, token] of Object.entries(entries).sort(([a], [b]) => (a < b ? -1 : 1))) {
    if (!known.has(token) || ours.has(key)) continue;
    const shade = color(token).toLowerCase();
    const icon = `FileIcon { icon: .${ident(token)}, color: ${shade === '#adadb1' ? 'GRAY' : shade.replace('#', '0x')} }`;
    groups.set(icon, [...(groups.get(icon) ?? []), `"${key}"`]);
  }
  return [...groups].map(([icon, keys]) => {
    let line = `        ${keys[0]}`;
    let text = '';
    for (const key of keys.slice(1)) {
      if (line.length + key.length > 116) {
        text += `${line} |\n`;
        line = `            ${key}`;
      } else {
        line += ` | ${key}`;
      }
    }
    return `${text}${line} => ${icon}\n`;
  }).join('');
};
const MARK = '        // From Pierre.\n';
const table_of = (text, fn, entries) => {
  const from = text.indexOf(`priv fn ${fn}(`);
  const mark = text.indexOf(MARK, from);
  if (from < 0 || mark < 0) fail(`${fn} is not in the file`);
  const ours = new Set([...text.slice(from, mark).matchAll(/"([^"]+)"/g)].map(([, name]) => name));
  const end = text.indexOf('        _ => return .None\n', mark);
  return text.slice(0, mark) + MARK + arms(entries, ours) + text.slice(end);
};
writeFileSync(filesFile, table_of(table_of(rules, 'icon_by_name', names), 'icon_by_extension', extensions));
console.log(`${files.length} file icons`);
