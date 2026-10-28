// Editor state. The Rust backend owns the document; this mirrors it for the UI and turns user
// gestures into `edit` calls (one undoable step each).

import { ApiError, call, chooseBrowserFiles, upload } from './api';
import { baseName } from './format';
import { aabb, unionRects } from './geometry';
import type { Book, BookProps, ImportDefaults, ImportReport, ImportResult, Issue, Master, Metadata, Obj, Op, Outcome, Page, Recent, Rendered, Rect, Status, Styles } from './types';

export function domId(id: string): string {
  if (!id) return '';
  let s = id.replace(/[^A-Za-z0-9_-]/g, '-');
  if (!/^[A-Za-z_]/.test(s)) s = 'o-' + s;
  return s;
}

const emptyStatus = (): Status => ({
  open: false,
  root: null,
  title: '',
  dirty: false,
  can_undo: false,
  can_redo: false,
  undo_label: null,
  redo_label: null,
  pages: [],
  page_size: { w: 1024, h: 768 },
  masters: [],
  default_master: null,
});

export type Align = 'left' | 'center' | 'right' | 'top' | 'middle' | 'bottom';
export type Order = 'front' | 'back' | 'forward' | 'backward';
export type InsertKind = 'text' | 'rect' | 'ellipse' | 'image' | 'button' | 'gallery' | 'quiz' | 'media' | 'panzoom' | 'html';

class EditorStore {
  status = $state<Status>(emptyStatus());
  book = $state<Book | null>(null);
  styles = $state<Styles | null>(null);
  pageId = $state<string | null>(null);
  selection = $state<string[]>([]);
  rendered = $state<Record<string, Rendered>>({});
  /** Bumped whenever every cached rendering becomes stale. */
  epoch = $state(0);
  zoomMode = $state<'fit' | number>('fit');
  preview = $state(false);
  previewBase = $state('');
  issues = $state<Issue[]>([]);
  issuesOpen = $state(false);
  toast = $state<{ text: string; kind: 'info' | 'error' } | null>(null);
  editingText = $state<string | null>(null);
  /** Draw objects that start hidden (ghosted) so they can be selected. */
  showHidden = $state(true);
  /** When set, the canvas edits this master (header/footer layer) instead of a page. */
  masterMode = $state<string | null>(null);
  renderedMaster = $state<Record<string, Rendered>>({});
  tab = $state<'object' | 'page' | 'book'>('object');
  recent = $state<Recent[]>([]);
  busy = $state(false);
  opening = $state<string | null>(null);
  /** Import: the toolbar's dialog is open / the name of the file being imported / the report to show afterwards. */
  importOpen = $state(false);
  importing = $state<string | null>(null);
  importReport = $state<ImportReport | null>(null);
  importFile = $state('');
  importDest = $state('');
  importDefaults = $state<ImportDefaults | null>(null);
  clipboard: Obj[] = [];
  private pending = new Set<string>();
  private toastTimer: ReturnType<typeof setTimeout> | undefined;

  /** True while an import dialog, progress notice or report is on screen (editor shortcuts stand down). */
  get modalOpen(): boolean {
    return this.importOpen || this.importing !== null || this.importReport !== null;
  }

  /** The master being edited, if any. */
  get master(): Master | null {
    return this.masterMode ? (this.book?.masters?.find((m) => m.id === this.masterMode) ?? null) : null;
  }

  /** The thing the canvas edits: the current page, or a page-shaped view of the master being edited. */
  get page(): Page | null {
    const m = this.master;
    if (m) return { id: 'master:' + m.id, title: m.name, background: m.background, objects: [...(m.below ?? []), ...(m.above ?? [])] };
    return this.book?.pages.find((p) => p.id === this.pageId) ?? null;
  }

  /** What the canvas draws for the thing being edited. */
  get currentRendered(): Rendered | undefined {
    return this.masterMode ? this.renderedMaster[this.masterMode] : this.pageId ? this.rendered[this.pageId] : undefined;
  }

  get selected(): Obj[] {
    const p = this.page;
    return p ? p.objects.filter((o) => this.selection.includes(o.id)) : [];
  }

  get pageIndex(): number {
    return this.book?.pages.findIndex((p) => p.id === this.pageId) ?? -1;
  }

  // ---------------------------------------------------------------- feedback

  notify(text: string, kind: 'info' | 'error' = 'info') {
    this.toast = { text, kind };
    clearTimeout(this.toastTimer);
    this.toastTimer = setTimeout(() => (this.toast = null), kind === 'error' ? 8000 : 3500);
  }

