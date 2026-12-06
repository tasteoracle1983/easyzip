/** ofd.js 无类型声明（DLTech21/ofd.js，Apache-2.0，SVG+canvas 纯前端 OFD 渲染） */
declare module "ofd.js" {
  export interface ParseOfdOptions {
    /** OFD 文件字节：ArrayBuffer / Uint8Array / File */
    ofd: ArrayBuffer | Uint8Array | File;
    success: (res: unknown) => void;
    fail: (err: unknown) => void;
  }
  export interface OfdLib {
    /** 解析 OFD 文件（异步，结果通过 success 回调交付） */
    parseOfdDocument(opts: ParseOfdOptions): void;
    /** 渲染整份文档所有页，返回 DOM 元素数组（SVG+canvas） */
    renderOfd(documentIndex: number, width?: number): HTMLElement[];
    /** 渲染指定页 */
    renderOfdByIndex(documentIndex: number, pageIndex: number, width?: number): HTMLElement;
  }
  /** UMD 导出：module.exports 直接挂 parseOfdDocument 等命名导出 */
  const ofdLib: OfdLib;
  export default ofdLib;
}
