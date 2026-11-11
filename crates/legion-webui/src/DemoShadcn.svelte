<script lang="ts">
  import { Button } from "$lib/components/ui/button/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import { Textarea } from "$lib/components/ui/textarea/index.js";
  import * as Card from "$lib/components/ui/card/index.js";
  import { Separator } from "$lib/components/ui/separator/index.js";
  import * as Avatar from "$lib/components/ui/avatar/index.js";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import { Switch } from "$lib/components/ui/switch/index.js";
  import * as Tabs from "$lib/components/ui/tabs/index.js";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import * as DropdownMenu from "$lib/components/ui/dropdown-menu/index.js";
  import { Skeleton } from "$lib/components/ui/skeleton/index.js";
  import {
    LayoutGrid, MessageSquare, FolderOpen, Calendar, Plug, Sparkles,
    Settings, Plus, MoreHorizontal, Search, Send, PanelLeft,
    ChevronDown, FileText, Copy, Download, Trash2, Pencil,
  } from "@lucide/svelte";

  let theme = $state<"light" | "dark">("light");
  let dialogOpen = $state(false);

  /**
   * ⚠️ 主题开关要同时写 **class 和 data-theme**（2026-11-11 实测踩到的）。
   *
   * shadcn 官方用 `.dark` 类；legion 的 `initTheme()` 用 `[data-theme="dark"]` 属性。
   * 而 `@custom-variant dark` 只认 `[data-theme="dark"]` ⇒
   * 光加 `.dark` 的话：
   *   · 变量会变（因为 tailwind.css 里 `.dark` 在变量选择器列表里）
   *   · 但所有 `dark:xxx` 工具类**不生效**（比如 `dark:bg-input/30`）
   * ⇒ 两边都写，才是真正的中间态。
   */
  $effect(() => {
    const root = document.documentElement;
    root.classList.toggle("dark", theme === "dark");
    root.setAttribute("data-theme", theme);
    root.style.colorScheme = theme;
  });

  const nav = [
    { id: "todos", label: "我的待办", icon: LayoutGrid },
    { id: "calendar", label: "日历", icon: Calendar },
    { id: "library", label: "资料库", icon: FolderOpen },
    { id: "mcp", label: "MCP", icon: Plug },
    { id: "skills", label: "技能", icon: Sparkles },
  ];
  let active = $state("todos");

  const agents = [
    { id: "adai", name: "阿呆", desc: "务实 · 干活型" },
    { id: "er", name: "er", desc: "好奇 · 追问型" },
    { id: "yue", name: "小月", desc: "温和 · 陪伴型" },
  ];
  let agent = $state("adai");
</script>