  fail(e: unknown) {
    this.notify(e instanceof Error ? e.message : String(e), 'error');
  }

  // ---------------------------------------------------------------- project

  async init() {
    try {
      this.status = await call<Status>('configure', { asset_prefix: '/assets/' });
      if (this.status.opening) {
        this.opening = this.status.opening;
        void this.pollOpening();
      }
      this.recent = await call<Recent[]>('recent');
      if (this.status.open) await this.reloadBook();
    } catch (e) {
      this.fail(e);
    }
  }

  async pollOpening() {
    while (this.opening) {
      await new Promise((r) => setTimeout(r, 200));
      try {
        const st = await call<Status>('status');
        if (!st.opening) {
          this.opening = null;
          if (st.open) {
            this.status = st;
            await this.reloadBook();
          }
          break;
        }
      } catch {
        break;
      }
    }
  }

  async openProject(path: string) {
    await this.run(async () => {
      this.status = await call<Status>('open_project', { path });
      await this.afterOpen();
    });
  }

  async newProject(path: string, title: string) {
    await this.run(async () => {
      this.status = await call<Status>('new_project', { path, title });
      await this.afterOpen();
    });
  }

  async newDemo(path: string) {
    await this.run(async () => {
      this.status = await call<Status>('new_demo', { path });
      await this.afterOpen();
    });
  }

  // ---------------------------------------------------------------- import

  /** Opens the import dialog. It replaces the open book, so unsaved changes need a yes first. */
  openImport() {
    if (this.status.open && this.status.dirty && !confirm('You have unsaved changes. Importing opens the new book and closes this one. Close without saving?')) return;
    this.importOpen = true;
    void this.loadImportDefaults();
  }

  async loadImportDefaults() {
    if (this.importDefaults) return;
    try {
      this.importDefaults = await call<ImportDefaults>('import_defaults');
    } catch {
      /* the destination box just has no placeholder */
    }
  }

  /** Native chooser for a book to import. Without native dialogs (plain browser) the author types the path. */
  async chooseBookFile() {
    try {
      const [file] = await call<string[]>('pick_files', { filter: 'books', multiple: false, title: 'Choose a book to import' });
      if (file) this.importFile = file;
    } catch (e) {
      if (e instanceof ApiError && /dialogs/.test(e.message)) this.notify('No file dialog is available here. Paste the full path of the book instead.');
      else this.fail(e);
    }
  }

  async chooseImportFolder() {
    try {
      const dir = await call<string | null>('pick_folder', { title: 'Where should the imported book be saved?' });
      if (dir) this.importDest = dir;
    } catch (e) {
      if (e instanceof ApiError && /dialogs/.test(e.message)) this.notify('No folder dialog is available here. Paste the full path of the folder instead.');
      else this.fail(e);
    }
  }

  /** Imports `importFile` into a new project, opens it, runs the book check and shows the report. */
  async importBook() {
    const file = this.importFile.trim();
    if (!file) return this.notify('Choose the book to import first', 'error');
    this.importing = baseName(file.replace(/^"|"$/g, '')) || file;
    this.busy = true;
    try {
      const r = await call<ImportResult>('import_book', { file, dest_dir: this.importDest.trim() || null });
      this.importOpen = false;
      this.status = r.status;
      await this.afterOpen();
      this.recent = await call<Recent[]>('recent');
      await this.validate();
      this.issuesOpen = false;
      this.importFile = '';
      this.importReport = r.report;
    } catch (e) {
      this.fail(e);
    } finally {
      this.importing = null;
      this.busy = false;
    }
  }

  async setShowHidden(v: boolean) {
    this.showHidden = v;
    try {
      this.status = await call<Status>('configure', { show_hidden: v });
      await this.reloadBook();
    } catch (e) {
      this.fail(e);
    }
  }

  async closeProject() {
    if (this.status.dirty && !confirm('Close without saving your changes?')) return;
    this.status = await call<Status>('close_project');
    this.book = null;
    this.pageId = null;
    this.selection = [];
    this.recent = await call<Recent[]>('recent');
  }

  private async afterOpen() {
    this.pageId = null;
    this.selection = [];
    this.masterMode = null;
    this.editingText = null;
    this.preview = false;
    this.zoomMode = 'fit';
    await this.reloadBook();
    this.issues = [];
  }

