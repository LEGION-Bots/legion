<script lang="ts">
  /**
   * ⭐ **agent 头像 —— 全应用唯一的一处实现**（2026-11-12）。
   *
   * ## 为什么要抽成一个组件（煊的原话）
   *
   * > Avatar 可以用同一个组件这样可以用同一套了。
   *
   * 之前三处各写各的：
   *
   * | 位置 | 尺寸 | 实现 |
   * |---|---|---|
   * | 侧栏伙伴项 | 32px（`size-8`） | `Avatar.Root` + `Avatar.Fallback` |
   * | 聊天头 | 26px（`size-6.5`） | 同上 |
   * | 每条消息 | 26px（`--sz-avatar-sm`） | 手写的 `.av` span |
   *
   * 三处尺寸不一样、实现也不一样，加个新能力（比如现在这个 bot 头像）
   * 就得改三遍，而且改漏一处没人发现。
   *
   * ## 两条路径
   *
   * ```
   * 有 avatar spec  → open-bot-avatar 渲染（会动、会看人、有 mood）
   * 没有 spec       → 退回首字母（跟原来一模一样）
   * ```
   *
   * ⚠️ **`None` 不编默认头像** —— 老 profile 全都没设，平台不该替它决定
   *    「你长什么样」。退回首字母是诚实的：那就是「还没定」。
   *
   * ## 尺寸
   *
   * 统一 **32px**（煊 2026-11-12：「聊天区的这个头像不是 32x32 其实可以扩大到一样，
   * 那么就都可以稳定显示这个 Avatar 了」）。
   *
   * ⚠️ 「稳定显示」是实测出来的硬约束：这个库在 24px 是**下限**，
   *    16px 就只剩一团颜色、眼睛糊掉了（我量过 16/20/24/32/48/64 六档）。
   *    32px 以上才舒服 —— 所以三处统一到 32，不给「随手写个 20px」的机会。
   */
  import { mountAvatar, type MountedAvatar, type AvatarOptions } from "open-bot-avatar/dom";
  import type { AvatarDefinition } from "open-bot-avatar";
  import * as Avatar from "$lib/components/ui/avatar/index.js";
  import type { AvatarSpec } from "$lib/ipc/contract";
  import { cn } from "$lib/utils.js";
  import { getAvatarPrefs } from "$lib/appearance/avatar-prefs.svelte";

  let {
    /** agent 的头像 spec。`undefined` / `null` ⇒ 退回首字母 */
    avatar,
    /** 首字母（没有 spec 时显示）。调用方传 `avatarOf(name)` */
    fallback,
    /** 边长（px）。**默认 32** —— 别随手传更小的，见文件头那条实测约束 */
    size = 32,
    /** 状态。只有聊天区会传（那里有事件流）；其它地方保持 idle */
    mood = "idle",
    /** 无障碍标签。默认空串 = 装饰性（旁边本来就有名字文字） */
    label = "",
    /**
     * 眼睛跟着鼠标转。**默认开**（2026-11-12 煊：「我们是不是没做鼠标跟随」）。
     *
     * ## 为什么值得默认开
     *
     * 这是这个库最值钱的那个细节 —— 「它在看着我」的在线感，
     * 比任何状态圆点都强。而且成本几乎为零：
     *
     * · 指针是**全局监听一次**（`trackPointer` 引用计数，最后一个头像释放时
     *   才卸载），不是每个头像装一套
     * · 所有头像共用**一个** rAF 循环（`clock.js` 里同一个 rAF）
     *
     * ## ⚠️ 不传就用**用户全局设置**（外观页那个开关）
     *
     * 2026-11-12 改：原来是硬编码 `true`。煊说「让用户自己决定吧」——
     * 这本来就是个口味问题，不该由我替他定。
     *
     * ⇒ `undefined` = 读 `avatarPrefs.avatarFollow`；
     *    传布尔值 = **显式覆盖**（水印用得上，它有自己的开关）。
     */
    followPointer,
    /** 播不播动画。`undefined` = 读全局 `avatarAnim`；传布尔值 = 覆盖 */
    anim,
    /**
     * ⭐ **内部绘制尺寸**（< `size` 时降级渲染再放大）。默认 = `size`。
     *
     * ## 为什么要这个（2026-11-12，煊：「频率太高了吧」「阻塞了渲染」）
     *
     * 库按**绘制尺寸**分帧率（`dom/mount.js`）：
     *
     * ```
     * < 128px → 30fps
     * ≥ 128px → 60fps   ← 水印 520px 落在这里
     * ```
     *
     * 实测（2 秒主线程耗时，Chromium）：
     *
     * | 配置 | 净开销 |
     * |---|---|
     * | canvas 520px | 103ms |
     * | scene 520px | 119ms（**比 canvas 还贵**）|
     * | **120px 绘制 + CSS 放大** | **11ms** |
     *
     * ⇒ 真正的杠杆是**尺寸/帧率**，不是 canvas vs scene。
     *   一个装饰性水印按 520px 满帧重绘是纯浪费。
     *
     * ⚠️ **只有矢量渲染器（scene）能这样放大** —— CSS 3D 是矢量的，
     *    放大不糊（实测截图对比看不出差别）。
     *    canvas 是位图，放大会糊，所以 `drawSize` 只在 `renderer="scene"` 时有意义。
     *
     * ⚠️ 副作用：`followPointer` 的坐标映射按**绘制尺寸**算，
     *    放大后指针位置会偏。水印默认不跟随（且面积大不该跟随），所以不影响。
     *    **别对跟随中的头像用小 drawSize。**
     */
    /**
     * ## ⚠️ 为什么大尺寸必须用 scene（2026-11-12，煊：「频率太高了吧」）
     *
     * 库内部按尺寸分帧率（`dom/mount.js`）：
     *
     * ```
     * < 128px  → 30fps   （"the difference doesn't show, and pages often hold many"）
     * ≥ 128px  → 60fps   （满帧）
     * ```
     *
     * 我们的头像全是 32px ⇒ 本来就在 30fps，不费电。
     * **但水印 520px ⇒ 满帧重绘一张 828×828 的位图**（dpr 2）——
     * 每帧 68 万像素，那是真机上卡顿的来源。
     *
     * `"scene"` 是 CSS 3D + `will-change: transform` ⇒ 动画跑在**合成器线程**，
     * 主线程只算姿态（纯数学），不重画位图。
     * 库的注释原话：「less video memory for a single avatar several hundred
     * pixels wide」—— 这正是大尺寸的设计目标。
     *
     * ⚠️ 小尺寸**不要**用 scene：它会为每个可见切片建一个合成层，
     *    小而多的场合反而更贵。
     */
    renderer,
    drawSize,
    class: className,
  }: {
    avatar?: AvatarSpec | null;
    fallback: string;
    size?: number;
    mood?: AvatarOptions["mood"];
    label?: string;
    followPointer?: boolean;
    anim?: boolean;
    renderer?: AvatarOptions["renderer"];
    drawSize?: number;
    class?: string;
  } = $props();

  /** ⭐ 用户的外观偏好（外观页那五个开关） */
  const prefs = getAvatarPrefs();

  /** 实际生效的两个值：显式 prop 优先，否则跟全局设置 */
  const follow = $derived(followPointer ?? prefs.value.avatarFollow);
  const animated = $derived(anim ?? prefs.value.avatarAnim);
  /** 实际绘制尺寸 —— 没传 `drawSize` 就等于视觉尺寸（不分两层） */
  const draw = $derived(drawSize ?? size);

  /**
   * `AvatarSpec`（legion 的存储形状）→ `AvatarDefinition`（库的形状）。
   *
   * ⚠️ 两个形状**故意不一样**，不是笔误：
   *   · legion 存的是**平铺的 `path`**，因为它只是我们自己的数据；
   *   · 库要的是 `body: { path }` + `version` + `name`。
   *
   * 存库的形状会把库的 schema 泄漏到 `legion.toml` 里 ——
   * 将来换渲染库就得迁移所有人的 profile。
   * 转换只在这一处发生，换库只改这个函数。
   */
  function toDefinition(spec: AvatarSpec): AvatarDefinition {
    return {
      version: 1,
      id: spec.id,
      // 我们没存 name（那个是给 aria-label 用的，见下面的 label 选项）
      name: spec.id,
      body: { path: spec.path },
      eyes: spec.eyes,
    };
  }

  let host = $state<HTMLDivElement | null>(null);
  let mounted: MountedAvatar | null = null;

  /**
   * 挂载 / 卸载。
   *
   * ⚠️ 依赖里**只放 `avatar` 和元素本身**，不放 `mood` ——
   *    mood 变了只需要 `update()`，整个重建是浪费（而且会闪一下）。
   */
  $effect(() => {
    const spec = avatar;
    const el = host;

    // 先收掉旧的（spec 可能整个换了一个，或者被清空了）
    mounted?.destroy();
    mounted = null;

    if (!el || !spec) return;

    mounted = mountAvatar(el, {
      definition: toDefinition(spec),
      color: spec.color ?? undefined,
      mood,
      label,
      followPointer: follow,
      renderer,
      // ⚠️ `still: true` 才是「关动画」—— 库里没有 `animate: false` 这种写法，
      //    它的静帧模式就叫 `still`（输出一张不动的 SVG）
      still: !animated,
      // ⚠️ `"system"` 而不是 `false`：前庭功能障碍用户会被这类位移/缩放
      //    搞出真实不适。这是无障碍设置，不是产品开关。
      reducedMotion: "system",
    });

    return () => {
      mounted?.destroy();
      mounted = null;
    };
  });

  /**
   * mood / label / followPointer 变了**只 update，不重建**。
   *
   * ⚠️ `followPointer` 也走这里 —— 库的 `update()` 内部会按引用计数
   *    装/卸全局指针监听（见 `dom/pointer.js`），不需要我们重建实例。
   */
  $effect(() => {
    if (!mounted) return;
    mounted.update({ mood, label, followPointer: follow, still: !animated, renderer });
  });
