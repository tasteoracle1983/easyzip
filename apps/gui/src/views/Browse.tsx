import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import type { ArchiveView, Entry } from "../api";
import { api, baseName, friendlyError, humanSize } from "../api";
import { t } from "../i18n";
import { Button, Icon, inputCls, Modal } from "../ui";

type Row = {
  key: string;
  name: string; // 显示名（当前目录浏览时是文件名；搜索时是完整路径）
  path: string; // 勾选 / 复制用的条目路径
  is_dir: boolean;
  size: number;
  compressed_size: number;
  mtime?: string | null; // 最后修改时间 "YYYY-MM-DD HH:mm"
  enterDir?: string; // 点击文件夹时进入的目录（以 / 结尾）
  searchHit?: boolean;
};

type ContextMenu = { x: number; y: number; path?: string } | null;

/** 取父目录，统一以 / 结尾；根目录为 "" */
function parentOf(p: string): string {
  const s = p.replace(/\\/g, "/").replace(/\/+$/, "");
  const i = s.lastIndexOf("/");
  return i < 0 ? "" : s.slice(0, i + 1);
}

function baseOf(p: string): string {
  const s = p.replace(/\\/g, "/").replace(/\/+$/, "");
  const i = s.lastIndexOf("/");
  return i < 0 ? s : s.slice(i + 1);
}

function isDirEntry(e: Entry): boolean {
  return e.is_dir || e.path.replace(/\\/g, "/").endsWith("/");
}

/** 扩展名语法高亮式着色：颜色随主题 code 变量走，10 套主题自动适配 */
const EXT_COLOR_RULES: [RegExp, string][] = [
  [/\.(zip|7z|rar|tar|gz|xz|bz2)$/i, "var(--brand)"],
  [/\.(pdf|docx?|pptx?|ofd)$/i, "var(--code-function)"],
  [/\.(xlsx?|csv|numbers)$/i, "var(--accent)"],
  [/\.(png|jpe?g|gif|webp|bmp|svg|ico)$/i, "var(--code-number)"],
  [/\.(rs|py|js|ts|tsx|jsx|json|html?|css|c|cpp|h|java|go|md|txt|log|ini|toml|ya?ml)$/i, "var(--code-keyword)"],
];

function extColor(name: string): string | undefined {
  for (const [re, color] of EXT_COLOR_RULES) if (re.test(name)) return color;
  return undefined;
}

/** 文件名拆成 主名 + 着色扩展名 两段渲染 */
function FileName({ name, isDir }: { name: string; isDir: boolean }) {
  // 超长名采用「中段省略」：保留头部与尾部（尾部通常是扩展名/区分部分）
  if (name.length > 44) {
    const tail = name.slice(-14);
    const dot = tail.lastIndexOf(".");
    const coloredExt =
      !isDir && dot > 0 ? (
        <span style={{ color: extColor(name) }}>{tail.slice(dot)}</span>
      ) : null;
    return (
      <span className="truncate">
        {name.slice(0, 26)}…{!isDir && dot > 0 ? tail.slice(0, dot) : tail}
        {coloredExt}
      </span>
    );
  }
  if (isDir) return <span className="truncate">{name}/</span>;
  const dot = name.lastIndexOf(".");
  if (dot <= 0) return <span className="truncate">{name}</span>;
  return (
    <span className="truncate">
      {name.slice(0, dot)}
      <span style={{ color: extColor(name) }}>{name.slice(dot)}</span>
    </span>
  );
}

/** 统一的工具条按钮：图标 + 文字，同尺寸同风格 */
function ToolButton({
  icon,
  label,
  title,
  onClick,
  disabled,
  danger,
  shortcut,
}: {
  icon: string;
  label: string;
  title?: string;
  onClick: () => void;
  disabled?: boolean;
  danger?: boolean;
  shortcut?: string;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      disabled={disabled}
      title={shortcut ? `${title ?? label} (${shortcut})` : title ?? label}
      className={`inline-flex h-7 shrink-0 items-center gap-1.5 rounded-md px-2 text-[12px] font-medium transition-colors duration-150 disabled:cursor-not-allowed disabled:opacity-40 ${
        danger
          ? "text-[var(--danger)] hover:bg-[var(--danger)]/10"
          : "text-muted hover:bg-[var(--surface-3)] hover:text-ink"
      }`}
    >
      <Icon name={icon} size={15} />
      <span>{label}</span>
      {shortcut && (
        <span className="ml-0.5 text-[10px] font-normal text-faint/70">{shortcut}</span>
      )}
    </button>
  );
}