  async reloadBook() {
    const book = await call<Book>('get_book');
    this.styles = await call<Styles>('styles');
    this.book = book;
    this.rendered = {};
    this.renderedMaster = {};
    this.epoch++;
    if (this.masterMode && !book.masters?.some((m) => m.id === this.masterMode)) this.masterMode = null;
    if (!this.pageId || !book.pages.some((p) => p.id === this.pageId)) this.pageId = book.pages[0]?.id ?? null;
    const ids = new Set(this.page?.objects.map((o) => o.id));
    this.selection = this.selection.filter((id) => ids.has(id));
    if (this.pageId) await this.ensureRendered(this.pageId);
    if (this.masterMode) await this.ensureMasterRendered(this.masterMode);
  }

  async run(fn: () => Promise<void>) {
    this.busy = true;
    try {
      await fn();
    } catch (e) {
      this.fail(e);
    } finally {
      this.busy = false;
    }
  }

  async save() {
    await this.run(async () => {
      const before = this.status.last_backup;
      this.status = await call<Status>('save');
      // The first in-place save keeps the original file aside; say where, so it is never a surprise.
      const kept = this.status.last_backup;
      this.notify(kept && kept !== before ? `Saved. Your original file was kept as ${kept.split(/[\\/]/).pop()}` : 'Saved');
    });
  }

  // ---------------------------------------------------------------- rendering

  async ensureRendered(id: string) {
    if (this.rendered[id] || this.pending.has(id)) return;
    this.pending.add(id);
    const epoch = this.epoch;
    try {
      const r = await call<Rendered>('render_page', { id });
      if (epoch === this.epoch) this.rendered[id] = r;
    } catch {
      /* page may have been deleted meanwhile */
    } finally {
      this.pending.delete(id);
    }
  }

  async ensureMasterRendered(id: string) {
    try {
      this.renderedMaster[id] = await call<Rendered>('render_master', { id });
    } catch (e) {
      this.fail(e);
    }
  }

  async editMaster(id: string) {
    this.editingText = null;
    this.selection = [];
    this.preview = false;
    this.masterMode = id;
    await this.ensureMasterRendered(id);
  }

  leaveMaster() {
    this.editingText = null;
    this.selection = [];
    this.masterMode = null;
  }

  async selectPage(id: string) {
    this.masterMode = null;
    if (this.editingText) this.editingText = null;
    this.pageId = id;
    this.selection = [];
    await this.ensureRendered(id);
  }

  // ---------------------------------------------------------------- editing core

  async edit(label: string, ops: Op[]): Promise<boolean> {
    try {
      await this.applyOutcome(await call<Outcome>('edit', { label, ops }));
      return true;
    } catch (e) {
      this.fail(e);
      return false;
    }
  }

  /** Copies the current page, lets `mutate` change the copy, and commits it as one undo step. */
  async commitPage(label: string, mutate: (p: Page) => void): Promise<boolean> {
    const page = this.page;
    if (!page) return false;
    const copy = $state.snapshot(page) as Page;
    mutate(copy);
    const m = this.master;
    if (m) {
      // A master's objects are edited as one layer; they are saved back beneath the page content.
      const masters = ($state.snapshot(this.book!.masters ?? []) as Master[]).map((x) =>
        x.id === m.id ? { ...x, below: copy.objects, above: [], background: copy.background } : x,
      );
      return this.edit(label, [{ op: 'set_masters', masters }]);
    }
    return this.edit(label, [{ op: 'set_page', page: copy }]);
  }

  private async applyOutcome(out: Outcome) {
    this.status = out.status;
    if (out.touched.structure || out.touched.book) {
      await this.reloadBook();
    } else if (this.book) {
      for (const p of out.pages) {
        const i = this.book.pages.findIndex((q) => q.id === p.id);
        if (i >= 0) this.book.pages[i] = p;
      }
      for (const r of out.rendered) this.rendered[r.id] = r;
    }
    const ids = new Set(this.page?.objects.map((o) => o.id));
    this.selection = this.selection.filter((id) => ids.has(id));
    if (this.editingText && !ids.has(this.editingText)) this.editingText = null;
  }

  async undo() {
    if (!this.status.can_undo) return;
    try {
      this.editingText = null;
      await this.applyOutcome(await call<Outcome>('undo'));
    } catch (e) {
      this.fail(e);
    }
  }

  async redo() {
    if (!this.status.can_redo) return;
    try {
      this.editingText = null;
      await this.applyOutcome(await call<Outcome>('redo'));
    } catch (e) {
      this.fail(e);
    }
  }

  // ---------------------------------------------------------------- objects

  setSelection(ids: string[]) {
    this.selection = ids;
    if (ids.length) this.tab = 'object';
  }

