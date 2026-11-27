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
   * ## ⚠️ 这里**看不到** SVG 里的脚本
   *
   * `blob:` 在一个不透明源里，`<img>` 本来也不执行 SVG 里的脚本
   * （`<img>` 渲染 SVG 是「静态图」语义，跟 `file://` 直接打开不一样）。
   * 所以这里不需要再加沙箱 —— 但**别**改成 `<object>` / `<embed>`。
   */
  let { bytes, name = "" }: { bytes: ArrayBuffer | null; name?: string } = $props();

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
</script>

<div class="wrap">
  {#if url}
    <!-- `alt` 用文件名：读屏和「图裂了」时都靠它，别写空串 -->
    <img src={url} alt={name} data-testid="image-view" />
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
