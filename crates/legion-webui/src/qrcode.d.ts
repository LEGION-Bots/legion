/**
 * `qrcode` 的最小类型声明（2026-11-29）。
 *
 * # 为什么不装 `@types/qrcode`
 *
 * 装了它 npm 会把 **`@types/node` 拉到顶层**，而 `@types/node` 一旦全局可见，
 * 仓里二十多个测试文件里的 `// @ts-expect-error`（当初为了压「缺 node 类型」写的）
 * 就全部变成 **unused directive** ⇒ `tsc` 报 TS2578 一片红。
 *
 * 判据：**一个 UI 功能的依赖不该改变全局的类型环境。**
 * 那条路要修 20 多个别人的测试文件才能收尾，为一个二维码不值得。
 *
 * # 只声明我们真用到的那一个函数
 *
 * `toDataURL` 是唯一入口（见 `WeixinLoginDialog.svelte`）。其余 API
 * （`toCanvas` / `toString` / `toFile`）在这里是**故意不存在**的 ——
 * 用了就编译不过，那是对的：多声明一个没人调的函数等于给未来留一条没验过的路。
 */
declare module "qrcode" {
  export interface ToDataURLOptions {
    /** 四周静区宽度（模块数）。默认 4；我们传 1。 */
    margin?: number;
    /** 输出图边长（像素）。 */
    width?: number;
    errorCorrectionLevel?: "low" | "medium" | "quartile" | "high" | "L" | "M" | "Q" | "H";
    color?: { dark?: string; light?: string };
  }

  export function toDataURL(text: string, options?: ToDataURLOptions): Promise<string>;

  const _default: { toDataURL: typeof toDataURL };
  export default _default;
}
