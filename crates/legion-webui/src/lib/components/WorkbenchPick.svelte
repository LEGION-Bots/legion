<script lang="ts">
  let {
    agentName,
    candidates,
    onPick,
  }: {
    agentName: string;
    candidates: { id: string; name: string; badge: string }[];
    onPick: (id: string) => void;
  } = $props();
</script>

<div class="wb-empty">
  <div class="ring">＋</div>
  <div class="title">给{agentName}挂一个工作台</div>
  <div class="desc">
    工作台是 agent 的「店」——它就是在这个界面里干活的。<br />挂一个，它就有了自己的工位。
  </div>

  <div class="pick-list">
    {#each candidates as c (c.id)}
      <button class="pick-item" data-pick={c.id} onclick={() => onPick(c.id)}>
        <span class="pick-ico">{c.badge}</span>
        <span class="pick-meta">
          <span class="pick-name">{c.name}</span>
          <span class="pick-sub">无主理人 · 认领后归 {agentName}</span>
        </span>
        <span class="pick-tag">可挂</span>
      </button>
    {/each}
    <button class="pick-item" data-pick="__new" onclick={() => onPick("__new")}>
      <span class="pick-ico">＋</span>
      <span class="pick-meta">
        <span class="pick-name">从市场安装新的</span>
        <span class="pick-sub">装一个第三方 MCP App</span>
      </span>
    </button>
  </div>
</div>

<style>
  .wb-empty {
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 14px;
    padding: 40px;
    text-align: center;
    overflow: auto;
  }

  .ring {
    width: 64px;
    height: 64px;
    border-radius: 18px;
    border: 1.5px dashed #33333d;
    color: #4d4d57;
    display: grid;
    place-items: center;
    font-size: 26px;
  }

  .title {
    font-size: 14.5px;
    color: #a9a9b4;
    font-weight: 600;
  }

  .desc {
    font-size: 12.5px;
    color: #6b6b75;
    line-height: 1.8;
    max-width: 380px;
  }

  .pick-list {
    margin-top: 10px;
    width: 100%;
    max-width: 470px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .pick-item {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 11px 13px;
    border-radius: var(--r-item);
    border: 1px solid #26262f;
    background: #14141a;
    cursor: pointer;
    text-align: left;
    font-family: inherit;
    color: inherit;
    transition:
      background 0.15s,
      border-color 0.15s;
  }

  .pick-item:hover {
    background: #1a1a21;
    border-color: #3a3a45;
  }

  .pick-ico {
    width: 34px;
    height: 34px;
    flex: 0 0 34px;
    border-radius: 9px;
    background: #1d1d25;
    border: 1px solid #2c2c35;
    color: #8f8f99;
    display: grid;
    place-items: center;
    font-size: 14px;
  }

  .pick-meta {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }

  .pick-name {
    font-size: 13px;
    color: #dcdce3;
    font-weight: 600;
  }

  .pick-sub {
    font-size: 11.5px;
    color: #6b6b75;
    margin-top: 3px;
  }

  .pick-tag {
    font-size: 10.5px;
    color: #6f6f79;
    border: 1px solid #26262f;
    border-radius: 6px;
    padding: 2px 7px;
    white-space: nowrap;
  }
</style>
