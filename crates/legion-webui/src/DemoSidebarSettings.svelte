<script lang="ts">
  /**
   * ⭐ 试穿稿：用 shadcn 的 `sidebar` 重做设置面板的左栏导航。
   *
   * ## 这个文件要回答的问题
   *
   * 1. `Sidebar.MenuButton` 能不能吃下 legion 的 9 项导航（带禁用态、带分组）
   * 2. `Sidebar.Provider` 的折叠机制跟 legion 自己的 shell 冲不冲突
   * 3. 视觉上像不像「设置面板」，还是像「应用侧栏」
   *
   * ## ⚠️ dev-only
   *
   * `main.ts` 里用 `import.meta.env.DEV` 包着，prod 拿不到。
   * 定稿后要么删、要么把结论搬进真实现。
   *
   * ## 数据来源
   *
   * 导航项**照抄** `SettingsPanel.svelte` 里那份（含 `soon` 禁用态），
   * 不是编的 —— 假数据试不出真问题。
   */
  import * as Sidebar from "$lib/components/ui/sidebar/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Separator } from "$lib/components/ui/separator/index.js";
  import * as ToggleGroup from "$lib/components/ui/toggle-group/index.js";
  import { Switch } from "$lib/components/ui/switch/index.js";
  import {
    User, Users, Palette, Keyboard, Wrench, Settings, Boxes, Shield, Info, X,
  } from "@lucide/svelte";

  // 照抄 SettingsPanel 的导航（顺序 + 分组 + soon 态都一样）
  const navGroups = [
    {
      label: "Account",
      items: [
        { id: "account", name: "My account", icon: User },
        { id: "partners", name: "Partners", icon: Users },
      ],
    },
    {
      label: "Interface",
      items: [
        { id: "appearance", name: "Appearance", icon: Palette },
        { id: "shortcut", name: "Shortcuts", icon: Keyboard },
      ],
    },
    {
      label: "Platform",
      items: [
        { id: "tools", name: "Platform tools", icon: Wrench },
        { id: "general", name: "General", icon: Settings, soon: true },
        { id: "models", name: "Models", icon: Boxes, soon: true },
        { id: "perms", name: "Permissions", icon: Shield, soon: true },
      ],
    },
    {
      label: "About",
      items: [{ id: "about", name: "About legion", icon: Info, soon: true }],
    },
  ];

  let active = $state("appearance");
  let themeMode = $state("auto");
  let enterAnim = $state("rise");
  let darkPreview = $state(false);
</script>

<!-- 用 Provider 包住，拿到折叠能力（这是 sidebar-13 的做法） -->
<Sidebar.Provider class="h-svh bg-background">
  <!-- ⚠️ collapsible="none"：设置面板的导航不该折叠成图标栏（它不是主界面侧栏） -->
  <Sidebar.Root collapsible="none" class="border-r">
    <Sidebar.Header>
      <div class="flex items-center justify-between px-2 py-1">
        <span class="text-sm font-medium">Settings</span>
        <Button variant="ghost" size="icon-sm" aria-label="Close"><X /></Button>
      </div>
    </Sidebar.Header>

    <Sidebar.Content>
      {#each navGroups as group (group.label)}
        <Sidebar.Group>
          <Sidebar.GroupLabel>{group.label}</Sidebar.GroupLabel>
          <Sidebar.GroupContent>
            <Sidebar.Menu>
              {#each group.items as item (item.id)}
                <Sidebar.MenuItem>
                  <Sidebar.MenuButton
                    isActive={active === item.id}
                    aria-disabled={item.soon || undefined}
                    onclick={() => {
                      if (item.soon) return;
                      active = item.id;
                    }}
                    tooltipContent={item.soon ? `${item.name}（待做）` : item.name}
                  >
                    <item.icon />
                    <span>{item.name}</span>
                    {#if item.soon}
                      <span class="text-muted-foreground ml-auto text-[10px]">later</span>
                    {/if}
                  </Sidebar.MenuButton>
                </Sidebar.MenuItem>
              {/each}
            </Sidebar.Menu>
          </Sidebar.GroupContent>
        </Sidebar.Group>
      {/each}
    </Sidebar.Content>
  </Sidebar.Root>

  <!-- 右侧内容区：照 SettingsPanel 的 Appearance 一屏 -->
  <main class="flex h-[calc(100svh-0px)] flex-1 flex-col overflow-hidden">
    <header class="flex h-14 shrink-0 items-center border-b px-6">
      <h1 class="text-sm font-medium">Appearance</h1>
    </header>

    <div class="flex-1 overflow-y-auto p-6">
      <div class="flex max-w-2xl flex-col gap-6">
        <p class="text-muted-foreground text-xs">选一个主题。自动会跟随系统。</p>

        <!-- Theme -->
        <div class="flex items-start justify-between gap-6">
          <div class="min-w-0">
            <div class="text-sm font-medium">Theme</div>
            <div class="text-muted-foreground text-xs">自动 / 浅色 / 深色</div>
          </div>
          <ToggleGroup.Root
            type="single"
            bind:value={themeMode}
            variant="outline"
            size="sm"
          >
            <ToggleGroup.Item value="auto">Auto</ToggleGroup.Item>
            <ToggleGroup.Item value="light">Light</ToggleGroup.Item>
            <ToggleGroup.Item value="dark">Dark</ToggleGroup.Item>
          </ToggleGroup.Root>
        </div>

        <Separator />

        <!-- Preview -->
        <div class="flex items-center justify-between gap-6">
          <div>
            <div class="text-sm font-medium">Preview</div>
            <div class="text-muted-foreground text-xs">让主题这个设置看得见</div>
          </div>
          <div class="flex items-center gap-3">
            <div class="flex gap-1">
              <i class="bg-background size-5 rounded border"></i>
              <i class="bg-card size-5 rounded border"></i>
              <i class="bg-primary size-5 rounded border"></i>
              <i class="bg-foreground size-5 rounded border"></i>
            </div>
            <span class="text-foreground text-sm">正文示例 <small class="text-muted-foreground">· 次要文字</small></span>
          </div>
        </div>

        <Separator />

        <!-- 开关（直接试 shadcn Switch） -->
        <div class="flex items-center justify-between gap-6">
          <div>
            <div class="text-sm font-medium">深色预览</div>
            <div class="text-muted-foreground text-xs">切一下看暗色下的样子</div>
          </div>
          <Switch
            bind:checked={darkPreview}
            onCheckedChange={(v) => {
              darkPreview = v;
              const r = document.documentElement;
              r.classList.toggle("dark", v);
              r.setAttribute("data-theme", v ? "dark" : "light");
              r.style.colorScheme = v ? "dark" : "light";
            }}
          />
        </div>

        <Separator />

        <!-- Report entrance：四选一（这里是手搓的卡片，等试穿结论再定） -->
        <div>
          <div class="mb-3">
            <div class="text-sm font-medium">Report entrance</div>
            <div class="text-muted-foreground text-xs">正文出现时播一次动画</div>
          </div>
          <div class="grid grid-cols-4 gap-2">
            {#each ["fade", "rise", "slide", "none"] as id (id)}
              <button
                class="hover:border-border-hi flex flex-col gap-1 rounded-lg border p-2 text-left transition-colors
                       {enterAnim === id ? 'border-primary bg-card' : 'bg-muted/40'}"
                onclick={() => (enterAnim = id)}
              >
                <b class="text-xs uppercase">{id[0]}</b>
                <span class="text-muted-foreground text-[10px]">{id}</span>
              </button>
            {/each}
          </div>
        </div>
      </div>
    </div>
  </main>
</Sidebar.Provider>
