<script lang="ts">
  /**
   * 新建闹钟 dialog —— 从组头「+」打开，给指定泳道建第一条/第 N 条闹钟。
   *
   * ## 数据流
   *
   * 面板点 + ⇒ 传 agentId 进来 ⇒ 表单草稿（$state）⇒ 提交时 `draftToPayload`（纯函数，
   * model.ts）⇒ `scheduleStore.create` ⇒ IPC `createScheduleAlarm` ⇒ refresh。
   * 写口早已接好，这里只是把 UI 接上去。
   *
   * ## 时间控件形态（煊 2026-12-10 定稿 v4）
   *
   * - once：Date Picker（Popover + Calendar single，选完收起）+ Time（Input type=time）
   * - daily / weekly：只 Time Picker
   * - every：间隔数 + 单位（Select）+ 可选起算日（Date+Time）
   * - 活性窗口：Date Picker Range（Popover 回显按钮 + RangeCalendar，按天）
   *   起日 00:00:00、终日 23:59:59 的转换在 `draftToPayload`，组件只管选「天」。
   *
   * ## 纯逻辑不在这里
   *
   * 草稿→payload 的转换在 model.ts 单测；组件只管渲染 + 收集输入 + 调 store。
   */
  import CalendarIcon from "@lucide/svelte/icons/calendar";
  import { CalendarDate, DateFormatter, getLocalTimeZone, parseDate } from "@internationalized/date";
  import type { DateRange } from "bits-ui";

  import { t } from "$lib/i18n/index.svelte";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import * as Field from "$lib/components/ui/field/index.js";
  import * as Popover from "$lib/components/ui/popover/index.js";
  import * as Select from "$lib/components/ui/select/index.js";
  import * as ToggleGroup from "$lib/components/ui/toggle-group/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Calendar } from "$lib/components/ui/calendar/index.js";
  import { RangeCalendar } from "$lib/components/ui/range-calendar/index.js";
  import { Checkbox } from "$lib/components/ui/checkbox/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import { Textarea } from "$lib/components/ui/textarea/index.js";
  import { Switch } from "$lib/components/ui/switch/index.js";
  import Label from "$lib/components/ui/label/label.svelte";

  import {
    draftToPayload,
    type AlarmDraft,
    type Trigger,
    type Weekday,
  } from "./model";
  import { agentNames } from "./agent-names.svelte";
  import { scheduleStore } from "./store.svelte";

  interface Props {
    /** 非 null 才开框；值就是预填的泳道 id（点哪个组的 + 传谁）。 */
    agentId: string | null;
    /** 全量 roster，供「泳道」下拉改选。 */
    agents: string[];
    onClose: () => void;
  }
  let { agentId, agents, onClose }: Props = $props();

  const f = $derived(t().schedule.newAlarmForm);
  const WEEKDAYS: Weekday[] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

  function blankDraft(forAgent: string): AlarmDraft {
    return {
      agentId: forAgent,
      name: "",
      prompt: "",
      enabled: true,
      kind: "once",
      onceDate: "",
      onceTime: "09:00",
      dailyTime: "09:00",
      weeklyDays: ["mon", "tue", "wed", "thu", "fri"],
      weeklyTime: "09:00",
      everySecs: 3600,
      everyUnit: 60,
      everyAnchorDate: "",
      everyAnchorTime: "00:00",
      windowStartDay: "",
      windowEndDay: "",
    };
  }

  /** 每次打开（agentId 变非 null）重置草稿 —— 不留上一次的残留。 */
  let draft = $state<AlarmDraft>(blankDraft(""));
  let lastAgent = $state<string | null>(null);
  $effect(() => {
    if (agentId !== null && agentId !== lastAgent) {
      draft = blankDraft(agentId);
      onceValue = undefined;
      anchorValue = undefined;
      windowValue = undefined;
      error = "";
    }
    lastAgent = agentId;
  });

  let creating = $state(false);
  let error = $state("");

  // ── Date Picker 的桥：Calendar 用 CalendarDate / DateRange，草稿存字符串 ──
  const df = new DateFormatter("zh-CN", { dateStyle: "medium" });
  const dateOf = (s: string) => (s ? parseDate(s) : undefined);
  const strOf = (v: { year: number; month: number; day: number } | undefined) =>
    v ? `${v.year}-${String(v.month).padStart(2, "0")}-${String(v.day).padStart(2, "0")}` : "";

  let onceValue = $state<CalendarDate | undefined>(undefined);
  let anchorValue = $state<CalendarDate | undefined>(undefined);
  let windowValue = $state<DateRange | undefined>(undefined);

  // 选完写回草稿字符串
  $effect(() => { draft.onceDate = strOf(onceValue); });
  $effect(() => { draft.everyAnchorDate = strOf(anchorValue); });
  $effect(() => {
    draft.windowStartDay = strOf(windowValue?.start);
    draft.windowEndDay = strOf(windowValue?.end);
  });

  function toggleWeekday(day: Weekday, on: boolean) {
    draft.weeklyDays = on
      ? [...new Set([...draft.weeklyDays, day])]
      : draft.weeklyDays.filter((d) => d !== day);
  }

  function setWeekdays(on: boolean) {
    draft.weeklyDays = on ? [...WEEKDAYS] : [];
  }

  const weekdaysAll = $derived(WEEKDAYS.every((d) => draft.weeklyDays.includes(d)));

  async function submit() {
    error = "";
    if (!draft.name.trim()) { error = f.nameRequired; return; }
    if (!draft.prompt.trim()) { error = f.promptRequired; return; }
    creating = true;
    try {
      await scheduleStore.create(draftToPayload(draft, Math.floor(Date.now() / 1000)));
      onClose();
    } catch (e) {
      error = f.createFail(e instanceof Error ? e.message : String(e));
    } finally {
      creating = false;
    }
  }
