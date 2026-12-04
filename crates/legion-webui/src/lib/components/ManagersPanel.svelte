<script lang="ts">
  /**
   * Managers 面板（**仅开发面板**）—— 让骨架「活」起来。
   *
   * 三个 manager 各只有一个能力，这里把它们**真调一遍**，
   * 证明骨架不是死代码（判据：能跑起来才算数）。
   *
   * ## ⚠️ 2026-11-10 改（#354）：**不再自己 createManagers**
   *
   * 以前这里 `createManagers({...})` 并喂夹具，于是 manager 成了**局部实例** ——
   * 别的模块拿不到，只能各自找 agent 信息（「真相源散落」的现场）。
   *
   * 现在 managers 由 `App.svelte` 在根上创建一次（`initManagers(wb)`），
   * 这里**接收注入**。面板只剩「演示怎么调」，不再定义数据从哪来。
   *
   * ⚠️ 2026-12-04（#1366）订正：这里原写的是 `buildManagers(wb)` —— 那个是
   * `managers.svelte.ts` 里的**私有函数**（面板根本调不到），对外的是
   * `initManagers(wb)`。同一个文件里的注释写着「在 App.svelte 里调一次」、
   * 这里写着「已创建一次」，而实际**两边都是空的**：全仓 `initManagers` 零调用点。
   * 这批「描述一个从没发生过的调用」的注释现已补上真调用，并由
   * `managers/wiring.test.ts` 第 ③ 层扫源码钉住（回写就红）。
   */
  import { onMount } from "svelte";
  import { ipc } from "$lib/ipc";
  import type { Managers } from "$lib/managers";
  import type { AgentRow, WorkbenchDef } from "$lib/managers";
  import type { DiscoveredAgent } from "$lib/ipc/contract";

  /**
   * ⭐ **平台级 managers**（#354）—— 由 `App.svelte` 注入。
   *
   * ⚠️ 本面板**不创建** manager，也不决定数据从哪来 —— 那是 App 根的职责。
   *    这样「有哪些 agent」全 App 只有一个答案。
   */
  let { managers }: { managers: Managers } = $props();

  let version = $state("…");
  let rows = $state<AgentRow[]>([]);
  let defs = $state<WorkbenchDef[]>([]);
  /** ⭐ 「发现」的结果 —— 真实现来自 Rust（扫 ~/.legion/profiles/） */
  let discovered = $state<{ root: string; agents: DiscoveredAgent[] } | null>(null);
  /** 走的是哪条通路（mock = 浏览器快通道 / tauri = 真后端） */
  const mode = $state(window.__IPC_MODE__ ?? "mock");

  onMount(async () => {
    version = await managers.app.getVersion();
    rows = await managers.agents.list();
    defs = await managers.workbenches.list();
    // ⭐ 这条走 IPC：浏览器里是 mock，tauri 里是 legion-core 真扫盘
    discovered = await ipc.call("listAgents", {});
  });
</script>

