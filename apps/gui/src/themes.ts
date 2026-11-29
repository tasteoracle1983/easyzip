//! 主题体系：5 套风格 × 明暗两种 = 10 套配色。
//! 每套只定义 CSS 变量，组件层用 tailwind 语义色，不感知具体主题。

export const THEME_FAMILIES = [
  "default",
  "monokai",
  "solarized",
  "nord",
  "sepia",
] as const;
export type ThemeFamily = (typeof THEME_FAMILIES)[number];

export type ThemeMode = "system" | "light" | "dark";
export type ThemePref = { family: ThemeFamily; mode: ThemeMode };

/** 主题 id：family-mode，如 monokai-dark */
export function themeId(family: ThemeFamily, dark: boolean): string {
  return `${family}-${dark ? "dark" : "light"}`;
}

/** 把旧版的 "system"|"light"|"dark" 字符串迁移成新结构 */
export function normalizeTheme(raw: unknown): ThemePref {
  const fallback: ThemePref = { family: "default", mode: "system" };
  if (!raw) return fallback;
  if (typeof raw === "string") {
    if (raw === "system" || raw === "light" || raw === "dark") {
      return { family: "default", mode: raw };
    }
    return fallback;
  }
  if (typeof raw === "object") {
    const o = raw as Record<string, unknown>;
    const family = THEME_FAMILIES.includes(o.family as ThemeFamily)
      ? (o.family as ThemeFamily)
      : "default";
    const mode =
      o.mode === "system" || o.mode === "light" || o.mode === "dark"
        ? (o.mode as ThemeMode)
        : "system";
    return { family, mode };
  }
  return fallback;
}

/** 设置页用的主题预览色（每个 family 的浅/深代表色） */
export const THEME_SWATCHES: Record<ThemeFamily, { light: string[]; dark: string[] }> = {
  default: {
    light: ["#f5f7fb", "#ffffff", "#5b8def", "#1a2233"],
    dark: ["#0f141b", "#181e27", "#6a9bf5", "#e8eef7"],
  },
  monokai: {
    light: ["#faf8f0", "#fffdf5", "#d67a24", "#272822"],
    dark: ["#272822", "#34352f", "#a6e22e", "#f8f8f2"],
  },
  solarized: {
    light: ["#fdf6e3", "#fffbf0", "#268bd2", "#073642"],
    dark: ["#002b36", "#073642", "#2aa198", "#eee8d5"],
  },
  nord: {
    light: ["#f5f7fa", "#ffffff", "#5e81ac", "#2e3440"],
    dark: ["#2e3440", "#3b4252", "#88c0d0", "#eceff4"],
  },
  sepia: {
    light: ["#f4efe4", "#fffaf0", "#a06d3c", "#3d342b"],
    dark: ["#221d18", "#2d2620", "#c9a227", "#e8dfd2"],
  },
};
