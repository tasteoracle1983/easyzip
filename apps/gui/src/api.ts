import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { t } from "./i18n";

export type Entry = {
  path: string;
  is_dir: boolean;
  size: number;
  compressed_size: number;
  mtime: string | null;
};

export type ArchiveView = {
  path: string;
  name: string;
  entries: Entry[];
  total_size: number;
  encrypted: boolean;
};

export type PreviewData = {
  kind: string;
  name: string;
  text: string | null;
  data_url: string | null;
  truncated: boolean;
  size: number;
  staging_path: string | null;
};

export type FidelityResult = {
  pdf_url: string;
  cached: boolean;
};

// —— Office 原生秒开层（Rust core-formats 结构化 JSON）——
export type QuickSpan = { text: string; bold?: boolean; italic?: boolean };

export type QuickBlock =
  | { type: "Heading"; level: number; spans: QuickSpan[] }
  | { type: "Paragraph"; spans: QuickSpan[] }
  | { type: "ListItem"; depth: number; spans: QuickSpan[] }
  | { type: "Table"; rows: string[][] }
  | { type: "PageBreak" }
  | { type: "Image" };

export type QuickSheet = {
  name: string;
  rows: { text: string; numeric?: boolean }[][];
  more_rows: boolean;
  more_cols: boolean;
  truncated: boolean;
};

export type QuickSlide = { title: string; lines: [number, string][] };

export type QuickOfficeDoc =
  | { kind: "docx"; blocks: QuickBlock[]; truncated: boolean }
  | { kind: "xlsx"; sheets: QuickSheet[] }
  | { kind: "pptx"; slides: QuickSlide[]; thumbnail: string; thumbnail_is_png: boolean };

export type TaskStatus = "running" | "done" | "failed";

export type TaskUpdate = {
  id: string;
  title: string;
  kind: "extract" | "compress";
  status: TaskStatus;
  done: number;
  total: number;
  message?: string | null;
};

export type ArchiveFormat = "zip" | "7z" | "zst";

export type ConvertResult = {
  dest: string;
  size: number;
};

export type CompressRequest = {
  paths: string[];
  output: string;
  password?: string | null;
  level?: number;
  format?: ArchiveFormat;
  /** 分卷大小（字节，仅 7z）；省略 = 不分卷 */
  volumeSize?: number | null;
  /** 排除规则（glob，匹配相对路径或文件名） */
  excludes?: string[] | null;
};

export type ExtractRequest = {
  archive: string;
  dest: string;
  password?: string | null;
};

