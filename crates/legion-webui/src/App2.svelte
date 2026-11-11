<script lang="ts">
  /**
   * ⭐ App2 —— legion 主界面的**空骨架**（2026-11-11，按 shadcn `sidebar-07` 搭）
   *
   * ## 这个文件是什么
   *
   * 一个**没有业务逻辑**的三栏骨架。数据全是假的（左栏 6 项导航 + 3 个伙伴），
   * 中间和右边是两个占位块。
   *
   * 目的：先看**形状**对不对，再往里填肉。
   *
   * 煊定的工作流：
   *   > 做一个 <panel>2.svelte 骨架，在这里面先弄好，慢慢填肉，
   *   > 等都 ok 了就转正，干掉原版。
   *
   * ## 跟原版的区别（三处，都是煊拍的）
   *
   * ### ① rail 折叠用官方的
   *
   * 原版 `Sidebar.svelte` 手搓 462 行 scoped CSS 管 rail 模式，煊：
   *   > 我们的是手搓的……其实效果很垃圾。
   *
   * 官方 `collapsible="icon"` 自带：折叠动画、cookie 持久化（7 天）、
   * `Cmd/Ctrl+B` 快捷键、折叠时 tooltip 显示文字、拖拽把手。
   * ⚠️ `Sidebar.MenuButton` 已经内置 Tooltip，**不用自己传**。
   *
   * ### ② 内容区用浮起卡片（`variant="inset"`）
   *
   *   > 浮卡片，老样式没有层次感。这部分我们对齐 shadcn。
   *
   * `variant="inset"` 会让 `Sidebar.Inset` 得到 `m-2 rounded-xl shadow-sm`，
   * 整个内容区浮在 `--sidebar` 底色上 —— 这就是「层次感」的来源。
   *
   * ### ③ 宽度用 shadcn 默认（16rem / 3rem）
   *
   *   > 空骨架以 shadcn 为准。
   *
   * 展开 256px、折叠 48px。原版是 236 / 56（手调过的），这里**不覆盖**。
   *
   * ## ⚠️ 三栏怎么塞进「两栏」的壳
   *
   * `sidebar-07` 是**两栏**（侧栏 + 内容区）。legion 是**三栏**。
   * 官方的 `Sidebar.Inset` 里只有一栏的位置，所以中间那层
   * `flex flex-1 min-h-0` 是我们自己补的 —— 聊天栏（flex-1）+ 工作台栏（固定宽）。
   *
   * ## 🗑️ 归宿
   *
   * 骨架验收通过 → 一栏一栏搬真的 `ChatPane` / `WorkbenchPane` 进来 →
   * 全搬完、闸门绿 → 改名成 `App.svelte`，删掉原版。
   */
  import * as Sidebar from "$lib/components/ui/sidebar/index.js";
  import * as Breadcrumb from "$lib/components/ui/breadcrumb/index.js";
  import * as Collapsible from "$lib/components/ui/collapsible/index.js";
  import * as Avatar from "$lib/components/ui/avatar/index.js";
  import * as DropdownMenu from "$lib/components/ui/dropdown-menu/index.js";
  import { Separator } from "$lib/components/ui/separator/index.js";
  import {
    SquareTerminal, CalendarDays, Library, Clock, Plug, Sparkles,
    GalleryVerticalEnd, ChevronsUpDown, ChevronRight, Plus,
    Check, ChevronsUpDown as ChevronsUpDownIcon, Settings, LogOut,
  } from "@lucide/svelte";

  /* ════════ 假数据（骨架用，不含任何业务）════════ */

  /** 左栏上部：功能导航。`items` 非空 = 可折叠展开 */
  const navMain = [
    {
      title: "我的待办",
      icon: SquareTerminal,
      isActive: true,
      items: [{ title: "今天" }, { title: "本周" }, { title: "已归档" }],
    },
    {
      title: "我的日程",
      icon: CalendarDays,
      items: [{ title: "日视图" }, { title: "周视图" }],
    },
    { title: "资料库", icon: Library, items: [] },
    { title: "定时任务", icon: Clock, items: [] },
    { title: "MCP", icon: Plug, items: [] },
    { title: "Skills", icon: Sparkles, items: [] },
  ];

  /** 左栏中部：伙伴列表 */
  const partners = [
    { name: "阿呆", desc: "前端 / 架构 —", avatar: "阿" },
    { name: "er", desc: "后端 —", avatar: "e" },
    { name: "小月", desc: "设计 —", avatar: "小" },
  ];

  /** 左栏底部：当前账户 */
  const user = { name: "煊", email: "mima0000@…", avatar: "煊" };

  /** 顶部团队切换（骨架里只有一个） */
  const teams = [{ name: "legion", plan: "Local", logo: GalleryVerticalEnd }];

  let activeTeam = $state(teams[0]);
  let activePartner = $state(partners[0]);
