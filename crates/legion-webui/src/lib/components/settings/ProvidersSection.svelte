<script lang="ts">
  /**
   * 设置 · 模型供应商（BYOK）—— #614。
   *
   * ## 这一页的形状
   *
   * | 状态 | 界面 |
   * |---|---|
   * | 一条都没配 | 空态（**先说「不配也能用」**，再给 CTA） |
   * | 有内容 | 左列表 + 右详情（窄了就变单栏） |
   * | 新建 / 编辑 | 右栏变表单（带测试连接） |
   * | 删除 | 确认弹窗（**明说 key 文件不删**） |
   *
   * ## ⚠️ 三条来自 Rust/POLICY 的硬约束（别在这儿重新发明）
   *
   * ① **key 拿不到** —— `ProviderRow` 里根本没有那个字段，所以界面上
   *    只能显示「明文 / secrets/xxx / 没配」三态。别想做个「显示 key」的按钮，
   *    数据根本不在这儿（这是结构性的，不是没做）。
   *
   * ② **测试连接不落盘**（煊 2026-11-20）——
   *    「这个结果是以前的，不代表之后。跟邮箱测试连接、数据库工具测试数据库连接
   *    是一样的作用。仅仅当时 test 一下。」
   *    ⇒ `testResult` 只是本地 state：换行、关面板就没了。**不要**把它挪进 store，
   *    更不要显示成常驻绿勾。
   *
   * ③ **保存不用重启** —— `save_provider` 内部会热更 router。
   *    但它可能返回一个 `notice`（配置存了、这条还用不上），那个要显示出来。
   *
   * ## ⚠️ `apiKey` 三态（跟 Rust 那边一一对应）
   *
   * | 界面动作 | 传什么 | 结果 |
   * |---|---|---|
   * | 编辑时**没碰** key 输入框 | `undefined` | **不改**（老 key / 老引用原样留着）|
   * | 把 key 输入框清空 | `""` | 清空（custom 会因此过不了校验）|
   * | 填了新的 | `"sk-..."` | 换掉，写明文 |
   *
   * 所以：**编辑态下 key 输入框的初值是空串，而不是 `""` 语义**。
   * 用一个单独的 `keyTouched` 记「用户动过没有」—— 这是全文件最容易做错的地方。
   */
  import { onMount } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { ipc } from "$lib/ipc";
  import type { ProviderDraft, ProviderRow, ProvidersView, ProviderTestOutcome } from "$lib/ipc/contract";
  import * as Card from "$lib/components/ui/card/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import { Textarea } from "$lib/components/ui/textarea/index.js";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import { Field, FieldDescription, FieldError, FieldGroup, FieldLabel } from "$lib/components/ui/field/index.js";
  import { Plus, Trash2, Pencil, ArrowLeft, Loader2, Check, AlertCircle } from "@lucide/svelte";

  /** 右栏现在显示什么。 */
  type Mode = "detail" | "form";
  /** 测试连接的本地状态 —— ⚠️ **不进 store、不落盘**（见文件头 ②）。 */
  type TestState =
    | { kind: "idle" }
    | { kind: "running" }
    | { kind: "ok"; outcome: ProviderTestOutcome }
    | { kind: "err"; message: string };

  let view = $state<ProvidersView | null>(null);
  /** 读失败的原因 —— 跟「一条都没有」**必须分开**（前者该让人知道 + 重试） */
  let loadError = $state<string | null>(null);
  let loading = $state(true);

  let mode = $state<Mode>("detail");
  let selectedId = $state<string | null>(null);
  let testState = $state<TestState>({ kind: "idle" });
  let saving = $state(false);
  /** 保存失败 / 保存了但用不上的提示 */
  let formError = $state<string | null>(null);
  let formNotice = $state<string | null>(null);
  let confirmDelete = $state<ProviderRow | null>(null);

  /** 表单字段 */
  let fId = $state("");
  let fName = $state("");
  let fUrl = $state("");
  /**
   * ⚠️ **三态的关键**：输入框里永远是字符串，但「用户动过没有」要单独记。
   *
   * - `keyTouched === false` ⇒ 提交时传 `undefined`（= 不改）
   * - `keyTouched === true` ⇒ 传输入框的值（空串 = 明确要清空）
   *
   * 混成一个的话，编辑态一进表单就把 `apiKey: ""` 传出去 ⇒ **保存一次就把 key 清了**。
   */
  let fKey = $state("");
  let keyTouched = $state(false);
  /**
   * 手工模型清单（#902）—— **多行文本**，每行一个 id。
   *
   * ⚠️ 它跟 key 不一样，**没有「动过没有」这一态**：编辑态会回填现有清单，
   *    所以提交时永远发当前全量值（清空输入框 = 明确要清空）。
   */
  let fModels = $state("");
  /** 正在编辑的是哪一条（`null` = 新建） */
  let editing = $state<ProviderRow | null>(null);

  const rows = $derived(view?.providers ?? []);
  const selected = $derived(rows.find((r) => r.id === selectedId) ?? null);

  /**
   * 把 reject 的东西变成一句人话。
   *
   * # ⚠️ 为什么要这一步（两边形状不一样）
   *
   * | 哪边 | reject 出来的是什么 |
   * |---|---|
   * | 真机（Tauri） | **字符串**（`Err(String)` → Promise reject 字符串）|
   * | 快通道（mock） | `Error` 对象（`throw new Error(...)`）|
   *
   * 直接 `String(e)` 的话，快通道会多出一个 `Error: ` 前缀，
   * 而真机没有 —— **快通道看到的和真机长得不一样**，那就不是快通道了。
   *
   * 同 `pref_cmds` 那条教训的反面：那边是「mock 跟着错的一侧写、一致地错」；
   * 这里是不跟着写就会**不一致**，两种都是快通道失去意义。
   */
  function errText(e: unknown): string {
    return e instanceof Error ? e.message : String(e);
  }

  function nameOf(r: ProviderRow): string {
    return r.displayName ?? r.id;
  }

  /** key 状态那一行的文案（三态分开说 —— 见文件头 ①） */
  function keyLabel(r: ProviderRow): string {
    const s = t().settings;
    if (r.keyState === "plain") return s.providersKeyPlain;
    if (r.keyState === "secret") return s.providersKeySecret(r.secretName ?? "");
    return s.providersKeyNone;
  }

  async function load() {
    loading = true;
    loadError = null;
    try {
      view = await ipc.call("listProviders", {});
      // 选中的那条可能已经被删了
      if (selectedId && !view.providers.some((r) => r.id === selectedId)) {
        selectedId = view.providers[0]?.id ?? null;
      } else if (!selectedId && view.providers.length > 0) {
        selectedId = view.providers[0].id;
      }
    } catch (e) {
      /*
       * ⚠️ 读不出来**不能**吞成空列表 —— 那会让人以为「我的配置丢了」，
       *    而实际可能是权限 / 文件坏了。两件事的处置完全不同。
       */
      loadError = errText(e);
      view = null;
    } finally {
      loading = false;
    }
  }

  onMount(load);

  function resetForm() {
    fId = "";
    fName = "";
    fUrl = "";
    fKey = "";
    keyTouched = false;
    fModels = "";
    formError = null;
    formNotice = null;
    testState = { kind: "idle" };
  }

  function startNew() {
    resetForm();
    editing = null;
    mode = "form";
  }

  function startEdit(r: ProviderRow) {
    resetForm();
    editing = r;
    fId = r.id;
    fName = r.displayName ?? "";
    fUrl = r.baseUrl ?? "";
    // ⭐ 留空 = 不改。所以初值就是空串，且 `keyTouched` 保持 false。
    fKey = "";
    // ⚠️ 模型清单**必须回填** —— 不回填的话用户进一次编辑再保存，
    //    自己写的清单就没了（而文件里那次清空是"真的生效"的）。
    fModels = (r.models ?? []).join("\n");
    mode = "form";
  }

  /** 当前表单对应的草稿。`apiKey` 三态就在这里定。 */
  function currentDraft(): ProviderDraft {
    return {
      id: fId.trim(),
      displayName: fName.trim() || null,
      baseUrl: fUrl.trim() || null,
      // ⚠️ 用户没碰过 ⇒ `undefined`（= 不改），不是 `""`（= 清空）
      apiKey: keyTouched ? fKey : undefined,
      models: parseModels(fModels),
    };
  }

  /**
   * 多行/逗号混写的模型清单 → 数组。
   *
   * 两种都收：粘贴一行逗号分隔的、和一行一个的，都是很自然的写法。
   * 空白项直接丢掉（尾随空行不是用户的意图）。
   */
  function parseModels(raw: string): string[] {
    return raw
      .split(/[\n,]/)
      .map((s) => s.trim())
      .filter((s) => s.length > 0);
  }

  async function runTest() {
    testState = { kind: "running" };
    try {
      const outcome = await ipc.call("testProvider", { draft: currentDraft() });
      testState = { kind: "ok", outcome };
    } catch (e) {
      // ⚠️ 结果只在本地 —— 刷新 / 换行就没了（文件头 ②）
      testState = { kind: "err", message: errText(e) };
    }
  }

  async function save() {
    saving = true;
    formError = null;
    formNotice = null;
    try {
      const out = await ipc.call("saveProvider", { draft: currentDraft() });
      view = out.view;
      selectedId = fId.trim();
      mode = "detail";
      // ⚠️ `notice` 不是错误：文件已经写对了，它是「这条现在能不能用」
      if (out.notice) {
        formNotice = out.notice;
        // 留在表单里让用户看见？不 —— 保存成功就该回详情，
        // 但提示要跟着，所以放在组件级的 notice 上
        detailNotice = out.notice;
      } else {
        detailNotice = null;
      }
    } catch (e) {
      formError = errText(e);
    } finally {
      saving = false;
    }
  }

  /** 保存成功但「还用不上」的说明 —— 显示在详情卡顶部 */
  let detailNotice = $state<string | null>(null);

  async function doDelete() {
    const target = confirmDelete;
    if (!target) return;
    try {
      const out = await ipc.call("deleteProvider", { id: target.id });
      view = out.view;
      selectedId = out.view.providers[0]?.id ?? null;
      if (out.notice) detailNotice = out.notice;
      confirmDelete = null;
    } catch (e) {
      // 失败就留在弹窗里，把原因说出来
      formError = errText(e);
      confirmDelete = { ...target };
    }
  }

