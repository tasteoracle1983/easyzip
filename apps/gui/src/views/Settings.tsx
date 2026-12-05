import { useEffect, useState } from "react";
import { api, friendlyError, humanSize, type AppSettings } from "../api";
import { t, type Lang } from "../i18n";
import { Button, Card, Modal } from "../ui";
import { DONATE_QR } from "../donate-qr";
import { useAppVersion } from "../version";

function Toggle({
  on,
  disabled,
  onChange,
}: {
  on: boolean;
  disabled?: boolean;
  onChange: (v: boolean) => void;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={on}
      disabled={disabled}
      onClick={() => onChange(!on)}
      className={`relative h-[18px] w-[34px] shrink-0 rounded-full transition-colors duration-150 disabled:opacity-50 ${
        on ? "bg-brand" : "bg-[var(--surface-2)] ring-1 ring-line"
      }`}
    >
      <span
        className={`absolute top-[2px] h-[14px] w-[14px] rounded-full bg-white shadow transition-all duration-150 ${
          on ? "left-[18px]" : "left-[2px]"
        }`}
      />
    </button>
  );
}
import {
  THEME_FAMILIES,
  THEME_SWATCHES,
  type ThemeFamily,
  type ThemeMode,
  type ThemePref,
} from "../themes";

export default function Settings({
  theme,
  setTheme,
  lang,
  setLang,
  notify,
  resident,
  applySettings,
}: {
  theme: ThemePref;
  setTheme: (t: ThemePref) => void;
  lang: Lang;
  setLang: (l: Lang) => void;
  notify: (msg: string, kind?: "ok" | "err") => void;
  resident: boolean;
  applySettings: (s: AppSettings) => Promise<void>;
}) {
  const appVersion = useAppVersion();
  const [clipBytes, setClipBytes] = useState<number | null>(null);
  const [showDonate, setShowDonate] = useState(false);
  const [residentOn, setResidentOn] = useState(resident);
  const [autostartOn, setAutostartOn] = useState(false);
  const [hotkeyOn, setHotkeyOn] = useState(true);
  const [hotkey, setHotkeyStr] = useState("ctrl+alt+z");
  const [capturing, setCapturing] = useState(false);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    setResidentOn(resident);
  }, [resident]);

  useEffect(() => {
    api
      .getSettings()
      .then((s) => {
        setAutostartOn(s.autostart);
        setHotkeyOn(s.hotkey_enabled);
        setHotkeyStr(s.hotkey || "ctrl+alt+z");
      })
      .catch(() => undefined);
  }, []);

  async function toggleSetting(next: {
    resident?: boolean;
    autostart?: boolean;
    hotkey_enabled?: boolean;
  }) {
    if (busy) return;
    setBusy(true);
    try {
      const s = await api.getSettings();
      const merged = { ...s, ...next };
      await applySettings(merged);
      setResidentOn(merged.resident);
      setAutostartOn(merged.autostart);
      setHotkeyOn(merged.hotkey_enabled);
    } catch (e) {
      notify(friendlyError(e), "err");
    } finally {
      setBusy(false);
    }
  }

  /// 保存自定义热键（null = 恢复默认 Ctrl+Alt+Z）
  async function saveHotkey(next: string | null) {
    try {
      const s = await api.getSettings();
      await applySettings({ ...s, hotkey: next });
      setHotkeyStr(next || "ctrl+alt+z");
      notify(t("settings.hotkey.saved"), "ok");
    } catch (e) {
      notify(friendlyError(e), "err");
    }
  }

  // 捕获新热键：window 级 keydown，必须含 Ctrl/Alt/Shift/Super 修饰键 + 主键
  useEffect(() => {
    if (!capturing) return;
    const onKey = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape") {
        setCapturing(false);
        return;
      }
      const key = e.key.toLowerCase();
      // 只按了修饰键本身：等待主键
      if (["control", "alt", "shift", "meta"].includes(key)) return;
      const mods: string[] = [];
      if (e.ctrlKey) mods.push("ctrl");
      if (e.altKey) mods.push("alt");
      if (e.shiftKey) mods.push("shift");
      if (e.metaKey) mods.push("super");
      if (mods.length === 0) return;
      setCapturing(false);
      void saveHotkey([...mods, key].join("+"));
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [capturing]);

  function displayHotkey(h: string): string {
    return h
      .split("+")
      .map((p) => (p.length === 1 ? p.toUpperCase() : p.charAt(0).toUpperCase() + p.slice(1)))
      .join("+");
  }

  useEffect(() => {
    api
      .clipUsage()
      .then(setClipBytes)
      .catch(() => setClipBytes(null));
  }, []);

  async function cleanClipboard(all: boolean) {
    try {
      const left = all ? await api.cleanClipAll() : await api.cleanClip();
      setClipBytes(left);
      notify(t(all ? "toast.clipAllCleaned" : "toast.clipCleaned", { size: humanSize(left) }), "ok");
    } catch (e) {
      notify(friendlyError(e), "err");
    }
  }

  const modes: { key: ThemeMode; label: string }[] = [
    { key: "system", label: t("settings.theme.system") },
    { key: "light", label: t("settings.theme.light") },
    { key: "dark", label: t("settings.theme.dark") },
  ];

  return (
    <div className="mx-auto w-full max-w-3xl">
      <h1 className="mb-6 text-[20px] font-medium tracking-tight">{t("settings.title")}</h1>

      <Card className="mb-3 p-5">
        <h2 className="mb-1 text-[13.5px] font-medium">{t("settings.appearance")}</h2>
        <p className="mb-3 text-[12px] text-muted">{t("settings.appearanceHint")}</p>
        {/* 主题风格：5 套，每套展示代表色预览 */}
        <div className="grid grid-cols-2 gap-2 sm:grid-cols-5">
          {THEME_FAMILIES.map((fam) => {
            const active = theme.family === fam;
            const sw = THEME_SWATCHES[fam];
            return (
              <button
                key={fam}
                onClick={() => setTheme({ ...theme, family: fam })}
                className={`rounded-xl border p-2 text-left transition-all ${
                  active
                    ? "border-brand bg-[var(--brand-soft)] shadow-sm"
                    : "border-line hover:border-brand/40 hover:bg-[var(--surface-2)]"
                }`}
              >
                <div className="mb-1.5 flex gap-1">
                  {sw.light.map((c, i) => (
                    <span key={i} className="h-5 flex-1 rounded" style={{ background: c }} />
                  ))}
                </div>
                <div className="mb-1.5 flex gap-1">
                  {sw.dark.map((c, i) => (
                    <span key={i} className="h-5 flex-1 rounded" style={{ background: c }} />
                  ))}
                </div>
                <div className={`text-[12px] ${active ? "text-brand font-medium" : "text-ink"}`}>
                  {t(`settings.theme.${fam}`)}
                </div>
              </button>
            );
          })}
        </div>
        {/* 明暗模式：跟随系统 / 浅色 / 深色 */}
        <div className="mt-3 inline-flex rounded-lg bg-[var(--surface-2)] p-1">
          {modes.map((item) => (
            <button
              key={item.key}
              onClick={() => setTheme({ ...theme, mode: item.key })}
              className={`rounded-md px-3 py-1.5 text-[12.5px] transition-colors ${
                theme.mode === item.key
                  ? "bg-brand text-white"
                  : "text-muted hover:bg-[var(--surface-2)]"
              }`}
            >
              {item.label}
            </button>
          ))}
        </div>
      </Card>

      <Card className="mb-3 p-4">
        <h2 className="mb-1 text-[13.5px] font-medium">{t("settings.language")}</h2>
        <p className="mb-3 text-[12px] text-muted">{t("settings.languageHint")}</p>
        <div className="inline-flex rounded-lg bg-[var(--surface-2)] p-1">
          {([
            ["zh", "简体中文"],
            ["en", "English"],
          ] as [Lang, string][]).map(([key, label]) => (
            <button
              key={key}
              onClick={() => {
                setLang(key);
                // 同步后端语言（通知 / 托盘 / 右键菜单文案），立即生效
                void api
                  .getSettings()
                  .then((s) => applySettings({ ...s, lang: key === "zh" ? "zh-CN" : "en-US" }))
                  .catch(() => undefined);
              }}
              className={`rounded-md px-3 py-1.5 text-[12.5px] transition-colors ${
                lang === key ? "bg-brand text-white" : "text-muted hover:bg-[var(--surface-2)]"
              }`}
            >
              {label}
            </button>
          ))}
        </div>
      </Card>

      <Card className="mb-3 p-4">
        <h2 className="mb-1 text-[13.5px] font-medium">{t("settings.resident.title")}</h2>
        <p className="mb-3 text-[12px] text-muted">{t("settings.resident.hint")}</p>
        <div className="flex flex-col gap-3">
          <label className="flex cursor-pointer items-center gap-3">
            <Toggle on={residentOn} disabled={busy} onChange={(v) => void toggleSetting({ resident: v })} />
            <span className="text-[12.5px]">{t("settings.resident.enable")}</span>
          </label>
          <label className="flex cursor-pointer items-center gap-3">
            <Toggle on={autostartOn} disabled={busy} onChange={(v) => void toggleSetting({ autostart: v })} />
            <span className="text-[12.5px]">{t("settings.resident.autostart")}</span>
          </label>
          <label className="flex cursor-pointer items-center gap-3">
            <Toggle
              on={hotkeyOn}
              disabled={busy}
              onChange={(v) => void toggleSetting({ hotkey_enabled: v })}
            />
            <span className="text-[12.5px]">{t("settings.hotkey.enable")}</span>
          </label>
          <p className="text-[12px] text-muted">{t("settings.hotkey.hint")}</p>
          {/* 热键自定义：点击捕获组合键 */}
          <div className="flex flex-wrap items-center gap-2 pl-8">
            <span className="rounded-md bg-[var(--surface-2)] px-2.5 py-1 font-mono text-[12px] text-ink">
              {displayHotkey(hotkey)}
            </span>
            {capturing ? (
              <span className="text-[12px] text-brand">{t("settings.hotkey.press")}</span>
            ) : (
              <>
                <Button size="sm" variant="ghost" onClick={() => setCapturing(true)}>
                  {t("settings.hotkey.custom")}
                </Button>
                {hotkey !== "ctrl+alt+z" && (
                  <Button size="sm" variant="ghost" onClick={() => void saveHotkey(null)}>
                    {t("settings.hotkey.reset")}
                  </Button>
                )}
              </>
            )}
          </div>
        </div>
      </Card>

      <Card className="mb-3 p-4">
        <h2 className="mb-1 text-[13.5px] font-medium">{t("settings.clip")}</h2>
        <p className="mb-3 text-[12px] text-muted">{t("settings.clipHint")}</p>
        <div className="flex items-center gap-3">
          <span className="text-[12.5px] text-muted">
            {t("settings.clipUsage")}
            {clipBytes === null ? "—" : humanSize(clipBytes)}
          </span>
          <Button size="sm" onClick={() => void cleanClipboard(false)}>
            {t("settings.cleanNow")}
          </Button>
          <Button size="sm" onClick={() => void cleanClipboard(true)}>
            {t("settings.cleanAll")}
          </Button>
        </div>
      </Card>

      <Card className="p-5">
        <h2 className="mb-2 text-[13.5px] font-medium">{t("settings.about")}</h2>
        <dl className="grid grid-cols-[90px_1fr] gap-y-1.5 text-[12.5px]">
          <dt className="text-faint">{t("settings.version")}</dt>
          <dd>{appVersion || "—"}</dd>
          <dt className="text-faint">{t("settings.engine")}</dt>
          <dd>zip 9.9 + sevenz-rust2 0.27（AES-256）</dd>
          <dt className="text-faint">{t("settings.ui")}</dt>
          <dd>Tauri 2 + React 18 + Tailwind</dd>
          <dt className="text-faint">{t("settings.license")}</dt>
          <dd>MIT OR Apache-2.0</dd>
          <dt className="text-faint">{t("settings.author")}</dt>
          <dd>Sun Tao</dd>
          <dt className="text-faint">{t("settings.email")}</dt>
          <dd>
            <a
              href="mailto:tasteoracle@163.com"
              className="text-brand underline-offset-2 hover:underline"
            >
              tasteoracle@163.com
            </a>
          </dd>
        </dl>
        <div className="mt-4 flex flex-wrap items-center gap-3 pt-4">
          <Button size="sm" onClick={() => setShowDonate(true)}>
            <span className="text-[14px]">♡</span> {t("settings.donateBtn")}
          </Button>
          <span className="text-[12px] text-faint">{t("settings.donateHint")}</span>
        </div>
      </Card>

      {/* 捐赠二维码 */}
      <Modal open={showDonate} title={t("settings.donateScan")} onClose={() => setShowDonate(false)}>
        <div className="flex flex-col items-center gap-3">
          <img
            src={DONATE_QR}
            alt={t("settings.donateScan")}
            className="w-full max-w-[260px] rounded-xl bg-white p-3 ring-1 ring-line"
          />
          <p className="text-center text-[12px] text-muted">{t("settings.donateHint")}</p>
        </div>
      </Modal>
    </div>
  );
}