</script>

<Dialog.Root open={agentId !== null} onOpenChange={(v) => !v && onClose()}>
  <Dialog.Content class="max-h-[90vh] overflow-y-auto sm:max-w-xl" data-testid="schedule-new-dialog">
    <Dialog.Header>
      <Dialog.Title>{f.title(agentId ? agentNames.nameOf(agentId) : "")}</Dialog.Title>
      <Dialog.Description>{f.description}</Dialog.Description>
    </Dialog.Header>

    <Field.FieldGroup class="gap-5 py-2">
      <!-- 泳道 -->
      <Field.Field>
        <Field.FieldLabel for="na-agent">{f.agent}</Field.FieldLabel>
        <Select.Root type="single" value={draft.agentId} onValueChange={(v) => v && (draft.agentId = v)}>
          <Select.Trigger id="na-agent">
            <Select.Value>{agentNames.nameOf(draft.agentId)}</Select.Value>
          </Select.Trigger>
          <Select.Content>
            <Select.Group>
              {#each agents as id (id)}
                <Select.Item value={id}>{agentNames.nameOf(id)}</Select.Item>
              {/each}
            </Select.Group>
          </Select.Content>
        </Select.Root>
        <Field.FieldDescription>{f.agentHint}</Field.FieldDescription>
      </Field.Field>

      <!-- 名称 -->
      <Field.Field>
        <Field.FieldLabel for="na-name">{f.name}</Field.FieldLabel>
        <Input id="na-name" bind:value={draft.name} placeholder={f.namePlaceholder} />
      </Field.Field>

      <!-- 到点做什么 -->
      <Field.Field>
        <Field.FieldLabel for="na-prompt">{f.prompt}</Field.FieldLabel>
        <Textarea id="na-prompt" bind:value={draft.prompt} placeholder={f.promptPlaceholder} rows={3} />
      </Field.Field>

      <!-- 什么时候响：trigger ToggleGroup（4 选 1）+ 条件字段 -->
      <Field.Field>
        <Field.FieldLabel>{f.when}</Field.FieldLabel>
        <ToggleGroup.Root
          type="single"
          value={draft.kind}
          onValueChange={(v) => v && (draft.kind = v as Trigger["kind"])}
          spacing={2}
          class="bg-muted shrink-0 justify-start rounded-lg p-0.5"
        >
          <ToggleGroup.Item
            value="once"
            size="sm"
            class="data-[state=on]:bg-background data-[state=on]:text-foreground data-[state=on]:shadow-xs"
          >{f.kindOnce}</ToggleGroup.Item>
          <ToggleGroup.Item
            value="daily"
            size="sm"
            class="data-[state=on]:bg-background data-[state=on]:text-foreground data-[state=on]:shadow-xs"
          >{f.kindDaily}</ToggleGroup.Item>
          <ToggleGroup.Item
            value="weekly"
            size="sm"
            class="data-[state=on]:bg-background data-[state=on]:text-foreground data-[state=on]:shadow-xs"
          >{f.kindWeekly}</ToggleGroup.Item>
          <ToggleGroup.Item
            value="every"
            size="sm"
            class="data-[state=on]:bg-background data-[state=on]:text-foreground data-[state=on]:shadow-xs"
          >{f.kindEvery}</ToggleGroup.Item>
        </ToggleGroup.Root>

        <!-- once：Date Picker + Time Picker -->
        {#if draft.kind === "once"}
          <div class="grid grid-cols-[1.3fr_1fr] gap-2">
            <Field.Field>
              <Field.FieldLabel>{f.onceDate}</Field.FieldLabel>
              <Popover.Root>
                <Popover.Trigger>
                  {#snippet child({ props })}
                    <Button {...props} variant="outline" class="justify-start font-normal">
                      <CalendarIcon data-icon="inline-start" />
                      {onceValue ? df.format(onceValue.toDate(getLocalTimeZone())) : f.pickDate}
                    </Button>
                  {/snippet}
                </Popover.Trigger>
                <Popover.Content class="w-auto p-0" align="start">
                  <Calendar type="single" bind:value={onceValue} initialFocus />
                </Popover.Content>
              </Popover.Root>
            </Field.Field>
            <Field.Field>
              <Field.FieldLabel for="na-once-time">{f.time}</Field.FieldLabel>
              <Input id="na-once-time" type="time" bind:value={draft.onceTime} class="appearance-none [&::-webkit-calendar-picker-indicator]:hidden [&::-webkit-calendar-picker-indicator]:appearance-none" />
            </Field.Field>
          </div>
        {/if}

        <!-- daily：只 Time Picker -->
        {#if draft.kind === "daily"}
          <Field.Field>
            <Field.FieldLabel for="na-daily-time">{f.dailyTime}</Field.FieldLabel>
            <Input id="na-daily-time" type="time" bind:value={draft.dailyTime} class="appearance-none [&::-webkit-calendar-picker-indicator]:hidden [&::-webkit-calendar-picker-indicator]:appearance-none" />
          </Field.Field>
        {/if}

        <!-- weekly：星期多选（Checkbox FieldSet）+ 工作日快捷 + 时间 -->
        {#if draft.kind === "weekly"}
          <!-- FieldSet 默认带浏览器 UA 的 2px groove 边框（组件没 reset），带 legend 时顶部被顶开成 U 形；这里只是分组，不要边框 -->
          <Field.FieldSet class="border-0">
            <Field.FieldLegend>{f.weeklyDays}</Field.FieldLegend>
            <div class="flex flex-wrap gap-3">
              {#each WEEKDAYS as day (day)}
                <div class="flex items-center gap-2">
                  <Checkbox
                    id="na-wd-{day}"
                    checked={draft.weeklyDays.includes(day)}
                    onCheckedChange={(v) => toggleWeekday(day, v === true)}
                  />
                  <Label for="na-wd-{day}">{t().schedule.week[day]}</Label>
                </div>
              {/each}
              <div class="flex items-center gap-2">
                <Checkbox id="na-wd-quick" checked={weekdaysAll} onCheckedChange={(v) => setWeekdays(v === true)} />
                <Label for="na-wd-quick">{f.weekdays}</Label>
              </div>
            </div>
          </Field.FieldSet>
          <Field.Field>
            <Field.FieldLabel for="na-weekly-time">{f.weeklyTime}</Field.FieldLabel>
            <Input id="na-weekly-time" type="time" bind:value={draft.weeklyTime} class="appearance-none [&::-webkit-calendar-picker-indicator]:hidden [&::-webkit-calendar-picker-indicator]:appearance-none" />
          </Field.Field>
        {/if}

        <!-- every：间隔 + 单位 + 可选起算日 -->
        {#if draft.kind === "every"}
          <div class="grid grid-cols-[1fr_1fr] gap-2">
            <Field.Field>
              <Field.FieldLabel for="na-every-span">{f.everySpan}</Field.FieldLabel>
              <Input id="na-every-span" type="number" min="1" step="1" bind:value={draft.everySecs} />
            </Field.Field>
            <Field.Field>
              <Field.FieldLabel for="na-every-unit">{f.everyUnit}</Field.FieldLabel>
              <Select.Root type="single" value={String(draft.everyUnit)} onValueChange={(v) => v && (draft.everyUnit = Number(v))}>
                <Select.Trigger id="na-every-unit"><Select.Value /></Select.Trigger>
                <Select.Content>
                  <Select.Group>
                    <Select.Item value="1">{f.unitSecond}</Select.Item>
                    <Select.Item value="60">{f.unitMinute}</Select.Item>
                    <Select.Item value="3600">{f.unitHour}</Select.Item>
                  </Select.Group>
                </Select.Content>
              </Select.Root>
            </Field.Field>
          </div>
          <div class="grid grid-cols-[1.3fr_1fr] gap-2">
            <Field.Field>
              <Field.FieldLabel>{f.everyAnchorDate}</Field.FieldLabel>
              <Popover.Root>
                <Popover.Trigger>
                  {#snippet child({ props })}
                    <Button {...props} variant="outline" class="justify-start font-normal">
                      <CalendarIcon data-icon="inline-start" />
                      {anchorValue ? df.format(anchorValue.toDate(getLocalTimeZone())) : f.pickDate}
                    </Button>
                  {/snippet}
                </Popover.Trigger>
                <Popover.Content class="w-auto p-0" align="start">
                  <Calendar type="single" bind:value={anchorValue} initialFocus />
                </Popover.Content>
              </Popover.Root>
              <Field.FieldDescription>{f.everyAnchorHint}</Field.FieldDescription>
            </Field.Field>
            <Field.Field>
              <Field.FieldLabel for="na-anchor-time">{f.time}</Field.FieldLabel>
              <Input id="na-anchor-time" type="time" bind:value={draft.everyAnchorTime} class="appearance-none [&::-webkit-calendar-picker-indicator]:hidden [&::-webkit-calendar-picker-indicator]:appearance-none" />
            </Field.Field>
          </div>
        {/if}
      </Field.Field>

      <!-- 活性窗口：Date Picker Range（按天） -->
      <Field.Field>
        <Field.FieldLabel>{f.window}</Field.FieldLabel>
        <div class="flex items-center gap-2">
          <Popover.Root>
            <Popover.Trigger>
              {#snippet child({ props })}
                <Button {...props} variant="outline" class="justify-start font-normal">
                  <CalendarIcon data-icon="inline-start" />
                  {#if windowValue?.start}
                    {df.format(windowValue.start.toDate(getLocalTimeZone()))}{#if windowValue.end} – {df.format(windowValue.end.toDate(getLocalTimeZone()))}{/if}
                  {:else}
                    {f.windowPick}
                  {/if}
                </Button>
              {/snippet}
            </Popover.Trigger>
            <Popover.Content class="w-auto p-0" align="start">
              <RangeCalendar bind:value={windowValue} />
              <div class="border-t p-2">
                <Button variant="ghost" size="sm" onclick={() => (windowValue = undefined)}>{f.windowClear}</Button>
              </div>
            </Popover.Content>
          </Popover.Root>
        </div>
        <Field.FieldDescription>{f.windowHint}</Field.FieldDescription>
      </Field.Field>

      <!-- 建好就启用 -->
      <Field.Field>
        <div class="flex items-center gap-2">
          <Switch id="na-enabled" checked={draft.enabled} onCheckedChange={(v) => (draft.enabled = v)} />
          <Label for="na-enabled">{f.enabled}</Label>
        </div>
        <Field.FieldDescription>{f.enabledHint}</Field.FieldDescription>
      </Field.Field>

      {#if error}
        <div class="bg-destructive/5 text-destructive rounded-md border p-2 text-sm" role="alert" data-testid="schedule-new-error">{error}</div>
      {/if}
    </Field.FieldGroup>

    <Dialog.Footer>
      <Button variant="outline" onclick={onClose} data-testid="schedule-new-cancel">{f.cancel}</Button>
      <Button disabled={creating} onclick={submit} data-testid="schedule-new-submit">
        {creating ? f.creating : f.create}
      </Button>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>
