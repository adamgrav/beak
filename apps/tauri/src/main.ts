import { CodeView, type CodeViewItem, type CodeViewOptions, parseDiffFromFile } from '@pierre/diffs';
import { getOrCreateWorkerPoolSingleton } from '@pierre/diffs/worker';
import HighlightWorker from '@pierre/diffs/worker/worker.js?worker';
import { FileTree, type GitStatusEntry, themeToTreeStyles } from '@pierre/trees';
import pierreDark from '@pierre/theme/pierre-dark';
import { invoke } from '@tauri-apps/api/core';

interface Change {
  path: string;
  oldPath: string | null;
  status: GitStatusEntry['status'];
  old: string;
  new: string;
  binary: boolean;
}
interface Snapshot {
  name: string;
  branch: string;
  changes: Change[];
}
type Mode = 'unified' | 'split';

const $ = <T extends HTMLElement = HTMLElement>(s: string) => document.querySelector<T>(s)!;
const diffRoot = $('#diff');
const treeRoot = $('#tree');

let mode: Mode = 'split';
const options = (): CodeViewOptions<undefined, undefined> => ({
  theme: 'pierre-dark',
  themeType: 'dark',
  diffStyle: mode,
  hunkSeparators: 'line-info',
  stickyHeaders: true,
});

const workers = getOrCreateWorkerPoolSingleton({
  poolOptions: { workerFactory: () => new HighlightWorker(), poolSize: 2 },
  highlighterOptions: { theme: 'pierre-dark', langs: ['nix', 'markdown'] },
});

const toItem = (c: Change): CodeViewItem<undefined> => {
  const side = (name: string, contents: string) => ({ name, contents });
  const isNew = c.status === 'added' || c.status === 'untracked';
  // A binary file has no text to show, so its row is only a header.
  const oldFile = isNew ? null : side(c.oldPath ?? c.path, c.old);
  const newFile = c.status === 'deleted' ? null : side(c.path, c.new);
  return { id: c.path, type: 'diff', fileDiff: parseDiffFromFile(oldFile, newFile), collapsed: c.binary };
};

let view: CodeView<undefined, undefined> | undefined;
let tree: FileTree | undefined;

function show(snapshot: Snapshot) {
  const items = snapshot.changes.map(toItem);
  let added = 0;
  let removed = 0;
  for (const item of items) {
    if (item.type !== 'diff') continue;
    for (const hunk of item.fileDiff.hunks) {
      added += hunk.additionLines;
      removed += hunk.deletionLines;
    }
  }
  $('#title').textContent = snapshot.name;
  $('#counts').textContent = `${snapshot.branch}  ·  ${items.length} files  +${added} −${removed}`;

  view?.cleanUp();
  tree?.cleanUp();
  diffRoot.replaceChildren();
  treeRoot.replaceChildren();
  if (items.length === 0) {
    const empty = document.createElement('p');
    empty.className = 'empty';
    empty.textContent = 'No changes in the working tree.';
    diffRoot.append(empty);
    view = tree = undefined;
    return;
  }

  view = new CodeView(options(), workers);
  view.setup(diffRoot);
  view.setItems(items);
  view.render(true);

  tree = new FileTree({
    paths: snapshot.changes.map((c) => c.path),
    gitStatus: snapshot.changes.map(({ path, status }) => ({ path, status })),
    initialExpansion: 'open',
    flattenEmptyDirectories: true,
    density: 'compact',
    onSelectionChange: (paths) => {
      const path = paths.at(-1);
      if (path && view?.getItem(path)) view.scrollTo({ type: 'item', id: path, align: 'start' });
    },
  });
  tree.render({ containerWrapper: treeRoot });
  const host = tree.getFileTreeContainer();
  if (host) Object.assign(host.style, { height: '100%' });
  for (const [k, v] of Object.entries(themeToTreeStyles(pierreDark))) {
    host?.style.setProperty(k, String(v));
  }
}

function setMode(next: Mode) {
  mode = next;
  for (const b of document.querySelectorAll<HTMLElement>('#mode button')) {
    b.setAttribute('aria-pressed', String(b.dataset.mode === mode));
  }
  view?.setOptions(options());
  view?.render(true);
}

async function load() {
  try {
    show(await invoke<Snapshot>('snapshot'));
  } catch (e) {
    diffRoot.textContent = String(e);
  }
}

for (const b of document.querySelectorAll<HTMLElement>('#mode button')) {
  b.addEventListener('click', () => setMode(b.dataset.mode as Mode));
}
window.addEventListener('keydown', (e) => {
  if (e.metaKey && e.key === 'r') {
    e.preventDefault();
    void load();
  }
});
$('#grip').addEventListener('pointerdown', (e) => {
  const grip = e.currentTarget as HTMLElement;
  grip.setPointerCapture(e.pointerId);
  const move = (m: PointerEvent) => {
    treeRoot.style.width = `${Math.min(600, Math.max(160, m.clientX))}px`;
  };
  grip.addEventListener('pointermove', move);
  grip.addEventListener('lostpointercapture', () => grip.removeEventListener('pointermove', move), { once: true });
});

setMode(mode);
await load();
// Two frames on, the first diff has been painted.
requestAnimationFrame(() => requestAnimationFrame(() => void invoke('ready')));
