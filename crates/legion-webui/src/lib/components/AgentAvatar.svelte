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
   * ## ⭐ 2026-11-21：不再需要「三点指示器」
 *
 * 0.2.1 的库**没有**任何看得清的「在干活」姿态（`thinking` 在 32px 下就是
 * 眼睛挪 2px，我当年量过），所以 legion 自己在头像外挂了三个跳动的点。
 *
 * 0.3.0 有 `working`（丝带绕圈 + 眼睛跟着丝带走）和 `thinking`（身体让位给
 * 一组符号，32px 下比原来清楚得多）⇒ **官方接管了这件事**，
 * `ThinkingDots.svelte` 连同 `relative` 那层浮层一起删掉。
 *
 * ⚠️ 教训：当初补三点是因为「库做不到」；库一旦做到了，
 *    自己那套就变成**重复表达**（两处都在说「它在忙」，而且占地方）。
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
  import { untrack } from "svelte";
  import { mountAvatar, type MountedAvatar, type AvatarOptions } from "open-bot-avatar/dom";
  import type { AvatarDefinition, AvatarMood, AvatarState } from "open-bot-avatar";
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
    /**
     * ⭐ **在干什么**（open-bot-avatar 0.3.0 的 `state`，六个值）。
     *
     * ## 跟 `mood` 是**两个轴**，别再混着用
     *
     * ```
     * state: idle | thinking | working | waiting | blocked | done   ← 干什么
     * mood : neutral | happy                                        ← 心情
     * ```
     *
     * 0.2.1 只有一维 `mood: idle | thinking | happy`，状态和情绪是**糊在一起**的
     * （`happy` 既是「干完了」又是「心情好」）。0.3.0 把它们拆开了 ——
     * 所以这里也拆成两个 prop。
     *
     * ## ⚠️⚠️ 升级时踩的坑（记下来，别再踩）
     *
     * 0.3.0 的 `mood` 参数**还兼容**老写法：传 `mood: "thinking"` 会被当成
     * `state = "thinking"` 解释（`dom/mount.js:175` 把 mood 同时当老 motion 传进去）。
     * ⇒ 升级后如果继续用 `mood` 表达状态，**编译不报错、界面直接变空白**
     *   （thinking 的 `bodyScale = 0`，身体没了）。
     *   类型也拦不住 —— `AvatarOptions["mood"]` 至今写着 `| 'idle' | 'thinking'`。
     *
     * ⇒ **状态一律走 `state`**，`mood` 只用来表达心情。
     */
    // ⚠️ 解构时改名：这个组件里到处是 `$state(...)`，
    //    如果局部变量就叫 `state`，`$state` 会被编译器当成
    //    「订阅名为 state 的 store」⇒ 报 "Cannot use 'state' as a store"。
    //    对外 prop 名仍叫 `state`（跟库一致），内部用 `avatarState`。
    state: avatarState = "idle",
    /** 心情。`happy` 只在 `done` 时有意义（眼睛变 `^^`）；其余时候别乱传 */
    mood = "neutral",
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
    /**
     * ⭐ **这个位置是否允许跟随**（默认 `true`）。
     *
     * ## 为什么需要它（2026-11-12 晚，issue #432）
     *
     * > 「只有选中的聊天的 avatar 才开启视线跟随。」
     *
     * ## 三层判据（缺一不可）
     *
     * ```
     * canFollow        ← 位置层：这个头像有没有资格跟（侧栏只有选中项有）
     *   && 用户偏好     ← 设置层：外观页那个总开关
     *   && mood==="idle" ← 状态层：思考/高兴时不跟（视线是它自己的）
     * ```
     *
     * ⚠️ 为什么不复用 `followPointer`：那个的语义是「**显式覆盖用户偏好**」，
     *    传 `false` 会连全局开关都盖掉。而这里要表达的是「**没资格**」——
     *    是个正交的维度，得单独一个 prop。
     *
     * ## 为什么这条值得做
     *
     * **语义**：一屏 5~8 个头像同时追着鼠标转，那不是「在看着你」，
     * 是「一排人在盯着你」。只有当前对话的那个跟才符合直觉。
     *
     * **性能**：每个开着的头像都在**每帧根据指针位置重算 gaze**。
     * 一屏只有一两个眼睛跟，比八个都在算便宜得多。
     */
    canFollow = true,
    /** 播不播动画。`undefined` = 读全局 `avatarAnim`；传布尔值 = 覆盖 */
    anim,
    /**
     * 渲染器。`"scene"` = CSS 3D（矢量、要合成层），默认 canvas（位图）。
     *
     * ⚠️ 大尺寸（水印 520px）用 scene：canvas 要一张 828×828 的位图，
     *    scene 是切片，省**显存**（CPU 其实略贵一点）。
     */
    renderer,
    class: className,
  }: {
    avatar?: AvatarSpec | null;
    fallback: string;
    size?: number;
    state?: AvatarState;
    mood?: AvatarMood;
    label?: string;
    followPointer?: boolean;
    canFollow?: boolean;
    anim?: boolean;
    renderer?: AvatarOptions["renderer"];
    class?: string;
  } = $props();

  /** ⭐ 用户的外观偏好（外观页那五个开关） */
  const prefs = getAvatarPrefs();

  /**
   * ⭐ **实际生效的「跟不跟鼠标」**。
   *
   * 除了 prop / 全局设置，还多一道：**只有 `idle` 才跟**。
   *
   * ## 为什么（2026-11-12，煊：「a 只有空闲的时候才看鼠标 才是合理的」）
   *
   * 库的实现里，鼠标一开就**完全接管视线**：
   *
   * ```js
   * if (pose.eyeShape === 'pill') {
   *   pose.gazeX = mix(pose.gazeX, given[0] * share);   // ← 覆盖掉 thinking 的 gaze
   *   pose.gazeY = mix(pose.gazeY, given[1] * share);
   * }
   * ```
   *
   * 而 `thinking` 的「在思考」正是靠 `gazeX = 0.55, gazeY = -0.8`（往右上、眯眼）
   * 表达的 —— 被鼠标抢走之后就只剩「头歪 5 度」，32px 下根本看不出来。
   * ⚠️ 0.3.0 之后判据从 `mood === "idle"` 变成 `state === "idle"`（v0.2.1 只有 mood 一维）。
   *    `waiting` 也**不跟** —— 它歪头看向一边（`gazeX = 0.5`），那是「靠在旁边等着」，
   *    追着鼠标反而把这个姿态破坏掉。而 `waiting` 只会出现在**没选中**的侧栏项上，
   *    那里 `canFollow` 本来就是 `false`，两道口子都堵着。
   *
   * ⇒ **这既是语义问题（思考时注意力在里面，不该追着鼠标），也是可见性问题。**
   *
   * `happy` 不受影响（那时 `eyeShape === 'happy'`，眼睛变 `^^`，不走这支）。
   *
   * ⚠️ 动态开关是安全的：库的 `update()` 里 `followPointer` 走**引用计数**
   *    （`dom/pointer.js` 的 `users++`），最后一个头像放开时才卸全局监听。
   */
  const follow = $derived(
    canFollow && (followPointer ?? prefs.value.avatarFollow) && avatarState === "idle",
  );

  const animated = $derived(anim ?? prefs.value.avatarAnim);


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
   * ⚠️⚠️ 依赖里**只放 `avatar` 和元素本身** —— `state` / `mood` / `follow` /
   *    `still` 一律经 `untrack()` 取，**不许裸读**。
   *
   * ## 裸读会怎样（2026-11-21 实测，不是推测）
   *
   * `$effect` 的依赖是**运行时按读过什么**收集的。裸读 `avatarState` ⇒ 它一变
   * Svelte 就把整个 effect 重跑 ⇒ `destroy()` + 全新的 `mountAvatar()`。
   *
   * 而库的过渡状态（`animator.js` 里的 `shown`）是**实例私有**的：新实例第一帧
   * 直接就是目标姿态 ⇒ **420ms 的平滑过渡整个消失，画面跳变**。
   *
   * 实测四层证据：node 里直接喂 `createAnimator`（同实例有 blend、新实例没有）
   * → 页面里给 canvas 打标记（切状态后标记全丢 = 真重建了）→ 同样的实验加
   * `untrack` 后标记保留 → 逐帧抓图（有过渡 vs 一步到位）。
   *
   * ⚠️ 这个 bug 在 0.2.1 时代就有，但那时只有 `idle`/`thinking`/`happy`
   *    三个 mood，32px 下差异细微看不出来；0.3.0 的 `waiting`（横眼）是
   *    **形状级**差异，跳变才刺眼。
   *
   * 守门的是 `avatar-mount-deps.test.ts`（扫源码，防回退）。
   *
   * ⚠️ 0.3.0 的 `stateAge` **不需要我们传** —— animator 自己记「这个 state
   *    从什么时候开始」（`dom/mount.js:210` 把 `step.stateAge` 喂给 render）。
   *    所以 working 的丝带、done 的庆祝都从切状态那一刻算起，不会因为
   *    父组件重渲染而重置。
   */
  $effect(() => {
    const spec = avatar;
    const el = host;

    // ⚠️ 这一坨**只在 mount 那一刻取一次**（`untrack` 让它们不成为本 effect 的
    //    依赖）。之后它们的变化一律走下面的 `update()` —— 见上面那段长注释。
    const init = untrack(() => ({
      state: avatarState,
      mood,
      label,
      followPointer: follow,
      renderer,
      // ⚠️ `still: true` 才是「关动画」—— 库里没有 `animate: false` 这种写法，
      //    它的静帧模式就叫 `still`（输出一张不动的 SVG）
      still: !animated,
    }));

    // 先收掉旧的（spec 可能整个换了一个，或者被清空了）
    mounted?.destroy();
    mounted = null;

    if (!el || !spec) return;

    mounted = mountAvatar(el, {
      definition: toDefinition(spec),
      color: spec.color ?? undefined,
      ...init,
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
   * state / mood / label / followPointer 变了**只 update，不重建**。
   *
   * ⚠️ `followPointer` 也走这里 —— 库的 `update()` 内部会按引用计数
   *    装/卸全局指针监听（见 `dom/pointer.js`），不需要我们重建实例。
   */
  $effect(() => {
    if (!mounted) return;
    mounted.update({ state: avatarState, mood, label, followPointer: follow, still: !animated, renderer });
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

    ⚠️ 外层 `div` **留着的理由变了**（2026-11-21）：
       原来是为了让 thinking 三点浮到头像外（避开 `overflow-hidden` 的裁剪）。
       三点删了之后它只剩「定尺寸 + shrink-0」，**留着是为了不动布局**
       （外面还有 `span.av` 靠它撑 `margin-top` 的居中公式）。
  -->

  <div class="relative shrink-0" style="width: {size}px; height: {size}px;">
    <div
      bind:this={host}
      class={cn(
        "bg-muted overflow-hidden rounded-full",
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
      data-state={avatarState}
      data-mood={mood}
      data-follow={follow ? "1" : "0"}
      role={label ? "img" : "presentation"}
      aria-label={label || undefined}
    ></div>

  </div>
{:else}
  <!-- 没有 spec ⇒ 退回首字母，跟改造前一模一样 -->
  <div class="relative shrink-0" style="width: {size}px; height: {size}px;">
    <Avatar.Root class={className} style="width: {size}px; height: {size}px;">
      <Avatar.Fallback class="font-medium" style="font-size: {Math.round(size * 0.42)}px;">
        {fallback}
      </Avatar.Fallback>
    </Avatar.Root>

  </div>
{/if}
