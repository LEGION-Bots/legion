<script lang="ts">
  /**
   * ⭐⭐ **装一个 MCP server 的对话框**（#798）。
   *
   * ## 它补的是哪个洞
   *
   * 发现页的卡片本来是 `<button onclick={openInstall}>` —— 有 hover、有光标，
   * 点了**什么都不发生**：`installTarget` 设了，**全历史没有任何组件渲染它**
   * （1451 个提交 × 所有 `.svelte`，`git grep` 零命中）。
   *
   * ## 三个字段的设计依据（都是实测，不是偏好）
   *
   * | 决定 | 依据 |
   * |---|---|
   * | 短名**不能**填完整 id | 前缀由 Rust 按归属拼；让用户填 `t1.gitea` 就会变成 `t1.t1.gitea`，症状是「装好了但 attach 找不到」 |
   * | 归属**单选** | 每个 agent 一份配置意味着**各自的凭据**；多选就得给 N 个 agent 填同一份 token，那没有意义（煊 2026-11-21 定） |
   * | 命令是一整行 + 分词预览 | registry 的 `packages[]` **不给命令**（实测 6/6 条只有 `identifier`），`npx -y` 是我们拼的 ⇒ 必须可改、且切错了要能当场看见 |
   *
   * ## ⚠️ 失败不关、不回滚
   *
   * 一次网络抖动不该让用户重填 20 个字段。错误显示在表单内部，
   * 用户改一处再按一次即可。
   *
   * ## ⚠️ 没实现的东西一个都不放上来
   *
   * magpie 有 `SSE` / `OAuth 应用` / `保存并登录` / `同步到其他电脑` / `经过 MCP 路由`，
   * legion 这五样**一个都没有实现**。放上来就是又一个「看着能点、点了没用」。
   */
  import { t } from "$lib/i18n/index.svelte";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import { Label } from "$lib/components/ui/label/index.js";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import AgentAvatar from "$lib/components/AgentAvatar.svelte";
  import type { HubEntry } from "./hub/types";
  import type { McpInstallRequest, McpTransport } from "$lib/ipc/contract";
  import { shortNameFromRegistry, splitCommand, suggestCommand } from "./model";
  import { mcpStore } from "./store.svelte";

  /** 弹层开着时正在装的那条（`null` = 关着） */
  const entry = $derived(mcpStore.installTarget);

  let short = $state("");
  let displayName = $state("");
  let kind = $state<"stdio" | "http">("http");
  let url = $state("");
  let cmdLine = $state("");
  let rows = $state<{ k: string; v: string }[]>([]);
  /** 归属：`null` = 公共 */
  let owner = $state<string | null>(null);

  let submitting = $state(false);
  let error = $state<string | null>(null);
  /** 装成了：停在这里给回执，不自动关 —— 用户要能看见「写到哪个文件、几个工具」 */
  let done = $state<{ id: string; tools: number; toml: string } | null>(null);

  /** 上一次预填的条目 —— 用来判「是不是换了一条」，避免 effect 自己触发自己 */
  let lastFilled: HubEntry | null = null;

  /**
   * ⚠️ 用 `$effect` 而不是在打开处初始化：`openInstall()` 在 store 里，
   * 它只设一个 state。把「预填」放这里，**入口只有一处** ——
   * 将来加「从 JSON 粘贴入口」时也是走同一个 `installTarget`。
   */
  $effect(() => {
    const e = entry;
    if (!e) {
      lastFilled = null;
      return;
    }
    if (e === lastFilled) return;
    lastFilled = e;
    fillFrom(e);
  });

  function fillFrom(e: HubEntry): void {
    short = shortNameFromRegistry(e.name);
    displayName = e.title ?? "";
    owner = null;
    submitting = false;
    error = null;
    done = null;

    if (e.install.kind === "remote") {
      kind = "http";
      url = e.install.url;
      cmdLine = "";
    } else {
      kind = "stdio";
      url = "";
      cmdLine = suggestCommand(e.install.registryType, e.install.identifier);
    }

    // 需要的 env / headers 预填成空值行 —— 名字先摆出来，用户只填值
    const want = kind === "http" ? "header" : "env";
    rows = e.env.filter((x) => x.kind === want).map((x) => ({ k: x.name, v: "" }));
  }

  /** 命令分词（`stdio` 才要）—— 分词失败要说清是引号问题 */
  const split = $derived(kind === "stdio" ? splitCommand(cmdLine) : null);

  /** 提交时会写到的文件（给用户看的唯一可验证事实） */
  const targetPath = $derived(
    owner ? `profiles/${owner}/mcp/${short || "…"}.toml` : `mcp/${short || "…"}.toml`,
  );

  /** 同名已存在 ⇒ 覆盖提示（不是报错：覆盖是 install 的语义） */
  const willReplace = $derived(
    mcpStore.installed.some((s) => s.id === (owner ? `${owner}.${short}` : short)),
  );

  function close(): void {
    mcpStore.closeInstall();
  }

  function buildTransport(): McpTransport | null {
    if (kind === "http") {
      const u = url.trim();
      if (!u) return null;
      return {
        kind: "http",
        url: u,
        headers: rows.filter((r) => r.k.trim()).map((r) => [r.k.trim(), r.v]),
      };
    }
    if (!split || !split.ok) return null;
    return {
      kind: "stdio",
      command: split.command,
      args: split.args,
      env: rows.filter((r) => r.k.trim()).map((r) => [r.k.trim(), r.v]),
    };
  }

  async function submit(): Promise<void> {
    error = null;
    const transport = buildTransport();
    if (!short.trim()) {
      error = t().mcp.installNeedName;
      return;
    }
    if (kind === "http" && !url.trim()) {
      error = t().mcp.installNeedUrl;
      return;
    }
    if (kind === "stdio" && !split) {
      error = t().mcp.installNeedCmd;
      return;
    }
    if (kind === "stdio" && split && !split.ok) {
      // ⚠️ 说清是**引号**没闭合，不是「命令无效」—— 后者用户不知道改哪儿
      error = split.reason === "unclosed" ? t().mcp.installUnclosedQuote : t().mcp.installNeedCmd;
      return;
    }
    if (!transport) {
      error = t().mcp.installNeedCmd;
      return;
    }

    const req: McpInstallRequest = {
      short: short.trim(),
      name: displayName.trim() || null,
      owner,
      transport,
    };

    submitting = true;
    const res = await mcpStore.install(req);
    submitting = false;

    if (!res.ok) {
      // ⚠️ 不关弹层、不清字段 —— 一次网络抖动不该让人重填
      error = res.error;
      return;
    }
    done = { id: res.result.id, tools: res.result.toolCount, toml: res.result.toml };
  }

  function avatarOf(name: string): string {
    return name.trim().slice(0, 1).toUpperCase() || "?";
  }