  async insert(kind: InsertKind, assets: string[] = []) {
    try {
      const obj = await call<Obj>('new_object', { kind, assets });
      const ok = await this.commitPage(`Insert ${obj.name || kind}`, (p) => p.objects.push(obj));
      if (ok) this.setSelection([obj.id]);
    } catch (e) {
      this.fail(e);
    }
  }

  /** Insert an object that needs a file (image, gallery, media, pan & zoom): ask for the file first. */
  async insertWithFiles(kind: 'image' | 'gallery' | 'media' | 'panzoom') {
    const files = await this.chooseAssets(kind === 'media' ? 'media' : 'images', kind === 'gallery');
    if (files.length) await this.insert(kind, files);
  }

  /** Native dialog when the backend has one, otherwise the browser's file chooser. Returns asset paths. */
  async chooseAssets(filter: 'images' | 'media' | 'fonts' | 'any', multiple: boolean): Promise<string[]> {
    try {
      const picked = await call<string[]>('pick_files', { filter, multiple, title: 'Choose files' });
      const out: string[] = [];
      for (const path of picked) out.push(await call<string>('import_asset', { path }));
      return out;
    } catch (e) {
      if (!(e instanceof ApiError) || !/dialogs/.test(e.message)) {
        this.fail(e);
        return [];
      }
    }
    const accept = { images: 'image/*', media: 'video/*,audio/*', fonts: '.ttf,.otf,.woff,.woff2', any: '*' }[filter];
    const files = await chooseBrowserFiles(accept, multiple);
    const out: string[] = [];
    try {
      for (const f of files) out.push(await upload(f));
    } catch (e) {
      this.fail(e);
    }
    return out;
  }

  async importFiles(files: File[]): Promise<string[]> {
    const out: string[] = [];
    for (const f of files) out.push(await upload(f));
    return out;
  }

  /** Updates objects by id with a mutator (one undo step). */
  async updateObjects(label: string, ids: string[], mutate: (o: Obj) => void) {
    await this.commitPage(label, (p) => {
      for (const o of p.objects) if (ids.includes(o.id)) mutate(o);
    });
  }

  async deleteSelected() {
    const ids = this.selection.filter((id) => !this.page?.objects.find((o) => o.id === id)?.locked);
    if (!ids.length) return;
    await this.commitPage(ids.length > 1 ? 'Delete objects' : 'Delete object', (p) => {
      p.objects = p.objects.filter((o) => !ids.includes(o.id));
    });
    this.selection = [];
  }

  copy(cut = false) {
    if (!this.selected.length) return;
    this.clipboard = $state.snapshot(this.selected) as Obj[];
    if (cut) void this.deleteSelected();
    else this.notify(`Copied ${this.clipboard.length} object${this.clipboard.length > 1 ? 's' : ''}`);
  }

  async paste(offset = 24) {
    if (!this.clipboard.length) return;
    try {
      const copies = await call<Obj[]>('clone_objects', { objects: this.clipboard });
      for (const c of copies) {
        c.frame.x += offset;
        c.frame.y += offset;
      }
      this.clipboard = copies.map((c) => ({ ...c, frame: { ...c.frame } }));
      const ok = await this.commitPage('Paste', (p) => p.objects.push(...copies));
      if (ok) this.setSelection(copies.map((c) => c.id));
    } catch (e) {
      this.fail(e);
    }
  }

  async duplicateSelected() {
    if (!this.selected.length) return;
    this.clipboard = $state.snapshot(this.selected) as Obj[];
    await this.paste(24);
  }

  async nudge(dx: number, dy: number) {
    const ids = this.selection;
    if (!ids.length) return;
    await this.updateObjects('Nudge', ids, (o) => {
      o.frame.x += dx;
      o.frame.y += dy;
    });
  }

  async reorder(order: Order) {
    const ids = this.selection;
    if (!ids.length) return;
    await this.commitPage('Arrange', (p) => {
      const sel = p.objects.filter((o) => ids.includes(o.id));
      const rest = p.objects.filter((o) => !ids.includes(o.id));
      if (order === 'front') p.objects = [...rest, ...sel];
      else if (order === 'back') p.objects = [...sel, ...rest];
      else {
        const objs = p.objects;
        if (order === 'forward') {
          for (let i = objs.length - 2; i >= 0; i--) {
            if (ids.includes(objs[i].id) && !ids.includes(objs[i + 1].id)) [objs[i], objs[i + 1]] = [objs[i + 1], objs[i]];
          }
        } else {
          for (let i = 1; i < objs.length; i++) {
            if (ids.includes(objs[i].id) && !ids.includes(objs[i - 1].id)) [objs[i], objs[i - 1]] = [objs[i - 1], objs[i]];
          }
        }
      }
    });
  }

