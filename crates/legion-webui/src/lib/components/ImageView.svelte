<script lang="ts">
  /**
   * ⭐ **图片** —— `image` 档的 viewer（#918 第 3 步，右栏接 `<img>`）。
   *
   * ## 为什么用 `blob:` 而不是 `asset://`
   *
   * 两条路都能显示本地图：
   *
   * | 路 | 要什么 | 这里能不能用 |
   * |---|---|---|
   * | `convertFileSrc`（Tauri asset 协议） | `assetProtocol.scope` 里得放行那个路径 | ❌ 用户的图在哪儿都有（`~/Downloads`、`/tmp`），不可能预先放行 |
   * | `blob:` | 已经在手里的 `ArrayBuffer` | ✅ 数据是 store 读进来的，不经过第二个权限系统 |
   *
   * ⚠️ **必须 revoke**：`URL.createObjectURL` 的每一份都钉着内存，
   * 换一份图不 revoke 就是泄漏一整份图片字节。
   *
   * ## 点击放大 → lightbox（2026-12-16）
   *
   * 右栏只有六百多宽，大图得缩到看不清 —— 点图弹出 `$lib/ui/lightbox`
   * （跟聊天气泡里点图同一个全屏浮层：缩放 / 拖拽 / Esc / 点遮罩关）。
   *
   * ⚠️ 浮层里的三个动作（打开 / 在文件夹里显示 / 另存为）走的是 `ipc` ——
   * 外部窗口（`ViewerApp`）走 http 适配器，那三个命令**没有 HTTP 端点**。
   * 所以只在 `docked`（右栏）时给 `localPath` / 回调；不传 = 那三个按钮不渲染。
   *
   * ⚠️ `src` 传的是 `blob:` URL（已经在手里），不是 `asset://` —— 浮层只关心
   * 「一个能显示的图地址」。`localPath` 才是原件路径（动作按钮用的）。
   *
   * ## ⚠️ 这里**看不到** SVG 里的脚本
   *
   * `blob:` 在一个不透明源里，`<img>` 本来也不执行 SVG 里的脚本
   * （`<img>` 渲染 SVG 是「静态图」语义，跟 `file://` 直接打开不一样）。
   * 所以这里不需要再加沙箱 —— 但**别**改成 `<object>` / `<embed>`。
   */
  import { t } from "$lib/i18n/index.svelte";
  import { ipc } from "$lib/ipc";
  import { openImageLightbox } from "$lib/ui/lightbox";
  import { Button } from "$lib/components/ui/button/index.js";

  /**
   * 包裹图片那层按钮的 class —— 把 `Button` 基元的默认外观掰回「无样式包装层」：
   * 块级、自适应宽高、内边距 0、无圆角 / 底色 / 悬停色。
   *
   * ⚠️ 走 tailwind 常量而不是 `<style>` 里的 `.zoom`：class 是表达式传进组件的，
   * Svelte 不给它加作用域哈希（ChatPane 2026-11-22 实测过），scoped 规则命中不上。
   */
  const ZOOM_BTN =
    "block h-auto w-auto max-w-full p-0 rounded-none border-0 bg-transparent hover:bg-transparent dark:hover:bg-transparent active:translate-y-0!";

  let {
    bytes,
    name = "",
    /** 这一份原件的路径（lightbox 的三个动作要用）。 */
    path = "",
    /** 外部窗口里没有 ipc 端点 ⇒ 不给动作按钮。 */
    docked = false,
  }: { bytes: ArrayBuffer | null; name?: string; path?: string; docked?: boolean } = $props();

  /** 当前这张图的 `blob:` URL（`null` = 没有 / 还没转好）。 */
  let url = $state<string | null>(null);

  $effect(() => {
    const buf = bytes;
    if (!buf) {
      url = null;
      return;
    }
    const u = URL.createObjectURL(new Blob([buf]));
    url = u;
    return () => URL.revokeObjectURL(u);
  });

  /**
   * 点图 → 全屏 lightbox。文案每次现读 `t()`（切语言后闭包不拿旧快照）。
   *
   * ⚠️ `localPath` 只在右栏（`docked`）且真有路径时给 —— 不给的话
   * `openImageLightbox` 会把三个动作按钮置灰（外部窗口里点了必报错）。
   */
  function zoom(): void {
    if (!url) return;
    const m = t();
    const canAct = docked && !!path;
    /** 动作失败必须说出来（同 MarkdownBody 的 lightbox 回调）。 */
    const fail = (what: string) => (e: unknown) => {
      console.error("[lightbox]", what, e);
      alert(`${t().lightbox.actionFailed}\n\n${what}`);
    };
    openImageLightbox({
      src: url,
      localPath: canAct ? path : null,
      fileName: name || undefined,
      alt: name,
      labels: {
        close: m.lightbox.close,
        zoomHint: m.lightbox.zoomHint,
        actions: {
          openFile: m.lightbox.openFile,
          revealInFolder: m.lightbox.revealInFolder,
          saveAs: m.lightbox.saveAs,
        },
      },
      onOpenFile: canAct
        ? (p) => {
            void ipc.call("openWithDefault", { path: p }).catch(fail(p));
          }
        : undefined,
      onRevealInFolder: canAct
        ? (p) => {
            void ipc.call("revealInFolder", { path: p }).catch(fail(p));
          }
        : undefined,
      onSaveAs: canAct
        ? (p, fileName) => {
            void ipc.call("saveFileAs", { src: p, fileName }).catch(fail(fileName));
          }
        : undefined,
    });
  }
