import JSZip from "jszip";

/**
 * liteofd 不解析注释层（Doc_0/Annots），发票监制章等 Stamp 注释会丢失。
 * 这里自行解析 OFD zip 内的注释 XML，把 Stamp 注释里的图片按毫米坐标
 * 换算（页面实际渲染宽度 / 页面物理毫米宽度）后叠加到页容器上。
 * 兼容两种注释索引写法（PageRef/File 属性 与 Page/FileLoc）与两种图片资源
 * 声明（Image/BaseLoc 与 MultiMedia/MediaFile）。失败仅打印日志，不影响主渲染。
 */
export async function overlayOfdStampAnnots(ofdBytes: Uint8Array, pageContainers: HTMLElement[]): Promise<void> {
  try {
    if (pageContainers.length === 0) return;
    const zip = await JSZip.loadAsync(ofdBytes);
    const parser = new DOMParser();
    const readXml = async (path: string): Promise<Element | null> => {
      const f = zip.file(path);
      if (!f) return null;
      const d = parser.parseFromString(await f.async("text"), "application/xml");
      return (d.documentElement || null) as Element | null;
    };
    const tag = (doc: Node, name: string): Element[] =>
      Array.from((doc as Element).getElementsByTagNameNS("*", name));
    const text = (el: Element | undefined | null): string => el?.textContent?.trim() || "";

    // OFD.xml -> DocRoot -> 文档基目录
    const ofdXml = await readXml("OFD.xml");
    if (!ofdXml) return;
    const docRoot = text(tag(ofdXml, "DocRoot")[0]);
    if (!docRoot) return;
    const base = docRoot.includes("/") ? docRoot.slice(0, docRoot.lastIndexOf("/") + 1) : "";

    const docXml = await readXml(docRoot);
    if (!docXml) return;

    // 页面物理毫米尺寸：CommonData/PageArea/PhysicalBox（宽=第3个值）
    let pageWidthMm = 0;
    const physBox = text(tag(docXml, "PhysicalBox")[0]).split(/\s+/).map(parseFloat);
    if (physBox.length >= 4 && physBox[2] > 0) pageWidthMm = physBox[2];

    // 资源映射：ResourceID -> 图片 zip 路径候选
    const resMap = new Map<string, string[]>();
    const addRes = (id: string, paths: string[]) => {
      const prev = resMap.get(id);
      if (prev) prev.push(...paths);
      else resMap.set(id, paths);
    };
    const collectRes = (resDoc: Element, resBase: string) => {
      // 写法一：<ofd:Image ID="x" BaseLoc="a/b.png">
      for (const img of tag(resDoc, "Image")) {
        const id = img.getAttribute("ID");
        const loc = img.getAttribute("BaseLoc");
        if (id && loc) addRes(id, [base + loc, resBase + loc, loc]);
      }
      // 写法二：<ofd:MultiMedia ID="x"><ofd:MediaFile>a.png</ofd:MediaFile></ofd:MultiMedia>
      // 资源文件自身 BaseLoc（如 "Res"）作为其内部相对路径的基目录
      const selfBaseLoc = resDoc.getAttribute("BaseLoc") || "";
      for (const mm of tag(resDoc, "MultiMedia")) {
        const id = mm.getAttribute("ID");
        const file = text(tag(mm, "MediaFile")[0]);
        if (id && file) {
          addRes(id, [
            base + (selfBaseLoc ? selfBaseLoc + "/" : "") + file,
            resBase + (selfBaseLoc ? selfBaseLoc + "/" : "") + file,
            selfBaseLoc + "/" + file,
            file,
          ]);
        }
      }
    };
    // Document.xml 里资源引用可能是 BaseLoc 属性或元素文本
    for (const el of [...tag(docXml, "DocumentRes"), ...tag(docXml, "PublicRes")]) {
      const loc = el.getAttribute("BaseLoc") || text(el);
      if (!loc) continue;
      const path = base + loc.replace(/^\/+/, "");
      const resDoc = await readXml(path);
      if (!resDoc) continue;
      const resBase = path.includes("/") ? path.slice(0, path.lastIndexOf("/") + 1) : "";
      collectRes(resDoc, resBase);
    }

    const blobCache = new Map<string, string>();
    const loadStampImage = async (resourceId: string): Promise<string | null> => {
      if (blobCache.has(resourceId)) return blobCache.get(resourceId)!;
      for (const p of resMap.get(resourceId) || []) {
        const f = zip.file(p);
        if (!f) continue;
        const bytes = await f.async("uint8array");
        let mime = "image/png";
        if (bytes[0] === 0xff && bytes[1] === 0xd8) mime = "image/jpeg";
        else if (bytes[0] === 0x47 && bytes[1] === 0x49) mime = "image/gif";
        const url = URL.createObjectURL(new Blob([bytes as unknown as BlobPart], { type: mime }));
        blobCache.set(resourceId, url);
        return url;
      }
      return null;
    };

    // 注释文件列表：[(页索引, 注释zip路径)]
    const annotFiles: Array<[number, string]> = [];
    const annotsXml = await readXml(base + "Annots/Annotations.xml");
    if (annotsXml) {
      // 写法 A：<ofd:PageAnnot PageRef="0" File="Annots/Page_0/Annot_0.xml">
      for (const pa of tag(annotsXml, "PageAnnot")) {
        const pageRef = parseInt(pa.getAttribute("PageRef") || "0", 10) || 0;
        const file = pa.getAttribute("File");
        if (file) annotFiles.push([pageRef, base + file.replace(/^\/+/, "")]);
        else annotFiles.push([pageRef, ""]); // 内联
      }
      // 写法 B：<ofd:Page PageID="1"><ofd:FileLoc>Page_0/Annot_0.xml</ofd:FileLoc></ofd:Page>
      // PageID 对应 Document.xml 中 ofd:Page 的 ID，按出现顺序映射页索引
      const pageIdOrder = tag(docXml, "Page").map(p => p.getAttribute("ID"));
      for (const pa of tag(annotsXml, "Page")) {
        const pid = pa.getAttribute("PageID");
        const idx = pid ? pageIdOrder.indexOf(pid) : -1;
        const fileLoc = text(tag(pa, "FileLoc")[0]);
        if (fileLoc) annotFiles.push([idx >= 0 ? idx : 0, base + "Annots/" + fileLoc.replace(/^\/+/, "")]);
        else annotFiles.push([idx >= 0 ? idx : 0, ""]);
      }
    }

    for (const [pageRef, annotPath] of annotFiles) {
      const container = pageContainers[pageRef];
      if (!container) continue;
      const rect = container.getBoundingClientRect();
      if (!rect.width || !pageWidthMm) continue;
      const pxPerMm = rect.width / pageWidthMm;

      let annotEls: Element[] = [];
      if (annotPath) {
        const annotXml = await readXml(annotPath);
        if (annotXml) annotEls = tag(annotXml, "Annot");
      } else {
        annotEls = []; // 内联注释暂不处理（罕见）
      }
      for (const annot of annotEls) {
        if ((annot.getAttribute("Type") || "") !== "Stamp") continue;
        const appearance = tag(annot, "Appearance")[0];
        if (!appearance) continue;
        const boundary = (appearance.getAttribute("Boundary") || "").split(/\s+/).map(parseFloat);
        if (boundary.length < 4 || boundary.some(isNaN)) continue;
        const imgObj = tag(appearance, "ImageObject")[0];
        const resourceId = imgObj?.getAttribute("ResourceID") || "";
        const url = await loadStampImage(resourceId);
        if (!url) continue;
        const img = document.createElement("img");
        img.src = url;
        img.style.cssText = [
          "position:absolute",
          `left:${boundary[0] * pxPerMm}px`,
          `top:${boundary[1] * pxPerMm}px`,
          `width:${boundary[2] * pxPerMm}px`,
          `height:${boundary[3] * pxPerMm}px`,
          "pointer-events:none",
        ].join(";");
        img.alt = "";
        container.style.position ||= "relative";
        container.appendChild(img);
      }
    }
  } catch (e) {
    // 注释层渲染失败不影响主渲染
    console.error("ofdStamps overlay failed:", e);
  }
}