</script>

<Dialog.Root
  open={entry !== null}
  onOpenChange={(v) => {
    if (!v) close();
  }}
>
  <Dialog.Content class="sm:max-w-lg" data-testid="mcp-install-dialog">
    <Dialog.Header>
      <Dialog.Title>
        {#if done}
          {t().mcp.installOk(done.id, done.tools)}
        {:else}
          {t().mcp.installTitle}
        {/if}
      </Dialog.Title>
      {#if entry && !done}
        <Dialog.Description>{entry.name}</Dialog.Description>
      {/if}
    </Dialog.Header>

    {#if done}
      <!-- ⭐ 回执：id / 工具数 / 文件路径。关掉之前用户能核对 -->
      <div class="flex flex-col gap-1 py-2 text-sm" data-testid="mcp-install-done">
        <span class="font-medium">{done.id}</span>
        <span class="text-muted-foreground text-xs">{done.toml}</span>
      </div>
      <Dialog.Footer>
        <Button onclick={close}>{t().mcp.installCancel}</Button>
      </Dialog.Footer>
    {:else if entry}
      <div class="flex max-h-[60vh] flex-col gap-4 overflow-y-auto py-1 pr-1">
        <!-- 名称（短名） -->
        <div class="flex flex-col gap-1.5">
          <Label for="mcp-install-name">{t().mcp.installName}</Label>
          <Input id="mcp-install-name" bind:value={short} data-testid="mcp-install-name" />
          <span class="text-muted-foreground text-xs">{t().mcp.installNameHint}</span>
        </div>

        <!-- 显示名 -->
        <div class="flex flex-col gap-1.5">
          <Label for="mcp-install-display">{t().mcp.installDisplayName}</Label>
          <Input id="mcp-install-display" bind:value={displayName} />
        </div>

        <!-- 运行方式 -->
        <div class="flex flex-col gap-1.5">
          <Label>{t().mcp.installTransport}</Label>
          <div class="flex gap-1">
            <Button
              variant={kind === "http" ? "default" : "outline"}
              size="sm"
              data-testid="mcp-install-kind-http"
              onclick={() => (kind = "http")}>{t().mcp.installTransportHttp}</Button
            >
            <Button
              variant={kind === "stdio" ? "default" : "outline"}
              size="sm"
              data-testid="mcp-install-kind-stdio"
              onclick={() => (kind = "stdio")}>{t().mcp.installTransportCmd}</Button
            >
          </div>
        </div>

        {#if kind === "http"}
          <div class="flex flex-col gap-1.5">
            <Label for="mcp-install-url">{t().mcp.installUrl}</Label>
            <Input id="mcp-install-url" bind:value={url} data-testid="mcp-install-url" />
          </div>
        {:else}
          <div class="flex flex-col gap-1.5">
            <Label for="mcp-install-cmd">{t().mcp.installCmd}</Label>
            <Input id="mcp-install-cmd" bind:value={cmdLine} data-testid="mcp-install-cmd" />
            <!--
              ⭐ 分词预览：registry 不给命令，`npx -y <identifier>` 是我们拼的。
              切错了（引号、多余空格）当场看得见，而不是装完收到一个握手失败。
            -->
            {#if split && split.ok}
              <span class="text-muted-foreground text-xs" data-testid="mcp-install-preview">
                {t().mcp.installPreview(split.command, split.args)}
              </span>
            {:else if split && !split.ok && split.reason === "unclosed"}
              <span class="text-destructive text-xs">{t().mcp.installUnclosedQuote}</span>
            {/if}
          </div>
        {/if}

        <!-- env / headers -->
        <div class="flex flex-col gap-1.5">
          <div class="flex items-center justify-between">
            <Label>{kind === "http" ? t().mcp.installHeaders : t().mcp.installEnv}</Label>
            <Button
              variant="ghost"
              size="sm"
              data-testid="mcp-install-add-row"
              onclick={() => (rows = [...rows, { k: "", v: "" }])}
            >
              + {t().mcp.installAddRow}
            </Button>
          </div>
          {#each rows as row, i (i)}
            <div class="flex items-center gap-1.5">
              <Input class="flex-1" bind:value={row.k} placeholder={t().mcp.installKey} />
              <Input class="flex-1" bind:value={row.v} placeholder={t().mcp.installValue} />
              <Button
                variant="ghost"
                size="sm"
                aria-label={t().mcp.installRemoveRow}
                onclick={() => (rows = rows.filter((_, j) => j !== i))}>−</Button
              >
            </div>
          {/each}
        </div>

        <!-- 装给谁（**单选**） -->
        <div class="flex flex-col gap-1.5">
          <Label>{t().mcp.installOwner}</Label>
          <div class="flex flex-wrap gap-1.5">
            <Button
              variant={owner === null ? "default" : "outline"}
              size="sm"
              data-testid="mcp-install-owner-public"
              onclick={() => (owner = null)}>{t().mcp.installOwnerPublic}</Button
            >
            {#each mcpStore.agents as a (a.id)}
              <Button
                variant={owner === a.id ? "default" : "outline"}
                size="sm"
                class="gap-1.5"
                data-testid="mcp-install-owner-{a.id}"
                onclick={() => (owner = a.id)}
              >
                <AgentAvatar avatar={a.avatar} fallback={avatarOf(a.name)} size={16} canFollow={false} />
                {a.name}
              </Button>
            {/each}
          </div>
          <!--
            ⭐ 用户定的那句 hint：**凭据不隔离就别装私有**。
            选中具体 agent 时提醒「装公共更省事」，选公共时说清「只写一个文件」。
          -->
          <span class="text-muted-foreground text-xs" data-testid="mcp-install-owner-hint">
            {owner
              ? t().mcp.installOwnerAgentHint(mcpStore.agentOf(owner)?.name ?? owner)
              : t().mcp.installOwnerPublicHint}
          </span>
          <span class="text-muted-foreground text-xs">
            {t().mcp.installWillWrite}：<code>{targetPath}</code>
          </span>
          {#if willReplace}
            <span class="text-destructive text-xs">{t().mcp.installOverwrite(short)}</span>
          {/if}
        </div>

        {#if error}
          <!-- 失败留在表单里：用户填的东西不能丢 -->
          <div
            class="border-destructive/40 bg-destructive/5 text-destructive rounded-md border p-2 text-xs whitespace-pre-wrap"
            data-testid="mcp-install-error"
          >
            {error}
          </div>
        {/if}
      </div>

      <Dialog.Footer>
        <Button variant="outline" onclick={close}>{t().mcp.installCancel}</Button>
        <Button disabled={submitting} data-testid="mcp-install-submit" onclick={submit}>
          {submitting ? t().mcp.installSubmitting : t().mcp.installSubmit}
        </Button>
      </Dialog.Footer>
    {/if}
  </Dialog.Content>
</Dialog.Root>
