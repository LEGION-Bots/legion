<script lang="ts">
  /**
   * ⭐ 待办条目的**右键菜单内容** —— 待办页（列表行 + 看板卡片）和部门白板右栏
   *    （`board/BoardTodoPane.svelte`）**共用这一份**。
   *
   * ## 为什么抽成一个组件（2026-12-28，煊）
   *
   * 煊：「待办 指派的时候 通知agent 是待办那边的行为。部门白板的 待办 我觉得要对齐行为。
   *      不然用户习惯会很割裂。」
   *
   * 白板右栏原来只有「点行 → 开抽屉 → 选归属」，没有待办页那一右键；
   * 各写一份菜单必然漂（今天是「派给」列少一个人，明天是「移动到」漏了未分组）。
   * ⇒ 菜单内容只留这一个入口：宿主只负责包 `ContextMenu.Root` + `Trigger`。
   *
   * ⚠️ 「指派会通知 agent」不是这里做的事 —— 走的是跟待办页**同一条**管线：
   *    `todoStore.patchItem` → `updateTodoItem` → `todo_notify::notify`（总开关在那边判）。
   *    两边共用这个组件，就是为了不出现「两个入口两种行为」。
   *
   * ## 为什么是 `RadioGroup` 而不是一排普通 `Item`
   *
   * 一条待办的归属列表是**单选**（`item.list_id` 一个字段），而且用户打开菜单
   * 最想知道的是『它现在到底在哪』—— `RadioItem` 自带勾选位（当前那个打勾），
   * 读屏软件也能念出「选中」语义。一排普通 Item 得自己画勾、自己维护"谁算选中"。
   *
   * ## ⚠️ `value` 不能 `bind:`
   *
   * 这里**不需要也不应该**双向绑定：真相在 `item.listId`（数据库），菜单只是把它读出来。
   * 因此用受控 `value` + `onValueChange`：选一下就 `patchItem`，刷完新数据
   * `item.listId` 变了、菜单里的勾自动跟着走。
   *
   * ## ⚠️ 空串 = 「无列表」这一项的值
   *
   * `patchItem` 的契约是空串=清空。所以这一项 `value=""`，
   * 回调里 `v === ""` 就翻成 `null` 再传给 `moveItemTo`。
   */
  import * as ContextMenu from "$lib/components/ui/context-menu/index.js";
  import { getManagers } from "$lib/managers/managers.svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { agentIds } from "./agent-ids.svelte";
  import { todoStore } from "./store.svelte";
  import {
    assigneeCandidates,
    assigneeMenuValue,
    buildTree,
    itemMenuValue,
    listIdFromMenuValue,
    type TodoItem,
  } from "./model";

  let {
    item,
    onError,
  }: {
    item: TodoItem;
    /** 写失败的回调（null = 这次成功了，宿主顺手清掉旧红字）；不传就只留在 console。 */
    onError?: (message: string | null) => void;
  } = $props();

  /**
   * 「移动到 ▸」的候选树。跟待办页左树同一份 `buildTree`（组 → 列表）。
   * 白板宿主里 `todoStore.loadTree()` 也已经拉过（`BoardTodoPane` 的 `$effect`），
   * 所以这里直接读，不再另查一份。
   */
  const tree = $derived(buildTree(todoStore.groups, todoStore.lists));

  /**
   * 「派给」的候选 —— **跟抽屉的「归属」下拉同一份**（`agent-ids.svelte.ts`）。
   *
   * ⚠️ 别在这里再写一段 `getManagers().agents.list()`：两边各拉一次不会报错，
   *    只会某天变成「抽屉里选得到小肆、右键里没有」—— 那种漂移没人查得出来。
   * ⚠️ 传 `todoStore.items` 是历史兜底（老 todo 可能指向已删的 agent），
   *    真源仍是 manager；两者的分工写在 `assigneeCandidates` 的注释里。
   */
  const assignees = $derived(assigneeCandidates(todoStore.items, agentIds.ids));

  /* 拉一次（幂等）—— 抽屉也调同一个，模块级只会真发一次请求。 */
  $effect(() => {
    void agentIds.load();
  });

  const myName = $derived(t().todo.badge.me);
  const labelOf = (id: string) => getManagers().agents.labelOf(id);

  function report(e: unknown) {
    const msg = e instanceof Error ? e.message : String(e);
    if (onError) onError(msg);
    else console.error("[todo] 右键菜单写失败", e);
  }

  /**
   * 右键菜单的「派给」—— 快速 assign，不用开抽屉。
   *
   * ⚠️ 菜单值**原样**当 patch 值用：`""` 在两边都表示「未指派」
   *    （后端契约见 `TodoItemPatch.assignee`），中间不需要转。
   * ⚠️ 已经是这个人 ⇒ 直接返回，不算错误（菜单里那一项本来就带着勾），
   *    跟 `moveItemTo` 同一套判断 —— 不然会白写一次、还把菜单关掉。
   */
  async function assignItem(item: TodoItem, value: string) {
    if ((item.assignee ?? "") === value) return;
    try {
      await todoStore.patchItem(item.id, { assignee: value });
      onError?.(null);
    } catch (e) {
      // ⚠️ 必须看得见：用户点了「派给阿呆」，菜单关了、界面没变，那就是静默失败
      report(e);
    }
  }

  async function moveItemTo(item: TodoItem, listId: string | null) {
    try {
      await todoStore.moveItemToList(item, listId);
      onError?.(null);
    } catch (e) {
      report(e);
    }
  }

  /**
   * ⭐ 把一条 done 待办**移入废纸篓**（v7；右键菜单与抽屉共用这一个入口）。
   *
   * ⚠️ 跟「取消」(`deleteItem` → status 翻 cancelled) 是两件事：这里**不动 status**，
   *    done 还是 done —— 只是从正常视图消失、在废纸篓里能整桶恢复。
   * ⚠️ 为什么只给 done：pending / doing 有自己的「取消」通道（抽屉的 `noteTools`）。
   */
  async function trashItem(item: TodoItem) {
    try {
      await todoStore.trashItem(item.id);
      onError?.(null);
    } catch (e) {
      report(e);
    }
  }