</script>

<div class="wrap">
  {#if url}
    <!--
      `alt` 用文件名：读屏和「图裂了」时都靠它，别写空串。
      点击放大（lightbox）—— 图外面套一层 `<Button>` 基元（不是裸 `<button>`：裸元素闸门会打回；
      也不直接给 `<img>` 挂 button 角色：svelte 的 a11y 检查不允许非交互元素拿交互角色）。
    -->
    <Button
      variant="ghost"
      class={ZOOM_BTN}
      aria-label={name || undefined}
      onclick={zoom}
    >
      <img src={url} alt={name} data-testid="image-view" />
    </Button>
  {/if}
</div>

<style>
  .wrap {
    flex: 1;
    min-height: 0;
    overflow: auto;
    display: flex;
    /* 小图居中，大图从左上开始滚 —— `center` 会把超大图的左边缘推到滚动区外 */
    align-items: flex-start;
    justify-content: center;
    padding: var(--sp-4);
    /*
     * ⚠️ **这里不铺底色**（2026-11-27 #1023）：页面区底由宿主 `.stage` 的
     * `--doc-bg` 铺（一处），viewer 只负责自己的纸。
     * 原来这里铺的 `--sunken` 是**界面色**，跟文档纸面不是一套。
     */
  }

  .wrap img {
    /* 大的缩小到容器宽，小的不放大（放大只会糊） */
    max-width: 100%;
    height: auto;
    object-fit: contain;
    /* 能点（lightbox）—— 光标要说出来 */
    cursor: zoom-in;
    /*
     * ⭐ **相纸白边**：图自己那张纸。
     *
     * 图不像 md / txt 那样有“一页”可铺 —— 纸只能跟着图走。给它一圈白边 +
     * 同一道投影，观感跟 PDF 的 `.page` 对齐：**挑出来的东西放在一张纸上**。
     *
     * ⚠️ 圆角也去掉了（原 `--r-sm`）：PDF 的纸是直角，图要还是圆角，两者
     * 在同一栏里就是两种“纸”。纸只有一种形状。
     */
    background: var(--doc-sheet);
    padding: var(--sp-3);
    box-shadow: 0 4px 18px var(--doc-shadow);
  }
</style>