  async align(kind: Align) {
    const ids = this.selection;
    if (!ids.length || !this.book) return;
    const page = this.book.page_size;
    // One object aligns to the page; several align to their common bounds.
    const bounds: Rect = ids.length > 1 ? (unionRects(this.selected.map(aabb)) as Rect) : { x: 0, y: 0, w: page.w, h: page.h };
    await this.updateObjects('Align', ids, (o) => {
      const b = aabb(o);
      const dx = { left: bounds.x - b.x, center: bounds.x + bounds.w / 2 - (b.x + b.w / 2), right: bounds.x + bounds.w - (b.x + b.w) }[kind as 'left'] ?? 0;
      const dy = { top: bounds.y - b.y, middle: bounds.y + bounds.h / 2 - (b.y + b.h / 2), bottom: bounds.y + bounds.h - (b.y + b.h) }[kind as 'top'] ?? 0;
      o.frame.x = Math.round(o.frame.x + dx);
      o.frame.y = Math.round(o.frame.y + dy);
    });
  }

  // ---------------------------------------------------------------- text threads & flow

  findObject(id: string): { page: Page; obj: Obj } | null {
    if (!this.book) return null;
    for (const p of this.book.pages) {
      const o = p.objects.find((x) => x.id === id);
      if (o) return { page: p, obj: o };
    }
    for (const m of this.book.masters ?? []) {
      const o = [...(m.below ?? []), ...(m.above ?? [])].find((x) => x.id === id);
      if (o) return { page: { id: 'master:' + m.id, title: m.name, background: m.background, objects: [...(m.below ?? []), ...(m.above ?? [])] }, obj: o };
    }
    return null;
  }

  findAllTextObjects(): { pageId: string; pageTitle: string; pageIndex: number; obj: Obj }[] {
    if (!this.book) return [];
    const list: { pageId: string; pageTitle: string; pageIndex: number; obj: Obj }[] = [];
    this.book.pages.forEach((p, idx) => {
      for (const o of p.objects) {
        if (o.kind.type === 'text') {
          list.push({ pageId: p.id, pageTitle: p.title || `Page ${idx + 1}`, pageIndex: idx, obj: o });
        }
      }
    });
    return list;
  }

  findIncomingThread(targetId: string): { pageId: string; pageTitle: string; pageIndex: number; obj: Obj } | null {
    if (!this.book) return null;
    for (let idx = 0; idx < this.book.pages.length; idx++) {
      const p = this.book.pages[idx];
      for (const o of p.objects) {
        if (o.kind.type === 'text' && o.kind.next_box === targetId) {
          return { pageId: p.id, pageTitle: p.title || `Page ${idx + 1}`, pageIndex: idx, obj: o };
        }
      }
    }
    return null;
  }

  async linkTextBox(fromId: string, toId: string | null) {
    const loc = this.findObject(fromId);
    if (!loc) return;
    if (loc.page.id === this.pageId) {
      await this.updateObjects('Link text box', [fromId], (o) => {
        if (o.kind.type === 'text') {
          if (toId) o.kind.next_box = toId;
          else delete o.kind.next_box;
        }
      });
    } else {
      const copy = $state.snapshot(loc.page) as Page;
      const o = copy.objects.find((x) => x.id === fromId);
      if (o && o.kind.type === 'text') {
        if (toId) o.kind.next_box = toId;
        else delete o.kind.next_box;
        await this.edit('Link text box', [{ op: 'set_page', page: copy }]);
      }
    }
  }

  async jumpToObject(objId: string) {
    const loc = this.findObject(objId);
    if (!loc) return;
    if (this.pageId !== loc.page.id) {
      await this.selectPage(loc.page.id);
    }
    this.setSelection([loc.obj.id]);
  }

