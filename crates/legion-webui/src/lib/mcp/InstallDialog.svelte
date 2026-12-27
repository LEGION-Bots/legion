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
   * ## ⭐ 它还是「设置」（#798 最后一件）—— 同一个对话框，两种模式
   *
   * 编辑一份已有配置要填的东西跟装一份**一模一样**（名字 / 运行方式 / 地址
   * 或命令 / env），所以复用这一个组件。但三处必须不同，否则就是「装的对、改的不对」：
   *
   * | | 安装 | 编辑 |
   * |---|---|---|
   * | 名称 / 归属 | 可填 | **只读**（换归属 = 装到别处，那是新增一份）|
   * | 字段从哪来 | registry / 空表单 | **磁盘原样**（`${secret:x}` 引用，不许展开）|
   * | 提交动作 | `install` | `update` |
   *
   * ⚠️⚠️ 编辑态**不能**用 `mcpStore.installed` 里那份填表：那是
   * `McpServerView`，它的 `env` 根本不存在（`endpoint` 明写了「绝不包含 env」）。
   * 用它将得到的是一张 env 全空的表 —— 用户改个名字保存，
   * 原来那行 `GITEA_ACCESS_TOKEN = "${secret:gitea}"` 就没了，**而且没有任何提示**。
   *
   * ## ⚠️ 没实现的东西一个都不放上来
   *
   * magpie 有 `SSE` / `OAuth 应用` / `保存并登录` / `同步到其他电脑` / `经过 MCP 路由`，
   * legion 这五样**一个都没有实现**。放上来就是又一个「看着能点、点了没用」。
   */
  import { t } from "$lib/i18n/index.svelte";
  import { ipc } from "$lib/ipc";
  import { getChiefStore } from "$lib/agent/chief.svelte";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import * as Field from "$lib/components/ui/field/index.js";
  import * as ToggleGroup from "$lib/components/ui/toggle-group/index.js";
  import * as Tabs from "$lib/components/ui/tabs/index.js";
  import { Textarea } from "$lib/components/ui/textarea/index.js";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import AgentAvatar from "$lib/components/AgentAvatar.svelte";
  import type { HubEntry } from "./hub/types";
  import type {
    McpCapability,
    McpConfigView,
    McpInstallRequest,
    McpTransport,
    McpUpdateRequest,
  } from "$lib/ipc/contract";
  import {
    isDgcTokenAuth,
    packageCommand,
    parseMcpJson,
    quoteIfNeeded,
    shortNameFromRegistry,
    splitCommand,
  } from "./model";
  import { mcpStore } from "./store.svelte";
  import { buildInstallPrompt, planPromptSend } from "./installPrompt";
  import type { McpInstallDraft } from "$lib/deeplink/parse";

  /** 弹层开着时正在装的是哪一种（`null` = 关着） */
  const target = $derived(mcpStore.installTarget);
  /** registry 条目 —— **只有从卡片进来时才有**（自定义 / 编辑时是 `null`） */
  const entry = $derived(target?.kind === "hub" ? target.entry : null);
  /** 编辑态要改的那条（`null` = 不是编辑） */
  const editServer = $derived(target?.kind === "edit" ? target.server : null);
  /** 这次安装是不是从 `legion://mcp/install?...` 深链进来的（只影响一行提示） */
  const fromLink = $derived(target?.kind === "link");

  /**
   * 编辑态：**磁盘上那份配置**（`env` 里是 `${secret:x}` 引用）。
   *
   * ⚠️ 它是「这次要写回去的东西」，所以只能来自 `readConfig`（不展开那条路）。
   */
  let loaded = $state<McpConfigView | null>(null);
  /** 正在读配置 —— 这期间不给填，也不给按保存 */
  let loading = $state(false);
  /** 读不到就不给填（运行时注册的 server / 文件被删了）—— **不给一张空表** */
  let loadError = $state<string | null>(null);
  /** 防串号：换目标 / 关弹层时作废在途的读取（老的回来不许写状态） */
  let loadToken = 0;

  let short = $state("");
  let displayName = $state("");
  let kind = $state<"stdio" | "http">("http");
  let url = $state("");
  let cmdLine = $state("");
  let rows = $state<{ k: string; v: string }[]>([]);
  /** 归属：`null` = 公共 */
  let owner = $state<string | null>(null);
  /** ToggleGroup 选中态：照 NewAlarmDialog 样板，选中项浮起 */
  const toggleOnCls =
    "data-[state=on]:bg-background data-[state=on]:text-foreground data-[state=on]:shadow-xs";

  /**
   * 三种安装模式（#1604）：题词 / 表单 / JSON。
   *
   * ⚠️ **单一事实源**：tab 的 value、内容分支、footer 都读这一个 `mode`，
   * 不要再叠第二个布尔（原来是 `jsonMode: boolean`）。
   *
   * JSON 态的作用是**填表单**，不是「直接装」：解析完切回表单，
   * 用户能看见填进去的是什么。直接装的话，一份粘错的 JSON 会变成一个
   * 装了但握手失败的 server —— 而界面上从来没显示过它到底装了什么。
   */
  type InstallMode = "prompt" | "form" | "json";
  let mode = $state<InstallMode>("form");
  let jsonText = $state("");
  let jsonError = $state<string | null>(null);
  /** 多条时「用了第一个 X（共 N 个）」—— 不让它静默，但文案在 i18n 里 */
  let jsonExtra = $state<{ used: string; total: number } | null>(null);

  /** 题词态（#1604）：Textarea 内容 + 上一次自动拼出来的基线（判「用户改没改过」） */
  let promptText = $state("");
  let promptBase = $state("");
  /** 题词已发给谁（`null` = 还没发）—— 发给之后的回执 */
  let sent = $state<{ agentId: string; agentName: string; forPublic: boolean } | null>(null);
  /** 总管（`~/.legion/org.toml` 的 `chief_of_staff`）—— 选「公共」时题词发给它 */
  const chief = getChiefStore();

  let submitting = $state(false);
  let error = $state<string | null>(null);
  /** 装成 / 保存成：停在这里给回执 —— 用户要能看见「写到哪个文件、几个工具」 */
  let done = $state<{
    id: string;
    tools: number;
    toml: string;
    edit: boolean;
    /**
     * ⭐ **能力面到底怎么了**（#1058 阶段 0.6）。
     *
     * ## 为什么回执上必须有它
     *
     * 回执原来只说「已装好：x（0 个工具）」。对一个 `tools/list` 回 401 的
     * server，那句话把一个「要你去登录」说成了「装好了但没工具」——
     * 人看到这个会去查命令、查网络，就是不会想到要登录。
     *
     * `null` = 没尝试连（保存一个 `enabled = false` 的配置时）。
     */
    capability: McpCapability | null;
    /**
     * 保存时这条是**关着的**。
     *
     * ⚠️ 必须有这个字段：关着的 server 不握手 ⇒ `tools` 恒是 0，
     * 而「0 个工具」读起来是「它没有工具」—— 那是假的。
     */
    wasDisabled: boolean;
  } | null>(null);
  /**
   * 编辑态：表单打开时那一行命令（`null` = 不是 stdio 编辑）。
   *
   * ⚠️ 判据是「用户改没改过它」：没改过就**用盘上的 command + args 原值**提交。
   * 否则「拼成一行 → 再切开」这道转换会把盘上的参数悄悄改成切出来的那个 ——
   * 大多数时候一样，但带引号的参数不一样，而且**看不出来**。
   */
  let originalCmdLine = $state<string | null>(null);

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
    else if (tg.kind === "custom") fillEmpty();
    else if (tg.kind === "link") fillFromLink(tg.draft);
    else void fillFromDisk(tg.server);
  });

  /**
   * 编辑态填表 —— **从磁盘读**，读完再填。
   *
   * ## ⚠️ 为什么不在 `openEdit` 里读完再开
   *
   * 读取是 `await`：先开弹层再 await 的话，中间那一帧是一张**空表**，
   * 手快的人能按到「保存」—— 那就把空值写回盘了。
   * ⇒ `loading` 期间整块表单不渲染（见模板），只剩一行「正在读取配置…」。
   */
  async function fillFromDisk(server: { id: string }): Promise<void> {
    const token = ++loadToken;
    fillEmpty();
    loading = true;
    loadError = null;
    loaded = null;
    const r = await mcpStore.readConfig(server.id);
    if (token !== loadToken) return; // 期间换了目标 / 关了弹层
    loading = false;
    if (typeof r === "string") {
      loadError = r;
      return;
    }
    loaded = r;
    fillFromConfig(r);
  }

  /**
   * 把磁盘那份摊到表单字段上。
   *
   * ⚠️ 命令要拼回**一整行**给用户看/改（`command + args`），拼的时候
   * 按参数分别 quote —— 否则参数里的空格会在预览里被切成两个，
   * 而用户会以为是配置本身的问题。
   */
  function fillFromConfig(cfg: McpConfigView): void {
    short = cfg.owner ? cfg.id.slice(cfg.owner.length + 1) : cfg.id;
    displayName = cfg.name;
    owner = cfg.owner;
    submitting = false;
    error = null;
    done = null;
    resetModes();
    originalCmdLine = null;
    if (cfg.transport.kind === "http") {
      kind = "http";
      url = cfg.transport.url;
      cmdLine = "";
      rows = cfg.transport.headers.map(([k, v]) => ({ k, v }));
    } else {
      kind = "stdio";
      url = "";
      cmdLine = [cfg.transport.command, ...cfg.transport.args.map(quoteIfNeeded)].join(" ");
      // ⭐ 记下「原始那一行」—— 用户没改它时，提交用**盘上原值**，
      //    不经过「拼起来再切开」这一道（切法跟磁盘的 args 不保证逐字一致）
      originalCmdLine = cmdLine;
      rows = cfg.transport.env.map(([k, v]) => ({ k, v }));
    }
  }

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
    resetModes();
  }

  function resetModes(): void {
    mode = "form";
    jsonText = "";
    jsonError = null;
    jsonExtra = null;
    promptText = "";
    promptBase = "";
    sent = null;
  }

  /**
   * ⭐ **深链预填**（`legion://mcp/install?...`，2026-12-22）。
   *
   * - `json`：塞进 JSON 页签 + 走**同一个** `applyJson()`（成功切回表单；失败留在 JSON 态
   *   把错误显示出来 —— 链接里的 JSON 坏了要让用户看见，不静默丢）。
   * - `remote`：直接填 http 两格（`short` 可能为空 —— 空的话提交时会被「名称必填」拦住）。
   *
   * ⚠️ **只预填、不提交**：要人按「安装」才落盘（深链谁都能发，见 store 的 link 支注释）。
   */
  function fillFromLink(draft: McpInstallDraft): void {
    fillEmpty();
    if (draft.kind === "json") {
      mode = "json";
      jsonText = draft.text;
      applyJson();
    } else {
      kind = "http";
      url = draft.url;
      short = draft.name;
      displayName = draft.name;
    }
  }

  /**
   * 把 registry 条目拼成题词（#1604 / 补全字段）—— i18n 消息对象由这里传给纯函数。
   *
   * 拼法见 `installPrompt.ts` 顶部：哪个 server / 去哪看教程（主页 + 源码）/
   * 怎么连 / 连之前填什么；字段缺就不拼那一行，不编空行。
   */
  function promptFor(e: HubEntry, forPublic: boolean): string {
    return buildInstallPrompt(e, forPublic, t().mcp);
  }

  /**
   * 换「装给谁」。
   *
   * ⚠️ 题词里那句「装到公共」跟着收件人走 —— 但**只在用户没改过题词时**重拼；
   * 改过了就不动他的字（那已经是用户自己写的话）。
   */
  function changeOwner(v: string): void {
    const next = v === "__public__" ? null : v;
    if (next === owner) return;
    owner = next;
    if (!entry) return;
    const nextText = promptFor(entry, next === null);
    if (promptText === promptBase) promptText = nextText;
    promptBase = nextText;
  }

  function fillFrom(e: HubEntry): void {
    short = shortNameFromRegistry(e.name);
    displayName = e.title ?? "";
    owner = null;
    submitting = false;
    error = null;
    done = null;
    resetModes();
    // ⭐ 题词预填（默认「装给」是公共 ⇒ 带上「装到公共」那句）
    promptText = promptFor(e, true);
    promptBase = promptText;

    if (e.install.kind === "remote") {
      kind = "http";
      url = e.install.url;
      cmdLine = "";
    } else {
      kind = "stdio";
      url = "";
      cmdLine = packageCommand(e.install);
    }

    // 需要的 env / headers 预填成空值行 —— 名字先摆出来，用户只填值
    const want = kind === "http" ? "header" : "env";
    rows = e.env.filter((x) => x.kind === want).map((x) => ({ k: x.name, v: "" }));
  }

  /** 命令分词（`stdio` 才要）—— 分词失败要说清是引号问题 */
  const split = $derived(kind === "stdio" ? splitCommand(cmdLine) : null);

  /**
   * 提交时会写到的文件（给用户看的唯一可验证事实）。
   *
   * ⚠️ 编辑态用**后端返回的 `toml`**，不自己拼：那是「这份现在住在哪」
   * 的实际答案。自己拼的话，一旦拼法跟 `config_path` 有差（比如归属是
   * 从目录读出来的、id 里带点），界面会显示一个不存在的路径 ——
   * 而这是用户排查时唯一能抓的东西。
   */
  const targetPath = $derived(
    editServer && loaded
      ? loaded.toml
      : owner
        ? `profiles/${owner}/mcp/${short || "…"}.toml`
        : `mcp/${short || "…"}.toml`,
  );

  /** 同名已存在 ⇒ 覆盖提示（不是报错：覆盖是 install 的语义） */
  const willReplace = $derived(
    mcpStore.installed.some((s) => s.id === (owner ? `${owner}.${short}` : short)),
  );

  /**
   * 题词态：「发给 agent」会发给谁（只用于说明文字）。
   *
   * - 选了具体 agent ⇒ 它
   * - 选「公共」（`owner === null`）⇒ 总管（`~/.legion/org.toml` 的 `chief_of_staff`）
   * - 所述二者都没有 ⇒ `null`（界面说清楚，不悄悄改发给别人）
   */
  const promptTarget = $derived.by(() => {
    if (owner !== null) {
      return { id: owner, name: mcpStore.agentOf(owner)?.name ?? owner, isChief: false };
    }
    const id = chief.id;
    if (!id) return null;
    return { id, name: mcpStore.agentOf(id)?.name ?? id, isChief: true };
  });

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
    const env = rows.filter((r) => r.k.trim()).map((r) => [r.k.trim(), r.v] as [string, string]);
    // ⭐ 编辑态且命令行**一个字没改** ⇒ 用磁盘原值（不经过「拼起来再切开」）
    const t0 = loaded?.transport;
    if (t0 && t0.kind === "stdio" && originalCmdLine !== null && cmdLine === originalCmdLine) {
      return { kind: "stdio", command: t0.command, args: t0.args, env };
    }
    return {
      kind: "stdio",
      command: split.command,
      args: split.args,
      env,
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

    submitting = true;

    // ⭐ 编辑态：`update`。**不发 short / owner** —— 那两个是只读的，
    //    而且 id 已经是完整 id，让前端拆开再拼回去只会多一条能对不上的路。
    if (editServer) {
      const req: McpUpdateRequest = {
        id: editServer.id,
        name: displayName.trim() || null,
        transport,
      };
      const res = await mcpStore.update(req);
      submitting = false;
      if (!res.ok) {
        // ⚠️ 不关弹层、不清字段 —— 一次网络抖动不该让人重填
        error = res.error;
        return;
      }
      done = {
        id: res.result.id,
        tools: res.result.toolCount,
        toml: res.result.toml,
        edit: true,
        capability: res.result.capability ?? null,
        wasDisabled: editServer.enabled === false,
      };
      return;
    }

    const req: McpInstallRequest = {
      short: short.trim(),
      name: displayName.trim() || null,
      owner,
      transport,
      // #1657：registry 条目 `auth: dgc-token` ⇒ 装带 `dgc_credential = true`，
      // 运行时才会读槽注 `X-DGC-Credential`。手填 / 编辑路径没有 `entry` ⇒ false。
      dgcCredential: isDgcTokenAuth(entry?.auth),
      // ⭐ 图标 URL：registry 条目自带的就原样落进 toml `icon`（右栏兜底显示）。
      // 手填 / 编辑路径没有 `entry` ⇒ null；编辑保存由 core 读原样保留旧 icon。
      icon: entry?.icon ?? null,
    };

    const res = await mcpStore.install(req);
    submitting = false;

    if (!res.ok) {
      // ⚠️ 不关弹层、不清字段 —— 一次网络抖动不该让人重填
      error = res.error;
      return;
    }
    /*
     * ⭐ 装成功就**当场收尾**（安装流程顺畅化）：关掉对话框 + 跳「已安装」并展开
     * 刚装的那条，不再把用户拦在一张「已装好」回执上多点一次「关闭」。
     *
     * 需要登录的 server 现在也能走到这里 —— IPC 把 `Handshake{auth:Some}` 翻成了
     * 带 `capability.needsAuth` 的 Ok（见 main.rs 的 install_mcp_server）。那条在展开区
     * 里直接露出 AuthBlock 的「连接」按钮，用户自己点 —— 装的人点了才装，用的人点了
     * 才授权，不替用户代理 OAuth。
     *
     * ⚠️ `done` 回执分支留着，但只服务编辑态（`settingsSaved` 那些）——那边没有「新条目
     * 要看」，原地给个保存确认就好；安装态从此不再设 done。
     */
    mcpStore.closeInstall();
    mcpStore.revealInstalled(res.result.id);
  }

  /**
   * ⭐ 题词态的「安装」= **把题词发给 agent**（#1604），不是装。
   *
   * ⚠️ 这里**不调 `mcpStore.install`** —— 全仓唯一一处 `installMcpServer` 在
   * `store.svelte.ts` 的 `install()` 里；走了那条路就会落 `~/.legion/mcp/*.toml`。
   *
   * 发出去的是 Textarea 里**当时的内容**（可改，改了按改后的发）；发给谁见
   * `promptTarget`（选公共 ⇒ 总管）。失败不关弹层、不丢已填的字。
   */
  async function submitPrompt(): Promise<void> {
    error = null;
    // 选「公共」时收件人是总管 —— 组织关系还没读回来就现读一次（不然会误报「没有总管」）
    if (owner === null && !chief.ready) await chief.load();
    const plan = planPromptSend({ owner, chiefId: chief.id, text: promptText });
    if (!plan.ok) {
      error = plan.reason === "empty" ? t().mcp.installPromptEmpty : t().mcp.installPromptNoChief;
      return;
    }
    submitting = true;
    let accepted = false;
    try {
      const r = await ipc.call("agentSubmitMessage", { agentId: plan.agentId, text: plan.text });
      accepted = !!r?.accepted;
      if (!accepted) error = t().mcp.installPromptRejected;
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    }
    submitting = false;
    if (!accepted) return;
    sent = {
      agentId: plan.agentId,
      agentName: mcpStore.agentOf(plan.agentId)?.name ?? plan.agentId,
      forPublic: plan.forPublic,
    };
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
    mode = "form";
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
          <!--
            ⭐ **回执先说「还差登录」，再说「装好了」**（#1058 阶段 0.6）。

            顺序不能反：原来那句「已装好：x（0 个工具）」对 401 的 server
            是**误导**（人会去查命令 / 网络，不会想到登录）。先认能力面，
            再回退到旧文案 —— 旧文案本身没错，错的是它被当成唯一结论。
          -->
          {#if done.capability?.needsAuth}
            {t().mcp.installNeedsAuth(done.id)}
          {:else if done.capability && !done.capability.fetched}
            {t().mcp.installCapabilityFailed(done.id)}
          {:else if done.edit}
            {done.wasDisabled
              ? t().mcp.settingsSavedDisabled(done.id)
              : t().mcp.settingsSaved(done.id, done.tools)}
          {:else}
            {t().mcp.installOk(done.id, done.tools)}
          {/if}
        {:else if sent}
          {t().mcp.installPromptSentTitle(sent.agentName)}
        {:else if editServer}
          {t().mcp.settingsTitle(editServer.name)}
        {:else}
          {t().mcp.installTitle}
        {/if}
      </Dialog.Title>
      <!-- ⚠️ registry 那行副标题只在卡片进来时才有；自定义时它会是空的 -->
      {#if entry && !done && !sent}
        <Dialog.Description>{entry.name}</Dialog.Description>
      {/if}
    </Dialog.Header>

    {#if done}
      <!-- ⭐ 回执：id / 工具数 / 文件路径。关掉之前用户能核对 -->
      <div class="flex flex-col gap-1 py-2 text-sm" data-testid="mcp-install-done">
        <span class="font-medium">{done.id}</span>
        <span class="text-muted-foreground text-xs">{done.toml}</span>
        <!--
          ⭐ **能力面的一句话**（#1058 阶段 0.6）。

          `data-testid` 分开给：快通道 / 真机都能直接断言「这一行出来了」，
          不用靠文案匹配（文案会改，`needsAuth` 不会）。
        -->
        {#if done.capability?.needsAuth}
          <p class="text-primary text-xs break-all" data-testid="mcp-install-needs-auth">
            {t().mcp.needsAuthNote(done.capability.loginEntry ?? "—")}
          </p>
        {:else if done.capability && !done.capability.fetched}
          <p class="text-primary text-xs break-all" data-testid="mcp-install-unavailable">
            {t().mcp.unavailableNote(done.capability.error ?? "—")}
          </p>
        {:else if done.capability?.declaresTools && done.tools === 0}
          <!--
            它自报有工具、却一个都没给。**不是错误**，但得说一句 ——
            否则人只看到「0 个工具」会当成正常。
          -->
          <p class="text-muted-foreground text-xs" data-testid="mcp-install-suspicious">
            {t().mcp.declaresToolsButEmpty}
          </p>
        {/if}
      </div>
      <Dialog.Footer>
        <!-- ⚠️ 成功回执上不能写「取消」：东西已经装上了，没有可取消的 -->
        <Button data-testid="mcp-install-close" onclick={close}>{t().mcp.installClose}</Button>
      </Dialog.Footer>
    {:else if sent}
      <!-- ⭐ 题词回执（#1604）：发给谁了、怎么发的 —— 没有东西被装到本机 -->
      <div class="flex flex-col gap-1 py-2 text-sm" data-testid="mcp-install-prompt-sent">
        <span class="font-medium">{sent.agentId}</span>
        <span class="text-muted-foreground text-xs">
          {sent.forPublic
            ? t().mcp.installPromptSentChief(sent.agentName)
            : t().mcp.installPromptSent(sent.agentName)}
        </span>
      </div>
      <Dialog.Footer>
        <Button data-testid="mcp-install-prompt-sent-close" onclick={close}>{t().mcp.installClose}</Button>
      </Dialog.Footer>
    {:else if editServer && (loading || loadError)}
      <!--
        ⚠️ 读配置期间**不渲染表单** —— 否则先出现一张空表，手快的人能按到保存，
        那就把空值写回盘了。「读不到」同理：宁可什么都不给，也不给一张能保存的空表。
      -->
      <div class="py-4 text-sm" data-testid="mcp-edit-loading">
        {#if loadError}
          <span class="text-destructive whitespace-pre-wrap" data-testid="mcp-edit-load-error"
            >{loadError}</span
          >
        {:else}
          <span class="text-muted-foreground">{t().mcp.settingsLoading}</span>
        {/if}
      </div>
      <Dialog.Footer>
        <Button data-testid="mcp-edit-load-close" onclick={close}>{t().mcp.installClose}</Button>
      </Dialog.Footer>
    {:else if target}
      <!--
        「表单 / JSON」（#808）—— magpie 也有这一对，它解决的问题很具体：
        registry 的 packages[] **不给命令**，`npx -y <identifier>` 是我们拼的；
        从 README 粘一段反而更可靠。⇒ 必须有一条能贴原始 JSON 的路。
      -->
      <!-- ⚠️ 编辑态没有 JSON tab：粘一段 JSON 改一份**已有**配置，
           会连 id / 归属一起变 —— 那不是「设置」，是「再装一份」。 -->
      {#if fromLink}
        <!-- ⚠️ 告诉用户「这些值是链接给的」—— 看一眼再按安装，别把它当自己填的 -->
        <p class="text-muted-foreground text-xs" data-testid="mcp-install-from-link">
          {t().mcp.installFromLink}
        </p>
      {/if}
      {#if !editServer}
      <!--
        ⭐ 三种安装模式（#1604）：题词 / 表单 / JSON。
        题词是从 registry 条目的 name / title / websiteUrl 拼的 —— 没有条目（自定义）时不出现。
        连体 Tabs（shadcn Tabs.List/Trigger）：bits-ui 原生输出 tablist/tab/aria-selected。
        value 受控于 `mode`（单一事实源），内容分支与 footer 继续读它。
      -->
      <Tabs.Root
        value={mode}
        onValueChange={(v) => (mode = v === "json" ? "json" : v === "prompt" ? "prompt" : "form")}
      >
        <Tabs.List>
          {#if entry}
            <Tabs.Trigger value="prompt" data-testid="mcp-install-tab-prompt"
              >{t().mcp.installTabPrompt}</Tabs.Trigger
            >
          {/if}
          <Tabs.Trigger value="form" data-testid="mcp-install-tab-form">{t().mcp.installTabForm}</Tabs.Trigger>
          <Tabs.Trigger value="json" data-testid="mcp-install-tab-json">{t().mcp.installTabJson}</Tabs.Trigger>
        </Tabs.List>
      </Tabs.Root>
      {/if}

      {#if mode === "prompt" && entry}
        <!--
          ⭐ 题词态（#1604）：「让 agent 去装」—— 不写任何 toml。
          Textarea 预填 registry 的 name / title / websiteUrl，可编辑；点「发给 agent」
          把当时的内容当一条用户消息发给选中的 agent（公共 ⇒ 总管）。
        -->
        <div class="flex flex-col gap-2 py-1" data-testid="mcp-install-prompt-pane">
          <Field.FieldGroup class="-mx-1 max-h-[66vh] gap-4 overflow-y-auto px-1 py-1">
            <!-- 装给谁（题词态：说明发给谁） -->
            <Field.Field>
              <Field.FieldLabel>{t().mcp.installOwner}</Field.FieldLabel>
              {@render ownerToggle()}
              <Field.FieldDescription data-testid="mcp-install-prompt-target">
                {#if promptTarget === null}
                  {t().mcp.installPromptNoChief}
                {:else if promptTarget.isChief}
                  {t().mcp.installPromptToChief(promptTarget.name)}
                {:else}
                  {t().mcp.installPromptToAgent(promptTarget.name)}
                {/if}
              </Field.FieldDescription>
            </Field.Field>
            <Field.Field>
              <Field.FieldLabel for="mcp-install-prompt-text">{t().mcp.installPromptLabel}</Field.FieldLabel>
              <Textarea
                id="mcp-install-prompt-text"
                class="min-h-40 text-xs"
                bind:value={promptText}
                placeholder={t().mcp.installPromptPlaceholder}
                data-testid="mcp-install-prompt-text"
              />
              <Field.FieldDescription>{t().mcp.installPromptHint}</Field.FieldDescription>
            </Field.Field>
            {#if error}
              <div
                class="border-destructive/40 bg-destructive/5 text-destructive rounded-md border p-2 text-xs whitespace-pre-wrap"
                data-testid="mcp-install-error"
              >
                {error}
              </div>
            {/if}
          </Field.FieldGroup>
        </div>
      {:else if mode === "json"}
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
      <Field.FieldGroup class="-mx-1 max-h-[66vh] gap-4 overflow-y-auto px-1 py-1">
        {#if jsonExtra}
          <!-- 多条时那句「用了第一个」—— 解析完就吃掉等于静默 -->
          <span class="text-muted-foreground text-xs" data-testid="mcp-install-json-note"
            >{t().mcp.installJsonMulti(jsonExtra.used, jsonExtra.total)}</span
          >
        {/if}
        <!-- 名称（短名） -->
        <Field.Field>
          <Field.FieldLabel for="mcp-install-name">{t().mcp.installName}</Field.FieldLabel>
          <!--
            ⚠️ 编辑态**只读**：这个名字就是文件名（`profiles/t1/mcp/gitea.toml`）。
            改它 = 换一个文件 = 新增一份，而旧那份还在 —— 那不是「设置」。
          -->
          <Input
            id="mcp-install-name"
            bind:value={short}
            disabled={!!editServer}
            data-testid="mcp-install-name"
          />
          <Field.FieldDescription>
            {editServer ? t().mcp.settingsFixedHint : t().mcp.installNameHint}
          </Field.FieldDescription>
        </Field.Field>

        <!-- 显示名 -->
        <Field.Field>
          <Field.FieldLabel for="mcp-install-display">{t().mcp.installDisplayName}</Field.FieldLabel>
          <Input id="mcp-install-display" bind:value={displayName} />
        </Field.Field>

        <!-- 运行方式（ToggleGroup 单选，照 NewAlarmDialog 样板） -->
        <Field.Field>
          <Field.FieldLabel>{t().mcp.installTransport}</Field.FieldLabel>
          <ToggleGroup.Root
            type="single"
            value={kind}
            onValueChange={(v) => v && (kind = v as "http" | "stdio")}
            spacing={2}
            class="bg-muted shrink-0 justify-start rounded-lg p-0.5"
          >
            <ToggleGroup.Item value="http" size="sm" class={toggleOnCls} data-testid="mcp-install-kind-http"
              >{t().mcp.installTransportHttp}</ToggleGroup.Item
            >
            <ToggleGroup.Item value="stdio" size="sm" class={toggleOnCls} data-testid="mcp-install-kind-stdio"
              >{t().mcp.installTransportCmd}</ToggleGroup.Item
            >
          </ToggleGroup.Root>
        </Field.Field>

        {#if kind === "http"}
          <Field.Field>
            <Field.FieldLabel for="mcp-install-url">{t().mcp.installUrl}</Field.FieldLabel>
            <Input id="mcp-install-url" bind:value={url} data-testid="mcp-install-url" />
          </Field.Field>
        {:else}
          <Field.Field>
            <Field.FieldLabel for="mcp-install-cmd">{t().mcp.installCmd}</Field.FieldLabel>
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
          </Field.Field>
        {/if}

        <!-- env / headers -->
        <Field.Field>
          <div class="flex items-center justify-between">
            <Field.FieldLabel>{kind === "http" ? t().mcp.installHeaders : t().mcp.installEnv}</Field.FieldLabel>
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
        </Field.Field>

        <!-- 装给谁（**单选**，ToggleGroup 维持按钮组形态、只统一材质/间距） -->
        <Field.Field>
          <Field.FieldLabel>{t().mcp.installOwner}</Field.FieldLabel>
          {#if editServer}
            <!-- ⚠️ 换归属 = 装到别处（新文件、旧文件还在）—— 那是「装」，不是「改」 -->
            <span class="text-sm" data-testid="mcp-edit-owner">
              {owner ? (mcpStore.agentOf(owner)?.name ?? owner) : t().mcp.installOwnerPublic}
            </span>
          {:else}
            {@render ownerToggle()}
          {/if}
          <!--
            ⚠️ **判据在前，解释在后**：`文件：` 那行是「装到哪了」的唯一依据，
            内容一长就会被挤出可视区 —— 被挤掉的必须是 hint，不能是它。
          -->
          <Field.FieldDescription data-testid="mcp-install-will-write">
            {t().mcp.installWillWrite}：<code>{targetPath}</code>
          </Field.FieldDescription>
          <!--
            ⭐ 用户定的那句 hint：**凭据不隔离就别装私有**。
            选中具体 agent 时提醒「装公共更省事」，选公共时说清「只写一个文件」。
          -->
          {#if !editServer}
            <Field.FieldDescription data-testid="mcp-install-owner-hint">
              {owner
                ? t().mcp.installOwnerAgentHint(mcpStore.agentOf(owner)?.name ?? owner)
                : t().mcp.installOwnerPublicHint}
            </Field.FieldDescription>
          {/if}
          {#if willReplace && !editServer}
            <span class="text-destructive text-xs">{t().mcp.installOverwrite(short)}</span>
          {/if}
        </Field.Field>

        {#if error}
          <!-- 失败留在表单里：用户填的东西不能丢 -->
          <div
            class="border-destructive/40 bg-destructive/5 text-destructive rounded-md border p-2 text-xs whitespace-pre-wrap"
            data-testid="mcp-install-error"
          >
            {error}
          </div>
        {/if}
      </Field.FieldGroup>
      {/if}

      <Dialog.Footer>
        <Button variant="outline" onclick={mode !== "form" ? () => (mode = "form") : close}
          >{t().mcp.installCancel}</Button
        >
        {#if mode === "json"}
          <Button data-testid="mcp-install-json-apply" onclick={applyJson}
            >{t().mcp.installJsonApply}</Button
          >
        {:else if mode === "prompt" && entry}
          <Button disabled={submitting} data-testid="mcp-install-prompt-submit" onclick={submitPrompt}>
            {submitting ? t().mcp.installPromptSending : t().mcp.installPromptSubmit}
          </Button>
        {:else}
          <Button disabled={submitting} data-testid="mcp-install-submit" onclick={submit}>
            {#if editServer}
              {submitting ? t().mcp.settingsSaving : t().mcp.settingsSave}
            {:else}
              {submitting ? t().mcp.installSubmitting : t().mcp.installSubmit}
            {/if}
          </Button>
        {/if}
      </Dialog.Footer>
    {/if}
  </Dialog.Content>
</Dialog.Root>

<!--
  「装给」选择器 —— 表单态和题词态共用同一份（#1604）。
  ⚠️ 写在 snippet 里而不是抄两遍：两处一旦漂移，题词和表单就会对「装给谁」给出两个答案。
-->
{#snippet ownerToggle()}
  <ToggleGroup.Root
    type="single"
    value={owner ?? "__public__"}
    onValueChange={(v) => v && changeOwner(String(v))}
    spacing={2}
    class="bg-muted flex-wrap justify-start rounded-lg p-1"
  >
    <ToggleGroup.Item value="__public__" size="sm" class={toggleOnCls} data-testid="mcp-install-owner-public"
      >{t().mcp.installOwnerPublic}</ToggleGroup.Item
    >
    {#each mcpStore.agents as a (a.id)}
      <ToggleGroup.Item
        value={a.id}
        size="sm"
        class={toggleOnCls + " gap-1.5"}
        data-testid="mcp-install-owner-{a.id}"
      >
        <AgentAvatar avatar={a.avatar} fallback={avatarOf(a.name)} size={16} canFollow={false} />
        {a.name}
      </ToggleGroup.Item>
    {/each}
  </ToggleGroup.Root>
{/snippet}