</script>

{#if avatar}
  <!--
    ⭐ 有 spec ⇒ bot 头像。

    ⚠️ 尺寸用内联 style 而不是 Tailwind 类 —— `size` 是运行时数字，
       Tailwind 的 JIT 扫不到动态拼出来的类名（`size-[{size}px]` 生成不出规则）。
       踩过同类坑：`[color-scheme:light]` 任意属性类也没生成。

    ⚠️ `rounded-full overflow-hidden` 必须一起来 —— 库渲染的是方形 canvas，
       圆角靠外层裁（跟侧栏那个圆头像视觉一致）。
  -->
  <!--
    ⭐ 两层结构（只在 `drawSize` < `size` 时真的分两层）：

    ```
    外层：视觉尺寸 size（布局占位、圆角、裁剪）
      └ 内层：实际绘制尺寸 drawSize，CSS scale 放大到 size
     ```

    ⚠️ `mountAvatar` 挂**内层** —— 库读 `getBoundingClientRect()` 判断尺寸，
       它必须看到小尺寸才会走 30fps 那一档。

    ⚠️ `transform-origin: top left` 配合 scale 才能对齐左上角，
       否则会从中心放大、整体偏移。
  -->
  <div
    class={cn(
      "bg-muted shrink-0 overflow-hidden rounded-full",
      /*
       * ⚠️⚠️ **`[&_svg]:size-full` 不能少**（2026-11-12 煊指出：
       *      「关闭头像动画 agent item 的头像变小了 缩到左上角了」）
       *
       * 库的两种渲染形态的 DOM 结构**不一样**：
       *
       * ```
       * canvas 模式：div[width:100%] > canvas[绝对定位 + 内缩]
       * still 模式 ：<svg viewBox="0 0 100 100">   ← 直接是子元素，
       *                                             **没有 width / height 属性**
       * ```
       *
       * 没有 width/height 的 SVG 走浏览器默认尺寸（150×300 的 inline 元素），
       * 在 flex 容器里被压成 **16×16 并贴在左上角**，而宿主是 32×32。
       *
       * ⇒ 强制让它铺满宿主。canvas 模式不受影响（那里没有 svg）。
       *
       * ⭐ 教训：**只验了 canvas 模式就以为两种都对了**。
       *    `still` 是另一条渲染路径，得单独看。
       */
      "[&_svg]:size-full",
      className,
    )}
    style="width: {size}px; height: {size}px;"
    role={label ? "img" : "presentation"}
    aria-label={label || undefined}
  >
    <div
      bind:this={host}
      style="width: {draw}px; height: {draw}px; transform: scale({size / draw}); transform-origin: top left;"
    ></div>
  </div>
{:else}
  <!-- 没有 spec ⇒ 退回首字母，跟改造前一模一样 -->
  <Avatar.Root class={cn("shrink-0", className)} style="width: {size}px; height: {size}px;">
    <Avatar.Fallback class="font-medium" style="font-size: {Math.round(size * 0.42)}px;">
      {fallback}
    </Avatar.Fallback>
  </Avatar.Root>
{/if}