</script>

<ContextMenu.Content>
  <ContextMenu.Sub>
    <ContextMenu.SubTrigger>{t().todo.actions.moveTo}</ContextMenu.SubTrigger>
    <ContextMenu.SubContent>
      <ContextMenu.RadioGroup
        value={itemMenuValue(item.listId)}
        onValueChange={(v) => void moveItemTo(item, listIdFromMenuValue(v))}
      >
        {#each tree.groups as entry (entry.group.id)}
          {#if entry.lists.length > 0}
            <ContextMenu.Group>
              <ContextMenu.GroupHeading>{entry.group.name}</ContextMenu.GroupHeading>
              {#each entry.lists as l (l.id)}
                <!-- ⚠️ `closeOnSelect`：选完就关 —— 移动已经生效、条目很可能已经
                     从当前视图消失，菜单还开着只会让人以为没点上 -->
                <ContextMenu.RadioItem value={l.id} closeOnSelect>{l.name}</ContextMenu.RadioItem>
              {/each}
            </ContextMenu.Group>
          {/if}
        {/each}
        {#if tree.ungrouped.length > 0}
          <ContextMenu.Group>
            <ContextMenu.GroupHeading>{t().todo.sections.ungrouped}</ContextMenu.GroupHeading>
            {#each tree.ungrouped as l (l.id)}
              <ContextMenu.RadioItem value={l.id} closeOnSelect>{l.name}</ContextMenu.RadioItem>
            {/each}
          </ContextMenu.Group>
        {/if}
        <ContextMenu.Separator />
        <ContextMenu.RadioItem value="" closeOnSelect>
          {t().todo.actions.moveToNone}
        </ContextMenu.RadioItem>
      </ContextMenu.RadioGroup>
    </ContextMenu.SubContent>
  </ContextMenu.Sub>

  <!--
    ⭐ **派给 ▸**（煊 2026-12-07 派单：「todo item 右键菜单加入 assign,
       让用户可以快速 assign 给别人」）。

    ⚠️ 用 `RadioGroup` 而不是普通 item：跟「移动到」一样，菜单打开时就该看见
       **现在派给谁**（带勾）。普通 item 只能表达「点它会怎样」。
    ⚠️ 候选来自 `assignees` —— 跟抽屉的「归属」下拉**同一份**。
       各写一套不会报错，只会某天变成「抽屉里选得到、右键里没有」。
    ⚠️ `value=""` = 未指派：`assigneeMenuValue` 把 `null` 归成空串，
       而空串喂给 `patchItem` 正好就是「清空」—— 两边同形，不用转。
  -->
  <ContextMenu.Sub>
    <ContextMenu.SubTrigger>{t().todo.actions.assignTo}</ContextMenu.SubTrigger>
    <ContextMenu.SubContent>
      <ContextMenu.RadioGroup
        value={assigneeMenuValue(item.assignee)}
        onValueChange={(v) => void assignItem(item, v)}
      >
        <ContextMenu.RadioItem value="" closeOnSelect>
          {t().todo.actions.assignNone}
        </ContextMenu.RadioItem>
        <ContextMenu.RadioItem value="user" closeOnSelect>
          {`@${myName}`}
        </ContextMenu.RadioItem>
        {#each assignees as name (name)}
          <ContextMenu.RadioItem value={`agent:${name}`} closeOnSelect>
            {`@${labelOf(name)}`}
          </ContextMenu.RadioItem>
        {/each}
      </ContextMenu.RadioGroup>
    </ContextMenu.SubContent>
  </ContextMenu.Sub>

  <!--
    ⭐ **移入废纸篓**（v7）—— 只给 done 条目。

    ⚠️ 跟「取消」是两件事：`cancelled` 是「不做了」、还在「已取消」组里看得见；
       `trashedAt` 是「扔掉了」，从正常视图消失、在废纸篓里整桶恢复。
    ⚠️ pending / doing 不给这一项：它们有自己的「取消」（抽屉的 `noteTools`）。
  -->
  {#if item.status === "done"}
    <ContextMenu.Separator />
    <ContextMenu.Item onSelect={() => void trashItem(item)}>
      {t().todo.actions.trashItem}
    </ContextMenu.Item>
  {/if}
</ContextMenu.Content>