</script>

<!--
  ⚠️ 不加 `bind:open` —— 完全用官方默认逻辑（cookie 持久化 + Cmd/Ctrl+B）。
     将来要接回 legion 的 layout store 时，在这里 `bind:open={rail}` 就行。
-->
<Sidebar.Provider>
  <!-- ════════════ 左栏 ════════════ -->
  <Sidebar.Root collapsible="icon" variant="inset">
    <Sidebar.Header>
      <!-- 团队切换（sidebar-07 的 TeamSwitcher） -->
      <Sidebar.Menu>
        <Sidebar.MenuItem>
          <DropdownMenu.Root>
            <DropdownMenu.Trigger>
              {#snippet child({ props })}
                <Sidebar.MenuButton
                  {...props}
                  size="lg"
                  class="data-[state=open]:bg-sidebar-accent data-[state=open]:text-sidebar-accent-foreground"
                >
                  <div class="bg-sidebar-primary text-sidebar-primary-foreground flex aspect-square size-8 items-center justify-center rounded-lg">
                    <activeTeam.logo class="size-4" />
                  </div>
                  <div class="grid flex-1 text-start text-sm leading-tight">
                    <span class="truncate font-medium">{activeTeam.name}</span>
                    <span class="truncate text-xs">{activeTeam.plan}</span>
                  </div>
                  <ChevronsUpDown class="ms-auto" />
                </Sidebar.MenuButton>
              {/snippet}
            </DropdownMenu.Trigger>
            <DropdownMenu.Content class="w-(--bits-dropdown-menu-anchor-width) min-w-56 rounded-lg" align="start" sideOffset={4}>
              <DropdownMenu.Label class="text-muted-foreground text-xs">工作区</DropdownMenu.Label>
              {#each teams as team (team.name)}
                <DropdownMenu.Item onSelect={() => (activeTeam = team)} class="gap-2 p-2">
                  <div class="flex size-6 items-center justify-center rounded-md border">
                    <team.logo class="size-3.5 shrink-0" />
                  </div>
                  {team.name}
                </DropdownMenu.Item>
              {/each}
              <DropdownMenu.Separator />
              <DropdownMenu.Item class="gap-2 p-2">
                <div class="flex size-6 items-center justify-center rounded-md border bg-transparent">
                  <Plus class="size-4" />
                </div>
                <div class="text-muted-foreground font-medium">新建工作区</div>
              </DropdownMenu.Item>
            </DropdownMenu.Content>
          </DropdownMenu.Root>
        </Sidebar.MenuItem>
      </Sidebar.Menu>
    </Sidebar.Header>

    <Sidebar.Content>
      <!-- 功能导航（可折叠项 + 无子项项混排） -->
      <Sidebar.Group>
        <Sidebar.GroupLabel>平台</Sidebar.GroupLabel>
        <Sidebar.Menu>
          {#each navMain as item (item.title)}
            {#if item.items.length > 0}
              <Collapsible.Root open={item.isActive} class="group/collapsible">
                {#snippet child({ props })}
                  <Sidebar.MenuItem {...props}>
                    <Collapsible.Trigger>
                      {#snippet child({ props })}
                        <Sidebar.MenuButton {...props} tooltipContent={item.title}>
                          <item.icon />
                          <span>{item.title}</span>
                          <ChevronRight class="ms-auto transition-transform duration-200 group-data-[state=open]/collapsible:rotate-90" />
                        </Sidebar.MenuButton>
                      {/snippet}
                    </Collapsible.Trigger>
                    <Collapsible.Content>
                      <Sidebar.MenuSub>
                        {#each item.items as sub (sub.title)}
                          <Sidebar.MenuSubItem>
                            <Sidebar.MenuSubButton>
                              <span>{sub.title}</span>
                            </Sidebar.MenuSubButton>
                          </Sidebar.MenuSubItem>
                        {/each}
                      </Sidebar.MenuSub>
                    </Collapsible.Content>
                  </Sidebar.MenuItem>
                {/snippet}
              </Collapsible.Root>
            {:else}
              <Sidebar.MenuItem>
                <Sidebar.MenuButton tooltipContent={item.title}>
                  <item.icon />
                  <span>{item.title}</span>
                </Sidebar.MenuButton>
              </Sidebar.MenuItem>
            {/if}
          {/each}
        </Sidebar.Menu>
      </Sidebar.Group>

      <!-- 伙伴列表 -->
      <Sidebar.Group>
        <Sidebar.GroupLabel>伙伴</Sidebar.GroupLabel>
        <Sidebar.GroupAction title="新建伙伴">
          <Plus />
        </Sidebar.GroupAction>
        <Sidebar.GroupContent>
          <Sidebar.Menu>
            {#each partners as p (p.name)}
              <Sidebar.MenuItem>
                <Sidebar.MenuButton
                  isActive={activePartner.name === p.name}
                  onclick={() => (activePartner = p)}
                  tooltipContent={p.name}
                  class="h-auto gap-2.5 py-1.5"
                >
                  <!--
                    ⚠️ Avatar 不带 `rounded-*`，也不带固定 `size-*` 之外的类。
                    折叠态（`collapsible=icon`）MenuButton 会变成 `size-8 p-2`，
                    里面塞一个 24px 的元素居中；给了 `rounded-md` 会让它跟按钮
                    的圆角打架，看着「没居中」。

                    2026-11-11：24px → **32px**（炸要求大一点），
                    跟底部账户头像（`size-8`）对齐。
                    `size-8` 在折叠态（按钮内宽 16px）会被挤，所以外面给
                    `shrink-0` 保证不被压缩。
                  -->
                  <Avatar.Root class="size-8 shrink-0">
                    <Avatar.Fallback class="text-xs">{p.avatar}</Avatar.Fallback>
                  </Avatar.Root>
                  <!-- 名字 + 描述两行（煊给的参考样式：左边 Avatar，右边 name / description） -->
                  <div class="grid min-w-0 flex-1 gap-0.5 text-start leading-tight">
                    <span class="truncate text-sm">{p.name}</span>
                    <span class="text-muted-foreground truncate text-xs">{p.desc}</span>
                  </div>
                </Sidebar.MenuButton>
              </Sidebar.MenuItem>
            {/each}
          </Sidebar.Menu>
        </Sidebar.GroupContent>
      </Sidebar.Group>
    </Sidebar.Content>

    <!-- 底部：账户 -->
    <Sidebar.Footer>
      <Sidebar.Menu>
        <Sidebar.MenuItem>
          <DropdownMenu.Root>
            <DropdownMenu.Trigger>
              {#snippet child({ props })}
                <Sidebar.MenuButton
                  {...props}
                  size="lg"
                  class="data-[state=open]:bg-sidebar-accent data-[state=open]:text-sidebar-accent-foreground"
                >
                  <Avatar.Root class="size-8 shrink-0 rounded-lg">
                    <Avatar.Fallback class="rounded-lg">{user.avatar}</Avatar.Fallback>
                  </Avatar.Root>
                  <div class="grid flex-1 text-start leading-tight">
                    <span class="truncate text-sm font-medium">{user.name}</span>
                    <span class="text-muted-foreground truncate text-xs">{user.email}</span>
                  </div>
                  <ChevronsUpDownIcon class="ms-auto size-4" />
                </Sidebar.MenuButton>
              {/snippet}
            </DropdownMenu.Trigger>
            <DropdownMenu.Content class="w-(--bits-dropdown-menu-anchor-width) min-w-56 rounded-lg" side="right" align="end" sideOffset={4}>
              <DropdownMenu.Label class="p-0 font-normal">
                <div class="flex items-center gap-2 px-1 py-1.5 text-start text-sm">
                  <Avatar.Root class="size-8 rounded-lg">
                    <Avatar.Fallback class="rounded-lg">{user.avatar}</Avatar.Fallback>
                  </Avatar.Root>
                  <div class="grid flex-1 text-start text-sm leading-tight">
                    <span class="truncate font-medium">{user.name}</span>
                    <span class="truncate text-xs">{user.email}</span>
                  </div>
                </div>
              </DropdownMenu.Label>
              <DropdownMenu.Separator />
              <DropdownMenu.Group>
                <DropdownMenu.Item><Settings />设置</DropdownMenu.Item>
              </DropdownMenu.Group>
              <DropdownMenu.Separator />
              <DropdownMenu.Item><LogOut />退出登录</DropdownMenu.Item>
            </DropdownMenu.Content>
          </DropdownMenu.Root>
        </Sidebar.MenuItem>
      </Sidebar.Menu>
    </Sidebar.Footer>

    <Sidebar.Rail />
  </Sidebar.Root>

  <!-- ════════════ 右侧：内容区 ════════════ -->
  <Sidebar.Inset>
    <header class="flex h-16 shrink-0 items-center gap-2 transition-[width,height] ease-linear group-has-data-[collapsible=icon]/sidebar-wrapper:h-12">
      <div class="flex items-center gap-2 px-4">
        <Sidebar.Trigger class="-ms-1" />
        <Separator orientation="vertical" class="me-2 data-vertical:h-4 data-vertical:self-auto" />
        <Breadcrumb.Root>
          <Breadcrumb.List>
            <Breadcrumb.Item class="hidden md:block">
              <Breadcrumb.Link href="##">{activePartner.name}</Breadcrumb.Link>
            </Breadcrumb.Item>
            <Breadcrumb.Separator class="hidden md:block" />
            <Breadcrumb.Item>
              <Breadcrumb.Page>搭好了，四栏：图标栏</Breadcrumb.Page>
            </Breadcrumb.Item>
          </Breadcrumb.List>
        </Breadcrumb.Root>
      </div>
    </header>

    <!--
      ⭐ **三栏的中间层 —— 官方没有，我们自己补**

      `Sidebar.Inset` 里只有「一栏」的位置。legion 要两栏：
      聊天（`flex-1`，跟着窗口伸缩）+ 工作台（固定宽，将来可拖）。
    -->
    <div class="flex min-h-0 flex-1 gap-2 p-2 pt-0">
      <!-- 聊天栏占位 -->
      <div class="bg-card flex min-w-0 flex-1 flex-col rounded-xl border">
        <div class="flex h-11 shrink-0 items-center border-b px-4">
          <span class="text-sm font-medium">{activePartner.name}</span>
        </div>
        <div class="text-muted-foreground flex flex-1 items-center justify-center text-sm">
          ChatPane 占位
        </div>
        <div class="shrink-0 border-t p-3">
          <div class="bg-muted/50 text-muted-foreground flex h-16 items-center rounded-lg px-3 text-xs">
            输入框占位
          </div>
        </div>
      </div>

      <!-- 工作台栏占位（固定 620px，对应原版 --w-workbench） -->
      <div class="bg-card hidden w-[620px] shrink-0 flex-col rounded-xl border lg:flex">
        <div class="flex h-11 shrink-0 items-center gap-2 border-b px-3">
          <span class="text-sm font-medium">工作台</span>
        </div>
        <div class="text-muted-foreground flex flex-1 items-center justify-center text-sm">
          WorkbenchPane 占位
        </div>
      </div>
    </div>
  </Sidebar.Inset>
</Sidebar.Provider>