export default function Browse({
  archive,
  password,
  onExtract,
  onCopy,
  onAddFiles,
  onDeleteFiles,
  onOpenEntry,
  onPreview,
  previewOpen,
  nested,
  onClose,
}: {
  archive: ArchiveView;
  /** 打开归档所用的密码（null = 无密码），转换/校验等操作复用 */
  password?: string | null;
  onExtract: (entries: string[]) => void;
  onCopy: (entries: string[]) => void;
  onAddFiles: (paths: string[], prefix: string) => void;
  onDeleteFiles: (entries: string[]) => void;
  onOpenEntry: (entry: string) => void;
  onPreview: (entry: string) => void;
  previewOpen: boolean;
  /** 当前在浏览嵌套的内层包：修改类操作全部禁用 */
  nested?: boolean;
  onClose: () => void;
}) {
  const [query, setQuery] = useState("");
  const [sort, setSort] = useState<"name" | "size">("name");
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [currentDir, setCurrentDir] = useState(""); // 当前浏览目录，"" = 归档根
  const [menu, setMenu] = useState<ContextMenu>(null);
  const [confirmDelete, setConfirmDelete] = useState<string[] | null>(null);
  // 格式互转
  const [convertOpen, setConvertOpen] = useState(false);
  const [convertBusy, setConvertBusy] = useState(false);
  const [convertErr, setConvertErr] = useState("");
  const [convertResult, setConvertResult] = useState<{ dest: string; size: number } | null>(null);
  // SHA-256 校验
  const [hashOpen, setHashOpen] = useState(false);
  const [hashBusy, setHashBusy] = useState(false);
  const [hashValue, setHashValue] = useState<string | null>(null);
  const [hashErr, setHashErr] = useState("");
  // RAR 为只读格式（版权限制）；嵌套内层包是临时文件，修改无意义 → 只读
  const readOnly = Boolean(nested) || /\.rar$/i.test(archive.name);
  const [draggingOver, setDraggingOver] = useState(false);

  // 新增文件确认对话框（拖放 / 右键添加共用）
  const [pendingAdd, setPendingAdd] = useState<string[] | null>(null);

  // 鼠标拉选（框选）：在列表空白处按下拖动，选中与矩形相交的行
  const listRef = useRef<HTMLDivElement>(null);
  const [marquee, setMarquee] = useState<{
    left: number;
    top: number;
    width: number;
    height: number;
  } | null>(null);
  const dragRef = useRef<{ x: number; y: number; additive: boolean } | null>(null);
  const suppressClickRef = useRef(false);
  const anchorRef = useRef<string | null>(null); // Shift 范围选择的起点
  const rowsRef = useRef<Row[]>([]); // 键盘事件读取最新行列表（避免声明顺序问题）

  const goUp = useCallback(() => {
    setCurrentDir((prev) => {
      const s = prev.replace(/\/+$/, "");
      const i = s.lastIndexOf("/");
      return i < 0 ? "" : s.slice(0, i + 1);
    });
  }, []);

  // 切换归档时重置浏览位置与选择
  useEffect(() => {
    setCurrentDir("");
    setSelected(new Set());
    setQuery("");
    anchorRef.current = null;
  }, [archive.path]);

  // 监听文件拖放：放到本组件区域时弹出确认框，确认后添加到当前目录
  useEffect(() => {
    let dispose: (() => void) | undefined;
    void getCurrentWebview()
      .onDragDropEvent((event) => {
        const p = event.payload;
        if (p.type === "over" || p.type === "enter") setDraggingOver(true);
        else if (p.type === "leave") setDraggingOver(false);
        else if (p.type === "drop") {
          setDraggingOver(false);
          // App 层监听会处理"打开归档/新建压缩"；这里只接收普通文件拖放。
          if (p.paths.length > 0) setPendingAdd(p.paths);
        }
      })
      .then((un) => {
        dispose = un;
      });
    return () => dispose?.();
  }, []);

  // 键盘：Ctrl/Cmd+C 复制，Backspace 返回上级，Delete 删除选中，Esc 关闭归档
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (previewOpen) return; // Quick Look 打开时由它自己处理键盘
      const el = e.target as HTMLElement | null;
      if (el && (el.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(el.tagName))) return;
      // 确认框打开时：回车确认，其余快捷键一律不触发（Esc 由 Modal 关闭）
      if (pendingAdd !== null || confirmDelete !== null) {
        if (e.key === "Enter") {
          e.preventDefault();
          if (pendingAdd !== null) confirmAdd();
          else confirmDeleteSelected();
        }
        return;
      }
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "u") {
        e.preventDefault();
        if (!readOnly) void pickFilesToAdd();
        return;
      }
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "e") {
        e.preventDefault();
        onExtract([...selected]);
        return;
      }
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "a") {
        e.preventDefault();
        setSelected(new Set(rowsRef.current.map((r) => r.path)));
        anchorRef.current = rowsRef.current[0]?.path ?? null;
        return;
      }
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "c") {
        if (selected.size === 0) return;
        e.preventDefault();
        onCopy([...selected]);
        return;
      }
      if (e.key === "Backspace" && currentDir) {
        e.preventDefault(); // 同时阻止浏览器后退
        goUp();
        return;
      }
      if (e.key === "Delete" && selected.size > 0 && !readOnly) {
        e.preventDefault();
        setConfirmDelete([...selected]);
        return;
      }
      if (e.key === " " && selected.size > 0) {
        e.preventDefault();
        onPreview([...selected][0]);
        return;
      }
      if (e.key === "Enter" && selected.size > 0) {
        e.preventDefault();
        onOpenEntry([...selected][0]);
        return;
      }
      if (e.key === "Escape") {
        // 有对话框 / 右键菜单打开时，Esc 让它们自己处理，不关闭归档
        if (pendingAdd !== null || confirmDelete !== null || menu) return;
        e.preventDefault();
        onClose();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [selected, onCopy, onExtract, onOpenEntry, onPreview, previewOpen, currentDir, goUp, pendingAdd, confirmDelete, menu, onClose, readOnly]);

  // 点击别处关闭右键菜单
  useEffect(() => {
    if (!menu) return;
    const close = () => setMenu(null);
    window.addEventListener("click", close);
    return () => window.removeEventListener("click", close);
  }, [menu]);

  // 所有出现过的目录（含文件推导出的隐含目录），用于构建树
  const dirs = useMemo(() => {
    const set = new Set<string>();
    for (const e of archive.entries) {
      const p = e.path.replace(/\\/g, "/");
      if (isDirEntry(e)) {
        const d = p.replace(/\/+$/, "");
        if (d) set.add(d + "/");
      }
      let parent = parentOf(p);
      while (parent) {
        set.add(parent);
        parent = parentOf(parent.replace(/\/+$/, ""));
      }
    }
    return set;
  }, [archive.entries]);

  // 显式目录条目：路径（带 /）→ 原始条目路径，勾选时用它
  const dirEntryPath = useMemo(() => {
    const map = new Map<string, string>();
    for (const e of archive.entries) {
      if (!isDirEntry(e)) continue;
      const d = e.path.replace(/\\/g, "/").replace(/\/+$/, "");
      if (d) map.set(d + "/", e.path);
    }
    return map;
  }, [archive.entries]);

  const rows = useMemo<Row[]>(() => {
    const q = query.trim().toLowerCase();
    let out: Row[] = [];

    if (q) {
      // 搜索：全局匹配，显示完整路径
      out = archive.entries
        .filter((e) => e.path.toLowerCase().includes(q))
        .map((e) => {
          const p = e.path.replace(/\\/g, "/");
          const dir = isDirEntry(e);
          return {
            key: e.path,
            name: e.path,
            path: e.path,
            is_dir: dir,
            size: e.size,
            compressed_size: e.compressed_size,
            mtime: e.mtime,
            enterDir: dir ? p.replace(/\/+$/, "") + "/" : undefined,
            searchHit: true,
          };
        });
    } else {
      // 树形浏览：当前目录的直接子项
      for (const d of dirs) {
        if (parentOf(d) !== currentDir) continue;
        const name = baseOf(d);
        out.push({
          key: "dir:" + d,
          name,
          path: dirEntryPath.get(d) ?? d,
          is_dir: true,
          size: 0,
          compressed_size: 0,
          enterDir: d,
        });
      }
      for (const e of archive.entries) {
        if (isDirEntry(e)) continue;
        const p = e.path.replace(/\\/g, "/");
        if (parentOf(p) !== currentDir) continue;
        out.push({
          key: "file:" + e.path,
          name: baseOf(p),
          path: e.path,
          is_dir: false,
          size: e.size,
          compressed_size: e.compressed_size,
          mtime: e.mtime,
        });
      }
    }

    out.sort((a, b) => {
      if (a.is_dir !== b.is_dir) return a.is_dir ? -1 : 1;
      if (sort === "size") return b.size - a.size;
      return a.name.localeCompare(b.name, "zh-CN");
    });
    return out;
  }, [archive.entries, query, sort, currentDir, dirs, dirEntryPath]);
  rowsRef.current = rows;

  const files = archive.entries.filter((e) => !isDirEntry(e)).length;
  const dirsCount = archive.entries.length - files;

  const crumbs = useMemo(() => {
    const parts = currentDir.split("/").filter(Boolean);
    return parts.map((part, i) => ({
      label: part,
      dir: parts.slice(0, i + 1).join("/") + "/",
    }));
  }, [currentDir]);

  function enterDir(dir: string) {
    setCurrentDir(dir);
    setQuery("");
  }

  function toggle(path: string) {
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });
  }

  /// 行单击：Ctrl 切换、Shift 范围选、普通单击单选（文件夹则进入）
  function onRowClick(e: React.MouseEvent, row: Row) {
    if (suppressClickRef.current) return;
    if (e.ctrlKey || e.metaKey) {
      toggle(row.path);
      anchorRef.current = row.path;
      return;
    }
    if (e.shiftKey) {
      const anchor = anchorRef.current;
      const i = rows.findIndex((r) => r.path === anchor);
      const j = rows.findIndex((r) => r.path === row.path);
      if (i >= 0 && j >= 0) {
        const lo = Math.min(i, j);
        const hi = Math.max(i, j);
        setSelected(new Set(rows.slice(lo, hi + 1).map((r) => r.path)));
      } else {
        setSelected(new Set([row.path]));
        anchorRef.current = row.path;
      }
      return;
    }
    if (row.is_dir && row.enterDir) {
      enterDir(row.enterDir);
      return;
    }
    setSelected(new Set([row.path]));
    anchorRef.current = row.path;
  }

  // 列表按下：左键在行区域按下即开始跟踪；移动超过阈值才算拉选，否则保留单击行为
  function onListMouseDown(e: React.MouseEvent) {
    if (e.button !== 0) return;
    const target = e.target as HTMLElement;
    if (target.closest("button, input, select")) return;
    dragRef.current = { x: e.clientX, y: e.clientY, additive: e.shiftKey };
    setMarquee({ left: e.clientX, top: e.clientY, width: 0, height: 0 });
  }

  // 拉选过程：跟踪鼠标并更新矩形，mouseup 时勾选相交的行
  useEffect(() => {
    if (!marquee) return;
    const onMove = (e: MouseEvent) => {
      const start = dragRef.current;
      if (!start) return;
      if (Math.abs(e.clientX - start.x) < 4 && Math.abs(e.clientY - start.y) < 4) return;
      setMarquee({
        left: Math.min(start.x, e.clientX),
        top: Math.min(start.y, e.clientY),
        width: Math.abs(e.clientX - start.x),
        height: Math.abs(e.clientY - start.y),
      });
    };
    const onUp = (e: MouseEvent) => {
      const start = dragRef.current;
      dragRef.current = null;
      setMarquee(null);
      if (!start) return;
      const moved =
        Math.abs(e.clientX - start.x) >= 4 || Math.abs(e.clientY - start.y) >= 4;
      if (!moved) return; // 单击，交给行 onClick 处理
      const left = Math.min(start.x, e.clientX);
      const right = Math.max(start.x, e.clientX);
      const top = Math.min(start.y, e.clientY);
      const bottom = Math.max(start.y, e.clientY);
      const picked = new Set<string>();
      listRef.current?.querySelectorAll<HTMLElement>("[data-row-path]").forEach((node) => {
        const r = node.getBoundingClientRect();
        if (r.right >= left && r.left <= right && r.bottom >= top && r.top <= bottom) {
          const path = node.dataset.rowPath;
          if (path) picked.add(path);
        }
      });
      setSelected((prev) => {
        // 普通拉选为「切换」：框内已选的取消、未选的勾选，再拉一次即可取消上一次的选择。
        // Shift+拉选仍为纯追加。
        const next = new Set(prev);
        picked.forEach((p) => {
          if (start.additive) next.add(p);
          else if (next.has(p)) next.delete(p);
          else next.add(p);
        });
        return next;
      });
      // 拉选结束会紧跟一个 click，抑制它避免误进入文件夹 / 误切换勾选
      suppressClickRef.current = true;
      window.setTimeout(() => {
        suppressClickRef.current = false;
      }, 0);
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
    return () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };
  }, [marquee !== null]);

  function onRowContext(e: React.MouseEvent, row: Row) {
    e.preventDefault();
    e.stopPropagation();
    if (!selected.has(row.path)) setSelected(new Set([row.path]));
    setMenu({ x: e.clientX, y: e.clientY, path: row.path });
  }

  async function pickFilesToAdd() {
    const picked = await openDialog({ multiple: true, directory: false });
    const paths = typeof picked === "string" ? [picked] : picked;
    if (paths && paths.length > 0) setPendingAdd(paths);
  }

  /// 确认添加（按钮与 Enter 共用）
  function confirmAdd() {
    if (!pendingAdd) return;
    onAddFiles(pendingAdd, currentDir);
    setPendingAdd(null);
  }

  /// 确认删除（按钮与 Enter 共用）
  function confirmDeleteSelected() {
    if (!confirmDelete) return;
    onDeleteFiles(confirmDelete);
    setSelected((prev) => {
      const next = new Set(prev);
      for (const p of confirmDelete) next.delete(p);
      return next;
    });
    setConfirmDelete(null);
  }

  /// 格式互转：调后端 convert_archive（临时展开 → 重收集 → 写入）
  async function doConvert(fmt: "zip" | "7z" | "zst") {
    setConvertBusy(true);
    setConvertErr("");
    setConvertResult(null);
    try {
      const r = await api.convertArchive(archive.path, fmt, password);
      setConvertResult(r);
    } catch (e) {
      setConvertErr(friendlyError(e));
    } finally {
      setConvertBusy(false);
    }
  }

  /// SHA-256 校验当前归档
  async function runHash() {
    setHashBusy(true);
    setHashErr("");
    setHashValue(null);
    try {
      setHashValue(await api.archiveSha256(archive.path));
    } catch (e) {
      setHashErr(friendlyError(e));
    } finally {
      setHashBusy(false);
    }
  }

  return (
    <div
      className="animate-view flex h-full w-full flex-col"
      onClick={(e) => {
        setMenu(null);
        // 点击行 / 按钮 / 输入框以外的任何区域都释放选择，消除“粘滞”感
        const el = e.target as HTMLElement;
        if (!suppressClickRef.current && !el.closest("[data-row-path]") && !el.closest("button") && !el.closest("input") && !el.closest("select")) {
          setSelected(new Set());
        }
      }}
    >
      <div className="mb-3">
        <div className="min-w-0">
          <h1 className="break-all text-[16px] font-medium leading-snug tracking-tight">{archive.name}</h1>
          <p className="mt-0.5 break-all text-[11.5px] leading-relaxed text-muted">{archive.path}</p>
          <div className="mt-1.5 flex flex-wrap gap-3 text-[11.5px] text-faint">
            <span>{t("browse.files", { n: files })}</span>
            <span>{t("browse.dirs", { n: dirsCount })}</span>
            <span>{t("browse.uncompressed", { size: humanSize(archive.total_size) })}</span>
          </div>
        </div>
        {/* 统一风格的工具条：新增 / 复制 / 解压 / 返回上级 / 关闭 */}
        <div className="mt-3 flex flex-nowrap items-center gap-0.5 overflow-x-auto px-0.5 py-1">
          <ToolButton
            icon="plus"
            label={t("browse.toolbarAdd")}
            title={t("browse.addFiles")}
            shortcut="Ctrl+U"
            disabled={readOnly}
            onClick={() => void pickFilesToAdd()}
          />
          <ToolButton
            icon="search"
            label={t("browse.toolbarPreview")}
            title={t("browse.preview")}
            shortcut="Space"
            disabled={selected.size === 0}
            onClick={() => onPreview([...selected][0])}
          />
          <ToolButton
            icon="copy"
            label={t("browse.toolbarCopy")}
            title={t("browse.copyHint")}
            shortcut="Ctrl+C"
            disabled={selected.size === 0}
            onClick={() => onCopy([...selected])}
          />
          <ToolButton
            icon="extract"
            label={t("browse.toolbarExtract")}
            title={t("browse.extractHint")}
            shortcut="Ctrl+E"
            onClick={() => onExtract([...selected])}
          />
          <ToolButton
            icon="trash"
            label={t("browse.toolbarDelete")}
            title={t("browse.delete")}
            shortcut="Del"
            disabled={readOnly || selected.size === 0}
            onClick={() => setConfirmDelete([...selected])}
          />
          <ToolButton
            icon="repeat"
            label={t("browse.toolbarConvert")}
            title={t("browse.convert")}
            disabled={readOnly || convertBusy}
            onClick={() => {
              setConvertErr("");
              setConvertResult(null);
              setConvertOpen(true);
            }}
          />
          <ToolButton
            icon="hash"
            label={t("browse.toolbarHash")}
            title={t("browse.sha256")}
            onClick={() => {
              setHashOpen(true);
              void runHash();
            }}
          />
          <span className="mx-1.5 h-5 w-px shrink-0 bg-[var(--border-strong)]" />
          <ToolButton
            icon="back"
            label={t("browse.toolbarUp")}
            title={t("browse.up")}
            shortcut="Backspace"
            disabled={!currentDir}
            onClick={goUp}
          />
          <ToolButton
            icon="close"
            label={t("browse.toolbarClose")}
            title={t("browse.close")}
            shortcut="Esc"
            onClick={onClose}
          />
          {selected.size > 0 && (
            <span className="ml-auto shrink-0 whitespace-nowrap px-2 text-[11.5px] text-brand">
              {t("browse.toolbarSelected", { n: selected.size })}
            </span>
          )}
        </div>
      </div>

      {/* 目录面包屑：整段文字流到行尾自动换行，不截断；返回上级用工具条按钮或 Backspace */}
      <div className="mb-3 px-1 text-[12.5px] leading-6 text-muted [overflow-wrap:anywhere]">
        <button
          onClick={() => {
            setCurrentDir("");
            setQuery("");
          }}
          className="text-left hover:text-ink"
          title={archive.name}
        >
          {archive.name}
        </button>
        {crumbs.map((c) => (
          <span key={c.dir}>
            <span className="px-1.5 text-faint">›</span>
            <button
              onClick={() => enterDir(c.dir)}
              className="text-left hover:text-ink"
              title={c.label}
            >
              {c.label}
            </button>
          </span>
        ))}
      </div>

      <div className="mb-3 flex items-center gap-2">
        <div className="relative flex-1">
          <span className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-faint">
            <Icon name="search" size={15} />
          </span>
          <input
            className={`${inputCls} pl-8`}
            placeholder={t("browse.search")}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
        </div>
        <select
          className="rounded-md bg-[var(--surface-2)] px-2.5 py-1.5 text-[12.5px] text-ink outline-none"
          value={sort}
          onChange={(e) => setSort(e.target.value as "name" | "size")}
        >
          <option value="name">{t("browse.sortName")}</option>
          <option value="size">{t("browse.sortSize")}</option>
        </select>
      </div>

      <div
        ref={listRef}
        className={`relative min-h-0 flex-1 overflow-hidden rounded-lg bg-surface ring-1 ring-line ${
          draggingOver ? "ring-2 ring-brand" : ""
        }`}
        onMouseDown={onListMouseDown}
        onContextMenu={(e) => {
          // 屏蔽 WebView 默认右键菜单，显示自定义菜单
          e.preventDefault();
          setMenu({ x: e.clientX, y: e.clientY });
        }}
      >
        {draggingOver && (
          <div className="pointer-events-none absolute inset-0 z-30 flex items-center justify-center rounded-xl bg-brand/10">
            <span className="text-[14px] font-medium text-brand">{t("browse.dropAddHint")}</span>
          </div>
        )}
        <div className="grid grid-cols-[minmax(0,1fr)_minmax(115px,135px)_minmax(80px,95px)_minmax(80px,95px)] gap-2 bg-[var(--surface-2)] px-3 py-1.5 text-[11.5px] font-medium text-faint">
          <span>{t("browse.name")}</span>
          <span>{t("browse.mtime")}</span>
          <span className="text-right">{t("browse.originalSize")}</span>
          <span className="text-right">{t("browse.compressedSize")}</span>
        </div>
        <div className="h-[calc(100%-33px)] overflow-y-auto">
          {rows.length === 0 ? (
            <div className="px-4 py-10 text-center text-[12.5px] text-faint">{t("browse.noMatch")}</div>
          ) : (
            rows.map((r) => {
              const checked = selected.has(r.path);
              return (
                <div
                  key={r.key}
                  data-row-path={r.path}
                  onClick={(e) => onRowClick(e, r)}
                  onDoubleClick={() => {
                    if (suppressClickRef.current) return;
                    onOpenEntry(r.path);
                  }}
                  onContextMenu={(e) => onRowContext(e, r)}
                  className={`grid cursor-pointer grid-cols-[minmax(0,1fr)_minmax(115px,135px)_minmax(80px,95px)_minmax(80px,95px)] items-center gap-2 rounded-sm px-3 py-1 text-[12.5px] transition-colors duration-100 ${
                    checked ? "bg-[var(--brand-soft)]" : "hover:bg-[var(--surface-2)]"
                  }`}
                >
                  <span className="flex min-w-0 items-center gap-2" title={r.name}>
                    <span className={r.is_dir ? "text-brand" : "text-faint"}>
                      <Icon name={r.is_dir ? "folder" : "file"} size={15} />
                    </span>
                    <FileName name={r.name} isDir={r.is_dir} />
                  </span>
                  <span className="mono truncate text-muted" title={r.mtime ?? undefined}>
                    {r.mtime ?? "-"}
                  </span>
                  <span className="mono text-right text-muted">
                    {r.is_dir ? "-" : humanSize(r.size)}
                  </span>
                  <span className="mono text-right text-faint">
                    {r.is_dir ? "-" : humanSize(r.compressed_size)}
                  </span>
                </div>
              );
            })
          )}
        </div>
      </div>

      <p className="mt-2 text-[11.5px] text-faint">{t("browse.copyFooter")}</p>

      {/* 拉选矩形：挂到 body，避免祖先 transform 劫持 fixed 定位 */}
      {marquee &&
        (marquee.width > 0 || marquee.height > 0) &&
        createPortal(
          <div
            className="pointer-events-none fixed z-[70] rounded-sm border border-brand bg-brand/15"
            style={{
              left: marquee.left,
              top: marquee.top,
              width: marquee.width,
              height: marquee.height,
            }}
          />,
          document.body,
        )}

      {/* 自定义右键菜单：无「更多功能」，仅保留常用操作 */}
      {menu && (
        <div
          className="fixed z-[60] min-w-[190px] rounded-xl bg-surface p-1.5 shadow-lg animate-pop"
          style={{ left: menu.x, top: menu.y }}
          onClick={(e) => e.stopPropagation()}
        >
          {!readOnly && (
            <button
              className="flex w-full items-center gap-2 rounded-md px-2.5 py-1.5 text-left text-[12.5px] text-ink hover:bg-[var(--surface-2)]"
              onClick={() => {
                setMenu(null);
                void pickFilesToAdd();
              }}
            >
              <Icon name="plus" size={15} /> {t("browse.addFiles")}
            </button>
          )}
          {menu.path && (
            <>
              <button
                className="flex w-full items-center gap-2 rounded-md px-2.5 py-1.5 text-left text-[12.5px] text-ink hover:bg-[var(--surface-2)]"
                onClick={() => {
                  setMenu(null);
                  onPreview(menu.path!);
                }}
              >
                <Icon name="search" size={15} /> {t("browse.preview")}
              </button>
              <button
                className="flex w-full items-center gap-2 rounded-md px-2.5 py-1.5 text-left text-[12.5px] text-ink hover:bg-[var(--surface-2)]"
                onClick={() => {
                  setMenu(null);
                  onOpenEntry(menu.path!);
                }}
              >
                <Icon name="file" size={15} /> {t("browse.openEntry")}
              </button>
              <button
                className="flex w-full items-center gap-2 rounded-md px-2.5 py-1.5 text-left text-[12.5px] text-ink hover:bg-[var(--surface-2)]"
                onClick={() => {
                  setMenu(null);
                  const list = selected.size > 0 ? [...selected] : [menu.path!];
                  onCopy(list);
                }}
              >
                <Icon name="file" size={15} /> {t("browse.copy")}
              </button>
              {!readOnly && (
                <button
                  className="flex w-full items-center gap-2 rounded-md px-2.5 py-1.5 text-left text-[12.5px] text-[var(--danger)] hover:bg-[var(--surface-2)]"
                  onClick={() => {
                    setMenu(null);
                    const list = selected.size > 0 ? [...selected] : [menu.path!];
                    setConfirmDelete(list);
                  }}
                >
                  ✕ {t("browse.delete")}
                </button>
              )}
            </>
          )}
          {currentDir && (
            <button
              className="flex w-full items-center gap-2 rounded-md px-2.5 py-1.5 text-left text-[12.5px] text-muted hover:bg-[var(--surface-2)]"
              onClick={() => {
                setMenu(null);
                goUp();
              }}
            >
              ↑ {t("browse.up")}
            </button>
          )}
        </div>
      )}

      {/* 添加文件确认：拖放与右键添加都走这里 */}
      <Modal
        open={pendingAdd !== null}
        title={t("browse.confirmAdd")}
        onClose={() => setPendingAdd(null)}
      >
        <p className="mb-2 text-[13px] text-ink">
          {t("browse.addAsk", { n: pendingAdd?.length ?? 0, dir: currentDir || archive.name })}
        </p>
        <ul className="mb-4 max-h-40 overflow-y-auto rounded-lg bg-[var(--surface-2)] px-3 py-2 text-[12px] text-muted">
          {pendingAdd?.map((p) => <li key={p} className="truncate">📄 {baseName(p)}</li>)}
        </ul>
        <div className="flex justify-end gap-2">
          <Button size="sm" onClick={() => setPendingAdd(null)}>{t("common.cancel")}</Button>
          <Button size="sm" variant="primary" onClick={confirmAdd}>
            {t("common.ok")}
          </Button>
        </div>
      </Modal>

      {/* 删除确认 */}
      <Modal
        open={confirmDelete !== null}
        title={t("browse.confirmDelete")}
        onClose={() => setConfirmDelete(null)}
      >
        <p className="mb-4 text-[13px] text-ink">
          {t("browse.deleteAsk", { n: confirmDelete?.length ?? 0 })}
        </p>
        <div className="flex justify-end gap-2">
          <Button size="sm" onClick={() => setConfirmDelete(null)}>{t("common.cancel")}</Button>
          <Button size="sm" variant="danger" onClick={confirmDeleteSelected}>
            {t("browse.delete")}
          </Button>
        </div>
      </Modal>

      {/* 格式互转 */}
      <Modal
        open={convertOpen}
        title={t("browse.convert")}
        onClose={() => !convertBusy && setConvertOpen(false)}
      >
        {convertResult ? (
          <>
            <p className="mb-2 text-[13px] text-ink">{t("browse.convertDone")}</p>
            <p className="mb-1 break-all rounded-lg bg-[var(--surface-2)] px-3 py-2 text-[12px] text-muted">
              {convertResult.dest}
            </p>
            <p className="mb-4 text-[11.5px] text-faint">
              {t("browse.uncompressed", { size: humanSize(convertResult.size) })}
            </p>
            <div className="flex justify-end gap-2">
              <Button size="sm" variant="ghost" onClick={() => void api.reveal(convertResult.dest)}>
                {t("browse.reveal")}
              </Button>
              <Button size="sm" variant="primary" onClick={() => setConvertOpen(false)}>
                {t("common.ok")}
              </Button>
            </div>
          </>
        ) : (
          <>
            <p className="mb-3 text-[13px] text-ink">{t("browse.convertAsk")}</p>
            <div className="mb-3 flex flex-wrap gap-2">
              {(["zip", "7z", "zst"] as const).map((f) => (
                <Button
                  key={f}
                  size="sm"
                  variant="default"
                  disabled={convertBusy}
                  onClick={() => void doConvert(f)}
                >
                  {f === "zst" ? "ZSTD (.tar.zst)" : f.toUpperCase()}
                </Button>
              ))}
            </div>
            {convertBusy && <p className="mb-2 text-[12.5px] text-muted">{t("browse.convertRunning")}</p>}
            {convertErr && <p className="mb-2 text-[12.5px] text-[var(--danger)]">{convertErr}</p>}
            <div className="flex justify-end">
              <Button size="sm" variant="ghost" disabled={convertBusy} onClick={() => setConvertOpen(false)}>
                {t("common.cancel")}
              </Button>
            </div>
          </>
        )}
      </Modal>

      {/* SHA-256 校验 */}
      <Modal
        open={hashOpen}
        title={t("browse.sha256")}
        onClose={() => setHashOpen(false)}
      >
        {hashBusy && <p className="mb-2 text-[12.5px] text-muted">{t("browse.hashRunning")}</p>}
        {hashErr && <p className="mb-2 text-[12.5px] text-[var(--danger)]">{hashErr}</p>}
        {hashValue && (
          <p className="mb-3 break-all rounded-lg bg-[var(--surface-2)] px-3 py-2 font-mono text-[11.5px] text-ink">
            {hashValue}
          </p>
        )}
        <div className="flex justify-end gap-2">
          {hashValue && (
            <Button size="sm" variant="primary" onClick={() => void navigator.clipboard.writeText(hashValue)}>
              {t("browse.copyHash")}
            </Button>
          )}
          <Button size="sm" variant="ghost" onClick={() => setHashOpen(false)}>
            {t("common.close")}
          </Button>
        </div>
      </Modal>
    </div>
  );
}
