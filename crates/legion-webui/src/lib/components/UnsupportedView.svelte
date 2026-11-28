<script lang="ts">
  /**
   * ⭐ **legion 真看不了** —— `unsupported` 档的 viewer（#918 第 3 步 / #914 ②）。
   *
   * ## 它为什么是一个 viewer，而不是「没有 viewer」
   *
   * 煊 2026-11-24 拍板（#914「已定」）：docx / 二进制这类 legion 真解析不了的格式，
   * **右栏照样开**（不弹窗、不抢焦点 —— 这正是那个需求的动机），
   * 里面显示「看不了」，**再给一个出口**。
   *
   * 所以它跟 pdf / markdown 走**完全同一条路**：`show_in` 算出 `Unsupported`
   * ⇒ `Embedded` ⇒ 右栏 ⇒ 查表查到这个组件。没有特殊分支
   * （没有特殊分支，就不会有「这条分支忘了改」）。
   *
   * ⚠️ 跟「没接组件」（`viewerFor()` 返回 `null`）是**两件事**：
   * 那个是「我们还没写」，这个是「我们写不了」。用户看到的都是没内容，
   * 但前者该补代码，后者该说真话 + 给出口。
   *
   * ## ⚠️ 按钮只在右栏给（`docked`）
   *
   * 外部窗口（`ViewerApp`）由 `local_server` 用 HTTP 供，走 `http-adapter` ——
   * `openWithDefault` / `revealInFolder` 这两个命令**没有 HTTP 端点**，调了就是 throw。
   * 「点一下弹个不支持」比「点了没反应」好，但两个都不如**不显示那个按钮**。
   *
   * 判据来自宿主（`props(docked)`），不是这里猜。
   */
  import { t } from "$lib/i18n/index.svelte";
  import { ipc } from "$lib/ipc";
  import { Button } from "$lib/components/ui/button/index.js";

  let {
    docked = false,
    path,
    /**
     * ⭐ **为什么打不开**（2026-11-28 加的，给 docx 降级用）。
     *
     * `null` = 这个格式 legion 本来就不支持（原来的语义）。
     * 有值 = 格式支持，但**这一份**解析不了（文案换成「这份文档打不开」+ 这个原因）。
     *
     * ⚠️ 两件事不要用同一句话：「我们没写这个功能」和「你这个文件坏了」，
     * 用户该做的事完全不同（一个只能找系统程序，一个可以换个文件试试）。
     */
    reason = null,
  }: { docked?: boolean; path: string; reason?: string | null } = $props();

  let busy = $state(false);
  /** 失败原因（**必须显示**：点了没动静会被当成卡了）。 */
  let error = $state<string | null>(null);

  /** 文件名（只显示名字，完整路径放 `title`）。 */
  function baseName(p: string): string {
    const parts = p.split(/[\\/]/);
    return parts[parts.length - 1] || p;
  }

  /**
   * 交给系统默认程序打开。
   *
   * ⚠️ 2026-11-25：原来这里是 `run(action: "openWithDefault" | "revealInFolder")`。
   * 右栏那个「在文件夹里显示」按钮摘掉之后（宿主工具栏已经有了），
   * `revealInFolder` 就**没有任何调用者**了 —— 留着那个字面量联合类型，
   * 会让下一个人以为还有个没找到的入口。
   */
  async function openWithSystem(): Promise<void> {
    if (!path) return;
    busy = true;
    error = null;
    try {
      await ipc.call("openWithDefault", { path });
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      busy = false;
    }
  }
</script>

<div class="wrap" data-testid="unsupported-view">
  <p class="title">{reason ? t().viewer.parseFailed : t().viewer.unsupported}</p>
  {#if reason}
    <!-- 具体原因：不给的话用户只能看见「打不开」，没法判断要不要换个文件 -->
    <p class="reason" data-testid="unsupported-reason" title={reason}>{reason}</p>
  {/if}
  {#if path}
    <!-- 完整路径放 title，正文只显示名字（右栏窄） -->
    <p class="name" title={path}>{baseName(path)}</p>
  {/if}

  {#if docked && path}
    <!--
      ⚠️ 2026-11-25：右栏**只给「用系统程序打开」**一个按钮。

      宿主（`DocApp`）的工具栏已经统一了三个出口（外部打开 / 打开到目录 / 另存为）。
      「在文件夹里显示」在右栏里出现两次 —— 用户会问「这两个是不是不一样」。

      而这个按钮工具栏里**没有**：它是「这份我解析不了，用你自己的程序看吧」，
      跟「把它所在目录开给我」不是同一个意思。
    -->
    <div class="actions">
      <Button
        size="sm"
        variant="outline"
        data-testid="unsupported-open-with-system"
        disabled={busy}
        onclick={openWithSystem}
      >
        {t().viewer.openWithSystem}
      </Button>
    </div>
  {/if}

  {#if error}
    <p class="err" data-testid="unsupported-error">{error}</p>
  {/if}
</div>

<style>
  .wrap {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--sp-2);
    padding: var(--sp-4);
    text-align: center;
  }

  .title {
    margin: 0;
    font-size: var(--fs-name);
    color: var(--text-2);
  }

  .name {
    margin: 0;
    font-size: var(--fs-meta);
    color: var(--text-5);
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* 解析失败的具体原因：比标题弱一档，但要能读清（可能带路径） */
  .reason {
    margin: 0;
    font-size: var(--fs-meta);
    color: var(--text-4);
    max-width: 100%;
    overflow-wrap: anywhere;
    text-align: center;
    /*
     * ⚠️ 限两行 —— 库的错误串可能很长（JSZip 会附一个文档网址）。
     * 全文在 `title` 里：想排查的人悬停能看全，不想看的人不必被一整段技术栈术语占满屏。
     */
    display: -webkit-box;
    -webkit-line-clamp: 2;
    /* 标准属性：只写 `-webkit-` 那份会触发 svelte-check 的兼容性警告 */
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .actions {
    display: flex;
    gap: var(--sp-2);
    margin-top: var(--sp-1);
  }

  .err {
    margin: 0;
    font-size: var(--fs-meta);
    color: var(--danger);
    white-space: pre-wrap;
  }
</style>
