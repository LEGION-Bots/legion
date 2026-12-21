<!--
  ⭐ 设置 · 授信名单（#1283）

  ## 这张单**不是**要用户手填的表

  它是**投影**：邮局见过的外部地址（入站发件人 ∪ 出站收件人，按 Address::key() 去重），
  再并上 `mail_contact` 里已有的行。微信来的是 openid（32 个字符），
  让人手打一串去「登记」根本不成其为入口 —— 见过的人自己冒出来，点一行打个名字。

  ## 两个态，只标不拦

  | 态 | 界面 | 意思是 |
  |---|---|---|
  | `unknown` | 未登记 | 还没标过 —— **不等于坏人** |
  | `registered` | 登记：老婆 | 用户给的名字（不是发信人自称的 from_name） |

  ⚠️ 登记**不改**收信 / 叫醒，也**不放行**出站（#1062 / #1275）——
  它只影响摘要里那个标记怎么打出来。界面文案不能说成「白名单」。

  ## ⚠️ 三态（加载 / 空 / 读不到）必须分开

  「读不到」渲染成空列表 = 用户以为「还没人来过信」。所以 `loadState` 是三个值，
  错误态要有原因 + 重试。

  ## 这里测不到的东西（别假装覆盖了）

  - SSR 只跑到挂载前那一帧（`onMount` 不跑）⇒ 只会渲染「正在读取」；
    列表 / 空 / 错三态靠快通道（`?contacts=empty|error`）和真 Tauri 验。
  - 「点保存真的写进库」靠真 Tauri（mock 只存内存，刷新即失效）。
