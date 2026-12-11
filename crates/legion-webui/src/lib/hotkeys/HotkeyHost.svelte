<script lang="ts">
  /**
   * ⭐ **组件上下文的命令执行体注册区**（issue #741）
   *
   * ## 为什么要有这个组件
   *
   * 命令表里有的命令**不依赖组件实例**（`chat.abort` → `bus.emit`，
   * `bus` 是模块级单例），那些注册在 `main.ts` 里就够。
   *
   * 但有的命令**只能在组件树里注册**：
   *
   * | 命令 | 依赖 | 为什么必须在组件里 |
   * |---|---|---|
   * | `panel.toggleSidebar` | `useSidebar()` | 它是 `getContext()`，要有 `Sidebar.Provider` 作用域 |
   * | `settings.open` | `shell` store | `shell` 是 `App.svelte` 里 `createShellStore()` 的**局部实例**（#1476 起走 `shell.openSettings()`，不碰 `activeNav`） |
   *
   * ## ⚠️ 为什么是单独一个组件，而不是写在 App.svelte 里
   *
   * 2026-11-11 的教训（`2288c0a`，App2 转正）：旧 `App.svelte` 被整个删掉，
   * 里面四个热键相关的调用**没迁到新壳**，键位死了 9 天没人发现。
   *
   * 所以现在把这个职责**集中到一个有名字的文件**里，而不是散在壳的几百行中间：
   * 换壳时要搬的就只是模板里一个 `<HotkeyHost {shell} />`，不是四行要在一千行里找的调用。
   *
   * ⚠️ 但它仍然是**运行时的**注册 —— 新壳忘了挂这个组件就不会有任何报错。
   * 所以真正的防线是 `wiring.test.ts`（静态扫源码，见 `dispatcher.ts` 的注释）。
   *
   * ## 为什么是无 UI 组件
   *
   * 它只需要「活着的组件实例」来拿 context 和生命周期。渲染 `null` 是有意的 ——
   * 给它包一层 `<div>` 会破坏 `Sidebar.Provider` 的 flex 布局。
   */

  import { onDestroy } from "svelte";
  import { useSidebar } from "$lib/components/ui/sidebar/context.svelte.js";
  import { getHotkeyStore } from "./index.svelte";

  /** `shell` 由 `App.svelte` 传进来 —— 它不能是模块级单例（每个应用实例一份） */
  let {
    shell,
  }: {
    shell: {
      /* #1476：设置开合走独立状态，不再借 `selectNav("settings")` 冲掉平台模块路由 */
      openSettings: () => void;
    };
  } = $props();

  const sidebar = useSidebar();
  const store = getHotkeyStore();

  /*
   * ⚠️ 在 **script 顶层**注册，不在 `onMount` 里 ——
   * `mount()` 返回时组件 script 已经跑完了，所以 `main.ts` / `App.svelte`
   * 在 mount 之后立刻调 `verifyHotkeyWiring()` 能看到这两个 handler。
   * 放 `onMount` 虽然也够，但「先 mount 后检查」就多了一个时序依赖。
   */
  const unwire = [
    /*
     * ⚠️ `() => { sidebar.toggle(); }` 的花括号不能省。
     * `toggle()` 返回 `boolean | void`（它是 `return cond ? (x = !x) : setOpen(...)`），
     * 直接传 `() => sidebar.toggle()` 就变成「有返回值的 handler」—— `CommandHandler`
     * 声明的是 `void | Promise<void>`，类型对不上。返回值我们不关心，丢掉。
     */
    store.registerHandler("panel.toggleSidebar", () => {
      sidebar.toggle();
    }),
    store.registerHandler("settings.open", () => shell.openSettings()),
  ];

  /*
   * ⚠️ 必须解绑 —— `registerHandler` 返回解除函数。
   *
   * 退出登录时 `Root` 会把 `App` **销毁**（不是藏起来），重登会重建。
   * 不解绑的话 handler 表会一直指向**旧的**实例：旧 `shell` 已经死了，
   * 按 `Ctrl+,` 改的是一个没人渲染的 store 值 ⇒ 界面不动。
   *
   * （`store` 本身是模块级单例，跨挂载存活 —— 所以它必须由我们来清。）
   */
  onDestroy(() => {
    for (const fn of unwire) fn();
  });
</script>