  async createLinkedBox(sourceId: string, targetMode: 'next_page' | 'this_page') {
    if (!this.book) return;
    const loc = this.findObject(sourceId);
    if (!loc || loc.obj.kind.type !== 'text') return;
    try {
      const newObj = await call<Obj>('new_object', { kind: 'text', assets: [] });
      if (newObj.kind.type === 'text') {
        const srcKind = loc.obj.kind;
        newObj.kind.font_family = srcKind.font_family;
        newObj.kind.font_size = srcKind.font_size;
        newObj.kind.color = srcKind.color;
        newObj.kind.line_height = srcKind.line_height;
        newObj.kind.letter_spacing = srcKind.letter_spacing;
        newObj.kind.padding = srcKind.padding;
        newObj.kind.columns = srcKind.columns;
        newObj.kind.column_gap = srcKind.column_gap;
        newObj.kind.valign = srcKind.valign;
        newObj.kind.scrollable = srcKind.scrollable;
        newObj.name = (loc.obj.name || 'Text') + ' (Cont.)';
        newObj.kind.html = '';
      }

      if (targetMode === 'this_page') {
        const pw = this.book.page_size.w;
        const ph = this.book.page_size.h;
        const sf = loc.obj.frame;
        newObj.frame = { ...sf };
        if (sf.x + sf.w * 2 + 20 <= pw) {
          newObj.frame.x = Math.round(sf.x + sf.w + 20);
        } else if (sf.y + sf.h * 2 + 20 <= ph) {
          newObj.frame.y = Math.round(sf.y + sf.h + 20);
        } else {
          newObj.frame.x = Math.round(Math.min(pw - sf.w, sf.x + 30));
          newObj.frame.y = Math.round(Math.min(ph - sf.h, sf.y + 30));
        }

        await this.commitPage('Create linked text box', (p) => {
          const src = p.objects.find((x) => x.id === sourceId);
          if (src && src.kind.type === 'text') {
            src.kind.next_box = newObj.id;
          }
          p.objects.push(newObj);
        });
        this.setSelection([newObj.id]);
        this.notify('Created and linked text box on current page');
      } else {
        const curIndex = this.book.pages.findIndex((p) => p.id === loc.page.id);
        newObj.frame = { ...loc.obj.frame };

        if (curIndex >= 0 && curIndex + 1 < this.book.pages.length) {
          const targetPage = $state.snapshot(this.book.pages[curIndex + 1]) as Page;
          targetPage.objects.push(newObj);

          const sourcePage = $state.snapshot(loc.page) as Page;
          const src = sourcePage.objects.find((x) => x.id === sourceId);
          if (src && src.kind.type === 'text') {
            src.kind.next_box = newObj.id;
          }

          await this.edit('Create linked text box on next page', [
            { op: 'set_page', page: sourcePage },
            { op: 'set_page', page: targetPage },
          ]);
          await this.selectPage(targetPage.id);
          this.setSelection([newObj.id]);
          this.notify(`Created linked text box on ${targetPage.title || 'Page ' + (curIndex + 2)}`);
        } else {
          const newP = await call<Page>('new_page', { title: `Page ${this.book.pages.length + 1}` });
          newP.objects.push(newObj);

          const sourcePage = $state.snapshot(loc.page) as Page;
          const src = sourcePage.objects.find((x) => x.id === sourceId);
          if (src && src.kind.type === 'text') {
            src.kind.next_box = newObj.id;
          }

          const insertIndex = this.book.pages.length;
          await this.edit('Create linked text box on new page', [
            { op: 'set_page', page: sourcePage },
            { op: 'insert_page', index: insertIndex, page: newP },
          ]);
          await this.selectPage(newP.id);
          this.setSelection([newObj.id]);
          this.notify(`Created new page with linked text box`);
        }
      }
    } catch (e) {
      this.fail(e);
    }
  }

  async pushOverflow(sourceId: string) {
    const loc = this.findObject(sourceId);
    if (!loc || loc.obj.kind.type !== 'text' || !loc.obj.kind.next_box) return;
    const targetLoc = this.findObject(loc.obj.kind.next_box);
    if (!targetLoc || targetLoc.obj.kind.type !== 'text') {
      this.notify('Target linked box not found in book', 'error');
      return;
    }

    const html = loc.obj.kind.html || '';
    if (!html.trim()) {
      this.notify('No text content in source box to flow');
      return;
    }

    const parser = new DOMParser();
    const doc = parser.parseFromString(html, 'text/html');
    const nodes = Array.from(doc.body.children);
    if (nodes.length <= 1) {
      const text = doc.body.textContent || '';
      const words = text.split(/\s+/).filter(Boolean);
      if (words.length > 20) {
        const half = Math.floor(words.length / 2);
        const keepHtml = `<p>${words.slice(0, half).join(' ')}</p>`;
        const flowHtml = `<p>${words.slice(half).join(' ')}</p>`;
        await this.applySplitText(loc, targetLoc, keepHtml, flowHtml);
        return;
      }
      this.notify('Text is too short to split into overflow');
      return;
    }

    const splitIndex = Math.max(1, Math.floor(nodes.length / 2));
    const keepHtml = nodes.slice(0, splitIndex).map((n) => n.outerHTML).join('');
    const flowHtml = nodes.slice(splitIndex).map((n) => n.outerHTML).join('');
    await this.applySplitText(loc, targetLoc, keepHtml, flowHtml);
  }

