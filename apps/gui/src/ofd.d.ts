/** liteofd 类型声明（SignitDoc/liteofd，MIT；npm 包 dist 缺内部 d.ts，此处自行声明） */
declare module "liteofd" {
  export default class LiteOfd {
    /** 解析 OFD 文件（File / ArrayBuffer / url），成功后可调用 render */
    parse(file: File | ArrayBuffer | string): Promise<unknown>;
    /**
     * 渲染已解析文档。
     * @param pageRenderOption 页级渲染配置（传 undefined 用默认）
     * @param style 附加到容器 div 的内联样式
     * @returns 包含全部页面的容器 DOM 元素
     */
    render(pageRenderOption?: unknown, style?: string): HTMLElement | null;
  }
}
