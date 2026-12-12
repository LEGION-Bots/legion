<script lang="ts">
  /**
   * 设置 · 关于（煊 2026-12-12拍板）
   *
   * ## 这一节为什么这么薄
   *
   * About 是**纯展示**：没有表单、开关、状态、交互逻辑。
   * 内容（品牌故事 + 官网/条款外链 + 版权）全在 `about.md` 里，
   * 用现成的 `MarkdownBody`（渲染 md 的唯一出口）渲染 —— 改文案只动 md，不碰组件。
   * 这正解了「写死的比较多」：文案与界面分开。
   *
   * ## 三块
   *
   * | 块 | 内容 | 来源 |
   * |---|---|---|
   * | 品牌头 | ICON + `LEGION` 大写 | 现成 `LEGION_MARK`（跟侧栏同一个） |
   * | 内容 card | 品牌故事 + 外链 + 版权 | `about.md`（`?raw` 内联进 bundle，非独立 resource 文件） |
   * | 版本行 | `v… · <hash> · <build time>` | `buildInfo` IPC（动态值，**不写进 md**，否则写死） |
   *
   * ## ⚠️ 版本行的两条纪律
   *
   * ① **mock 模式不显示**（跟 `App.svelte` 侧栏版本同款）：那边 `buildInfo` 返回
   *    `0.0.0-mock` / `build_id:"mock"`，摆出来等于让人以为真版本叫这个。
   * ② 拿不到 / 报错就保持 `null`、**不渲染** —— 不用 `…` 占位（11px 里省略号比没有更像 bug）。
   * ③ 版本与 hash 同源：`buildInfo` 的 `version` 和 `build_id` 背后都是同一个
   *    `env!("CARGO_PKG_VERSION")` / `BUILD_ID` 编译期常量，不是两个事实源。
   */
  import { onMount } from "svelte";
  import { ipc } from "$lib/ipc";
  import * as Card from "$lib/components/ui/card/index.js";
  import MarkdownBody from "$lib/components/MarkdownBody.svelte";
  import { LEGION_MARK } from "$lib/components/icons";
  import aboutMd from "./about.md?raw";

  let versionLine = $state<string | null>(null);

  onMount(() => {
    if (window.__IPC_MODE__ === "mock") return;
    void (async () => {
      try {
        const info = await ipc.call("buildInfo", {});
        versionLine = `v${info.version} · ${info.build_id}`;
      } catch {
        versionLine = null;
      }
    })();
  });
</script>

<div class="flex flex-col gap-4">
  <header class="flex items-center gap-3">
    <span class="size-9 shrink-0 text-foreground [&>svg]:size-full">{@html LEGION_MARK}</span>
    <span class="text-2xl font-semibold tracking-widest text-foreground">LEGION</span>
  </header>

  <Card.Root>
    <Card.Content class="pt-5 text-sm">
      <MarkdownBody class="about-body" source={aboutMd} />
    </Card.Content>
  </Card.Root>

  {#if versionLine}
    <p class="text-xs text-muted-foreground">{versionLine}</p>
  {/if}
</div>
