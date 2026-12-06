import { useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { marked } from "marked";
import DOMPurify from "dompurify";
import JSZip from "jszip";
import { renderAsync } from "docx-preview";
import * as XLSX from "xlsx";
import * as pdfjs from "pdfjs-dist";
// worker 内联为字符串再转 Blob URL：Tauri custom protocol 无法加载独立 assets 文件
import pdfWorkerSrc from "pdfjs-dist/build/pdf.worker.min.js?raw";
import Prism from "prismjs";
import "prismjs/components/prism-javascript";
import "prismjs/components/prism-typescript";
import "prismjs/components/prism-jsx";
import "prismjs/components/prism-tsx";
import "prismjs/components/prism-json";
import "prismjs/components/prism-python";
import "prismjs/components/prism-rust";
import "prismjs/components/prism-go";
import "prismjs/components/prism-java";
import "prismjs/components/prism-c";
import "prismjs/components/prism-cpp";
import "prismjs/components/prism-csharp";
import "prismjs/components/prism-sql";
import "prismjs/components/prism-yaml";
import "prismjs/components/prism-markdown";
import "prismjs/components/prism-bash";
import "prismjs/themes/prism.css";
import type { PreviewData, QuickOfficeDoc } from "../api";
import { api, friendlyError, humanSize } from "../api";
import { t } from "../i18n";
import { Icon } from "../ui";

// pdf.js worker：用内联源码构造 Blob URL，绕开 Tauri 的 /assets 路由
let pdfWorkerReady = false;
function ensurePdfWorker() {
  if (pdfWorkerReady) return;
  const blob = new Blob([pdfWorkerSrc], { type: "text/javascript" });
  pdfjs.GlobalWorkerOptions.workerSrc = URL.createObjectURL(blob);
  pdfWorkerReady = true;
}

const EXT_LANG: Record<string, string> = {
  js: "javascript", jsx: "jsx", ts: "typescript", tsx: "tsx", mjs: "javascript",
  json: "json", jsonc: "json", py: "python", rs: "rust", go: "go", java: "java",
  c: "c", h: "c", cpp: "cpp", hpp: "cpp", cs: "csharp", sql: "sql",
  yaml: "yaml", yml: "yaml", md: "markdown", markdown: "markdown",
  sh: "bash", bat: "bash", ps1: "bash", ini: "ini", toml: "ini", cfg: "ini",
  conf: "ini", env: "ini", properties: "ini", xml: "markup", html: "markup",
  htm: "markup", svg: "markup", css: "css", scss: "css", vue: "markup",
  svelte: "markup", kt: "kotlin", swift: "swift", rb: "ruby", php: "php",
  lua: "lua", diff: "diff", patch: "diff",
};

function isMarkdown(name: string) {
  return /\.(md|markdown)$/i.test(name);
}

/** 从 data URL 取回字节 */
async function dataUrlBytes(url: string): Promise<Uint8Array> {
  const res = await fetch(url);
  const buf = await res.arrayBuffer();
  return new Uint8Array(buf);
}

type OfficePreview = { text: string; thumb: string | null };

/** 高保真预览：走本机 Office/WPS 转 PDF 的状态机 */
type FidelityState =
  | { status: "loading" }
  | { status: "error"; error: string }
  | { status: "ready"; url: string };

/** 支持高保真转换的扩展名 */
const FIDELITY_EXTS = new Set(["doc", "docx", "xls", "xlsx", "ppt", "pptx"]);

/** 支持原生秒开层（Rust 结构化解析）的扩展名 */
const QUICK_EXTS = new Set(["docx", "xlsx", "pptx"]);

/** Office 富预览：docx 走 docx-preview，xlsx 走 SheetJS；渲染失败回落纯文本 */
type OfficeRich =
  | { kind: "docx" }
  | { kind: "xlsx"; sheets: { name: string; html: string }[] }
  | { kind: "fallback" };

/** docx / xlsx / pptx 的轻量预览：提取封面缩略图 + OOXML 文本 */
async function officePreview(dataUrl: string, ext: string): Promise<OfficePreview> {
  const zip = await JSZip.loadAsync(await dataUrlBytes(dataUrl));
  const lines: string[] = [];
  const strip = (s: string) =>
    s.replace(/<[^>]+>/g, "").replace(/&amp;/g, "&").replace(/&lt;/g, "<")
      .replace(/&gt;/g, ">").replace(/&quot;/g, '"').replace(/&#39;/g, "'")
      .replace(/&apos;/g, "'");


  // 封面缩略图（Office 内嵌的 docProps/thumbnail.*），空文档也能看到第一页
  let thumb: string | null = null;
  const thumbName = ["docProps/thumbnail.jpeg", "docProps/thumbnail.jpg", "docProps/thumbnail.png"]
    .find((n) => zip.file(n));
  if (thumbName) {
    const b64 = await zip.file(thumbName)!.async("base64");
    const mime = thumbName.endsWith(".png") ? "image/png" : "image/jpeg";
    thumb = `data:${mime};base64,${b64}`;
  }

  // 文档元信息（标题/作者）
  const core = zip.file("docProps/core.xml");
  if (core) {
    const xml = await core.async("string");
    const title = xml.match(/<dc:title>([\s\S]*?)<\/dc:title>/)?.[1];
    const author = xml.match(/<dc:creator>([\s\S]*?)<\/dc:creator>/)?.[1];
    if (title) lines.push(t("preview.metaTitle", { v: strip(title) }));
    if (author) lines.push(t("preview.metaAuthor", { v: strip(author) }));
  }
  if (ext === "docx") {
    const doc = zip.file("word/document.xml");
    if (doc) {
      const xml = await doc.async("string");
      for (const p of xml.split(/<w:p[ >]/).slice(1)) {
        const text = [...p.matchAll(/<w:t[^>]*>([\s\S]*?)<\/w:t>/g)]
          .map((m) => strip(m[1])).join("");
        if (text.trim()) lines.push(text);
      }
    }
  } else if (ext === "xlsx") {
    let shared: string[] = [];
    const ss = zip.file("xl/sharedStrings.xml");
    if (ss) {
      const xml = await ss.async("string");
      shared = [...xml.matchAll(/<si>([\s\S]*?)<\/si>/g)].map((m) =>
        [...m[1].matchAll(/<t[^>]*>([\s\S]*?)<\/t>/g)].map((t) => strip(t[1])).join(""),
      );
    }
    const sheets = Object.keys(zip.files).filter((n) => /^xl\/worksheets\/sheet\d+\.xml$/.test(n)).sort();
    for (const sheet of sheets) {
      lines.push(`— ${sheet.match(/sheet(\d+)/)?.[1] ?? "?"} —`);
      const xml = await zip.file(sheet)!.async("string");
      for (const row of xml.split(/<row[ >]/).slice(1)) {
        const cells = [...row.matchAll(/<c\b([^>]*)>([\s\S]*?)<\/c>/g)].map((m) => {
          const attrs = m[1];
          const isShared = /t="s"/.test(attrs);
          const v = m[2].match(/<v>([\s\S]*?)<\/v>/);
          if (!v) {
            const inline = m[2].match(/<is>[\s\S]*?<t[^>]*>([\s\S]*?)<\/t>/);
            return inline ? strip(inline[1]) : "";
          }
          return isShared ? (shared[Number(v[1])] ?? "") : strip(v[1]);
        });
        if (cells.some((c) => c.trim())) lines.push(cells.join("\t"));
      }
    }
  } else if (ext === "pptx") {
    const slides = Object.keys(zip.files)
      .filter((n) => /^ppt\/slides\/slide\d+\.xml$/.test(n))
      .sort((a, b) => Number(a.match(/slide(\d+)/)?.[1]) - Number(b.match(/slide(\d+)/)?.[1]));
    if (slides.length === 0) lines.push(t("preview.pptxEmpty"));
    for (const slide of slides) {
      const xml = await zip.file(slide)!.async("string");
      const texts = [...xml.matchAll(/<a:t[^>]*>([\s\S]*?)<\/a:t>/g)].map((m) => strip(m[1]));
      if (texts.length) lines.push(`— ${slide.match(/slide(\d+)/)?.[1]} —`, ...texts);
    }
  }
  return { text: lines.join("\n"), thumb };
}

export default function QuickLook({
  data,
  onClose,
  onOpenDefault,
}: {
  data: PreviewData;
  onClose: () => void;
  onOpenDefault: () => void;
}) {
  const [zoom, setZoom] = useState(1);
  const [office, setOffice] = useState<OfficePreview | null>(null);
  const [rich, setRich] = useState<OfficeRich | null>(null);
  const [fidelity, setFidelity] = useState<FidelityState | null>(null);
  // 原生秒开层：Rust 结构化解析结果 + 加载状态 + 当前阶梯（quick/rich）
  const [quick, setQuick] = useState<QuickOfficeDoc | null>(null);
  const [quickState, setQuickState] = useState<"idle" | "loading" | "ok" | "fail">("idle");
  const [officeMode, setOfficeMode] = useState<"quick" | "rich">("quick");
  const [sheetIdx, setSheetIdx] = useState(0);
  const docxRef = useRef<HTMLDivElement | null>(null);
  const [pdfPage, setPdfPage] = useState(1);
  const [pdfPages, setPdfPages] = useState(0);
  const [pdfError, setPdfError] = useState<string | null>(null);
  const [ofdPage, setOfdPage] = useState(1);
  const [ofdPages, setOfdPages] = useState(0);
  const [ofdError, setOfdError] = useState<string | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const ofdCanvasRef = useRef<HTMLCanvasElement | null>(null);
  const ext = data.name.split(".").pop()?.toLowerCase() ?? "";

  useEffect(() => {
    setZoom(1);
    setOffice(null);
    setRich(null);
    setFidelity(null);
    setQuick(null);
    setQuickState("idle");
    setOfficeMode("quick");
    setPdfPage(1);
    setPdfPages(0);
    setPdfError(null);
    setOfdPage(1);
    setOfdPages(0);
    setOfdError(null);
  }, [data.name, data.data_url]);

  const quickEligible = data.kind === "office" && QUICK_EXTS.has(ext) && !!data.staging_path;

  // 原生秒开层：staging 落盘文件直接交给 Rust 解析，毫秒级返回结构化 JSON
  useEffect(() => {
    setQuick(null);
    if (!quickEligible) {
      setQuickState("idle");
      return;
    }
    setQuickState("loading");
    let cancelled = false;
    api
      .quickOfficePreview(data.staging_path!, data.name)
      .then((doc) => {
        if (cancelled) return;
        setQuick(doc);
        setQuickState("ok");
        setOfficeMode("quick");
      })
      .catch(() => {
        if (cancelled) return;
        setQuick(null);
        setQuickState("fail");
        setOfficeMode("rich");
      });
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [data.name, data.data_url, quickEligible]);

  // 高保真预览：调后端用本机 Office/WPS 转 PDF，成功后交给 pdf.js 管线
  const startFidelity = () => {
    if (!data.staging_path || fidelity?.status === "loading") return;
    setPdfPage(1);
    setPdfError(null);
    setFidelity({ status: "loading" });
    api
      .officeFidelity(data.staging_path, data.name)
      .then((r) => setFidelity({ status: "ready", url: r.pdf_url }))
      .catch((e) => setFidelity({ status: "error", error: friendlyError(e) }));
  };

  // 高保真转换出的 PDF 复用与原生 pdf 预览相同的渲染管线
  useEffect(() => {
    if (fidelity?.status !== "ready") return;
    const pdfUrl = fidelity.url;
    let cancelled = false;
    let task: { destroy: () => void } | null = null;
    setPdfError(null);
    void (async () => {
      try {
        ensurePdfWorker();
        const res = await fetch(pdfUrl);
        if (cancelled) return;
        const bytes = new Uint8Array(await res.arrayBuffer());
        const loading = pdfjs.getDocument({ data: bytes });
        task = loading;
        const doc = await loading.promise;
        if (cancelled) return;
        setPdfPages(doc.numPages);
        const page = await doc.getPage(Math.min(pdfPage, doc.numPages));
        if (cancelled || !canvasRef.current) return;
        const canvas = canvasRef.current;
        const ctx = canvas.getContext("2d");
        if (!ctx) return;
        const base = page.getViewport({ scale: 1 });
        const fit = Math.min(1.6, 900 / Math.max(1, base.width));
        const viewport = page.getViewport({ scale: fit * zoom });
        const dpr = Math.min(2, window.devicePixelRatio || 1);
        canvas.width = Math.floor(viewport.width * dpr);
        canvas.height = Math.floor(viewport.height * dpr);
        canvas.style.width = `${Math.floor(viewport.width)}px`;
        canvas.style.height = `${Math.floor(viewport.height)}px`;
        ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
        await page.render({ canvasContext: ctx, viewport }).promise;
      } catch (e) {
        if (!cancelled) setPdfError(String(e));
      }
    })();
    return () => {
      cancelled = true;
      try { task?.destroy(); } catch { /* ignore */ }
    };
  }, [fidelity?.status, fidelity?.status === "ready" ? fidelity.url : "", pdfPage, zoom]);
  useEffect(() => {
    if (data.kind !== "office" || !data.data_url) return;
    // 快速层可用（或解析中）且用户停在快速层时跳过重量级 JS 解析；
    // 失败/不支持/用户手动切到富文本时才走富渲染 + 文本兜底
    if (quickEligible && quickState !== "fail" && officeMode !== "rich") return;
    let cancelled = false;
    // 富预览：docx → docx-preview；xlsx → SheetJS 表格；其余（pptx 等）回落文本
    void (async () => {
      try {
        const bytes = await dataUrlBytes(data.data_url!);
        if (cancelled) return;
        if (ext === "docx") {
          setRich({ kind: "docx" });
        } else if (ext === "xlsx") {
          const wb = XLSX.read(bytes, { type: "array" });
          const sheets = wb.SheetNames.map((name) => {
            // sheet_to_html 会输出完整 HTML 文档，只取 <table> 部分
            const raw = XLSX.utils.sheet_to_html(wb.Sheets[name], { editable: false });
            return { name, html: raw.match(/<table[\s\S]*<\/table>/i)?.[0] ?? raw };
          });
          setSheetIdx(0);
          setRich({ kind: "xlsx", sheets });
        } else {
          setRich({ kind: "fallback" });
        }
      } catch {
        if (!cancelled) setRich({ kind: "fallback" });
      }
    })();
    // 文本兜底始终准备（富渲染失败 / pptx 使用）
    void officePreview(data.data_url, ext).then((preview) => {
      if (!cancelled) setOffice(preview);
    }).catch(() => {
      if (!cancelled) setOffice({ text: "", thumb: null });
    });
    return () => { cancelled = true; };
  }, [data.kind, data.data_url, ext, quickEligible, quickState, officeMode]);

  // docx：富渲染到容器（分页 / 样式 / 表格 / 图片 / 页眉页脚）
  useEffect(() => {
    if (data.kind !== "office" || ext !== "docx" || rich?.kind !== "docx") return;
    const el = docxRef.current;
    if (!el) return;
    let cancelled = false;
    void (async () => {
      try {
        const bytes = await dataUrlBytes(data.data_url!);
        if (cancelled) return;
        el.innerHTML = "";
        await renderAsync(bytes, el, undefined, {
          inWrapper: true,
          renderHeaders: true,
          renderFooters: true,
          useBase64URL: true,
          experimental: true,
        });
      } catch {
        if (!cancelled) setRich({ kind: "fallback" });
      }
    })();
    return () => { cancelled = true; };
  }, [data.kind, data.data_url, ext, rich?.kind]);

  // PDF：用 pdf.js 把当前页画到 canvas（WebView2 不带 PDF 插件，<object> 显示空白）
  useEffect(() => {
    if (data.kind !== "pdf" || !data.data_url) return;
    let cancelled = false;
    let task: { destroy: () => void } | null = null;
    setPdfError(null);
    void (async () => {
      try {
        ensurePdfWorker();
        const bytes = await dataUrlBytes(data.data_url!);
        const loading = pdfjs.getDocument({ data: bytes });
        task = loading;
        const doc = await loading.promise;
        if (cancelled) return;
        setPdfPages(doc.numPages);
        const page = await doc.getPage(Math.min(pdfPage, doc.numPages));
        if (cancelled || !canvasRef.current) return;
        const canvas = canvasRef.current;
        const ctx = canvas.getContext("2d");
        if (!ctx) return;
        // 以 900px 宽为基准适配，再叠加用户缩放
        const base = page.getViewport({ scale: 1 });
        const fit = Math.min(1.6, 900 / Math.max(1, base.width));
        const viewport = page.getViewport({ scale: fit * zoom });
        const dpr = Math.min(2, window.devicePixelRatio || 1);
        canvas.width = Math.floor(viewport.width * dpr);
        canvas.height = Math.floor(viewport.height * dpr);
        canvas.style.width = `${Math.floor(viewport.width)}px`;
        canvas.style.height = `${Math.floor(viewport.height)}px`;
        ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
        await page.render({ canvasContext: ctx, viewport }).promise;
      } catch (e) {
        if (!cancelled) setPdfError(String(e));
      }
    })();
    return () => {
      cancelled = true;
      try { task?.destroy(); } catch { /* ignore */ }
    };
  }, [data.kind, data.data_url, pdfPage, zoom]);

  // OFD：版式文档，解析 zip 内的 Content.xml，把文字/图片按坐标画到 canvas
  useEffect(() => {
    if (data.kind !== "ofd" || !data.data_url) return;
    let cancelled = false;
    setOfdError(null);
    void (async () => {
      try {
        const zip = await JSZip.loadAsync(await dataUrlBytes(data.data_url!));
        const pages = Object.keys(zip.files)
          .filter((n) => /^Doc_\d+\/Pages\/Page_\d+\/Content\.xml$/i.test(n))
          .sort((a, b) => {
            const na = Number(a.match(/Page_(\d+)/i)?.[1] ?? 0);
            const nb = Number(b.match(/Page_(\d+)/i)?.[1] ?? 0);
            return na - nb;
          });
        if (!pages.length) throw new Error(t("preview.ofdNoPages"));
        if (cancelled) return;
        setOfdPages(pages.length);

        // 资源 ID → 图片路径
        const media = new Map<string, string>();
        for (const name of Object.keys(zip.files)) {
          if (!/DocRes\.xml$/i.test(name)) continue;
          const resXml = await zip.file(name)!.async("string");
          const base = name.replace(/[^/]+$/, "");
          for (const m of resXml.matchAll(/<ofd:MultiMedia\b([^>]*)>([\s\S]*?)<\/ofd:MultiMedia>/g)) {
            const id = m[1].match(/ID="([^"]+)"/)?.[1];
            const file = m[2].match(/<ofd:MediaFile>([\s\S]*?)<\/ofd:MediaFile>/)?.[1]?.trim();
            if (id && file) media.set(id, (base + "Res/" + file).replace(/\/+/g, "/"));
          }
        }

        const xml = await zip.file(pages[Math.min(ofdPage, pages.length) - 1])!.async("string");
        if (cancelled || !ofdCanvasRef.current) return;
        const canvas = ofdCanvasRef.current;
        const ctx = canvas.getContext("2d");
        if (!ctx) return;

        // 页面物理尺寸：OFD 单位为 mm
        const phys = xml.match(/<ofd:PhysicalBox>([^<]+)<\/ofd:PhysicalBox>/)?.[1]?.trim().split(/\s+/).map(Number);
        const pw = phys && phys.length === 4 ? phys[2] : 210;
        const ph = phys && phys.length === 4 ? phys[3] : 297;
        const scale = 3.2; // px per mm
        const W = Math.round(pw * scale), H = Math.round(ph * scale);
        const dpr = Math.min(2, window.devicePixelRatio || 1);
        canvas.width = W * dpr; canvas.height = H * dpr;
        canvas.style.width = W + "px"; canvas.style.height = H + "px";
        ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
        ctx.fillStyle = "#fff"; ctx.fillRect(0, 0, W, H);
        // OFD 原点在左下，canvas 在左上：翻转 y
        const cy = (y: number, h = 0) => (ph - y - h) * scale;

        // 图片
        for (const m of xml.matchAll(/<ofd:ImageObject\b([^>]*)\/>/g)) {
          const attrs = m[1];
          const rid = attrs.match(/ResourceID="([^"]+)"/)?.[1];
          const box = attrs.match(/Boundary="([^"]+)"/)?.[1]?.trim().split(/\s+/).map(Number);
          const file = rid ? media.get(rid) : undefined;
          if (!box || box.length !== 4 || !file || !zip.file(file)) continue;
          try {
            const bytes = await zip.file(file)!.async("uint8array");
            const copy = new Uint8Array(bytes.byteLength);
            copy.set(bytes);
            const blob = new Blob([copy], { type: "image/png" });
            const url = URL.createObjectURL(blob);
            const img = new Image();
            await new Promise<void>((resolve) => {
              img.onload = () => resolve();
              img.onerror = () => resolve();
              img.src = url;
            });
            ctx.drawImage(img, box[0] * scale, cy(box[1], box[3]), box[2] * scale, box[3] * scale);
            URL.revokeObjectURL(url);
          } catch { /* 忽略单张图片失败 */ }
        }

        // 文本
        ctx.fillStyle = "#111";
        for (const obj of xml.matchAll(/<ofd:TextObject\b([^>]*)>([\s\S]*?)<\/ofd:TextObject>/g)) {
          const attrs = obj[1];
          const box = attrs.match(/Boundary="([^"]+)"/)?.[1]?.trim().split(/\s+/).map(Number);
          const size = Number(attrs.match(/Size="([^"]+)"/)?.[1] ?? 3.5);
          if (!box || box.length !== 4) continue;
          const color = obj[2].match(/<ofd:FillColor Value="([^"]+)"/)?.[1]?.trim().split(/\s+/).map(Number);
          if (color && color.length === 3) ctx.fillStyle = `rgb(${color[0]},${color[1]},${color[2]})`;
          else ctx.fillStyle = "#111";
          ctx.font = `${Math.max(6, size * scale)}px "Microsoft YaHei", sans-serif`;
          ctx.textBaseline = "top";
          const texts = [...obj[2].matchAll(/<ofd:TextCode\b[^>]*>([\s\S]*?)<\/ofd:TextCode>/g)]
            .map((m) => m[1]).join("");
          if (texts) ctx.fillText(texts, box[0] * scale, cy(box[1] + box[3]) - size * scale * 0.2);
        }
        ctx.fillStyle = "#111";
      } catch (e) {
        if (!cancelled) setOfdError(String(e));
      }
    })();
    return () => { cancelled = true; };
  }, [data.kind, data.data_url, ofdPage]);

  const markdownHtml = useMemo(() => {
    if (data.kind !== "text" || !isMarkdown(data.name) || !data.text) return "";
    return DOMPurify.sanitize(marked.parse(data.text) as string);
  }, [data.kind, data.name, data.text]);

  const codeHtml = useMemo(() => {
    if (data.kind !== "text" || !data.text || isMarkdown(data.name)) return "";
    const lang = EXT_LANG[ext] ?? "text";
    try {
      return Prism.highlight(data.text, Prism.languages[lang] ?? Prism.languages.plaintext, lang);
    } catch {
      return "";
    }
  }, [data.kind, data.name, data.text, ext]);

  // Esc / 空格关闭
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" || e.key === " ") {
        e.preventDefault();
        e.stopImmediatePropagation();
        onClose();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onClose]);

  // Ctrl+滚轮缩放；Esc / 空格关闭由外部处理
  useEffect(() => {
    const onWheel = (e: WheelEvent) => {
      if (!e.ctrlKey) return;
      e.preventDefault();
      setZoom((z) => Math.min(4, Math.max(0.5, +(z + (e.deltaY < 0 ? 0.1 : -0.1)).toFixed(2))));
    };
    window.addEventListener("wheel", onWheel, { passive: false });
    return () => window.removeEventListener("wheel", onWheel);
  }, []);

  // —— 原生秒开层渲染 ——
  const renderSpans = (spans: { text: string; bold?: boolean; italic?: boolean }[]) =>
    spans.map((s, i) => (
      <span key={i} className={`${s.bold ? "font-semibold" : ""} ${s.italic ? "italic" : ""}`}>
        {s.text}
      </span>
    ));

  const renderQuickDocx = (d: Extract<QuickOfficeDoc, { kind: "docx" }>) => (
    <div className="mx-auto w-full max-w-[820px] px-8 py-6" style={{ zoom }}>
      {d.blocks.map((b, i) => {
        switch (b.type) {
          case "Heading": {
            const sizes = ["text-[19px] mt-5", "text-[16.5px] mt-5", "text-[14.5px] mt-4", "text-[13.5px] mt-4"];
            const cls = sizes[Math.min(3, Math.max(1, b.level) - 1)];
            return (
              <h3 key={i} className={`mb-1.5 font-semibold text-ink ${cls}`}>
                {renderSpans(b.spans)}
              </h3>
            );
          }
          case "Paragraph":
            return (
              <p key={i} className="mb-1.5 text-[13px] leading-[1.75] text-ink">
                {renderSpans(b.spans)}
              </p>
            );
          case "ListItem":
            return (
              <div key={i} className="mb-1 flex text-[13px] leading-[1.7] text-ink" style={{ paddingLeft: `${b.depth * 18}px` }}>
                <span className="mr-2 shrink-0 text-faint">{b.depth === 0 ? "•" : "–"}</span>
                <span>{renderSpans(b.spans)}</span>
              </div>
            );
          case "Table":
            return (
              <table key={i} className="my-2.5 w-full border-collapse text-[12px]">
                <tbody>
                  {b.rows.map((row, ri) => (
                    <tr key={ri} className={ri === 0 ? "bg-[var(--surface-2)]" : ""}>
                      {row.map((cell, ci) => (
                        <td key={ci} className="border border-line px-2 py-1 align-top text-ink">
                          {cell}
                        </td>
                      ))}
                    </tr>
                  ))}
                </tbody>
              </table>
            );
          case "PageBreak":
            return <hr key={i} className="my-4 border-line" />;
          case "Image":
            return (
              <div
                key={i}
                className="my-2 flex h-24 w-full items-center justify-center rounded-lg bg-[var(--surface-2)] text-[11px] text-faint ring-1 ring-line"
              >
                {t("preview.imagePlaceholder")}
              </div>
            );
          default:
            return null;
        }
      })}
      {d.truncated && <p className="mt-3 text-[11px] text-faint">{t("preview.truncated")}</p>}
    </div>
  );

  const renderQuickXlsx = (d: Extract<QuickOfficeDoc, { kind: "xlsx" }>) => {
    const s = d.sheets[Math.min(sheetIdx, Math.max(0, d.sheets.length - 1))];
    if (!s) return <p className="py-10 text-center text-[12.5px] text-faint">{t("preview.officeEmpty")}</p>;
    return (
      <div className="mx-auto flex w-full max-w-[1100px] flex-col gap-3 px-6 py-5" style={{ zoom }}>
        {d.sheets.length > 1 && (
          <div className="flex flex-wrap gap-1.5">
            {d.sheets.map((sheet, i) => (
              <button
                key={sheet.name}
                className={`rounded-md px-2.5 py-1 text-[12px] transition-colors ${
                  i === sheetIdx ? "bg-brand text-white" : "bg-[var(--surface-2)] text-muted hover:text-ink"
                }`}
                onClick={() => setSheetIdx(i)}
              >
                {sheet.name}
              </button>
            ))}
          </div>
        )}
        <div className="min-h-0 w-full overflow-auto rounded-lg bg-white ring-1 ring-line">
          <table className="w-full border-collapse text-[12px]">
            <tbody>
              {s.rows.map((row, ri) => (
                <tr key={ri} className={ri === 0 ? "bg-[var(--surface-2)]" : ""}>
                  {row.map((cell, ci) => (
                    <td
                      key={ci}
                      className={`whitespace-pre border-b border-r border-line px-2.5 py-1 align-top text-ink ${
                        cell.numeric ? "text-right tabular-nums" : ""
                      }`}
                    >
                      {cell.text}
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
        {(s.more_rows || s.more_cols || s.truncated) && (
          <p className="text-[11px] text-faint">{t("preview.xlsxTruncated")}</p>
        )}
      </div>
    );
  };

  const renderQuickPptx = (d: Extract<QuickOfficeDoc, { kind: "pptx" }>) => (
    <div className="mx-auto flex w-full max-w-[860px] flex-col gap-4 px-6 py-5">
      {d.thumbnail && (
        <img
          src={`data:${d.thumbnail_is_png ? "image/png" : "image/jpeg"};base64,${d.thumbnail}`}
          alt={data.name}
          className="max-h-[320px] self-center rounded-lg ring-1 ring-line"
          style={{ transform: `scale(${zoom})` }}
        />
      )}
      {d.slides.map((sl, i) => (
        <div key={i} className="rounded-xl bg-white p-5 ring-1 ring-line" style={{ zoom }}>
          <div className="mb-1.5 flex items-baseline gap-2">
            <span className="text-[11px] font-semibold text-faint">{i + 1}</span>
            {sl.title && <h4 className="text-[15px] font-semibold text-ink">{sl.title}</h4>}
          </div>
          {sl.lines.map(([lvl, txt], j) => (
            <div key={j} className="text-[12.5px] leading-[1.8] text-muted" style={{ paddingLeft: `${16 + lvl * 18}px` }}>
              {lvl > 0 && <span className="mr-1.5 text-faint">·</span>}
              {txt}
            </div>
          ))}
        </div>
      ))}
      {d.slides.length === 0 && <p className="text-center text-[12.5px] text-faint">{t("preview.pptxEmpty")}</p>}
    </div>
  );

  const pdfViewerUi = (
    <div className="flex h-full w-full flex-col items-center gap-2">
      <div className="flex shrink-0 items-center gap-3 text-[12px] text-muted">
        <button
          className="rounded px-2 py-1 hover:bg-[var(--surface-2)] disabled:opacity-40"
          disabled={pdfPage <= 1}
          onClick={() => setPdfPage((p) => Math.max(1, p - 1))}
        >‹</button>
        <span>{pdfPage}{pdfPages > 0 ? ` / ${pdfPages}` : ""}</span>
        <button
          className="rounded px-2 py-1 hover:bg-[var(--surface-2)] disabled:opacity-40"
          disabled={pdfPages > 0 && pdfPage >= pdfPages}
          onClick={() => setPdfPage((p) => p + 1)}
        >›</button>
        <span className="text-faint">{Math.round(zoom * 100)}%</span>
      </div>
      {pdfError ? (
        <div className="flex flex-col items-center gap-3 py-16 text-center">
          <p className="text-[12.5px] text-muted">{t("preview.pdfFailed")}</p>
          <p className="max-w-[520px] break-all text-[11px] text-faint">{pdfError}</p>
          <button className="rounded-lg bg-brand px-3 py-1.5 text-[12px] text-white" onClick={onOpenDefault}>
            {t("browse.openEntry")}
          </button>
        </div>
      ) : (
        <div className="min-h-0 w-full flex-1 overflow-auto rounded-lg bg-[var(--surface)]">
          <canvas ref={canvasRef} className="mx-auto block ring-1 ring-line" />
        </div>
      )}
    </div>
  );

  const content = () => {
    if (data.kind === "text") {
      if (isMarkdown(data.name)) {
        return (
          <div
            className="ql-markdown mx-auto max-w-[760px] px-8 py-6 text-[13.5px] leading-relaxed"
            style={{ transform: `scale(${zoom})`, transformOrigin: "top center" }}
            dangerouslySetInnerHTML={{ __html: markdownHtml }}
          />
        );
      }
      if (!data.text) return <p className="text-[12.5px] text-faint">{t("preview.empty")}</p>;
      return (
        <pre
          className="whitespace-pre-wrap px-6 py-5 text-[12.5px] leading-[1.65]"
          style={{ transform: `scale(${zoom})`, transformOrigin: "top left" }}
        >
          <code className={`language-${EXT_LANG[ext] ?? "text"}`} dangerouslySetInnerHTML={{ __html: codeHtml || "" }} />
        </pre>
      );
    }
    if (data.kind === "image" && data.data_url) {
      return (
        <div className="flex h-full w-full items-center justify-center overflow-hidden p-6">
          <img
            src={data.data_url}
            alt={data.name}
            className="max-h-full max-w-full object-contain"
            style={{ transform: `scale(${zoom})` }}
          />
        </div>
      );
    }
    if (data.kind === "video" && data.data_url) {
      return (
        <div className="flex h-full w-full items-center justify-center p-6">
          <video
            src={data.data_url}
            controls
            autoPlay
            className="max-h-full max-w-full"
            style={{ transform: `scale(${zoom})` }}
          />
        </div>
      );
    }
    if (data.kind === "audio" && data.data_url) {
      return (
        <div className="flex h-full w-full flex-col items-center justify-center gap-4 p-6">
          <div className="flex h-24 w-24 items-center justify-center rounded-full bg-[var(--surface-2)] text-[30px]">
            ♪
          </div>
          <p className="break-all px-6 text-center text-[12.5px] text-muted">{data.name}</p>
          <audio src={data.data_url} controls autoPlay className="w-full max-w-[420px]" />
        </div>
      );
    }
    if (data.kind === "pdf" && data.data_url) {
      return pdfViewerUi;
    }
    if (data.kind === "ofd" && data.data_url) {
      return (
        <div className="flex h-full w-full flex-col items-center gap-2">
          <div className="flex shrink-0 items-center gap-3 text-[12px] text-muted">
            <button
              className="rounded px-2 py-1 hover:bg-[var(--surface-2)] disabled:opacity-40"
              disabled={ofdPage <= 1}
              onClick={() => setOfdPage((p) => Math.max(1, p - 1))}
            >‹</button>
            <span>{ofdPage}{ofdPages > 0 ? ` / ${ofdPages}` : ""}</span>
            <button
              className="rounded px-2 py-1 hover:bg-[var(--surface-2)] disabled:opacity-40"
              disabled={ofdPages > 0 && ofdPage >= ofdPages}
              onClick={() => setOfdPage((p) => p + 1)}
            >›</button>
            <span className="text-faint">{Math.round(zoom * 100)}%</span>
          </div>
          {ofdError ? (
            <div className="flex flex-col items-center gap-3 py-16 text-center">
              <p className="text-[12.5px] text-muted">{t("preview.ofdFailed")}</p>
              <p className="max-w-[520px] break-all text-[11px] text-faint">{ofdError}</p>
              <button className="rounded-lg bg-brand px-3 py-1.5 text-[12px] text-white" onClick={onOpenDefault}>
                {t("browse.openEntry")}
              </button>
            </div>
          ) : (
            <div className="min-h-0 w-full flex-1 overflow-auto rounded-lg bg-[var(--surface)]">
              <canvas
                ref={ofdCanvasRef}
                className="mx-auto block ring-1 ring-line"
                style={{ transform: `scale(${zoom})`, transformOrigin: "top center" }}
              />
            </div>
          )}
        </div>
      );
    }
    if (data.kind === "office") {
      // 高保真模式优先：转换中 / 失败 / 就绪
      if (fidelity?.status === "loading") {
        return (
          <div className="flex h-full flex-col items-center justify-center gap-4 text-center">
            <div className="h-1 w-56 overflow-hidden rounded-full bg-[var(--surface-2)]">
              <div className="fid-bar h-full w-1/3 rounded-full bg-brand" />
            </div>
            <div>
              <p className="text-[12.5px] text-ink">{t("preview.fidelityLoading")}</p>
              <p className="mt-1 text-[11px] text-faint">{t("preview.fidelityHint")}</p>
            </div>
            <button className="text-[12px] text-faint underline" onClick={() => setFidelity(null)}>
              {t("preview.fidelityBack")}
            </button>
          </div>
        );
      }
      if (fidelity?.status === "error") {
        return (
          <div className="flex flex-col items-center gap-3 py-16 text-center">
            <p className="text-[12.5px] text-muted">{t("preview.fidelityFailed")}</p>
            <p className="max-w-[520px] break-all text-[11px] text-faint">{fidelity.error}</p>
            <button className="rounded-lg bg-brand px-3 py-1.5 text-[12px] text-white" onClick={() => setFidelity(null)}>
              {t("preview.fidelityBack")}
            </button>
          </div>
        );
      }
      if (fidelity?.status === "ready") {
        return pdfViewerUi;
      }
      // 原生秒开层优先：毫秒级结构化渲染；失败自动降级到富渲染
      if (officeMode === "quick") {
        if (quickState === "loading" || quickState === "idle") {
          return <p className="py-10 text-center text-[12.5px] text-faint">{t("preview.loading")}</p>;
        }
        if (quick) {
          if (quick.kind === "docx") return renderQuickDocx(quick);
          if (quick.kind === "xlsx") return renderQuickXlsx(quick);
          if (quick.kind === "pptx") return renderQuickPptx(quick);
        }
      }
      if (office === null && rich === null) return <p className="text-[12.5px] text-faint">{t("preview.loading")}</p>;
      if (rich?.kind === "docx") {
        return (
          <div
            className="min-h-full w-full px-6 py-5"
            style={{ transform: `scale(${zoom})`, transformOrigin: "top center" }}
          >
            <div ref={docxRef} className="docx-view mx-auto w-fit max-w-full" />
          </div>
        );
      }
      if (rich?.kind === "xlsx") {
        const s = rich.sheets[Math.min(sheetIdx, rich.sheets.length - 1)];
        return (
          // 用 CSS zoom 而非 transform：zoom 参与布局，缩放后滚动条/宽度正确
          <div className="mx-auto flex w-full max-w-[980px] flex-col gap-3 px-6 py-5" style={{ zoom }}>
            {rich.sheets.length > 1 && (
              <div className="flex flex-wrap gap-1.5">
                {rich.sheets.map((sheet, i) => (
                  <button
                    key={sheet.name}
                    className={`rounded-md px-2.5 py-1 text-[12px] transition-colors ${
                      i === sheetIdx ? "bg-brand text-white" : "bg-[var(--surface-2)] text-muted hover:text-ink"
                    }`}
                    onClick={() => setSheetIdx(i)}
                  >
                    {sheet.name}
                  </button>
                ))}
              </div>
            )}
            <div
              className="xlsx-view min-h-0 w-full overflow-auto rounded-lg bg-white ring-1 ring-line"
              dangerouslySetInnerHTML={{ __html: DOMPurify.sanitize(s.html) }}
            />
          </div>
        );
      }
      return (
        <div className="mx-auto flex max-w-[820px] flex-col items-center gap-4 px-6 py-5">
          {office?.thumb && (
            <img
              src={office.thumb}
              alt={data.name}
              className="max-h-[420px] max-w-full rounded-lg ring-1 ring-line"
              style={{ transform: `scale(${zoom})` }}
            />
          )}
          {office?.text ? (
            <pre
              className="w-full whitespace-pre-wrap text-[12.5px] leading-[1.65]"
              style={{ transform: `scale(${zoom})`, transformOrigin: "top left" }}
            >
              {office.text}
            </pre>
          ) : (
            <div className="flex flex-col items-center gap-3 py-8 text-center">
              <p className="text-[12.5px] text-muted">{t("preview.officeEmpty")}</p>
              <button className="rounded-lg bg-brand px-3 py-1.5 text-[12px] text-white" onClick={onOpenDefault}>
                {t("browse.openEntry")}
              </button>
            </div>
          )}
        </div>
      );
    }
    return (
      <div className="flex h-full flex-col items-center justify-center gap-3 text-center">
        <Icon name="file" size={40} />
        <p className="text-[12.5px] text-muted">{t("preview.unsupported")}</p>
        <button className="rounded-lg bg-brand px-3 py-1.5 text-[12px] text-white" onClick={onOpenDefault}>
          {t("browse.openEntry")}
        </button>
      </div>
    );
  };

  return createPortal(
    <div className="fixed inset-0 z-[90] flex flex-col bg-[var(--bg)]/95 animate-fade" onClick={onClose}>
      <div className="flex shrink-0 items-center gap-3 border-b border-line bg-surface px-5 py-3" onClick={(e) => e.stopPropagation()}>
        <div className="min-w-0 flex-1">
          <div className="truncate text-[13.5px] font-medium">{data.name}</div>
          <div className="text-[11px] text-faint">{humanSize(data.size)} · {t("preview.hint")}</div>
        </div>
        {data.truncated && <span className="rounded-full bg-[var(--surface-2)] px-2 py-1 text-[11px] text-muted">{t("preview.truncated")}</span>}
        {data.kind === "office" && quickState === "ok" && (
          <div className="flex shrink-0 overflow-hidden rounded-full bg-[var(--surface-2)] text-[11px]">
            <button
              className={`px-2.5 py-1 transition-colors ${officeMode === "quick" ? "bg-brand text-white" : "text-muted hover:text-ink"}`}
              onClick={() => setOfficeMode("quick")}
            >
              {t("preview.mode.quick")}
            </button>
            <button
              className={`px-2.5 py-1 transition-colors ${officeMode === "rich" ? "bg-brand text-white" : "text-muted hover:text-ink"}`}
              onClick={() => setOfficeMode("rich")}
            >
              {t("preview.mode.rich")}
            </button>
          </div>
        )}
        {data.kind === "office" && data.staging_path && FIDELITY_EXTS.has(ext) && (
          fidelity?.status === "ready" ? (
            <button
              className="rounded-full bg-[var(--surface-2)] px-2.5 py-1 text-[11px] text-muted hover:text-ink"
              onClick={() => {
                setFidelity(null);
                setPdfError(null);
                setOfficeMode(quickState === "ok" ? "quick" : "rich");
              }}
            >
              {t("preview.fidelityBack")}
            </button>
          ) : (
            <button
              className="rounded-full bg-brand px-2.5 py-1 text-[11px] text-white disabled:opacity-60"
              title={t("preview.fidelityHint")}
              disabled={fidelity?.status === "loading"}
              onClick={startFidelity}
            >
              {fidelity?.status === "loading" ? t("preview.fidelityLoading") : t("preview.fidelity")}
            </button>
          )
        )}
        <button className="rounded-lg p-1.5 text-muted hover:bg-[var(--surface-2)] hover:text-ink" onClick={onClose} aria-label="Close">
          <Icon name="close" size={17} />
        </button>
      </div>
      <div className="min-h-0 flex-1 overflow-auto bg-surface" onClick={(e) => e.stopPropagation()}>
        {content()}
      </div>
    </div>,
    document.body,
  );
}
