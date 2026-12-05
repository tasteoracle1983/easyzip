import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { useAppVersion } from "./version";
import { open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";

import {
  type ArchiveFormat,
  type ArchiveView,
  type TaskUpdate,
  type AppSettings,
  api,
  baseName,
  friendlyError,
  humanSize,
  onTaskUpdate,
  onSettingsChanged,
  onSecondInstanceIntent,
  type LaunchIntent,
  type PreviewData,
} from "./api";
import { t, getLang, setLang as setLangPref, type Lang } from "./i18n";
import { APP_ICON } from "./app-icon";
import { usePersistedState } from "./prefs";
import { Button, Field, Icon, Modal, inputCls } from "./ui";
import Browse from "./views/Browse";
import QuickLook from "./views/QuickLook";
import Home from "./views/Home";
import Settings from "./views/Settings";
import {
  type ThemePref,
  normalizeTheme,
  themeId,
} from "./themes";
import Tasks from "./views/Tasks";

type View = "home" | "browse" | "tasks" | "settings";

const NAV: { key: View; icon: string }[] = [
  { key: "home", icon: "home" },
  { key: "browse", icon: "archive" },
  { key: "tasks", icon: "tasks" },
  { key: "settings", icon: "settings" },
];

function isArchivePath(p: string) {
  return /\.(zip|7z|rar|tar|tgz|tbz2|tbz|txz|tzst|zst|tar\.gz|tar\.bz2|tar\.xz|tar\.zst)$/i.test(p)
    || /\.7z\.\d{3}$/i.test(p); // 7z 分卷
}

export default function App() {
  const [view, setView] = useState<View>("home");
  const [archive, setArchive] = useState<ArchiveView | null>(null);
  /// 嵌套浏览栈：进入内层压缩包时压入外层视图，返回时弹出
  const [nestedStack, setNestedStack] = useState<ArchiveView[]>([]);
  /// 与 nestedStack 平行的密码栈：进入嵌套前记录外层密码，返回时恢复
  const [nestedPwStack, setNestedPwStack] = useState<(string | null)[]>([]);
  // 当前归档打开时所用的密码（null = 无密码）。复制/解压复用它，不再每次弹框。
  const [archivePassword, setArchivePassword] = useState<string | null>(null);
  const [recent, setRecent] = useState<string[]>([]);
  const [tasks, setTasks] = useState<TaskUpdate[]>([]);
  const [themeRaw, setThemeRaw] = usePersistedState<ThemePref>("easyzip.theme.v2", {
    family: "default",
    mode: "system",
  });
  const theme = normalizeTheme(themeRaw);
  const setTheme = (next: ThemePref) => setThemeRaw(next);
  const [lang, setLangState] = useState<Lang>(getLang());
  const [toast, setToast] = useState<{ msg: string; kind: "ok" | "err" } | null>(null);

  const [quickLook, setQuickLook] = useState<{ entry: string; data: PreviewData } | null>(null);
  const [compressTargets, setCompressTargets] = useState<string[] | null>(null);
  const [output, setOutput] = useState("");
  const [password, setPassword] = useState("");
  const [level, setLevel] = useState(6);
  const [format, setFormat] = useState<ArchiveFormat>("zip");
  /// 分卷大小（MB/GB 数值），0 = 不分卷；仅 7Z 生效
  const [volume, setVolume] = useState(0);
  /// 排除规则：预设 chips + 自定义输入
  const [excludeChips, setExcludeChips] = useState<Set<string>>(new Set());
  const [excludeInput, setExcludeInput] = useState("");
  const [dragging, setDragging] = useState(false);

  // 常驻设置：拉取 + 监听变更（设置页切换后同步）
  const [resident, setResidentState] = useState(false);
  const residentRef = useRef(false);
  useEffect(() => {
    void api.getSettings().then((s) => {
      residentRef.current = s.resident;
      setResidentState(s.resident);
    }).catch(() => undefined);
    const un = onSettingsChanged((s) => {
      residentRef.current = s.resident;
      setResidentState(s.resident);
    });
    return () => {
      void un.then((f) => f());
    };
  }, []);

  // 拖放监听只注册一次；用 ref 读取最新的 view/archive，避免闭包捕获旧值导致误触"新建压缩包"
  const dragState = useRef({ view, archive });
  dragState.current = { view, archive };

  const applySettings = useCallback((next: AppSettings) => {
    return api.setSettings(next);
  }, []);

  // 向 Rust 声明拖放归属：浏览归档中 = 添加进包，其余 = 常规分类
  useEffect(() => {
    const scope = view === "browse" && archive ? "browse" : "app";
    void api.setDropScope(scope).catch(() => undefined);
  }, [view, archive]);

  function changeLang(next: Lang) {
    setLangPref(next);
    setLangState(next);
  }

  // 打开压缩向导时重置排除规则
  useEffect(() => {
    if (compressTargets !== null) {
      setExcludeChips(new Set());
      setExcludeInput("");
    }
  }, [compressTargets]);

  const notify = useCallback((msg: string, kind: "ok" | "err" = "ok") => {
    setToast({ msg, kind });
    window.setTimeout(() => setToast(null), 4200);
  }, []);

  const refreshRecent = useCallback(async () => {
    try {
      setRecent(await api.recent());
    } catch {
      /* 首次运行没有记录 */
    }
  }, []);

  useEffect(() => {
    void refreshRecent();
  }, [refreshRecent]);

  useEffect(() => {
    const un = onTaskUpdate((update) => {
      setTasks((prev) => {
        const idx = prev.findIndex((x) => x.id === update.id);
        if (idx === -1) return [update, ...prev];
        const next = [...prev];
        next[idx] = update;
        return next;
      });
      if (update.status === "failed") {
        notify(`${update.title}：${update.message ?? t("err.failed")}`, "err");
      }
    });
    return () => {
      void un.then((f) => f());
    };
  }, [notify]);

  useEffect(() => {
    const root = document.documentElement;
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      const dark = theme.mode === "dark" || (theme.mode === "system" && media.matches);
      // data-theme 决定整套 CSS 变量；dark class 供 tailwind dark: 与原生标题栏用
      root.dataset.theme = themeId(theme.family, dark);
      root.classList.toggle("dark", dark);
    };
    apply();
    // 标题栏只支持 light/dark/system，传模式即可
    void api.setWindowTheme(theme.mode).catch(() => undefined);
    media.addEventListener("change", apply);
    return () => media.removeEventListener("change", apply);
  }, [theme.family, theme.mode]);

  const openArchive = useCallback(
    async (path: string, password?: string) => {
      const load = async (pw?: string) => {
        const a = await api.openArchive(path, pw ?? null);
        setArchive(a);
        // 记住本次打开用的密码；无密码包直接 null，后续复制/解压不再弹框。
        setArchivePassword(pw?.trim() ? pw.trim() : null);
        setNestedStack([]);
        setView("browse");
        void refreshRecent();
      };
      try {
        await load(password);
      } catch (e) {
        const msg = String(e);
        // 7Z 加密头 / ZIP 加密条目：提示输入密码后重试一次
        if (/密码|加密|password/i.test(msg) && !password) {
          const pw = window.prompt(t("err.encryptedPrompt")) ?? "";
          if (!pw) {
            notify(t("err.passwordCancel"), "err");
            return;
          }
          try {
            await load(pw);
            return;
          } catch (e2) {
            notify(t("err.openFailed") + friendlyError(e2), "err");
            return;
          }
        }
        notify(t("err.openFailed") + friendlyError(msg), "err");
      }
    },
    [notify, refreshRecent],
  );

  // 启动意图与二次实例意图共用同一处理：右键菜单 --open/--extract/--compress、
  // 双击压缩包裸路径；常驻模式下右键"添加到压缩文件…"经 single-instance 转发，
  // 必须解析完整意图，否则只弹窗口不出向导。
  const intentHandlerRef = useRef<(intent: LaunchIntent) => void>(() => undefined);

  function applyLaunchIntent(intent: LaunchIntent) {
    if (intent.open) {
      void openArchive(intent.open);
    } else if (intent.compress.length > 0) {
      // "添加到压缩文件…"：预填待压缩文件并打开压缩向导
      setCompressTargets(intent.compress);
      setOutput("");
    } else if (intent.extract) {
      const path = intent.extract;
      // "解压文件…"：先载入归档拿到状态，再弹目录框；加密包提示一次密码。
      void api
        .openArchive(path, null)
        .then(() => {
          void extractFrom(path, null);
        })
        .catch((e) => {
          const msg = String(e);
          if (/密码|加密|password/i.test(msg)) {
            const pw = window.prompt(t("err.encryptedPrompt")) ?? "";
            if (!pw) return;
            void api
              .openArchive(path, pw)
              .then(() => {
                void extractFrom(path, pw);
              })
              .catch((e2) => notify(t("err.openFailed") + friendlyError(e2), "err"));
          } else {
            notify(t("err.openFailed") + friendlyError(msg), "err");
          }
        });
    }
  }
  intentHandlerRef.current = applyLaunchIntent;

  // 首次启动：消费本进程的启动意图（只取一次）
  useEffect(() => {
    let cancelled = false;
    void api
      .takeLaunchIntent()
      .then((intent) => {
        if (!cancelled) intentHandlerRef.current(intent);
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, []);

  // 常驻模式下二次实例转发完整意图（打开/压缩/解压），主实例聚焦并执行
  useEffect(() => {
    const un = onSecondInstanceIntent((intent) => intentHandlerRef.current(intent));
    return () => {
      void un.then((f) => f());
    };
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "o") {
        e.preventDefault();
        void pickArchive();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  useEffect(() => {
    let dispose: (() => void) | undefined;
    void getCurrentWebview()
      .onDragDropEvent((event) => {
        const p = event.payload;
        // 浏览归档时拖放交给 Browse 组件处理（添加文件到包内）
        if (dragState.current.view === "browse" && dragState.current.archive) return;
        if (p.type === "over" || p.type === "enter") {
          setDragging(true);
        } else if (p.type === "leave") {
          setDragging(false);
        } else if (p.type === "drop") {
          setDragging(false);
          const paths = p.paths;
          if (paths.length === 0) return;
          // 主页拖放走前端逻辑：单压缩包 = 打开浏览，其余 = 压缩向导
          // （无感压缩/解压已由全局热键 Ctrl+Alt+Z 承担，主页不再静默处理）
          if (paths.length === 1 && isArchivePath(paths[0])) {
            void openArchive(paths[0]);
          } else {
            setCompressTargets(paths);
            setOutput("");
          }
        }
      })
      .then((un) => {
        dispose = un;
      });
    return () => dispose?.();
  }, [openArchive]);

  async function pickArchive() {
    const picked = await openDialog({
      multiple: false,
      filters: [
        {
          name: t("file.filterArchives"),
          extensions: ["zip", "7z", "rar", "tar", "tgz", "tbz2", "txz", "tzst", "zst", "001"],
        },
      ],
    });
    if (typeof picked === "string") void openArchive(picked);
  }

  async function pickCompressSources() {
    const picked = await openDialog({ multiple: true, directory: false });
    if (Array.isArray(picked) && picked.length > 0) {
      setCompressTargets(picked);
      setOutput("");
    }
  }

  async function pickOutput(fmt: ArchiveFormat = format) {
    // zst：单文件 → 裸帧 .zst；多个/目录 → tar-in-zstd .tar.zst
    const zstExt =
      compressTargets?.length === 1 && /\.[^./\\]+$/.test(baseName(compressTargets[0]))
        ? "zst"
        : "tar.zst";
    const ext = fmt === "zst" ? zstExt : fmt;
    const suggested = compressTargets?.[0]
      ? `${baseName(compressTargets[0])}.${ext}`
      : `archive.${ext}`;
    const dest = await saveDialog({
      defaultPath: suggested,
      filters:
        fmt === "7z"
          ? [{ name: "7Z", extensions: ["7z"] }]
          : fmt === "zst"
            ? [{ name: "Zstandard", extensions: ["zst"] }]
            : [{ name: "ZIP", extensions: ["zip"] }],
    });
    if (typeof dest === "string") setOutput(dest);
  }

  function chooseFormat(fmt: ArchiveFormat) {
    setFormat(fmt);
    // 输出扩展名必须与格式一致，换了格式就重新选
    if (output && !output.toLowerCase().endsWith(`.${fmt}`)) setOutput("");
  }

  const EXCLUDE_PRESETS = ["node_modules", ".git", "*.log", "dist"];
  const excludes = [
    ...EXCLUDE_PRESETS.filter((p) => excludeChips.has(p)),
    ...excludeInput
      .split(/[\s,;]+/)
      .map((s) => s.trim())
      .filter(Boolean),
  ];

  async function submitCompress() {
    if (!compressTargets || compressTargets.length === 0) return;
    if (!output) {
      notify(t("err.noOutput"), "err");
      return;
    }
    try {
      await api.startCompress({
        paths: compressTargets,
        output,
        password: password.trim() ? password : null,
        level,
        format,
        volumeSize: format === "7z" && volume > 0 ? volume * 1024 * 1024 : null,
        excludes: excludes.length > 0 ? excludes : null,
      });
      setCompressTargets(null);
      setPassword("");
      setView("tasks");
      notify(t("toast.compressStarted"));
      // 记住本次格式/级别，任务栏拖放压缩沿用
      void api
        .getSettings()
        .then((s) => applySettings({ ...s, last_format: format, last_level: level }))
        .catch(() => undefined);
    } catch (e) {
      notify(t("err.startFailed") + friendlyError(e), "err");
    }
  }

  /// 向当前归档添加文件/目录，完成后重新打开以刷新列表
  async function addFilesToArchive(paths: string[], prefix: string) {
    if (!archive || paths.length === 0) return;
    try {
      const n = await api.addEntries(archive.path, paths, prefix, archivePassword);
      notify(t("toast.added", { n }));
      const fresh = await api.openArchive(archive.path, archivePassword);
      setArchive(fresh);
    } catch (e) {
      notify(t("err.addFailed") + friendlyError(e), "err");
    }
  }

  /// 从归档删除条目，完成后重新打开以刷新列表
  async function deleteFilesFromArchive(entries: string[]) {
    if (!archive || entries.length === 0) return;
    try {
      const n = await api.removeEntries(archive.path, entries, archivePassword);
      notify(t("toast.deleted", { n }));
      const fresh = await api.openArchive(archive.path, archivePassword);
      setArchive(fresh);
    } catch (e) {
      notify(t("err.deleteFailed") + friendlyError(e), "err");
    }
  }

  /// 解压选中的条目到指定目录
  async function extractSelectedEntries(entries: string[]) {
    if (!archive || entries.length === 0) return;
    const dest = await openDialog({ directory: true, multiple: false });
    if (typeof dest !== "string") return;
    try {
      const n = await api.extractEntries(archive.path, entries, dest, archivePassword);
      notify(t("toast.extractedSelected", { n }));
    } catch (e) {
      notify(t("err.startFailed") + friendlyError(e), "err");
    }
  }

  /// 空格预览：加载条目内容并弹出 Quick Look
  async function previewEntry(entry: string) {
    if (!archive) return;
    try {
      const data = await api.previewEntry(archive.path, entry, archivePassword);
      setQuickLook({ entry, data });
    } catch (e) {
      notify(t("err.openFailed") + friendlyError(e), "err");
    }
  }

  /// 用系统默认程序打开归档内的文件/文件夹
  async function openEntryInSystem(entry: string) {
    if (!archive) return;
    try {
      await api.openEntry(archive.path, entry, archivePassword);
    } catch (e) {
      notify(t("err.openFailed") + friendlyError(e), "err");
    }
  }

  /// 双击归档内的压缩包条目：进入嵌套浏览（临时解包后按普通归档打开）
  /// 内层包加密时追问一次密码并重试（entryPw 供递归重试传入）
  async function openNested(entry: string, entryPw?: string | null) {
    if (!archive) return;
    try {
      const inner = await api.openNestedArchive(archive.path, entry, archivePassword, entryPw ?? null);
      setNestedStack((s) => [...s, archive]);
      setNestedPwStack((s) => [...s, archivePassword]);
      setArchive(inner);
      setArchivePassword(entryPw ?? null);
    } catch (e) {
      const msg = String(e);
      if (/密码|加密|password/i.test(msg)) {
        const asked = window.prompt(t("err.encryptedPrompt")) ?? "";
        if (asked.trim()) return openNested(entry, asked.trim());
      }
      notify(t("err.openFailed") + friendlyError(e), "err");
    }
  }

  /// 从嵌套浏览返回外层：弹栈并清理内层包临时目录
  function exitNested(): boolean {
    if (nestedStack.length === 0 || !archive) return false;
    const prev = nestedStack[nestedStack.length - 1];
    const prevPw = nestedPwStack[nestedPwStack.length - 1];
    setNestedStack((s) => s.slice(0, -1));
    setNestedPwStack((s) => s.slice(0, -1));
    setArchive(prev);
    setArchivePassword(prevPw ?? null);
    void api.cleanupNested(archive.path).catch(() => undefined);
    return true;
  }

  async function copyEntries(entries: string[]) {
    if (!archive || entries.length === 0) return;
    try {
      // 直接用打开归档时的密码（无密码包为 null），不再无条件弹框。
      const count = await api.copyEntries(archive.path, entries, archivePassword);
      notify(t("toast.copied", { n: count }));
    } catch (e) {
      const msg = String(e);
      // 仅当确实因密码失败（例如 zip 中个别条目单独加密、打开时无需密码）才追问一次。
      if (/密码|加密|password|bad password/i.test(msg)) {
        const asked = window.prompt(t("err.encryptedPrompt")) ?? "";
        if (!asked.trim()) {
          notify(t("err.passwordCancel"), "err");
          return;
        }
        setArchivePassword(asked.trim());
        try {
          const count = await api.copyEntries(archive.path, entries, asked.trim());
          notify(t("toast.copied", { n: count }));
        } catch (e2) {
          notify(t("err.copyFailed") + friendlyError(e2), "err");
        }
        return;
      }
      notify(t("err.copyFailed") + friendlyError(e), "err");
    }
  }

  /// 弹出目录选择框并解压指定归档。`--extract` 启动与页面内"全部解压"共用。
  /// password 显式传入时优先用之；否则复用打开归档时的密码，不再无条件弹框。
  async function extractFrom(archivePath: string, password?: string | null) {
    const dest = await openDialog({ directory: true, multiple: false });
    if (typeof dest !== "string") return;
    const pw = password !== undefined ? password : archivePassword;
    try {
      await api.startExtract({
        archive: archivePath,
        dest,
        password: pw,
      });
      setView("tasks");
      notify(t("toast.extractStarted"));
    } catch (e) {
      notify(t("err.startFailed") + friendlyError(e), "err");
    }
  }

  /// 工具条解压：有选择则解压选中项，无选择则解压整个归档
  function handleExtract(entries: string[]) {
    if (!archive) return;
    if (entries.length > 0) void extractSelectedEntries(entries);
    else void extractFrom(archive.path);
  }

  const runningCount = useMemo(
    () => tasks.filter((t) => t.status === "running").length,
    [tasks],
  );
  const appVersion = useAppVersion();

  return (
    <div className="flex h-full">
      <aside className="flex w-[196px] shrink-0 flex-col bg-surface">
        <div className="flex items-center gap-2 px-4 pb-3 pt-4">
          <img src={APP_ICON} alt="EasyZip" className="h-7 w-7 rounded-md" />
          <div>
            <div className="text-[14px] font-medium leading-tight">EasyZip</div>
            <div className="text-[11px] text-faint">{appVersion ? `v${appVersion}` : ""}</div>
          </div>
        </div>

        <nav className="px-2">
          {NAV.map((n) => {
            const active = view === n.key;
            return (
              <button
                key={n.key}
                onClick={() => setView(n.key)}
                className={`mb-px flex w-full items-center gap-2.5 rounded-md px-3 py-1.5 text-[12.5px] transition-colors duration-150 ${
                  active
                    ? "bg-[var(--brand-soft)] text-brand font-medium"
                    : "text-muted hover:bg-[var(--surface-2)] hover:text-ink"
                }`}
              >
                <Icon name={n.icon} size={16} />
                <span className="flex-1 text-left">{t(`nav.${n.key}`)}</span>
                {n.key === "tasks" && runningCount > 0 && (
                  <span className="rounded-full bg-brand px-2 py-0.5 text-[10.5px] font-medium text-white">
                    {runningCount}
                  </span>
                )}
              </button>
            );
          })}
        </nav>

        <div className="mt-auto px-5 pb-5 pt-4 text-[11px] leading-relaxed text-faint">
          <div>ZIP / AES-256</div>
          <div>Windows 10 / 11</div>
        </div>
      </aside>

      <main className="relative min-w-0 flex-1 overflow-y-auto px-5 py-4">
        {dragging && (
          <div className="pointer-events-none absolute inset-4 z-40 flex items-center justify-center rounded-xl border-2 border-dashed border-brand bg-[var(--brand-soft)]/80 animate-fade">
            <span className="text-[14px] text-brand">{t("home.dropRelease")}</span>
          </div>
        )}

        {view === "home" && (
          <div className="animate-view" key="home">
          <Home
            recent={recent}
            onOpen={(p) => void openArchive(p)}
            onPickArchive={() => void pickArchive()}
            onNewCompress={() => void pickCompressSources()}
          />
          </div>
        )}

        {view === "browse" &&
          (archive ? (
            <Browse
              archive={archive}
              password={archivePassword}
              nested={nestedStack.length > 0}
              onExtract={(entries) => handleExtract(entries)}
              onCopy={(entries) => void copyEntries(entries)}
              onAddFiles={(paths, prefix) => void addFilesToArchive(paths, prefix)}
              onDeleteFiles={(entries) => void deleteFilesFromArchive(entries)}
              onOpenEntry={(entry) =>
                void (isArchivePath(entry) ? openNested(entry) : openEntryInSystem(entry))
              }
              onPreview={(entry) => void previewEntry(entry)}
              previewOpen={quickLook !== null}
              onClose={() => {
                if (!exitNested()) {
                  setArchive(null);
                  setView("home");
                }
              }}
            />
          ) : (
            <div className="flex h-full items-center justify-center">
              <div className="text-center">
                <p className="mb-3 text-[13px] text-muted">{t("browse.empty")}</p>
                <Button onClick={() => void pickArchive()}>{t("browse.pickFiles")}</Button>
              </div>
            </div>
          ))}

        {view === "tasks" && (
          <div className="animate-view" key="tasks">
          <Tasks
            tasks={tasks}
            onCancel={(id) => void api.cancelTask(id)}
            onClear={() => setTasks((prev) => prev.filter((t) => t.status === "running"))}
          />
          </div>
        )}

        {view === "settings" && (
          <div className="animate-view" key="settings">
            <Settings
              theme={theme}
              setTheme={setTheme}
              lang={lang}
              setLang={changeLang}
              notify={notify}
              resident={resident}
              applySettings={applySettings}
            />
          </div>
        )}
      </main>

      {quickLook && (
        <QuickLook
          data={quickLook.data}
          onClose={() => setQuickLook(null)}
          onOpenDefault={() => {
            const entry = quickLook.entry;
            setQuickLook(null);
            void openEntryInSystem(entry);
          }}
        />
      )}

      <Modal
        open={compressTargets !== null}
        title={t("compress.title")}
        onClose={() => setCompressTargets(null)}
      >
        <div className="mb-3 rounded-lg bg-[var(--surface-2)] p-3 text-[12px] text-muted">
          <div className="mb-1 text-[11.5px] text-faint">
            {t("compress.pending", { n: compressTargets?.length ?? 0 })}
          </div>
          <ul className="max-h-24 space-y-0.5 overflow-y-auto">
            {compressTargets?.map((p) => (
              <li key={p} className="truncate">
                {baseName(p)}
              </li>
            ))}
          </ul>
        </div>

        <Field label={t("compress.format")}>
          <div className="flex gap-2">
            {(["zip", "7z", "zst"] as ArchiveFormat[]).map((f) => (
              <Button
                key={f}
                size="sm"
                variant={format === f ? "primary" : "ghost"}
                onClick={() => chooseFormat(f)}
              >
                {f === "zst" ? "ZSTD" : f.toUpperCase()}
              </Button>
            ))}
            <span className="self-center text-[11.5px] text-faint">
              {format === "7z"
                ? t("compress.format.7z")
                : format === "zst"
                  ? t("compress.format.zst")
                  : t("compress.format.zip")}
            </span>
          </div>
        </Field>

        <Field label={t("compress.output")}>
          <div className="flex gap-2">
            <input className={inputCls} value={output} readOnly placeholder={t("compress.outputPlaceholder")} />
            <Button size="sm" onClick={() => void pickOutput()}>
              {t("compress.browse")}
            </Button>
          </div>
        </Field>

        <Field label={t("compress.password")}>
          <input
            className={inputCls}
            type="password"
            value={password}
            onChange={(e) => setPassword(e.target.value)}
            placeholder={t("compress.passwordPlaceholder")}
          />
        </Field>

        <Field label={t("compress.exclude")}>
          <div className="mb-2 flex flex-wrap gap-1.5">
            {EXCLUDE_PRESETS.map((p) => (
              <Button
                key={p}
                size="sm"
                variant={excludeChips.has(p) ? "primary" : "ghost"}
                onClick={() =>
                  setExcludeChips((prev) => {
                    const next = new Set(prev);
                    if (next.has(p)) {
                      next.delete(p);
                    } else {
                      next.add(p);
                    }
                    return next;
                  })
                }
              >
                {p}
              </Button>
            ))}
          </div>
          <input
            className={inputCls}
            value={excludeInput}
            onChange={(e) => setExcludeInput(e.target.value)}
            placeholder={t("compress.excludePlaceholder")}
          />
        </Field>

        <Field label={t("compress.level", { n: level })}>
          <input
            type="range"
            min={0}
            max={9}
            value={level}
            onChange={(e) => setLevel(Number(e.target.value))}
            className="w-full accent-[var(--brand)]"
          />
        </Field>

        {format === "7z" && (
          <Field label={t("compress.volume")}>
            <select
              className={inputCls}
              value={volume}
              onChange={(e) => setVolume(Number(e.target.value))}
            >
              <option value={0}>{t("compress.volume.none")}</option>
              <option value={10}>{t("compress.volume.mb", { n: 10 })}</option>
              <option value={100}>{t("compress.volume.mb", { n: 100 })}</option>
              <option value={1024}>{t("compress.volume.gb", { n: 1 })}</option>
              <option value={4096}>{t("compress.volume.gb", { n: 4 })}</option>
            </select>
          </Field>
        )}

        <div className="mt-5 flex justify-end gap-2">
          <Button variant="ghost" onClick={() => setCompressTargets(null)}>
            {t("compress.cancel")}
          </Button>
          <Button variant="primary" onClick={() => void submitCompress()}>
            {t("compress.start")}
          </Button>
        </div>
      </Modal>

      {toast && (
        <div
          className={`animate-toast fixed bottom-6 left-1/2 z-50 -translate-x-1/2 rounded-xl px-4 py-2.5 text-[12.5px] font-medium text-white shadow-lg ${
            toast.kind === "err" ? "bg-[var(--danger)]" : "bg-[var(--text)]"
          }`}
        >
          {toast.msg}
        </div>
      )}
    </div>
  );
}