</script>

<section class="flex min-h-0 flex-1 flex-col gap-4" data-testid="providers-section">
  <!-- ① 读失败 —— 明说 + 重试（别显示成「一条都没有」） -->
  {#if loading}
    <Card.Root class="[--card-spacing:--spacing(5)]">
      <Card.Content class="flex items-center gap-2 text-sm text-muted-foreground">
        <Loader2 class="size-4 animate-spin" />
        {t().settings.providersDetailTitle}…
      </Card.Content>
    </Card.Root>
  {:else if loadError}
    <Card.Root class="[--card-spacing:--spacing(5)]" data-testid="providers-load-error">
      <Card.Content class="flex flex-col gap-3">
        <div class="flex items-center gap-2 text-sm font-medium">
          <AlertCircle class="size-4" />
          {t().settings.providersLoadFailed}
        </div>
        <p class="text-muted-foreground text-xs break-all">{loadError}</p>
        <div>
          <Button variant="outline" size="sm" onclick={load}>{t().settings.providersRetry}</Button>
        </div>
      </Card.Content>
    </Card.Root>
  {:else if view}
    <!-- ② 空态 -->
    {#if rows.length === 0 && mode === "detail"}
      <Card.Root class="[--card-spacing:--spacing(5)]" data-testid="providers-empty">
        <Card.Content class="flex flex-col items-start gap-3">
          <div class="flex flex-col gap-1">
            <span class="text-sm font-medium">{t().settings.providersEmptyTitle}</span>
            <span class="text-muted-foreground text-xs leading-relaxed">
              {t().settings.providersEmptyBody}
            </span>
          </div>
          <Button size="sm" onclick={startNew}>
            <Plus class="size-4" />
            {t().settings.providersEmptyCta}
          </Button>
        </Card.Content>
      </Card.Root>
    {:else}
      <!--
        ③ 左列表 + 右详情

        ⚠️ 用容器查询（`@container`）而不是视口断点：
           设置面板本身可以在不同宽度的窗口里，视口宽不等于面板宽。
      -->
      <div class="@container flex min-h-0 flex-1 flex-col">
        <div
          class="grid min-h-0 flex-1 auto-rows-max grid-cols-1 gap-4 overflow-y-auto @2xl:grid-rows-[minmax(0,1fr)] @2xl:grid-cols-[minmax(0,15rem)_1fr] @2xl:overflow-visible"
        >
          <!-- 列表 -->
          <Card.Root class="[--card-spacing:--spacing(3)] @2xl:min-h-0" data-testid="providers-list">
            <Card.Content class="flex min-h-0 flex-col gap-1">
              <div class="flex items-center justify-between px-1 pb-1">
                <span class="text-muted-foreground text-xs">{t().settings.navProviders}</span>
                <Button
                  variant="ghost"
                  size="icon-sm"
                  onclick={startNew}
                  aria-label={t().settings.providersNew}
                  title={t().settings.providersNew}
                  data-testid="providers-new"
                >
                  <Plus class="size-4" />
                </Button>
              </div>
              <div class="-m-1 flex min-h-0 flex-col gap-1 @2xl:overflow-y-auto p-1">
                {#each rows as r (r.id)}
                <!--
                  ⚠️ 用 `Button` 而不是裸 `<button>` —— 裸元素闸门（`check:tokens` ④）。
                  `variant="ghost"` + `h-auto w-full flex-col items-start` 把它
                  拉回「一行能点的块」，同时保留 focus-visible 环 / disabled 语义。
                -->
                <Button
                  variant="ghost"
                  class="h-auto w-full flex-col items-start justify-start gap-0.5 rounded-md px-2 py-1.5 text-left aria-[current=true]:bg-muted"
                  aria-current={selectedId === r.id && mode === "detail"}
                  onclick={() => {
                    selectedId = r.id;
                    mode = "detail";
                    detailNotice = null;
                    testState = { kind: "idle" };
                  }}
                  data-testid="providers-row-{r.id}"
                >
                  <span class="w-full truncate text-sm font-medium">{nameOf(r)}</span>
                  <span class="text-muted-foreground w-full truncate text-[11px]">
                    {r.baseUrl ?? "—"}
                  </span>
                </Button>
                {/each}
              </div>
            </Card.Content>
          </Card.Root>

          <!-- 右栏 -->
          {#if mode === "form"}
            <!-- ④ 表单（新建 / 编辑） -->
            <Card.Root
              class="[--card-spacing:--spacing(5)] @2xl:min-h-0 @2xl:overflow-hidden"
              data-testid="providers-form"
            >
              <Card.Content class="flex min-h-0 flex-1 flex-col gap-4">
                <div class="flex items-center gap-2">
                  <Button
                    variant="ghost"
                    size="icon-sm"
                    onclick={() => (mode = "detail")}
                    aria-label={t().settings.providersCancel}
                    title={t().settings.providersCancel}
                  >
                    <ArrowLeft class="size-4" />
                  </Button>
                  <span class="text-sm font-medium">
                    {editing
                      ? t().settings.providersEditTitle(nameOf(editing))
                      : t().settings.providersNewTitle}
                  </span>
                </div>

                <div class="flex min-h-0 flex-col gap-4 @2xl:overflow-y-auto">
                  <FieldGroup class="gap-4">
                  <!--
                    ⚠️ 编辑态下 id **只读**：它写进了每个 agent 的 legion.toml，
                       改了等于让那些 agent 回落到平台默认。
                  -->
                  <Field>
                    <FieldLabel for="pv-id">{t().settings.providersFieldId}</FieldLabel>
                    <Input
                      id="pv-id"
                      bind:value={fId}
                      disabled={editing !== null}
                      spellcheck={false}
                      autocapitalize="off"
                      autocomplete="off"
                      data-testid="providers-field-id"
                    />
                    <FieldDescription>{t().settings.providersFieldIdHint}</FieldDescription>
                  </Field>

                  <Field>
                    <FieldLabel for="pv-name">{t().settings.providersFieldName}</FieldLabel>
                    <Input
                      id="pv-name"
                      bind:value={fName}
                      autocomplete="off"
                      data-testid="providers-field-name"
                    />
                    <FieldDescription>{t().settings.providersFieldNameHint}</FieldDescription>
                  </Field>

                  <Field>
                    <FieldLabel for="pv-url">{t().settings.providersFieldUrl}</FieldLabel>
                    <Input
                      id="pv-url"
                      bind:value={fUrl}
                      spellcheck={false}
                      autocapitalize="off"
                      autocomplete="off"
                      placeholder="https://llm.example.com"
                      data-testid="providers-field-url"
                    />
                    <FieldDescription>{t().settings.providersFieldUrlHint}</FieldDescription>
                  </Field>

                  <Field>
                    <FieldLabel for="pv-key">{t().settings.providersFieldKey}</FieldLabel>
                    <Input
                      id="pv-key"
                      type="password"
                      bind:value={fKey}
                      autocomplete="off"
                      placeholder={editing
                        ? editing.keyState === "secret"
                          ? t().settings.providersFieldKeyKeepSecret(editing.secretName ?? "")
                          : editing.keyState === "plain"
                            ? t().settings.providersFieldKeyKeepPlain
                            : ""
                        : ""}
                      oninput={() => (keyTouched = true)}
                      data-testid="providers-field-key"
                    />
                    <FieldDescription>{t().settings.providersFieldKeyHint}</FieldDescription>
                  </Field>

                  <!--
                    ⭐ 手工模型清单（#902）—— 火山方舟 Agent Plan 那类上游
                       数据面没有 `/models`，不填这里就一个模型都选不到。
                  -->
                  <Field>
                    <FieldLabel for="pv-models">{t().settings.providersFieldModels}</FieldLabel>
                    <Textarea
                      id="pv-models"
                      bind:value={fModels}
                      rows={3}
                      spellcheck={false}
                      autocapitalize="off"
                      autocomplete="off"
                      placeholder="ark-code-latest"
                      data-testid="providers-field-models"
                    />
                    <FieldDescription>{t().settings.providersFieldModelsHint}</FieldDescription>
                  </Field>
                </FieldGroup>

                <!-- 测试连接结果 —— ⚠️ 只反映当时，不进 store -->
                {#if testState.kind === "ok"}
                  <div class="flex items-start gap-2 rounded-md bg-muted px-3 py-2 text-xs" data-testid="providers-test-ok">
                    <Check class="mt-0.5 size-3.5 shrink-0" />
                    <div class="flex flex-col gap-0.5">
                      <span>{t().settings.providersTestOk(testState.outcome.modelCount)}</span>
                      {#if testState.outcome.sample.length > 0}
                        <span class="text-muted-foreground">
                          {t().settings.providersTestSample(testState.outcome.sample.join("、"))}
                        </span>
                      {/if}
                      {#if testState.outcome.note}
                        <span class="text-muted-foreground" data-testid="providers-test-note">
                          {testState.outcome.note}
                        </span>
                      {/if}
                    </div>
                  </div>
                {:else if testState.kind === "err"}
                  <div class="flex items-start gap-2 rounded-md bg-muted px-3 py-2 text-xs text-destructive" data-testid="providers-test-err">
                    <AlertCircle class="mt-0.5 size-3.5 shrink-0" />
                    <span class="break-all">{testState.message}</span>
                  </div>
                {/if}

                {#if formError}
                  <FieldError data-testid="providers-form-error">{formError}</FieldError>
                {/if}
                </div>

                <div class="flex shrink-0 items-center gap-2">
                  <Button size="sm" onclick={save} disabled={saving} data-testid="providers-save">
                    {saving ? t().settings.providersSaving : t().settings.providersSave}
                  </Button>
                  <Button
                    variant="outline"
                    size="sm"
                    onclick={runTest}
                    disabled={testState.kind === "running"}
                    data-testid="providers-test"
                  >
                    {testState.kind === "running"
                      ? t().settings.providersTesting
                      : t().settings.providersTest}
                  </Button>
                </div>
              </Card.Content>
            </Card.Root>
          {:else if selected}
            <!-- ⑤ 详情 -->
            <Card.Root
              class="[--card-spacing:--spacing(5)] @2xl:min-h-0 @2xl:overflow-y-auto"
              data-testid="providers-detail"
            >
              <Card.Content class="flex flex-col gap-4">
                <div class="flex items-start justify-between gap-2">
                  <div class="flex flex-col gap-0.5">
                    <span class="text-sm font-medium">{nameOf(selected)}</span>
                    <span class="text-muted-foreground text-xs">{selected.id}</span>
                  </div>
                  <div class="flex items-center gap-1">
                    <Button
                      variant="ghost"
                      size="icon-sm"
                      onclick={() => startEdit(selected)}
                      aria-label={t().settings.providersEdit}
                      title={t().settings.providersEdit}
                      data-testid="providers-edit"
                    >
                      <Pencil class="size-4" />
                    </Button>
                    <Button
                      variant="ghost"
                      size="icon-sm"
                      onclick={() => {
                        formError = null;
                        confirmDelete = selected;
                      }}
                      aria-label={t().settings.providersDelete}
                      title={t().settings.providersDelete}
                      data-testid="providers-delete"
                    >
                      <Trash2 class="size-4" />
                    </Button>
                  </div>
                </div>

                {#if detailNotice}
                  <div class="rounded-md bg-muted px-3 py-2 text-xs" data-testid="providers-detail-notice">
                    {detailNotice}
                  </div>
                {/if}

                <dl class="flex flex-col gap-2 text-sm">
                  <div class="flex flex-col gap-0.5">
                    <dt class="text-muted-foreground text-xs">{t().settings.providersFieldUrl}</dt>
                    <dd class="break-all font-mono text-xs">{selected.baseUrl ?? "—"}</dd>
                  </div>
                  <div class="flex flex-col gap-0.5">
                    <dt class="text-muted-foreground text-xs">{t().settings.providersFieldKey}</dt>
                    <dd>
                      <Badge variant="secondary" class="font-normal">{keyLabel(selected)}</Badge>
                    </dd>
                  </div>
                  <div class="flex flex-col gap-0.5">
                    <dt class="text-muted-foreground text-xs">{t().settings.providersFieldModels}</dt>
                    <dd class="text-xs" data-testid="providers-detail-models">
                      {#if selected.models && selected.models.length > 0}
                        <span class="font-mono break-all">{selected.models.join("、")}</span>
                      {:else}
                        <span class="text-muted-foreground">{t().settings.providersModelsAuto}</span>
                      {/if}
                    </dd>
                  </div>
                </dl>
              </Card.Content>
            </Card.Root>
          {:else}
            <Card.Root class="[--card-spacing:--spacing(5)]">
              <Card.Content class="text-muted-foreground text-xs">
                {t().settings.providersDetailEmpty}
              </Card.Content>
            </Card.Root>
          {/if}
        </div>
      </div>
    {/if}

  {/if}
</section>

<!-- ⑦ 删除确认 —— ⚠️ 明说 key 文件不删 -->
<Dialog.Root
  open={confirmDelete !== null}
  onOpenChange={(o: boolean) => {
    if (!o) confirmDelete = null;
  }}
>
  <Dialog.Content showCloseButton={false} data-testid="providers-delete-dialog">
    <Dialog.Header>
      <Dialog.Title>
        {t().settings.providersDeleteTitle(confirmDelete ? nameOf(confirmDelete) : "")}
      </Dialog.Title>
      <Dialog.Description>{t().settings.providersDeleteBody}</Dialog.Description>
    </Dialog.Header>
    <Dialog.Footer>
      <Button variant="outline" onclick={() => (confirmDelete = null)}>
        {t().settings.providersCancel}
      </Button>
      <Button variant="destructive" onclick={doDelete} data-testid="providers-delete-confirm">
        {t().settings.providersDeleteConfirm}
      </Button>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>
