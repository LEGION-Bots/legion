<script lang="ts">
  /**
   * 设置面板 —— **只负责骨架**（2026-11-11 重构，#386）。
   *
   * ## 骨架 = Dialog 壳 + 左栏导航 + 一个分发
   *
   * 内容全部搬到 `$lib/components/settings/*Section.svelte`。
   *
   * 煊的话（这次重构的起因）：
   *   > settings 这个分支我们只解决骨架。本来 settings 的骨架可以直接抄，
   *   > 然后把里面的 panel 内容全抽出去，这样就不会被碍着。
   *
   * 抽出前这个文件 1309 行（含 783 行 scoped CSS），改骨架时总被内容挡着。
   *
   * ## 形态：覆盖层（v7 定稿，煊拍）
   *
   * 不占主区域 —— 主区域切走会让用户「不知道跑哪去了」；
   * 覆盖层盖在上面、关掉还在原处。Esc / 点遮罩 / 点 ✕ 都能关。
   *
   * ## 本组件是**纯渲染**（AGENTS.md §2.3）
   *
   * 状态都在各自的 store 里（theme / enterAnim / submitMode / account），
   * 这里只读、只分发。
   */
  import { t } from "$lib/i18n/index.svelte";
  import type { McpServerView } from "$lib/ipc/contract";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import * as Sidebar from "$lib/components/ui/sidebar/index.js";
  import * as Breadcrumb from "$lib/components/ui/breadcrumb/index.js";

  // 四个内容 section（2026-11-11 抽出去）
  import AccountSection from "$lib/components/settings/AccountSection.svelte";
  import AppearanceSection from "$lib/components/settings/AppearanceSection.svelte";
  import ShortcutSection from "$lib/components/settings/ShortcutSection.svelte";
  import ToolsSection from "$lib/components/settings/ToolsSection.svelte";
  import PartnersSection from "$lib/components/settings/PartnersSection.svelte";
  import GeneralSection from "$lib/components/settings/GeneralSection.svelte";
  import ProvidersSection from "$lib/components/settings/ProvidersSection.svelte";
  import AboutSection from "$lib/components/settings/AboutSection.svelte";
  import FeedbackSection from "$lib/components/settings/FeedbackSection.svelte";
  import LicensesSection from "$lib/components/settings/LicensesSection.svelte";
  import WebhookSection from "$lib/components/settings/WebhookSection.svelte";
  /* ⭐ 授信名单（#1283）—— 见过的地址 + 打标（只标不拦） */
  import ContactsSection from "$lib/components/settings/ContactsSection.svelte";

  import {
    User as IconAccount,
    Users as IconPartners,
    Palette as IconAppearance,
    /* ⭐ 模型供应商（#614）—— `Server` 是「一台上游机器」那个意象，
       跟这个 section 「接一个网关」对得上。 */
    Server as IconProviders,
    Keyboard as IconShortcut,
    Wrench as IconTools,
    /* ⭐ 通用（#155）—— `SlidersHorizontal` 是「滑杆」，而这一节里
       唯一的一项是**阈值档位**，意象正好对上。 */
    SlidersHorizontal as IconGeneral,
    /* ⭐ 关于（About）—— `Info` 是「信息/说明」的通用意象，贴纯展示的 About。 */
    Info as IconAbout,
    /* ⭐ 反馈（#1234 / #1557）—— `MessageSquare` 是「说句话」的意象。 */
    MessageSquare as IconFeedback,
    /* ⭐ 开源许可（#1587）—— `Scale` 是天平，法律/许可那个意象。 */
    Scale as IconLicenses,
    /* ⭐ webhook 接收端点（#1534）—— `Webhook` 就是那个意象。 */
    Webhook as IconWebhook,
    /* ⭐ 授信名单（#1283）—— `Contact` 是「联系人」那个意象；
       它比 `Users`（伙伴）多一层「这人我认得」的意思。 */
    Contact as IconContacts,
  } from "@lucide/svelte";

  /**
   * 设置里有哪几节（**类型即清单** —— 加一节 TS 会强制 `NAV_ITEMS` 那处认它）。
   *
   * ⚠️ 顺序不在这里定：nav 的顺序看 `NAV_ITEMS`（账户在最上，煊 10-18 拍）。
   */
  type SettingsSection =
    | "account"
    | "partners"
    /* ⭐ 授信名单（#1283）—— 「楼外的人」。放伙伴之后：伙伴是楼里的人，这张单是楼外的人。 */
    | "contacts"
    | "appearance"
    | "providers"
    | "shortcut"
    | "tools"
    /* ⭐ 通用（#155）—— 「没有更好归属且影响全局」那些，第一个住民是
       在场感知阈值。⚠️ 往里加东西前先问：有没有更该去的地方？ */
    | "general"
    /* ⭐ 关于（煊 2026-12-12）—— 放最末，纯展示。 */
    | "about"
    /* ⭐ 反馈（#1234 / #1557）—— 一个表单 → `POST /api/v0/feedback`。 */
    | "feedback"
    /* ⭐ 开源许可（#1587）—— 放最末：关于之后，同属「关于这个应用」的纯展示。 */
    | "licenses"
    /* ⭐ webhook 接收端点（#1534）—— 外部系统（Gitea / CI）推事件进来的入口。 */
    | "webhook";

  /**
   * ⭐ 导航清单 —— **平铺一列，不分分组**（煊 2026-11-11 拍）。
   *
   * 原来分 Account / Interface / Platform 三组，每组带一个 `GroupLabel`。
   * 实测：分组标签每组白拿 48px（h-8 + Group 的 p-2 上下），三组 = 96px 空白，
   * 而全部导航项只有 5 个。官方那个 settings-dialog demo 也没有分组标签。
   *
   * ⚠️ 顺序有讲究（煊 2026-10-18 拍）：**账户在最上** —— 先是我，然后才是界面偏好。
   */
  const NAV_ITEMS: { id: SettingsSection; label: () => string; icon: typeof IconAccount }[] = [
    { id: "account", label: () => t().settings.navAccount, icon: IconAccount },
    { id: "partners", label: () => t().settings.navPartners, icon: IconPartners },
    /* ⭐ 授信名单（#1283）—— 紧跟伙伴：楼里的人 vs 楼外的人。
       ⚠️ 不塞「通用」（那是兜底分类），也不塞伙伴的「通信」tab（那是一伙伴一页，
          这张单整机一份）。 */
    { id: "contacts", label: () => t().settings.navContacts, icon: IconContacts },
    { id: "appearance", label: () => t().settings.navAppearance, icon: IconAppearance },
    /*
     * ⭐ 模型供应商（BYOK）—— #614。
     *
     * ⚠️ 它放在「外观」之后、「快捷键」之前：模型是**能干什么**，快捷键是
     *    **怎么操作**。先有用，再有手法。
     *
     * ⚠️ **release 也显示**（煊 2026-11-20 拍）—— #673 已经把「读取」和
     *    「要不要让用户知道能配」拆开了：读取=功能一律开，可见性=前端这件事。
     */
    { id: "providers", label: () => t().settings.navProviders, icon: IconProviders },
    { id: "shortcut", label: () => t().settings.navShortcut, icon: IconShortcut },
    { id: "tools", label: () => t().settings.navTools, icon: IconTools },
    /*
     * ⚠️ 「通用」放**最末**：它是「兜底分类」，用户不会一进来就找它。
     *    放前面会让「账户在最上」那条（煊 2026-10-18 拍）变得不明显。
     */
    { id: "general", label: () => t().settings.navGeneral, icon: IconGeneral },
    /* ⭐ 反馈（#1234 / #1557）—— 放在「关于」之前：先说话，再看品牌。 */
    { id: "feedback", label: () => t().settings.navFeedback, icon: IconFeedback },
    /* ⭐ 关于（煊 2026-12-12）—— 兜底之后是终点，纯展示。 */
    { id: "about", label: () => t().settings.navAbout, icon: IconAbout },
    /* ⭐ 开源许可（#1587）—— 关于的下一格：随包分发的第三方许可清单，纯展示。 */
    { id: "licenses", label: () => t().settings.navLicenses, icon: IconLicenses },
    /* ⭐ webhook 接收端点（#1534）—— 放在许可之后：它是「接外部」的入口，不是常改的偏好。 */
    { id: "webhook", label: () => t().settings.navWebhook, icon: IconWebhook },
  ];

  /**
   * `section`：**从外部指定打开时落在哪一节**。
   *
   * 为什么需要：同一个面板有多个入口，落点不同（侧栏账户条目 → account、
   * 伙伴列表的 `＋` → partners）。不传就是「面板自己决定」，传了就必须听。
   *
   * ## ⚠️ 默认落点是 **account**（2026-11-17 反转）
   *
   * 历史：2026-10-18 定的是「点设置按钮落在**外观**（大多数时候开设置是想改界面）」。
   * 2026-11-17 反过来了 —— **余额 / 额度是最常看的东西，改界面是低频动作**。
   *
   * ⚠️ 这段注释必须跟着改：不改的话，下一个人读到「该落在外观」，
   * 会把现在的正确行为当**回归**修回去（#617 就是为此提的）。
   */
  let {
    open,
    onClose,
    section,
    wb,
    onOpenMcpSettings,
  }: {
    open: boolean;
    onClose: () => void;
    section?: SettingsSection;
    /**
     * 工作台 store —— ⭐「伙伴」那一节要它，因为**列表的唯一事实源在 store 里**。
     *
     * ⚠️ 不要为了省事让 `PartnersSection` 自己再发一次 `listAgents`：
     *    那样创建完只刷新它自己，**左栏还是旧的**（2026-10-25 实测）。
     */
    wb: ReturnType<typeof import("$lib/workbench/store.svelte").createWorkbenchStore>;
    /**
     * 「设置」→ 打开这条 MCP server 的编辑对话框（#1229 ④）—— 伙伴「通信」tab 里
     * 那几行 MCP 通道的「设置」。`shell` 是 App 的局部实例，这里只穿手。
     */
    onOpenMcpSettings?: (s: McpServerView) => void;
  } = $props();

  /** 现在是哪一栏（纯视图状态）—— 默认 `account`，见上面 `section` 那段 */
  let activeSection = $state<SettingsSection>("account");

  /**
   * 当前节的显示名 —— 给面包屑用。
   *
   * ⚠️ 从 `NAV_ITEMS` 里查，不另写一份映射：两份清单必然漂移
   *    （加了节忘了改这里 ⇒ 面包屑显示上一节的标题）。
   */
  function currentSectionLabel(): string {
    return NAV_ITEMS.find((i) => i.id === activeSection)?.label() ?? "";
  }

  /**
   * ⭐ 外部指定落点 —— **只认 prop，不在面板里另存一份「希望打开的节」**。
   *
   * `section` 一变就跟着跳（点侧栏账户条目 ⇒ 面板已经开着也照样跳过去）。
   * 没传 = 不限（面板自己停在当前节）。
   *
   * ## ⚠️ 为什么要依赖 `open`，而不只是 `section`
   *
   * 这个组件**始终挂载**（`App.svelte` 用 `open` prop 控制显示，没有 `{#if}`）。
   * 只依赖 `section` 的话：用户手动切到「外观」→ 关面板 → 再打开，
   * `section` 的值**没变**（还是 `account`）⇒ effect 不重跑
   * ⇒ 面板**停在外观**，而需求是「每次打开都回账户」。
   *
   * 依赖 `open` 之后：每次 `open` 从 false 变 true 都会重置回落点。
   * 判据：#617「关掉再开 → 还是账户（不要记住上次那一节）」。 **/
  $effect(() => {
    if (open && section) activeSection = section;
  });

  /** Esc 关闭（纯视图行为 —— 什么时候关是界面的事，不是领域的事） */
  function onKey(e: KeyboardEvent) {
    if (e.key === "Escape" && open) onClose();
  }