<div class="shell">
  <!-- ═══ 左栏 ═══ -->
  <aside class="sidebar">
    <div class="sb-head">
      <div class="brand">
        <div class="brand-mark">L</div>
        <span>legion</span>
      </div>
      <Button variant="ghost" size="icon-sm"><PanelLeft /></Button>
    </div>

    <div class="sb-scroll">
      <div class="sb-group">
        <div class="sb-label">平台</div>
        {#each nav as item (item.id)}
          <button
            class="sb-item"
            data-active={active === item.id}
            onclick={() => (active = item.id)}
          >
            <item.icon class="size-4" />
            <span>{item.label}</span>
          </button>
        {/each}
      </div>

      <Separator />

      <div class="sb-group">
        <div class="sb-label">
          <span>伙伴</span>
          <Button variant="ghost" size="icon-xs"><Plus /></Button>
        </div>
        {#each agents as a (a.id)}
          <button
            class="sb-agent"
            data-active={agent === a.id}
            onclick={() => (agent = a.id)}
          >
            <Avatar.Root class="size-7">
              <Avatar.Fallback class="text-[10px]">{a.name.slice(0, 1)}</Avatar.Fallback>
            </Avatar.Root>
            <div class="sb-agent-text">
              <span class="sb-agent-name">{a.name}</span>
              <span class="sb-agent-desc">{a.desc}</span>
            </div>
            {#if a.id === agent}
              <Badge variant="secondary" class="text-[10px] px-1.5 py-0">当前</Badge>
            {/if}
          </button>
        {/each}
      </div>
    </div>

    <div class="sb-foot">
      <Separator />
      <div class="sb-user">
        <Avatar.Root class="size-7">
          <Avatar.Fallback class="text-[10px]">煊</Avatar.Fallback>
        </Avatar.Root>
        <div class="sb-agent-text">
          <span class="sb-agent-name">煊</span>
          <span class="sb-agent-desc">t2 在线</span>
        </div>
        <DropdownMenu.Root>
          <DropdownMenu.Trigger>
            {#snippet child({ props })}
              <Button {...props} variant="ghost" size="icon-xs"><MoreHorizontal /></Button>
            {/snippet}
          </DropdownMenu.Trigger>
          <DropdownMenu.Content align="end">
            <DropdownMenu.Item><Pencil class="size-4" /> 改昵称</DropdownMenu.Item>
            <DropdownMenu.Item><Settings class="size-4" /> 设置</DropdownMenu.Item>
            <DropdownMenu.Separator />
            <DropdownMenu.Item variant="destructive"><Trash2 class="size-4" /> 退出</DropdownMenu.Item>
          </DropdownMenu.Content>
        </DropdownMenu.Root>
      </div>
    </div>
  </aside>

  <!-- ═══ 中栏 ═══ -->
  <main class="chat">
    <header class="chat-head">
      <div class="chat-title">
        <Avatar.Root class="size-7">
          <Avatar.Fallback class="text-[10px]">阿</Avatar.Fallback>
        </Avatar.Root>
        <div>
          <div class="chat-name">阿呆</div>
          <div class="chat-sub">务实 · 干活型</div>
        </div>
        <Badge variant="outline" class="ml-1">在线</Badge>
      </div>
      <div class="chat-actions">
        <Button variant="ghost" size="icon-sm"><Search /></Button>
        <DropdownMenu.Root>
          <DropdownMenu.Trigger>
            {#snippet child({ props })}
              <Button {...props} variant="ghost" size="icon-sm"><MoreHorizontal /></Button>
            {/snippet}
          </DropdownMenu.Trigger>
          <DropdownMenu.Content align="end">
            <DropdownMenu.Item onclick={() => (dialogOpen = true)}>
              <FileText class="size-4" /> 记录查询
            </DropdownMenu.Item>
            <DropdownMenu.Item><Copy class="size-4" /> 复制会话</DropdownMenu.Item>
          </DropdownMenu.Content>
        </DropdownMenu.Root>
      </div>
    </header>

    <div class="chat-body">
      <div class="msg msg-user">
        <div class="msg-bubble">帮我看下 webui 现在的按钮有多少种写法</div>
      </div>

      <div class="msg msg-agent">
        <Avatar.Root class="size-7 shrink-0">
          <Avatar.Fallback class="text-[10px]">阿</Avatar.Fallback>
        </Avatar.Root>
        <div class="msg-content">
          <div class="msg-bubble">
            扫了一遍，<strong>146 个 button、78 种 class 组合</strong>。按视觉指纹聚类只剩 13 族，
            其中 7 种是 disabled、3 种是 hover —— <strong>真正不同的变体只有 5 个</strong>。
          </div>
          <div class="msg-tools">
            <div class="tool-row">
              <FileText class="size-3.5 text-muted-foreground" />
              <span>grep -rn "&lt;button" src</span>
              <span class="tool-meta">146 处</span>
            </div>
            <div class="tool-row">
              <FileText class="size-3.5 text-muted-foreground" />
              <span>聚类分析</span>
              <span class="tool-meta">78 组 → 13 族</span>
            </div>
          </div>
          <div class="msg-actions">
            <Button variant="ghost" size="icon-xs"><Copy /></Button>
            <Button variant="ghost" size="icon-xs"><Download /></Button>
          </div>
        </div>
      </div>

      <div class="msg msg-agent">
        <Avatar.Root class="size-7 shrink-0">
          <Avatar.Fallback class="text-[10px]">阿</Avatar.Fallback>
        </Avatar.Root>
        <div class="msg-content">
          <div class="msg-bubble">
            要不要我出一版归并清单？
            <div class="mt-2 flex gap-2">
              <Button size="sm">出清单</Button>
              <Button size="sm" variant="outline">先看看</Button>
            </div>
          </div>
        </div>
      </div>

      <div class="msg msg-user">
        <div class="msg-bubble">先出稿吧</div>
      </div>
      <div class="typing">
        <span></span><span></span><span></span>
      </div>
    </div>

    <div class="composer">
      <Card.Root class="composer-card">
        <Textarea placeholder="给阿呆发消息…" class="min-h-[52px] resize-none border-0 shadow-none focus-visible:ring-0" />
        <div class="composer-bar">
          <div class="flex gap-1">
            <Button variant="ghost" size="icon-sm"><Plus /></Button>
            <Button variant="ghost" size="sm">
              阿呆 <ChevronDown class="size-3.5 ml-1" />
            </Button>
          </div>
          <Button size="icon-sm"><Send /></Button>
        </div>
      </Card.Root>
    </div>
  </main>

  <!-- ═══ 右栏 ═══ -->
  <aside class="workbench">
    <div class="wb-head">
      <Tabs.Root value="preview">
        <Tabs.List>
          <Tabs.Trigger value="preview">预览</Tabs.Trigger>
          <Tabs.Trigger value="files">文件</Tabs.Trigger>
          <Tabs.Trigger value="logs">日志</Tabs.Trigger>
        </Tabs.List>
      </Tabs.Root>
    </div>

    <div class="wb-body">
      <Card.Root>
        <Card.Header>
          <Card.Title>组件归并</Card.Title>
          <Card.Description>78 种组合 → 5 个真变体</Card.Description>
        </Card.Header>
        <Card.Content>
          <div class="stat-grid">
            <div class="stat">
              <div class="stat-num">146</div>
              <div class="stat-label">button</div>
            </div>
            <div class="stat">
              <div class="stat-num">78</div>
              <div class="stat-label">class 组合</div>
            </div>
            <div class="stat">
              <div class="stat-num">13</div>
              <div class="stat-label">视觉族</div>
            </div>
          </div>
        </Card.Content>
      </Card.Root>

      <Card.Root>
        <Card.Header>
          <Card.Title>收件箱</Card.Title>
        </Card.Header>
        <Card.Content class="space-y-3">
          <div class="inbox-row">
            <Skeleton class="size-8 rounded-full" />
            <div class="flex-1 space-y-1.5">
              <Skeleton class="h-3 w-24" />
              <Skeleton class="h-2.5 w-full" />
            </div>
          </div>
          <div class="inbox-row">
            <Skeleton class="size-8 rounded-full" />
            <div class="flex-1 space-y-1.5">
              <Skeleton class="h-3 w-20" />
              <Skeleton class="h-2.5 w-4/5" />
            </div>
          </div>
          <Separator />
          <div class="setting-row">
            <span class="text-sm">自动保存</span>
            <Switch />
          </div>
          <div class="setting-row">
            <span class="text-sm">深色主题</span>
            <Switch
              checked={theme === "dark"}
              onCheckedChange={(v) => (theme = v ? "dark" : "light")}
            />
          </div>
        </Card.Content>
      </Card.Root>
    </div>
  </aside>
</div>

<Dialog.Root bind:open={dialogOpen}>
  <Dialog.Content>
    <Dialog.Header>
      <Dialog.Title>记录查询</Dialog.Title>
      <Dialog.Description>这是 shadcn 的 Dialog —— 焦点陷阱、Esc 关闭、aria 全都内建。</Dialog.Description>
    </Dialog.Header>
    <div class="space-y-3">
      <Input placeholder="搜索聊天记录…" />
      <div class="flex justify-end gap-2">
        <Button variant="outline" onclick={() => (dialogOpen = false)}>取消</Button>
        <Button onclick={() => (dialogOpen = false)}>查询</Button>
      </div>
    </div>
  </Dialog.Content>
</Dialog.Root>

<style>
  :global(body) {
    margin: 0;
  }

  .shell {
    display: flex;
    height: 100vh;
    background: var(--background);
    color: var(--foreground);
    font-family: var(--font-sans);
  }

  /* ── 左栏 ── */
  .sidebar {
    width: 244px;
    flex: 0 0 244px;
    background: var(--sidebar);
    border-right: 1px solid var(--sidebar-border);
    display: flex;
    flex-direction: column;
  }
  .sb-head {
    height: 48px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 0 10px 0 14px;
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 8px;
    font-weight: 600;
    font-size: 14px;
  }
  .brand-mark {
    width: 22px;
    height: 22px;
    border-radius: 6px;
    background: var(--primary);
    color: var(--primary-foreground);
    display: grid;
    place-items: center;
    font-size: 12px;
    font-weight: 700;
  }
  .sb-scroll {
    flex: 1;
    overflow-y: auto;
    padding: 4px 8px;
  }
  .sb-group {
    padding: 4px 0;
  }
  .sb-label {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 6px 6px 4px;
    font-size: 11px;
    font-weight: 500;
    color: var(--muted-foreground);
  }
  .sb-item {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 7px 8px;
    border: 0;
    border-radius: var(--radius-md);
    background: transparent;
    color: var(--foreground);
    font: inherit;
    font-size: 13px;
    cursor: pointer;
    text-align: left;
    transition: background 0.12s;
  }
  .sb-item:hover {
    background: var(--accent);
  }
  .sb-item[data-active="true"] {
    background: var(--accent);
    font-weight: 500;
  }
  .sb-agent {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 6px 8px;
    border: 0;
    border-radius: var(--radius-md);
    background: transparent;
    color: var(--foreground);
    font: inherit;
    cursor: pointer;
    text-align: left;
    transition: background 0.12s;
  }
  .sb-agent:hover {
    background: var(--accent);
  }
  .sb-agent[data-active="true"] {
    background: var(--accent);
  }
  .sb-agent-text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .sb-agent-name {
    font-size: 13px;
    font-weight: 500;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .sb-agent-desc {
    font-size: 11px;
    color: var(--muted-foreground);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .sb-foot {
    padding: 8px;
  }
  .sb-user {
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 6px 8px;
    margin-top: 8px;
    border-radius: var(--radius-md);
  }

  /* ── 中栏 ── */
  .chat {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    background: var(--background);
  }
  .chat-head {
    height: 52px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 0 14px;
    border-bottom: 1px solid var(--border);
  }
  .chat-title {
    display: flex;
    align-items: center;
    gap: 9px;
  }
  .chat-name {
    font-size: 13px;
    font-weight: 600;
    line-height: 1.3;
  }
  .chat-sub {
    font-size: 11px;
    color: var(--muted-foreground);
    line-height: 1.3;
  }
  .chat-actions {
    display: flex;
    gap: 2px;
  }
  .chat-body {
    flex: 1;
    overflow-y: auto;
    padding: 20px 20px 8px;
    display: flex;
    flex-direction: column;
    gap: 16px;
  }
  .msg {
    display: flex;
    gap: 10px;
  }
  .msg-user {
    justify-content: flex-end;
  }
  .msg-user .msg-bubble {
    background: var(--primary);
    color: var(--primary-foreground);
    max-width: 74%;
  }
  .msg-agent .msg-bubble {
    background: var(--muted);
    color: var(--foreground);
  }
  .msg-content {
    display: flex;
    flex-direction: column;
    gap: 6px;
    max-width: 80%;
  }
  .msg-bubble {
    padding: 9px 13px;
    border-radius: var(--radius-lg);
    font-size: 13px;
    line-height: 1.6;
  }
  .msg-tools {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .tool-row {
    display: flex;
    align-items: center;
    gap: 7px;
    padding: 5px 9px;
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    font-size: 11.5px;
    font-family: var(--font-mono);
    color: var(--muted-foreground);
  }
  .tool-meta {
    margin-left: auto;
    font-family: var(--font-sans);
    font-size: 10.5px;
  }
  .msg-actions {
    display: flex;
    gap: 2px;
  }
  .typing {
    display: flex;
    gap: 3px;
    padding: 10px 14px;
    background: var(--muted);
    border-radius: var(--radius-lg);
    width: fit-content;
    margin-left: 37px;
  }
  .typing span {
    width: 5px;
    height: 5px;
    border-radius: 50%;
    background: var(--muted-foreground);
    animation: blink 1.3s infinite;
  }
  .typing span:nth-child(2) {
    animation-delay: 0.2s;
  }
  .typing span:nth-child(3) {
    animation-delay: 0.4s;
  }
  @keyframes blink {
    0%,
    60%,
    100% {
      opacity: 0.3;
    }
    30% {
      opacity: 1;
    }
  }

  .composer {
    padding: 10px 20px 16px;
  }
  /* 🗑️ 这里原来有 `.composer-card { padding: 8px }` —— 2026-11-11 删掉。
     ⚠️ 它**从来没生效过**：模板写的是 `<Card.Root class="composer-card">`，
        class 传给的是**组件**不是 DOM，Svelte 的 scoped hash 加不到 Card.Root
        渲染出来的 div 上 ⇒ 选择器永远命不中（svelte-check 报了 Unused CSS）。
     要真生效得把 `p-2` 写进模板的 class（Tailwind 的 class 不靠 scoped hash）。
     删掉视觉零变化 —— 因为本来就没按这条渲染过。 */
  .composer-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-top: 4px;
  }

  /* ── 右栏 ── */
  .workbench {
    width: 340px;
    flex: 0 0 340px;
    background: var(--sidebar);
    border-left: 1px solid var(--border);
    display: flex;
    flex-direction: column;
  }
  .wb-head {
    height: 52px;
    display: flex;
    align-items: center;
    padding: 0 12px;
    border-bottom: 1px solid var(--border);
  }
  .wb-body {
    flex: 1;
    overflow-y: auto;
    padding: 12px;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  .stat-grid {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 8px;
  }
  .stat {
    text-align: center;
    padding: 10px 4px;
    background: var(--muted);
    border-radius: var(--radius-md);
  }
  .stat-num {
    font-size: 20px;
    font-weight: 600;
    line-height: 1.2;
  }
  .stat-label {
    font-size: 10.5px;
    color: var(--muted-foreground);
    margin-top: 2px;
  }
  .inbox-row {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .setting-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }
</style>
