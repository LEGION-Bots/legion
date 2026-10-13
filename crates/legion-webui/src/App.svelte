<script lang="ts">
  import { ipc } from "$lib/ipc";

  let greetName = $state("");
  let greetMsg = $state("");
  let busy = $state(false);
  let error = $state("");

  async function greet() {
    busy = true;
    error = "";
    try {
      greetMsg = await ipc.call("greet", { name: greetName });
    } catch (e) {
      error = `调用失败：${e}`;
      greetMsg = "";
    } finally {
      busy = false;
    }
  }
</script>

<main>
  <h1>legion</h1>
  <p class="tagline">IDES 商业版 · 预研骨架</p>

  <!-- 当前 IPC 模式：tauri = 真后端，mock = 浏览器假数据 -->
  <p class="mode" data-mode={ipc.mode}>
    IPC 模式：<b>{ipc.mode}</b>
  </p>

  <div class="probe">
    <input bind:value={greetName} placeholder="输入点什么，验证 IPC" />
    <button onclick={greet} disabled={busy}>
      {busy ? "…" : "调 Rust"}
    </button>
  </div>

  {#if error}
    <p class="error">{error}</p>
  {/if}
  {#if greetMsg}
    <p class="result">{greetMsg}</p>
  {/if}
</main>

<style>
  main {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    height: 100%;
    gap: 1rem;
  }

  h1 {
    font-size: 2.5rem;
    letter-spacing: 0.2em;
    text-transform: lowercase;
  }

  .tagline {
    color: #888;
    font-size: 0.9rem;
  }

  .mode {
    font-size: 0.8rem;
    color: #777;
  }

  .mode[data-mode="mock"] b {
    color: #d8a657;
  }

  .mode[data-mode="tauri"] b {
    color: #7dd87d;
  }

  .probe {
    display: flex;
    gap: 0.5rem;
    margin-top: 1rem;
  }

  input {
    padding: 0.5rem 0.75rem;
    border: 1px solid #333;
    border-radius: 6px;
    background: #151517;
    color: inherit;
    outline: none;
  }

  input:focus {
    border-color: #666;
  }

  button {
    padding: 0.5rem 1rem;
    border: 1px solid #333;
    border-radius: 6px;
    background: #1d1d20;
    color: inherit;
    cursor: pointer;
  }

  button:hover:not(:disabled) {
    background: #26262a;
  }

  button:disabled {
    opacity: 0.6;
    cursor: default;
  }

  .result {
    color: #7dd87d;
    font-size: 0.9rem;
  }

  .error {
    color: #e06c75;
    font-size: 0.9rem;
  }
</style>