</script>


<svelte:window onkeydown={onKey} />

<Dialog.Root open={open} onOpenChange={(v) => {
  if (!v) onClose();
}}>
  <Dialog.Content
    class="gap-0 overflow-hidden p-0 sm:max-w-[1120px] md:h-[720px] md:max-h-[720px]"
    trapFocus={false}
    showCloseButton={false}
    data-testid="settings-sheet"
  >
    <!--
      a11y：bits-ui 的 Dialog 要求有 Title/Description，否则屏幕阅读器读出来是匿名对话框。
      视觉上隐藏（`sr-only`）—— 标题已经画在左栏顶部了，不需要再来一遍。
    -->
    <Dialog.Title class="sr-only">{t().settings.title}</Dialog.Title>
    <Dialog.Description class="sr-only">{t().settings.title}</Dialog.Description>

    <!--
      ⭐ `--sidebar-width`：默认 16rem（256px），对设置面板来说太富裕了 ——
         导航项文字最长才 56px（「我的账户」「平台工具」），
         加上图标 16 + gap 8 + 两侧 padding 16 = 96px，剩 144px 全是空白。

         ⇐ 煊 2026-11-12：「Settings 左侧栏 宽度太富裕了 哈哈 给太多了 咱们收点？」

         收到 13rem（208px）：内容还有 112px 余量，够将来的长条目。
         代价：内容区从 864 → 912px，更宽裕（本来就不窄）。

      ⚠️ 官方 sidebar-13 那个 settings dialog 用的就是默认 16rem —— 但它面板宽只 800px，
         256px 侧栏占 32%，比例上是合理的。我们 1120px 下同为 256px 就只占 23%，
         显得空。判据：**侧栏宽度要跟着面板宽度看，不能照搬绝对值。**
    -->
    <Sidebar.Provider class="h-full min-h-0" style="--sidebar-width: 13rem">
      <!--
        ⚠️ `collapsible="none"` —— 设置面板的左栏**不该折叠成图标栏**。
        它不是主界面的侧栏，没有「腾出空间」的需求；折叠反而是负担
        （用户得先展开才能看到分类名）。
      -->
      <!--
        ⚠️ 没有 `border-r`（2026-11-11 煊指出）

        之前我加了个右边框当分隔线，但**那是多余的**：
          · shadcn 的官方 settings-dialog 没有它
          · 侧栏底色（`--sidebar` = oklch(0.985)）本来就比内容区（`--popover` = oklch(1)）暗一档
          · 边框反而让它看起来像「两个独立窗口」而不是「一个面板里的两栏」

        ⇒ 靠底色差分层，不加线。
      -->
      <Sidebar.Root collapsible="none">
        <Sidebar.Header>
          <!--
            ⚠️ 2026-11-12 煊：「左侧栏右上角有个关闭按钮。。。也顺便帮我干掉。。。
               多此一举 模态窗口弄了个关闭按钮」

            拆除的是那个 ✕。理由（也是为什么删得心安）：
              · 它本来就不该存在 —— 这是个**模态对话框**，关掉它有三条路：
                Esc / 点遮罩 / 走完向导自己关。右上角再来一个按钮是第四余。
              · Dialog.Content 的 `showCloseButton={false}` 已经关掉了**官方那个**，
                这个是当年手搓的残留 —— 官方 skeleton 里就没它。
              · 它驻在左栏顶部，跟「设置」标题并排，看着像标题的附属品，
                而不是一个全局动作。

            ⇒ 左栏顶部只剩「设置」两个字，干干净净。
          -->
          <div class="flex items-center gap-2 px-2 py-1">
            <span class="text-sm font-medium">{t().settings.title}</span>
          </div>
        </Sidebar.Header>

        <!--
          ⭐ 平铺，不分分组（2026-11-11 煊拍：「我们不需要分组了，直接平铺」）

          原来分了 Account / Interface / Platform 三组，每组带一个 `GroupLabel`。
          实测那个标签贡献了每组 **48px** 的额外间隔（h-8 + Group 的 p-2 上下），
          三组一共多出 96px 空白 —— 5 个导航项而已，看着很散。

          官方那个 demo 也**没有分组标签**（12 项一条紧凑的列），所以它是紧的。

          ⇒ 去掉 Group / GroupLabel / GroupContent 三层，只留一个 `Sidebar.Menu`。
             侧栏矮了 96px，5 项首尾相接 + menu 的 `gap-1`（4px）。

          ⚠️ 导航清单仍是 **8 个项平铺**，不是删项 —— `NAV_GROUPS` 现在叫 `NAV_ITEMS`。
        -->
        <!--
          ⚠️ 2026-11-11 加回 Group / GroupContent（跟官方 sidebar-13 结构一致）

          ## 我上一版的误读

          煊说「不需要分组了，直接平铺」时，我把 `Sidebar.Group` 当成分组一起删了。
          **那是错的** —— 「分组」指的是 `GroupLabel`（那个小标题），
          `Group` 只是「一组的内边距盒」（`p-2`）。

          删掉之后菜单项左右贴着侧栏边缘，官方那个 8px 边距没了。

          ## ⚠️ 顶部那 8px 不能砍（`py-0` → `pb-0`，2026-11-16 修）

          `Group` 默认 `p-2` = 上下左右各 8px。我当初把上下都砍成 `py-0`，
          图的是「内容区顶部别多 8px、跟 Header 之间别断档」。
          **那是个 bug**（煊截图：「第一个按钮上半部分被截断了」）。

          ```
          Content = overflow-auto（滚动容器）
          Group py-0 ⇒ 第一个 MenuButton 的 top == Content 的 top
          MenuButton 有 focus-visible:ring-2（环画在**盒子外侧** 2px）
          ⇒ 环的上半边落在滚动容器边界外 ⇒ 被裁掉
          ```

          实测（750×485，探针页量 + 扫像素）：

          | 边 | 环像素 | 结论 |
          |---|---|---|
          | 左 x=6,7 | (82,82,82) | 有 |
          | 下 y=136,137 | (82,82,82) | 有 |
          | 上 y=101~103 | (23,23,23) = 底色 | **被裁** |

          `getBoundingClientRect` 也印证：Content.top = 103.5，按钮.top = 103.5，
          **间距 0** —— 环没有落脚的地方。

          这和右边内容区那个「第一个 card 的 ring 上半边被裁」是**同一个坑**
          （见下面 `p-4` 那段）。我当时只修了右边一栏，忘了左边这一栏。

          ⚠️ 修法选「补回 8px」而不是 `focus-visible:ring-inset`：
             后者是靠把环画进盒子内来绕开裁剪，环会压住图标一侧、两种状态
             视觉重量不一样；而且条目多到要滚动时，滚到顶的那个还是会贴边。
             补 padding 是让**容器**别贴着画，治本。

          ⚠️ 官方 sidebar-13 的 `SidebarGroup` **就是默认 `p-2`**（没写 `py-0`）。
             之前注释里引的 `sidebar-12` 是另一个例子，套错了。

          ## 一层都不能少

          | 容器 | 管什么 |
          |---|---|
          | `Content` | 滚动 |
          | `Group` | 内边距（p-2，这里只砍底部 `pb-0`） |
          | `GroupContent` | 语义包装，无间距 |
          | `Menu` | 列表（gap-0） |
        -->
        <Sidebar.Content>
          <Sidebar.Group class="pb-0">
            <Sidebar.GroupContent>
              <Sidebar.Menu>
                {#each NAV_ITEMS as item (item.id)}
                  <Sidebar.MenuItem>
                    <Sidebar.MenuButton
                      isActive={activeSection === item.id}
                      onclick={() => (activeSection = item.id)}
                      data-testid="nav-{item.id}"
                    >
                      <item.icon />
                      <span>{item.label()}</span>
                    </Sidebar.MenuButton>
                  </Sidebar.MenuItem>
                {/each}
              </Sidebar.Menu>
            </Sidebar.GroupContent>
          </Sidebar.Group>
        </Sidebar.Content>
      </Sidebar.Root>

        <main class="flex min-w-0 flex-1 flex-col overflow-hidden" data-testid="settings-main">
          <!--
            ⭐ 面包屑 header（2026-11-11，对齐 shadcn 的 settings-dialog）

            官方 demo 的右侧顶部是一条 `h-16` 的 header，放 `Settings > 当前节`。
            我们没有它的时候，内容直接从 h2 开始 —— 视觉上「贴顶」，跟官方的
            呼吸感差一大截。这是对比截图里最明显的一处。

            ⚠️ 面包屑只是**位置指示**，不是导航（设置面板只有一层），
               所以第一段 "Settings" 没有链接（`aria-current` 之外不带 href）。
          -->
          <!--
            ⚠️ 没有 `border-b`（煊 2026-11-11 指出）

            我之前给 header 加了条下边框当分隔线，但**官方没有**。
            侧栏和内容区靠底色差分界，header 和内容区之间靠留白和字号区分 ——
            再加一条线就是三处分隔手段叠在一起，反而脏。

            ⚠️ 里面那层 `px-4` 也是照官方：header 撑满宽度，
               内容用 padding 缩进，而不是给 header 自己加 padding。
          -->
          <header class="flex h-14 shrink-0 items-center">
            <div class="flex items-center gap-2 px-4">
              <Breadcrumb.Root>
                <Breadcrumb.List>
                  <Breadcrumb.Item>
                    <Breadcrumb.Page class="text-muted-foreground font-normal">
                      {t().settings.title}
                    </Breadcrumb.Page>
                  </Breadcrumb.Item>
                  <Breadcrumb.Separator />
                  <Breadcrumb.Item>
                    <Breadcrumb.Page>{currentSectionLabel()}</Breadcrumb.Page>
                  </Breadcrumb.Item>
                </Breadcrumb.List>
              </Breadcrumb.Root>
            </div>
          </header>

          <!--
            ⭐ 内容区是**一个 flex 容器**，每个 Section 组件坐进去，靠 `gap-4` 自动排。

            （煊 2026-11-11：「这块似乎是每个 setting section 都单独一个组件塞进去，
             然后自动排。而不是一个大 svelte 全往里写。」）

            这正是官方 sidebar-13 的写法：
              `flex flex-1 flex-col gap-4 overflow-y-auto p-4 pt-0`

            ⚠️ **`pt-0` 是错误的，2026-11-12 改成 `pt-4`**

            当年写 `pt-0` 的理由是「header 自己 h-14 已经给了上方空间」——
            **那是视觉错觉**：header 里的面包屑垂直居中，看着上面有空白；
            但**容器边界就是贴着内容的**。

            后果（煊 2026-11-12 指出，并截图圈出来）：
            第一个 card 的 1px ring 画在容器 top = 0 处，
            被 `overflow-y-auto` 裁掉了上半边 ⇒ 「第一个 card 的上边框不见了」。
            实测：滚动容器 top=146，第一个 card top=146 —— 完全重合。

            ⇒ `p-4`（16px）给足呼吸，ring 不再被裁。

            ⚠️ `p-4`（16px）比原来的 `p-6`（24px）紧 —— 官方就是 16px。
               内容密的时候 16px 更合适，24px 会让长页面显得空。
          -->
          <div class="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto p-4">
          {#if activeSection === "partners"}
            <PartnersSection {wb} {onOpenMcpSettings} />
          {:else if activeSection === "contacts"}
            <ContactsSection />
          {:else if activeSection === "account"}
            <AccountSection />
          {:else if activeSection === "appearance"}
            <AppearanceSection />
          {:else if activeSection === "providers"}
            <ProvidersSection />
          {:else if activeSection === "shortcut"}
            <ShortcutSection />
          {:else if activeSection === "tools"}
            <ToolsSection onDone={onClose} />
          {:else if activeSection === "about"}
            <AboutSection />
          {:else if activeSection === "feedback"}
            <FeedbackSection />
          {:else if activeSection === "licenses"}
            <LicensesSection />
          {:else if activeSection === "webhook"}
            <WebhookSection />
          {:else}
            <GeneralSection />
          {/if}
          </div>
        </main>
    </Sidebar.Provider>
  </Dialog.Content>
</Dialog.Root>



