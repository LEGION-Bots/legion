<script lang="ts">
  /**
   * ⭐ **MCP 管理** —— 平台模块（issue #355）。
   *
   * ## ⚠️ 现在只是**入口壳**，不是界面
   *
   * P0 阶段只做一件最小的事：**让左栏那个 MCP 图标点得开**。
   * 发现 / 已安装 / 订阅三个视图（设计稿 v3）排在 P3 ——
   * 那时候**替换这个文件的内容**，别在 P0 里提前长草。
   *
   * ## ⚠️ 为什么写「界面还没做」而不是空态
   *
   * 「空」= 你有 0 个 MCP（这是**信息**）。
   * 「还没做」= 功能不存在（这是**事实**）。
   * 两个混起来就是撒谎 —— 用户会以为自己把 MCP 弄丢了。
   *
   * ## 注册表在哪
   *
   * `$lib/platform/registry.ts` 的 `platformModules` 里那一行。
   * 判据：**加第七个模块只改 registry 一行**，不动 `App.svelte`。
   */
  import PlatformPanel from "$lib/components/PlatformPanel.svelte";
  import { t } from "$lib/i18n/index.svelte";
</script>

<PlatformPanel title={t().mcp.title}>
  <div class="wrap">
    <div class="pending">
      <h3>{t().mcp.pendingTitle}</h3>
      <p>{t().mcp.pendingBody}</p>
    </div>
  </div>
</PlatformPanel>

<style>
  /* ⚠️ 内容根元素给 flex:1 + min-height:0 才撑满（PlatformPanel 的 .panel-body 是 flex 容器） */
  .wrap {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    /* spacing-exempt: 18px 是 PlatformPanel 的硬约束（跟标题文字对齐），不是间距刻度 */
    padding-left: 18px;
    overflow: auto;
  }

  .pending {
    display: flex;
    flex-direction: column;
    align-items: center;
    text-align: center;
    /* spacing-exempt: 空态需要比 --sp-6(32px) 更大的留白，44px 是刻意的（同 RecordsDialog 的先例） */
    padding: 44px 20px;
  }

  .pending h3 {
    font-size: 14.5px;
    font-weight: var(--fw-strong);
    /* spacing-exempt: 7px 是标题与正文的基线微调，不是间距刻度 */
    margin-bottom: 7px;
  }

  .pending p {
    font-size: var(--fs-body);
    color: var(--text-3);
    line-height: 1.7;
    max-width: 420px;
  }
</style>