export const api = {
  openArchive: (path: string, password?: string | null) =>
    invoke<ArchiveView>("open_archive", { path, password: password ?? null }),
  openNestedArchive: (
    archivePath: string,
    entry: string,
    password?: string | null,
    entryPassword?: string | null,
  ) =>
    invoke<ArchiveView>("open_nested_archive", {
      archive: archivePath,
      entry,
      password: password ?? null,
      entryPassword: entryPassword ?? null,
    }),
  cleanupNested: (path: string) => invoke<void>("cleanup_nested", { path }),
  recent: () => invoke<string[]>("recent_archives"),
  startExtract: (req: ExtractRequest) => invoke<string>("start_extract", { req }),
  startCompress: (req: CompressRequest) => invoke<string>("start_compress", { req }),
  cancelTask: (id: string) => invoke<void>("cancel_task", { id }),
  convertArchive: (
    archive: string,
    format: ArchiveFormat,
    password?: string | null,
  ) =>
    invoke<ConvertResult>("convert_archive", {
      req: { archive, format, password: password ?? null },
    }),
  archiveSha256: (path: string) => invoke<string>("archive_sha256", { path }),
  reveal: (path: string) => invoke<void>("reveal_in_explorer", { path }),
  copyEntries: (archive: string, entries: string[], password?: string | null) =>
    invoke<number>("copy_entries", { archive, entries, password: password ?? null }),
  extractEntries: (
    archive: string,
    entries: string[],
    dest: string,
    password?: string | null,
  ) => invoke<number>("extract_entries", { archive, entries, dest, password: password ?? null }),
  previewEntry: (archive: string, entry: string, password?: string | null) =>
    invoke<PreviewData>("preview_entry", { archive, entry, password: password ?? null }),
  officeFidelity: (source: string, name: string) =>
    invoke<FidelityResult>("office_fidelity_preview", { source, name }),
  quickOfficePreview: (source: string, name: string) =>
    invoke<QuickOfficeDoc>("quick_office_preview", { source, name }),
  openEntry: (archive: string, entry: string, password?: string | null) =>
    invoke<void>("open_entry", { archive, entry, password: password ?? null }),
  addEntries: (archive: string, paths: string[], prefix: string, password?: string | null) =>
    invoke<number>("add_entries", { archive, paths, prefix, password: password ?? null }),
  removeEntries: (archive: string, entries: string[], password?: string | null) =>
    invoke<number>("remove_entries", { archive, entries, password: password ?? null }),
  clipUsage: () => invoke<number>("clip_usage"),
  cleanClip: () => invoke<number>("clean_clip"),
  cleanClipAll: () => invoke<number>("clean_clip_all"),
  setWindowTheme: (mode: "system" | "light" | "dark") =>
    invoke<void>("set_window_theme", { mode }),
  takeLaunchIntent: () => invoke<LaunchIntent>("take_launch_intent"),
  getSettings: () =>
    invoke<AppSettings>("get_settings"),
  setSettings: (settings: AppSettings) =>
    invoke<void>("set_settings", { settings }),
  setDropScope: (scope: "app" | "browse") =>
    invoke<void>("set_drop_scope", { scope }),
};

export type LaunchIntent = {
  open: string | null;
  extract: string | null;
  compress: string[];
};

export type AppSettings = {
  resident: boolean;
  hotkey_enabled: boolean;
  /** 全局热键组合（tauri 格式，如 "ctrl+alt+z"）；null = 默认 Ctrl+Alt+Z */
  hotkey?: string | null;
  /** 后端语言（通知/托盘/右键菜单），"zh-CN" / "en-US"；null = 跟随系统 */
  lang?: string | null;
  autostart: boolean;
  last_format: string | null;
  last_level: number | null;
};

export function onSettingsChanged(handler: (s: AppSettings) => void) {
  return listen<AppSettings>("settings://changed", (e) => handler(e.payload));
}

export function onSecondInstanceIntent(handler: (intent: LaunchIntent) => void) {
  return listen<LaunchIntent>("single-instance://intent", (e) => handler(e.payload));
}

export function onTaskUpdate(handler: (t: TaskUpdate) => void) {
  return listen<TaskUpdate>("task://update", (e) => handler(e.payload));
}

export function humanSize(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "-";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = bytes;
  let i = 0;
  while (value >= 1024 && i < units.length - 1) {
    value /= 1024;
    i += 1;
  }
  return i === 0 ? `${bytes} B` : `${value.toFixed(1)} ${units[i]}`;
}

export function baseName(p: string): string {
  const parts = p.split(/[\\/]/);
  return parts[parts.length - 1] || p;
}

/** 把底层错误转成用户能看懂的提示：去掉系统噪音，并给常见失败一句可操作的解释。 */
export function friendlyError(err: unknown): string {
  let msg = err instanceof Error ? err.message : String(err);
  msg = msg.replace(/\s*\(os error \d+\)/gi, "").trim();
  if (/找不到指定的文件|No such file/i.test(msg)) {
    return t("err.notFound");
  }
  if (/拒绝访问|Access is denied/i.test(msg)) {
    return t("err.accessDenied");
  }
  if (/密码错误|MaybeBadPassword|bad password/i.test(msg)) {
    return t("err.badPassword");
  }
  return msg;
}