  private async applySplitText(
    srcLoc: { page: Page; obj: Obj },
    tgtLoc: { page: Page; obj: Obj },
    keepHtml: string,
    flowHtml: string
  ) {
    const existingTargetHtml = tgtLoc.obj.kind.type === 'text' ? (tgtLoc.obj.kind.html || '') : '';
    const newTargetHtml = existingTargetHtml ? (flowHtml + existingTargetHtml) : flowHtml;

    if (srcLoc.page.id === tgtLoc.page.id) {
      await this.commitPage('Flow overflow text', (p) => {
        const s = p.objects.find((x) => x.id === srcLoc.obj.id);
        const t = p.objects.find((x) => x.id === tgtLoc.obj.id);
        if (s && s.kind.type === 'text') s.kind.html = keepHtml;
        if (t && t.kind.type === 'text') t.kind.html = newTargetHtml;
      });
    } else {
      const srcPage = $state.snapshot(srcLoc.page) as Page;
      const tgtPage = $state.snapshot(tgtLoc.page) as Page;
      const s = srcPage.objects.find((x) => x.id === srcLoc.obj.id);
      const t = tgtPage.objects.find((x) => x.id === tgtLoc.obj.id);
      if (s && s.kind.type === 'text') s.kind.html = keepHtml;
      if (t && t.kind.type === 'text') t.kind.html = newTargetHtml;

      await this.edit('Flow overflow across pages', [
        { op: 'set_page', page: srcPage },
        { op: 'set_page', page: tgtPage },
      ]);
    }
    this.notify(`Pushed overflow to ${tgtLoc.obj.name || 'target box'} on ${tgtLoc.page.title}`);
  }

  // ---------------------------------------------------------------- pages

  async addPage() {
    try {
      const page = await call<Page>('new_page', { title: '' });
      const index = this.pageIndex + 1;
      if (await this.edit('Add page', [{ op: 'insert_page', index, page }])) await this.selectPage(page.id);
    } catch (e) {
      this.fail(e);
    }
  }

  async duplicatePage(id: string) {
    try {
      const page = await call<Page>('duplicate_page', { id });
      const index = (this.book?.pages.findIndex((p) => p.id === id) ?? 0) + 1;
      if (await this.edit('Duplicate page', [{ op: 'insert_page', index, page }])) await this.selectPage(page.id);
    } catch (e) {
      this.fail(e);
    }
  }

  async deletePage(id: string) {
    if ((this.book?.pages.length ?? 0) <= 1) return this.notify('A book needs at least one page', 'error');
    const idx = this.book?.pages.findIndex((p) => p.id === id) ?? 0;
    const next = this.book?.pages[idx + 1] ?? this.book?.pages[idx - 1];
    if (await this.edit('Delete page', [{ op: 'remove_page', id }]) && next && this.pageId === id) await this.selectPage(next.id);
  }

  async movePage(id: string, to: number) {
    await this.edit('Move page', [{ op: 'move_page', id, to }]);
  }

  async setMeta(meta: Metadata) {
    await this.edit('Edit book details', [{ op: 'set_meta', meta }]);
  }

  async setProps(props: BookProps) {
    await this.edit('Edit book settings', [{ op: 'set_book_props', props }]);
  }

  // ---------------------------------------------------------------- checks, preview, export

  async validate() {
    try {
      this.issues = await call<Issue[]>('validate');
    } catch (e) {
      this.fail(e);
    }
  }

  async startPreview() {
    await this.run(async () => {
      const r = await call<{ base: string }>('preview_build');
      this.previewBase = r.base;
      this.preview = true;
    });
  }

  async exportEpub() {
    await this.run(async () => {
      const name = (this.status.title || 'book').replace(/[^\w\- ]+/g, '').trim() || 'book';
      let out: string | null = null;
      try {
        out = await call<string | null>('pick_save', { title: 'Export EPUB', name: `${name}.epub`, ext: 'epub' });
        if (out === null) return;
      } catch (e) {
        if (!(e instanceof ApiError) || !/dialogs/.test(e.message)) throw e;
        out = prompt('Save the EPUB as (full path):', `${this.status.root ?? '.'}/../${name}.epub`);
        if (!out) return;
      }
      const rep = await call<{ pages: number; assets: number; warnings: string[]; out: string }>('export_epub', { out });
      this.notify(`Exported ${rep.pages} pages and ${rep.assets} files to ${rep.out}` + (rep.warnings.length ? ` (${rep.warnings.length} warnings)` : ''));
    });
  }

