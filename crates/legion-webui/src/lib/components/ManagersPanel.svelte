<script lang="ts">
  /**
   * Managers 面板（**仅开发面板**）—— 让骨架「活」起来。
   *
   * 三个 manager 现在各只有一个能力，这里把它们**真调一遍**，
   * 证明骨架不是死代码（判据：能跑起来才算数）。
   *
   * ⚠️ 骨架期：数据来自夹具；manager 只做「组装」。
   */
  import { onMount } from "svelte";
  import { ipc } from "$lib/ipc";
  import { createManagers } from "$lib/managers";
  import type { AgentRow, WorkbenchDef } from "$lib/managers";
  import type { DiscoveredAgent } from "$lib/ipc/contract";
  import { AGENTS, WORKBENCHES } from "$lib/workbench/fixtures";

  /** 夹具适配：把现在的形状映射到骨架类型（真实现来了这段就删） */
  const managers = createManagers({
    app: {
      version: () => ipc.call("getVersion", {}),
      runtime: "webui",
    },
    agents: {
      instances: () =>
        AGENTS.map((a) => ({
          id: a.id,
          profileId: a.id, // ⭐ 1:1 ⇒ 同一个 id，不引入第二套
          name: a.name,
          avatar: a.avatar,
          online: a.online,
        })),
      previewOf: (agentId) => AGENTS.find((x) => x.id === agentId)?.preview ?? "",
      workbenchOf: (agentId) =>
        AGENTS.find((x) => x.id === agentId)?.workbenchId ?? null,
    },
    workbenches: {
      defs: () =>
        WORKBENCHES.map((w) => ({
          // ⚠️ 现在用夹具 id；真实 = 从 serverUrl + tool 推出（见 types.ts）
          id: w.id,
          serverId: w.mcp ? w.mcp.serverUrl : `builtin:${w.id}`,
          tool: w.mcp?.tool ?? `builtin:${w.id}`,
          resourceUri: w.mcp?.viewUrl ?? `builtin:${w.id}`,
          title: w.name,
          owner: w.owner,
        })),
      runtimeOf: () => null, // ⬜ TODO: 接到 sessions 的运行态（现在先空着）
    },
  });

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
    <table>
      <thead>
        <tr><th>agent</th><th>profile</th><th>最后一条</th><th>工作台</th></tr>
      </thead>
      <tbody>
        {#each rows as r (r.instance.id)}
          <tr>
            <td>{r.instance.name}</td>
            <td class="dim">{r.instance.profileId}</td>
            <td class="dim">{r.preview.slice(0, 10) || "—"}</td>
            <td class="dim">{r.workbenchId ?? "（无）"}</td>
          </tr>
        {/each}
      </tbody>
    </table>
    <div class="note">❌ 不做（留人类）：创建 agent / 改门牌 / 挂工作台</div>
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
    <table>
      <thead>
        <tr><th>工作台</th><th>入口工具</th><th>主理人</th></tr>
      </thead>
      <tbody>
        {#each defs as d (d.id)}
          <tr>
            <td>{d.title}</td>
            <td class="dim">{d.tool}</td>
            <td class="dim">{d.owner ?? "（无主理人）"}</td>
          </tr>
        {/each}
      </tbody>
    </table>
    <div class="note">❌ 不做（留人类）：mount / unmount / claim（认领 = 挂载 = 分配）</div>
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
    border: 1px solid #232329;
    border-radius: 10px;
    background: #101015;
    padding: 12px 14px;
  }

  .hd {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 10px;
  }

  .nm {
    font-size: 12.5px;
    font-weight: 600;
    color: #dcdce3;
  }

  .tag {
    font-size: 10px;
    padding: 1px 6px;
    border-radius: 5px;
    border: 1px solid #2b4536;
    color: #6fae86;
  }

  .tag.real {
    border-color: #2c3a45;
    color: #8fc6e0;
  }

  .disc {
    border-color: rgba(112, 166, 210, 0.35);
    background: rgba(112, 166, 210, 0.04);
  }

  .root {
    font-size: 10.5px;
    color: #6f8f9c;
    font-family: ui-monospace, Menlo, monospace;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    margin: 4px 0 2px;
  }

  .kv {
    display: flex;
    justify-content: space-between;
    font-size: 11.5px;
    padding: 4px 0;
  }

  .k {
    color: #8d8d98;
    font-family: ui-monospace, Menlo, monospace;
  }

  .v {
    color: #b4b4bf;
  }

  .v.ok {
    color: #6fae86;
  }

  table {
    width: 100%;
    border-collapse: collapse;
    margin-top: 8px;
    font-size: 11px;
  }

  th {
    text-align: left;
    color: #5f5f69;
    font-weight: 500;
    padding: 4px 6px 4px 0;
    border-bottom: 1px solid #1c1c22;
  }

  td {
    padding: 4px 6px 4px 0;
    color: #b4b4bf;
    border-bottom: 1px solid #16161c;
  }

  td.dim {
    color: #6b6b75;
  }

  .note {
    margin-top: 10px;
    font-size: 10.5px;
    color: #55555f;
    line-height: 1.6;
  }
</style>