<div class="mgrs">
  <!-- App manager -->
  <div class="card">
    <div class="hd">
      <span class="nm">App manager</span>
      <span class="tag">运维档</span>
    </div>
    <div class="kv"><span class="k">getVersion()</span><span class="v ok">{version}</span></div>
    <div class="note">管 legion 应用本身（前端 + 配置）</div>
  </div>

  <!-- Agent manager -->
  <div class="card">
    <div class="hd">
      <span class="nm">Agent manager</span>
      <span class="tag">运维档</span>
    </div>
    <div class="kv"><span class="k">list()</span><span class="v ok">{rows.length} 个</span></div>
    <div class="tbl-scroll">
      <table>
        <thead>
          <tr><th>agent</th><th>profile</th><th>最后一条</th><th>开着</th></tr>
        </thead>
        <tbody>
          {#each rows as r (r.instance.id)}
            <tr>
              <td>{r.instance.name}</td>
              <td class="dim">{r.instance.profileId}</td>
              <td class="dim">{r.preview.slice(0, 10) || "—"}</td>
              <td class="dim">{r.openTabs.length}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
    <div class="note">❌ 不做（压根不是工具）：创建 agent / 改门牌 / 装工作台</div>
  </div>

  <!-- ⭐ 发现（legion-core 真扫盘；浏览器里是 mock）-->
  <div class="card disc">
    <div class="hd">
      <span class="nm">AgentProfile 发现</span>
      <span class="tag real">Rust · legion-core</span>
    </div>
    <div class="kv">
      <span class="k">listAgents()</span>
      <span class="v ok">{discovered?.agents.length ?? "…"} 个房间</span>
    </div>
    <div class="root" title={discovered?.root}>{discovered?.root ?? "…"}</div>
    <div class="tbl-scroll">
      <table>
        <thead><tr><th>房间（= agent 标识）</th><th>在哪</th></tr></thead>
        <tbody>
          {#each discovered?.agents ?? [] as a (a.id)}
            <tr><td>{a.id}</td><td class="dim">{a.home}</td></tr>
          {/each}
          {#if discovered && discovered.agents.length === 0}
            <tr><td colspan="2" class="dim">（还没有 agent —— mkdir 一个就有）</td></tr>
          {/if}
        </tbody>
      </table>
    </div>
    <div class="note">
      通路：<b style="color:{mode === "tauri" ? "#6fae86" : "#8fc6e0"}">{mode}</b>
      {mode === "tauri" ? "· 真扫 ~/.legion/profiles/" : "· 浏览器快通道（夹具）"}
    </div>
  </div>

  <!-- Workbench manager -->
  <div class="card">
    <div class="hd">
      <span class="nm">Workbench manager</span>
      <span class="tag">运维档</span>
    </div>
    <div class="kv"><span class="k">list()</span><span class="v ok">{defs.length} 个</span></div>
    <div class="tbl-scroll">
      <table>
        <thead>
          <tr><th>工作台</th><th>入口工具</th><th>被谁开着</th></tr>
        </thead>
        <tbody>
          {#each defs as d (d.id)}
            <tr>
              <td>{d.title}</td>
              <td class="dim">{d.tool}</td>
              <td class="dim">{d.openedBy.length ? d.openedBy.join(", ") : "（没人开）"}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
    <div class="note">❌ 不做（压根不是工具）：mount / unmount（装 = 分配 = 平台 UI 动作）</div>
  </div>
</div>

<style>
  .mgrs {
    display: flex;
    gap: 12px;
    align-items: flex-start;
  }

  .card {
    flex: 1;
    min-width: 0;
    border: 1px solid var(--border);
    border-radius: 10px;
    background: var(--sunken);
    padding: 12px 14px;
  }

  .hd {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 10px;
  }

  .nm {
    font-size: var(--fs-name);
    font-weight: var(--fw-strong);
    color: var(--text-1);
  }

  .tag {
    font-size: var(--fs-label);
    padding: 1px 6px;
    border-radius: 5px;
    border: 1px solid var(--ok-line);
    color: var(--ok);
  }

  .tag.real {
    border-color: var(--info-line);
    color: var(--info);
  }

  .disc {
    border-color: var(--info-line);
    background: var(--info-bg);
  }

  .root {
    font-size: var(--fs-meta);
    color: var(--info);
    font-family: var(--font-mono);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    margin: 4px 0 2px;
  }

  .kv {
    display: flex;
    justify-content: space-between;
    font-size: var(--fs-meta);
    padding: 4px 0;
  }

  .k {
    color: var(--text-3);
    font-family: var(--font-mono);
  }

  .v {
    color: var(--text-2);
  }

  .v.ok {
    color: var(--ok);
  }

  table {
    width: 100%;
    border-collapse: collapse;
    margin-top: 8px;
    font-size: var(--fs-meta);
  }

  /*
   * ⭐ 表格横向滚动兜底（#1160 §五 minor · ui-craft `tables/no-overflow-handling`）。
   *
   * 病：`.mgrs` 是三列并排 flex，每列 `min-width: 0`。窄窗口下一条 agent home
   * 那种长路径会把 `width: 100%` 的表格撑到溢出，而内容区的滚动不在这一层 ——
   * 溢出部分直接画到卡片外面（面板外层是 `overflow: hidden`，看着就是「被切掉」）。
   *
   * ⚠️ 用 `overflow-x: auto` 而不是 `hidden`：宁可让它自己能滚，也别默默切内容。
   * ⚠️ `min-width: 0` 是必须的 —— 滚动容器自己的 flex 默认按内容撑，不给它宽度上限
   *    就会把兄弟列挤窄，等于把病换了个地方。
   */
  .tbl-scroll {
    min-width: 0;
    overflow-x: auto;
  }

  th {
    text-align: left;
    color: var(--text-4);
    font-weight: var(--fw-medium);
    padding: 4px 6px 4px 0;
    border-bottom: 1px solid var(--border-soft);
  }

  td {
    padding: 4px 6px 4px 0;
    color: var(--text-2);
    border-bottom: 1px solid var(--border-soft);
  }

  td.dim {
    color: var(--text-4);
  }

  .note {
    margin-top: 10px;
    font-size: var(--fs-meta);
    color: var(--text-5);
    line-height: var(--lh-body);
  }
</style>
