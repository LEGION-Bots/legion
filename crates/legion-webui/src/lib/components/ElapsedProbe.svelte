<script lang="ts">
  /**
   * #266 的状态墙 —— 把 `<ElapsedTicker>` 的三种状态一次铺出来。
   *
   * 判据：**看到什么就是什么** —— mount 真组件、传真数据，不手抄样式。
   */
  import ElapsedTicker from "$lib/components/ElapsedTicker.svelte";
  import ChatMessageView from "$lib/components/ChatMessage.svelte";
  import type { AssistantTurn } from "$lib/ipc/contract";

  /** 一个在跑的轮次（用来验「集成」：ChatMessage → ticker 这条路） */
  const streamingTurn: AssistantTurn = {
    kind: "assistant",
    id: "probe#1",
    iters: [
      {
        index: 1,
        parts: [
          { kind: "tool", callId: "c1", name: "file_read", args: "{}", status: "running" },
          { kind: "tool", callId: "c2", name: "grep", args: "{}", status: "done", result: "ok" },
        ],
      },
    ],
    status: "streaming",
  };

  /** 已结束的轮次 */
  const doneTurn: AssistantTurn = {
    kind: "assistant",
    id: "probe#2",
    iters: [
      {
        index: 1,
        parts: [
          { kind: "tool", callId: "c3", name: "file_read", args: "{}", status: "done", result: "ok" },
        ],
      },
    ],
    status: "done",
    elapsedMs: 54400,
  };

  /** 开始时间：30 秒前（让 ticker 一上来就显示 30s 左右，看得出来在走） */
  let startedAt = $state(performance.now() - 30000);

  /** 重新开始计时（模拟「新的一轮」） */
  function restart() {
    startedAt = performance.now();
  }
</script>

<div class="wrap">
  <h1>#266 耗时 ticker —— 状态墙</h1>
  <p class="sub">三种状态一次看全。执行中那个<b>应该真的在走</b>（每秒 +1）。</p>

  <h2>A · 组件本身（三种状态）</h2>
  <div class="tbl-scroll">
    <table class="tbl">
    <thead>
      <tr><th>状态</th><th>传入</th><th>渲染结果</th></tr>
    </thead>
    <tbody>
      <tr>
        <td><b>执行中</b></td>
        <td><code>startedAt</code> 有值<br /><code>fallbackMs</code> 无</td>
        <td><span data-probe="live"><ElapsedTicker {startedAt} /></span></td>
      </tr>
      <tr>
        <td><b>已完成</b></td>
        <td><code>fallbackMs</code> 有值<br /><code>startedAt</code> 也有</td>
        <td><span data-probe="done"><ElapsedTicker {startedAt} fallbackMs={54400} /></span></td>
      </tr>
      <tr>
        <td><b>不知道</b></td>
        <td>两个都没有</td>
        <td>
          <span data-probe="unknown" class="ghost">[<ElapsedTicker />]</span>
          <span class="note-inline">← 应该什么都没有（括号里是空的）</span>
        </td>
      </tr>
      <tr>
        <td><b>只有 fallback</b></td>
        <td><code>fallbackMs</code> 有值<br /><code>startedAt</code> 无</td>
        <td><span data-probe="fallback-only"><ElapsedTicker fallbackMs={12500} /></span></td>
      </tr>
    </tbody>
    </table>
  </div>

  <button onclick={restart}>重新计时（30s → 0s）</button>

  <h2>B · 集成（真 ChatMessage → ticker）</h2>
  <div class="stage">
    <div class="cap">streaming 轮次 + <code>startedAt</code></div>
    <div data-probe="integ-live"><ChatMessageView message={streamingTurn} startedAt={startedAt} /></div>
  </div>
  <div class="stage">
    <div class="cap">done 轮次（<code>elapsedMs = 54400</code>）</div>
    <div data-probe="integ-done"><ChatMessageView message={doneTurn} startedAt={startedAt} /></div>
  </div>
  <div class="stage">
    <div class="cap">streaming 但<b>没有 startedAt</b>（中途重连）→ 不该编数</div>
    <div data-probe="integ-unknown"><ChatMessageView message={streamingTurn} /></div>
  </div>
</div>

<style>
  :root {
    color-scheme: light dark;
  }
  .wrap {
    /* spacing-exempt: 这是**最大宽度**（布局尺寸），不是间距刻度 */
    max-width: 860px;
    margin: 0 auto;
    padding: var(--sp-6) var(--sp-5) calc(var(--sp-6) * 2.5);
    font: 13px/1.6 -apple-system, BlinkMacSystemFont, "PingFang SC", sans-serif;
    color: var(--text-1);
    background: var(--bg);
    min-height: 100vh;
  }
  h1 {
    font-size: 20px;
    margin: 0 0 var(--sp-1);
  }
  h2 {
    font-size: 14px;
    margin: var(--sp-6) 0 var(--sp-3);
    padding-bottom: var(--sp-1);
    border-bottom: 1px solid var(--border);
  }
  .sub {
    color: var(--text-3);
    margin: 0 0 var(--sp-4);
  }
  .tbl {
    width: 100%;
    border-collapse: collapse;
    font-size: 12.5px;
  }
  /*
   * ⭐ 表格横向滚动兜底（#1160 §五 minor · ui-craft `tables/no-overflow-handling`）。
   *   这个探针页固定 `max-width: 860px`，但窗口拉窄时三列表格仍会被内容顶开；
   *   给它一个能滚的容器，而不是让内容溢出到页边。
   */
  .tbl-scroll {
    min-width: 0;
    overflow-x: auto;
  }
  .tbl th,
  .tbl td {
    text-align: left;
    padding: var(--sp-2) var(--sp-3);
    border-bottom: 1px solid var(--border-soft);
    vertical-align: middle;
  }
  .tbl th {
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--text-4);
  }
  code {
    font-family: ui-monospace, Menlo, monospace;
    font-size: 11.5px;
    background: var(--border-soft);
    padding: 0 var(--sp-1);
    border-radius: 3px;
  }
  .ghost {
    color: var(--text-5);
    font-family: ui-monospace, Menlo, monospace;
  }
  .note-inline {
    font-size: 11px;
    color: var(--text-4);
    margin-left: var(--sp-1);
  }
  .stage {
    margin-bottom: var(--sp-4);
    padding: var(--sp-3);
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--pane-2);
  }
  .cap {
    font-size: 11px;
    color: var(--text-4);
    margin-bottom: var(--sp-2);
    font-family: ui-monospace, Menlo, monospace;
  }
  button {
    margin-top: var(--sp-4);
    padding: var(--sp-1) var(--sp-3);
    font: inherit;
    font-size: 12px;
    border: 1px solid var(--border-hi);
    border-radius: 6px;
    background: var(--pane-2);
    color: inherit;
    cursor: pointer;
  }
  button:hover {
    background: var(--accent);
  }
</style>
