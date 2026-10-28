// Mirrors crates/colophon-core/src/model.rs. Fields the backend omits when they hold their
// default are optional here.

export type Color = string; // "#rrggbb" or "#rrggbbaa"

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}
export interface Size {
  w: number;
  h: number;
}

export interface Border {
  color: Color;
  width: number;
  style?: 'solid' | 'dashed' | 'dotted';
}
export interface Shadow {
  color: Color;
  dx: number;
  dy: number;
  blur: number;
  spread?: number;
}
export interface Appearance {
  fill?: Color;
  border?: Border;
  radius?: number;
  shadow?: Shadow;
}

export type Target = 'this' | { object: string } | { tag: string };
export type EffectKind = 'none' | 'fade' | 'zoom' | 'slide_up' | 'slide_down' | 'slide_left' | 'slide_right';
export interface Effect {
  kind?: EffectKind;
  duration_ms?: number;
}
export type Action =
  | { do: 'show' | 'hide' | 'toggle'; targets: Target[]; effect?: Effect }
  | { do: 'go_to_page'; page: string }
  | { do: 'next_page' }
  | { do: 'prev_page' }
  | { do: 'open_url'; url: string }
  | { do: 'script'; code: string };
export interface Binding {
  on: 'tap' | 'load';
  actions: Action[];
}

export interface TextBox {
  type: 'text';
  html: string;
  valign?: 'top' | 'middle' | 'bottom';
  padding?: number;
  font_family?: string;
  font_size?: number;
  color?: Color;
  line_height?: number;
  letter_spacing?: number;
  columns?: number;
  column_gap?: number;
  column_rule?: string;
  text_align?: 'left' | 'center' | 'right' | 'justify';
  text_indent?: number;
  hyphens?: boolean;
  scrollable?: boolean;
  selectable?: boolean;
  next_box?: string;
}
export interface ImageBox {
  type: 'image';
  src: string;
  fit?: 'contain' | 'cover' | 'fill';
  zoom?: number;
  pan_x?: number;
  pan_y?: number;
  magnify?: boolean;
}
export interface ShapeBox {
  type: 'shape';
  geometry?: 'rect' | 'ellipse';
  pattern?: string;
}
export interface ButtonBox {
  type: 'button';
  title: string;
  font_family?: string;
  font_size?: number;
  color?: Color;
}
export interface GalleryItem {
  src: string;
  caption?: string;
  alt?: string;
}
export interface GalleryBox {
  type: 'gallery';
  items: GalleryItem[];
  title?: string;
  arrows?: boolean;
  thumbnails?: boolean;
  captions?: boolean;
  fullscreen?: boolean;
  accent?: Color;
  text_color?: Color;
  font_family?: string;
}
export interface Answer {
  id: string;
  text: string;
  correct?: boolean;
  feedback?: string;
}
export interface Question {
  id: string;
  text: string;
  answers: Answer[];
  explanation?: string;
}
export interface QuizBox {
  type: 'quiz';
  title?: string;
  layout?: 'paged' | 'scroll';
  questions: Question[];
  show_missed?: boolean;
  allow_reset?: boolean;
  accent?: Color;
  text_color?: Color;
  font_family?: string;
  font_size?: number;
}
export interface MediaBox {
  type: 'media';
  media?: 'video' | 'audio';
  src: string;
  poster?: string;
  controls?: boolean;
  autoplay?: boolean;
  loop?: boolean;
  muted?: boolean;
}
export interface PanZoomBox {
  type: 'pan_zoom';
  src: string;
  pan?: boolean;
  zoom?: boolean;
  max_zoom?: number;
}
export interface HtmlBox {
  type: 'html';
  html: string;
  scrollable?: boolean;
}
export interface GroupBox {
  type: 'group';
  children: Obj[];
}
export type Kind = TextBox | ImageBox | ShapeBox | ButtonBox | GalleryBox | QuizBox | MediaBox | PanZoomBox | HtmlBox | GroupBox;

export interface Obj {
  id: string;
  name?: string;
  frame: Rect;
  rotation?: number;
  opacity?: number;
  hidden?: boolean;
  locked?: boolean;
  tags?: string[];
  alt?: string;
  decorative?: boolean;
  appearance?: Appearance;
  class?: string;
  css?: string;
  bindings?: Binding[];
  kind: Kind;
}

export interface Page {
  id: string;
  title: string;
  chapter?: string;
  master?: string;
  no_master?: boolean;
  background?: Color;
  objects: Obj[];
}
export interface Master {
  id: string;
  name: string;
  background?: Color;
  below?: Obj[];
  above?: Obj[];
}
export interface Metadata {
  title: string;
  authors?: string[];
  language: string;
  publisher?: string;
  description?: string;
  rights?: string;
  identifier?: string;
}
export interface FontFace {
  family: string;
  weight: number;
  italic?: boolean;
  src: string;
}
export interface Book {
  format_version: number;
  meta: Metadata;
  page_size: Size;
  fonts?: FontFace[];
  css?: string;
  js?: string;
  default_master?: string;
  cover?: string;
  masters?: Master[];
  pages: Page[];
}
export interface BookProps {
  page_size: Size;
  fonts: FontFace[];
  css: string;
  js?: string;
  default_master?: string | null;
  cover?: string | null;
}

export type Op =
  | { op: 'set_page'; page: Page }
  | { op: 'insert_page'; index: number; page: Page }
  | { op: 'remove_page'; id: string }
  | { op: 'move_page'; id: string; to: number }
  | { op: 'set_meta'; meta: Metadata }
  | { op: 'set_book_props'; props: BookProps }
  | { op: 'set_masters'; masters: Master[] };

// ---- backend responses

export interface PageStub {
  id: string;
  title: string;
  chapter?: string | null;
  objects: number;
}
export interface Status {
  open: boolean;
  root: string | null;
  backing_file?: string | null;
  /** Where the first in-place save of this session kept a copy of the original file. */
  last_backup?: string | null;
  title: string;
  dirty: boolean;
  can_undo: boolean;
  can_redo: boolean;
  undo_label: string | null;
  redo_label: string | null;
  pages: PageStub[];
  page_size: Size;
  masters: { id: string; name: string }[];
  default_master: string | null;
  opening?: string | null;
}
export interface Rendered {
  id: string;
  html: string;
  style: string;
}
export interface Touched {
  pages: string[];
  structure: boolean;
  book: boolean;
}
export interface Outcome {
  touched: Touched;
  pages: Page[];
  rendered: Rendered[];
  status: Status;
}
export interface Styles {
  fonts: string;
  widgets: string;
  book: string;
}
export interface Issue {
  severity: 'info' | 'warning' | 'error';
  code: string;
  page: string | null;
  object: string | null;
  message: string;
}
export interface AssetInfo {
  path: string;
  kind: 'image' | 'video' | 'audio' | 'font' | 'other';
  bytes: number;
  width: number | null;
  height: number | null;
}
export interface Recent {
  path: string;
  title: string;
}
export interface ImportReport {
  title: string;
  pages: number;
  objects: number;
  assets: number;
  asset_bytes: number;
  /** Source object kinds with no Colophon equivalent, with how many of each. */
  unsupported: Record<string, number>;
  warnings: string[];
  /** The new project folder, and the file it was made from. */
  path: string;
  source: string;
}
export interface ImportResult {
  status: Status;
  report: ImportReport;
}
export interface ImportDefaults {
  dest_dir: string | null;
  /** File types the backend can import, without the dot. */
  extensions: string[];
}