-->
<script lang="ts">
  import { onMount } from "svelte";
  import { ipc } from "$lib/ipc";
  import { t } from "$lib/i18n/index.svelte";
  import * as Card from "$lib/components/ui/card/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import type { MailContactRow } from "$lib/ipc/contract";
  import { displayAddr, isRegistered } from "$lib/mail/contacts";

  /**
   * 加载状态 —— ⚠️ 三个值，不是「rows 空不空」：
   * 「读不到」和「还没人来过信」在界面上是两句完全不同的话。
   */
  type LoadState = "loading" | "ready" | "error";

  let loadState = $state<LoadState>("loading");
  let rows = $state<MailContactRow[]>([]);
  let loadErr = $state<string | null>(null);

  /** 正在给哪一行打名字（`addr` 是 key）；`null` = 没有在编辑。 */
  let editing = $state<string | null>(null);
  let labelDraft = $state("");
  let noteDraft = $state("");
  let saving = $state(false);
  /**
   * 写失败的原因 + 是哪一行（`null` = 没事）—— ⚠️ 不许 catch 完不说话。
   *
   * ⚠️ 必须带 `addr`：原来是个裸字符串、画在每个 `<li>` 里 ⇒ 任一行失败，
   * **每一行**都挂一条红字，`data-testid="mail-contact-err"` 重复 N 份
   * （李维斯 26001 ③）。带上行键，只有出事的那一行说这句话。
   */
  let saveErr = $state<{ addr: string; msg: string } | null>(null);

  async function refresh(): Promise<void> {
    try {
      rows = await ipc.call("listMailContacts", {});
      loadState = "ready";
      loadErr = null;
    } catch (e) {
      loadState = "error";
      loadErr = e instanceof Error ? e.message : String(e);
    }
  }

  onMount(() => {
    void refresh();
  });

  function startEdit(row: MailContactRow): void {
    editing = row.addr;
    labelDraft = row.label ?? "";
    noteDraft = row.note ?? "";
    saveErr = null;
  }

  function cancelEdit(): void {
    editing = null;
    saveErr = null;
  }

  async function save(row: MailContactRow): Promise<void> {
    // 前端先拦一句空名字：别让它绕一圈 IPC 再回来报错
    if (!labelDraft.trim()) {
      saveErr = { addr: row.addr, msg: t().settings.mailContactsLabelRequired };
      return;
    }
    saving = true;
    saveErr = null;
    try {
      await ipc.call("setMailContactLabel", {
        addr: row.addr,
        label: labelDraft,
        note: noteDraft.trim() ? noteDraft : null,
      });
      await refresh();
      editing = null;
    } catch (e) {
      saveErr = { addr: row.addr, msg: e instanceof Error ? e.message : String(e) };
    } finally {
      saving = false;
    }
  }

  async function remove(row: MailContactRow): Promise<void> {
    saveErr = null;
    try {
      await ipc.call("deleteMailContact", { addr: row.addr });
      await refresh();
      if (editing === row.addr) editing = null;
    } catch (e) {
      saveErr = { addr: row.addr, msg: e instanceof Error ? e.message : String(e) };
    }
  }

  /** `12-20 14:03`（本地时区）—— 库里存的是 UTC RFC3339，显示时才转本地。 */
  function shortTime(rfc3339: string): string {
    const d = new Date(rfc3339);
    if (Number.isNaN(d.getTime())) return rfc3339;
    const p = (n: number) => String(n).padStart(2, "0");
    return `${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
  }

  /** 一行下面的那串字：通道 · 收/发封数 · 最后一次。只在名单里、没见过信 ⇒ 另一句。 */
  function metaText(row: MailContactRow): string {
    if (row.lastAt === null) return t().settings.mailContactsOnlyInList;
    const meta = t()
      .settings.mailContactsMeta.replace("{received}", String(row.received))
      .replace("{sent}", String(row.sent))
      .replace("{at}", shortTime(row.lastAt));
    return row.channel ? `${row.channel} · ${meta}` : meta;
  }
</script>

<section class="flex flex-col gap-5" data-testid="mail-contacts-section">
  <Card.Root class="[--card-spacing:--spacing(5)]">
    <Card.Content class="flex flex-col gap-4">
      <div class="flex flex-col gap-0.5">
        <span class="text-sm">{t().settings.navContacts}</span>
        <span class="text-muted-foreground text-xs">{t().settings.mailContactsSub}</span>
      </div>

      {#if loadState === "loading"}
        <span class="text-muted-foreground text-xs" data-testid="mail-contacts-loading">
          {t().settings.mailContactsLoading}
        </span>
      {:else if loadState === "error"}
        <div class="flex flex-col items-start gap-2" data-testid="mail-contacts-error">
          <span class="text-destructive text-xs">
            {t().settings.mailContactsError}：{loadErr}
          </span>
          <Button
            variant="secondary"
            size="sm"
            data-testid="mail-contacts-retry"
            onclick={() => void refresh()}
          >
            {t().settings.mailContactsRetry}
          </Button>
        </div>
      {:else if rows.length === 0}
        <div class="flex flex-col gap-1" data-testid="mail-contacts-empty">
          <span class="text-xs">{t().settings.mailContactsEmpty}</span>
          <span class="text-muted-foreground text-xs">{t().settings.mailContactsEmptyHint}</span>
        </div>
      {:else}
        <ul class="flex flex-col gap-3">
          {#each rows as row (row.addr)}
            <li
              class="flex flex-col gap-1.5 rounded-[10px] border p-3"
              data-testid="mail-contact-row"
              data-addr={row.addr}
              data-state={row.state}
            >
              <div class="flex items-start justify-between gap-2">
                <span class="text-sm font-medium">
                  {#if isRegistered(row)}
                    {t().settings.mailContactsRegisteredAs.replace("{label}", row.label ?? "")}
                  {:else}
                    <span class="text-muted-foreground">
                      {t().settings.mailContactsStateUnknown}
                    </span>
                  {/if}
                </span>
                <span class="flex shrink-0 items-center gap-1">
                  {#if editing !== row.addr}
                    <Button
                      variant="ghost"
                      size="sm"
                      data-testid="mail-contact-edit"
                      onclick={() => startEdit(row)}
                    >
                      {isRegistered(row)
                        ? t().settings.mailContactsRename
                        : t().settings.mailContactsName}
                    </Button>
                    {#if isRegistered(row)}
                      <Button
                        variant="ghost"
                        size="sm"
                        data-testid="mail-contact-delete"
                        onclick={() => void remove(row)}
                      >
                        {t().settings.mailContactsDelete}
                      </Button>
                    {/if}
                  {/if}
                </span>
              </div>

              <!-- ⚠️ 有原文显原文（微信 openid 大小写敏感）—— `displayAddr` -->
              <span class="text-muted-foreground text-xs break-all">{displayAddr(row)}</span>
              <span class="text-muted-foreground text-[11.5px] leading-snug">
                {metaText(row)}
              </span>
              {#if row.note && editing !== row.addr}
                <span class="text-muted-foreground text-[11.5px] leading-snug">{row.note}</span>
              {/if}

              {#if editing === row.addr}
                <div class="mt-1 flex flex-col gap-2">
                  <Input
                    bind:value={labelDraft}
                    placeholder={t().settings.mailContactsLabelPlaceholder}
                    data-testid="mail-contact-input"
                  />
                  <Input
                    bind:value={noteDraft}
                    placeholder={t().settings.mailContactsNotePlaceholder}
                    data-testid="mail-contact-note"
                  />
                  <div class="flex items-center gap-1">
                    <Button
                      size="sm"
                      disabled={saving}
                      data-testid="mail-contact-save"
                      onclick={() => void save(row)}
                    >
                      {t().settings.mailContactsSave}
                    </Button>
                    <Button
                      variant="ghost"
                      size="sm"
                      data-testid="mail-contact-cancel"
                      onclick={cancelEdit}
                    >
                      {t().settings.mailContactsCancel}
                    </Button>
                  </div>
                </div>
              {/if}

              <!-- ⚠️ 按行键控（`saveErr.addr`）—— 裸 `{#if saveErr}` 会让每一行都挂同一条红字 -->
              {#if saveErr && saveErr.addr === row.addr}
                <span
                  class="text-destructive text-[11.5px] leading-snug"
                  data-testid="mail-contact-err">{t().settings.mailContactsSaveFailed(saveErr.msg)}</span
                >
              {/if}
            </li>
          {/each}
        </ul>
      {/if}

      <span class="text-muted-foreground border-t pt-3 text-[11.5px] leading-snug">
        {t().settings.mailContactsNote}
      </span>
    </Card.Content>
  </Card.Root>
</section>