  async exportPubcoder() {
    await this.run(async () => {
      const name = (this.status.title || 'book').replace(/[^\w\- ]+/g, '').trim() || 'book';
      let out: string | null = null;
      try {
        out = await call<string | null>('pick_save', { title: 'Export PubCoder Package', name: `${name}.pubcoder`, ext: 'pubcoder' });
        if (out === null) return;
      } catch (e) {
        if (!(e instanceof ApiError) || !/dialogs/.test(e.message)) throw e;
        out = prompt('Save the PubCoder package as (full path):', `${this.status.root ?? '.'}/../${name}.pubcoder`);
        if (!out) return;
      }
      await call<{ out: string }>('export_pubcoder', { out });
      this.notify(`Exported PubCoder package to ${out}`);
    });
  }

  async exportWeb() {
    await this.run(async () => {
      const name = (this.status.title || 'book').replace(/[^\w\- ]+/g, '').trim() || 'book';
      let out: string | null = null;
      try {
        out = await call<string | null>('pick_save', { title: 'Export Standalone Web Publication', name: `${name}-web`, ext: 'html' });
        if (out === null) return;
      } catch (e) {
        if (!(e instanceof ApiError) || !/dialogs/.test(e.message)) throw e;
        out = prompt('Save the Web publication folder as (full path):', `${this.status.root ?? '.'}/../${name}-web`);
        if (!out) return;
      }
      const rep = await call<{ pages: number; assets: number; warnings: string[]; out: string }>('export_web', { out });
      this.notify(`Exported standalone Web player with ${rep.pages} pages to ${rep.out}`);
    });
  }

  async exportPdf() {
    await this.run(async () => {
      const name = (this.status.title || 'book').replace(/[^\w\- ]+/g, '').trim() || 'book';
      let out: string | null = null;
      try {
        out = await call<string | null>('pick_save', { title: 'Export PDF Document', name: `${name}.pdf`, ext: 'pdf' });
        if (out === null) return;
      } catch (e) {
        if (!(e instanceof ApiError) || !/dialogs/.test(e.message)) throw e;
        out = prompt('Save the PDF as (full path):', `${this.status.root ?? '.'}/../${name}.pdf`);
        if (!out) return;
      }
      await call<{ out: string }>('export_pdf', { out });
      this.notify(`Exported PDF document to ${out}`);
    });
  }

  async exportIbooks() {
    await this.run(async () => {
      const name = (this.status.title || 'book').replace(/[^\w\- ]+/g, '').trim() || 'book';
      let out: string | null = null;
      try {
        out = await call<string | null>('pick_save', { title: 'Export Apple iBooks (.ibooks)', name: `${name}.ibooks`, ext: 'ibooks' });
        if (out === null) return;
      } catch (e) {
        if (!(e instanceof ApiError) || !/dialogs/.test(e.message)) throw e;
        out = prompt('Save the iBooks file as (full path):', `${this.status.root ?? '.'}/../${name}.ibooks`);
        if (!out) return;
      }
      const rep = await call<{ pages: number; assets: number; warnings: string[]; out: string }>('export_ibooks', { out });
      this.notify(`Exported Apple iBooks publication with ${rep.pages} pages to ${rep.out}` + (rep.warnings?.length ? ` (${rep.warnings.length} warnings)` : ''));
    });
  }

  async exportIba() {
    await this.run(async () => {
      const name = (this.status.title || 'book').replace(/[^\w\- ]+/g, '').trim() || 'book';
      let out: string | null = null;
      try {
        out = await call<string | null>('pick_save', { title: 'Export iBooks Author (.iba)', name: `${name}.iba`, ext: 'iba' });
        if (out === null) return;
      } catch (e) {
        if (!(e instanceof ApiError) || !/dialogs/.test(e.message)) throw e;
        out = prompt('Save the iBooks Author file as (full path):', `${this.status.root ?? '.'}/../${name}.iba`);
        if (!out) return;
      }
      const rep = await call<{ pages: number; assets: number; warnings: string[]; out: string }>('export_ibooks', { out });
      this.notify(`Exported iBooks Author document with ${rep.pages} pages to ${rep.out}` + (rep.warnings?.length ? ` (${rep.warnings.length} warnings)` : ''));
    });
  }
}

export const ed = new EditorStore();

if (typeof window !== 'undefined') {
  (window as unknown as { __colophon_set_opening?: (n: string | null) => void }).__colophon_set_opening = (name: string | null) => {
    ed.opening = name;
    if (name) void ed.pollOpening();
  };
}
