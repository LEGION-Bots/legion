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
  import { Textarea } from "$lib/components/ui/textarea/index.js";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import AgentAvatar from "$lib/components/AgentAvatar.svelte";
  import type { HubEntry } from "./hub/types";
  import type { McpInstallRequest, McpTransport } from "$lib/ipc/contract";
  import { parseMcpJson, shortNameFromRegistry, splitCommand, suggestCommand } from "./model";
  import { mcpStore } from "./store.svelte";

  /** 弹层开着时正在装的是哪一种（`null` = 关着） */
  const target = $derived(mcpStore.installTarget);
  /** registry 条目 —— **只有从卡片进来时才有**（自定义时是 `null`） */
  const entry = $derived(target?.kind === "hub" ? target.entry : null);

  let short = $state("");
  let displayName = $state("");
  let kind = $state<"stdio" | "http">("http");
  let url = $state("");
  let cmdLine = $state("");
  let rows = $state<{ k: string; v: string }[]>([]);
  /** 归属：`null` = 公共 */
  let owner = $state<string | null>(null);

  /**
   * 「表单 / JSON」两态（#808）。
   *
   * ⚠️ JSON 态的作用是**填表单**，不是「直接装」：解析完切回表单，
   * 用户能看见填进去的是什么。直接装的话，一份粘错的 JSON 会变成一个
   * 装了但握手失败的 server —— 而界面上从来没显示过它到底装了什么。
   */
  let jsonMode = $state(false);
  let jsonText = $state("");
  let jsonError = $state<string | null>(null);
  /** 多条时「用了第一个 X（共 N 个）」—— 不让它静默，但文案在 i18n 里 */
  let jsonExtra = $state<{ used: string; total: number } | null>(null);

  let submitting = $state(false);
  let error = $state<string | null>(null);
  /** 装成了：停在这里给回执，不自动关 —— 用户要能看见「写到哪个文件、几个工具」 */
  let done = $state<{ id: string; tools: number; toml: string } | null>(null);

  /** 上一次预填的目标 —— 用来判「是不是换了一条」，避免 effect 自己触自己 */
  let lastFilled: unknown = null;

  /**
   * ⚠️ 用 `$effect` 而不是在打开处初始化：`openInstall()` / `openCustomInstall()`
   * 在 store 里，它们只设一个 state。把「预填」放这里，**入口只有一个** ——
   * 卡片进来和「+ 添加」进来走同一段。
   */
  $effect(() => {
    const tg = target;
    if (!tg) {
      lastFilled = null;
      return;
    }
    if (tg === lastFilled) return;
    lastFilled = tg;
    if (tg.kind === "hub") fillFrom(tg.entry);
    else fillEmpty();
  });

  /**
   * 空白表单 —— 自定义入口。
   *
   * ⚠️ `kind` 默认 `http`：实测 registry 94/100 是远程，
   * 而这台机器上手写的 8 个里 2 个 HTTP、6 个 stdio。
   * 默认值没有“更对的答案”，选 HTTP 是因为它**不需要拼命令**，
   * 而命令拼错是这一层最容易犯的错（拿错包名）。
   */
  function fillEmpty(): void {
    short = "";
    displayName = "";
    kind = "http";
    url = "";
    cmdLine = "";
    rows = [];
    owner = null;
    submitting = false;
    error = null;
    done = null;
    resetJson();
  }

  function resetJson(): void {
    jsonMode = false;
    jsonText = "";
    jsonError = null;
    jsonExtra = null;
  }

  function fillFrom(e: HubEntry): void {
    short = shortNameFromRegistry(e.name);
    displayName = e.title ?? "";
    owner = null;
    submitting = false;
    error = null;
    done = null;
    resetJson();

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

  /**
   * 把粘贴的 JSON 解析成表单字段。
   *
   * ⚠️ 成功后**切回表单**（不是直接装）：用户得看见填进去的是什么。
   * 一份粘错的 JSON 直接装，结果是一个装了但握手失败的 server，
   * 而界面上从头到尾没显示过它装的是什么。
   */
  function applyJson(): void {
    jsonError = null;
    jsonExtra = null;
    const r = parseMcpJson(jsonText);
    if (!r.ok) {
      jsonError = reasonText(r.reason);
      return;
    }
    const d = r.draft;
    short = d.short;
    displayName = d.displayName;
    kind = d.kind;
    url = d.url;
    cmdLine = d.cmdLine;
    rows = d.rows;
    error = null;
    jsonMode = false;
    // 多条时那句「用了第一个」要留在表单上 —— 不能解析完就把它吃了
    jsonExtra = r.extra;
  }

  /** 四种失败话不一样：说「sse 不支持」比说「格式错」有用 */
  function reasonText(reason: "empty" | "syntax" | "shape" | "sse"): string {
    const m = t().mcp;
    if (reason === "empty") return m.installJsonEmpty;
    if (reason === "syntax") return m.installJsonSyntax;
    if (reason === "sse") return m.installJsonSse;
    return m.installJsonShape;
  }

  function avatarOf(name: string): string {
    return name.trim().slice(0, 1).toUpperCase() || "?";
  }
</script>

<Dialog.Root
  open={target !== null}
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
      <!-- ⚠️ registry 那行副标题只在卡片进来时才有；自定义时它会是空的 -->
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
        <!-- ⚠️ 成功回执上不能写「取消」：东西已经装上了，没有可取消的 -->
        <Button data-testid="mcp-install-close" onclick={close}>{t().mcp.installClose}</Button>
      </Dialog.Footer>
    {:else if target}
      <!--
        「表单 / JSON」（#808）—— magpie 也有这一对，它解决的问题很具体：
        registry 的 packages[] **不给命令**，`npx -y <identifier>` 是我们拼的；
        从 README 粘一段反而更可靠。⇒ 必须有一条能贴原始 JSON 的路。
      -->
      <div class="flex gap-1" role="tablist">
        <Button
          variant={jsonMode ? "outline" : "default"}
          size="sm"
          role="tab"
          aria-selected={!jsonMode}
          data-testid="mcp-install-tab-form"
          onclick={() => (jsonMode = false)}>{t().mcp.installTabForm}</Button
        >
        <Button
          variant={jsonMode ? "default" : "outline"}
          size="sm"
          role="tab"
          aria-selected={jsonMode}
          data-testid="mcp-install-tab-json"
          onclick={() => (jsonMode = true)}>{t().mcp.installTabJson}</Button
        >
      </div>

      {#if jsonMode}
        <div class="flex flex-col gap-2 py-1">
          <!-- ⚠️ 必须用基元：裸 <textarea> 会让裸元素闸门变红（基元在 components/ui/） -->
          <Textarea
            class="min-h-40 font-mono text-xs"
            bind:value={jsonText}
            placeholder={t().mcp.installJsonPlaceholder}
            data-testid="mcp-install-json-text"
          />
          {#if jsonError}
            <span class="text-destructive text-xs" data-testid="mcp-install-json-error">{jsonError}</span>
          {/if}
        </div>
      {:else}
      <div class="flex max-h-[66vh] flex-col gap-4 overflow-y-auto py-1 pr-1">
        {#if jsonExtra}
          <!-- 多条时那句「用了第一个」—— 解析完就吃掉等于静默 -->
          <span class="text-muted-foreground text-xs" data-testid="mcp-install-json-note"
            >{t().mcp.installJsonMulti(jsonExtra.used, jsonExtra.total)}</span
          >
        {/if}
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
            ⚠️ **判据在前，解释在后**：`文件：` 那行是「装到哪了」的唯一依据，
            内容一长就会被挤出可视区 —— 被挤掉的必须是 hint，不能是它。
          -->
          <span class="text-muted-foreground text-xs" data-testid="mcp-install-will-write">
            {t().mcp.installWillWrite}：<code>{targetPath}</code>
          </span>
          <!--
            ⭐ 用户定的那句 hint：**凭据不隔离就别装私有**。
            选中具体 agent 时提醒「装公共更省事」，选公共时说清「只写一个文件」。
          -->
          <span class="text-muted-foreground text-xs" data-testid="mcp-install-owner-hint">
            {owner
              ? t().mcp.installOwnerAgentHint(mcpStore.agentOf(owner)?.name ?? owner)
              : t().mcp.installOwnerPublicHint}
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
      {/if}

      <Dialog.Footer>
        <Button variant="outline" onclick={jsonMode ? () => (jsonMode = false) : close}
          >{t().mcp.installCancel}</Button
        >
        {#if jsonMode}
          <Button data-testid="mcp-install-json-apply" onclick={applyJson}
            >{t().mcp.installJsonApply}</Button
          >
        {:else}
          <Button disabled={submitting} data-testid="mcp-install-submit" onclick={submit}>
            {submitting ? t().mcp.installSubmitting : t().mcp.installSubmit}
          </Button>
        {/if}
      </Dialog.Footer>
    {/if}
  </Dialog.Content>
</Dialog.Root>
