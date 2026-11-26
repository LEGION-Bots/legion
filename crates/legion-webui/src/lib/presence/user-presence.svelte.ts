/**
 * **用户在场感知的前端薄层**（issue #155）。
 *
 * ## 它只做四件事
 *
 * 1. 把 DOM 交互（节流后）报给 Rust
 * 2. 把窗口可见性变化报给 Rust
 * 3. 定时**读回**状态（给 badge 和设置页自检行）
 * 4. 手动状态 / 阈值的两个写入口
 *
 * ## ⚠️⚠️ 判据全在 Rust，这里一个都不许自己算
 *
 * 「多少算久」「手动压不压推断」—— 全在
 * `legion_core::sensing::evaluate_presence`（纯函数，20 条单测 + 6 组负向注入）。
 *
 * 这里**唯一**做的判断是「要不要刷新显示」，不是「现在是什么状态」。
 * 一旦这里开始自己推 presence，就会有两份判据（Rust 一份喂 agent、前端一份画界面），
 * 迟早漂成「badge 说在场、agent 以为你走了」—— 那种不一致用户根本查不出来。
 *
 * ## ⚠️ 为什么上报要节流到 5 秒
 *
 * `mousemove` 一秒能来几百个。每个都 `invoke` 一次 = IPC 打爆 + 主线程抖。
 * 而感知只需要「最后一次活动**大概**在什么时候」——
 * 阈值最小 10 秒，5 秒的粒度绰绰有余（最坏误差 5 秒，相对 10 秒阈值是 50%，
 * 但那是最小阈值；默认 600 秒时误差 0.8%，无意义）。
 *
 * ## ⚠️ 为什么不用事件推送（`domain:changed` 那套）
 *
 * 状态会**自己变**（用户不动了、超时了），没有任何「提交点」能 emit。
 * 而且这个状态是平台级的、变化频率低 ⇒ 轮询比加观察者简单。
 *
 * ⚠️ 但轮询间隔要短于「用户能感觉到的延迟」：
 * 「用户从离开状态回来」这个方向上，badge 要立刻灭（见 `reportActivity` 里的补刷）。
 */

import { ipc } from "$lib/ipc";

/** 上报节流：最多 5 秒一次。 */
const ACTIVITY_THROTTLE_MS = 5000;

/**
 * 轮询间隔。
 *
 * ⚠️ 10 秒的取舍：
 * - 更短 ⇒ `userPresenceState` 是纯内存读、很廉价，再短也不心疼
 * - 更长 ⇒ 「超时自动变 away」会晚最多这么久才反映到 badge 上
 *
 * 挑 10 秒是因为**最坏延迟 = 10 秒**，而最小阈值是 10 秒
 * ⇒ 验收时把阈值拖到 10 秒、不动鼠标，badge 会在 10–20 秒内亮起来，一眼能看到。
 */
const POLL_MS = 10_000;

/** 一次在场快照 —— 形状跟 `contract.ts` 的 `userPresenceState.result` 一致。 */
export type PresenceView = {
  presence: "present" | "away" | "unknown";
  manual: boolean;
  idleSecs: number | null;
  thresholdSecs: number;
};

/** 初始值：`unknown`（**不是 present**，也不是 away）—— 同 Rust 侧的判据。 */
const UNKNOWN: PresenceView = {
  presence: "unknown",
  manual: false,
  idleSecs: null,
  thresholdSecs: 600,
};

export function createUserPresenceStore() {
  let view = $state<PresenceView>({ ...UNKNOWN });

  /** 拉过至少一次没（区分「还没拉到」和「拉到了是 unknown」）。 */
  let loaded = $state(false);

  /** 上次上报的时刻（本地时钟，只用来节流 —— **不参与状态判断**）。 */
  let lastReportAt = 0;

  /** 在飞标记，防并发（跟 `background-ring` 同一个理由）。 */
  let inflight = false;

  /**
   * 读一次状态。
   *
   * ⚠️ 失败**不清空** `view` —— 清空会让 badge 闪一下消失。
   * 保留上一次的值更接近真相：IPC 抖一下不代表用户走了。
   * （但第一次就失败 ⇒ 停在 `unknown`，那时 badge 本来也不显示。）
   */
  async function refresh(): Promise<void> {
    if (inflight) return;
    inflight = true;
    try {
      const v = await ipc.call("userPresenceState", {});
      view = v;
      loaded = true;
    } catch {
      // 刻意不 log：10 秒一次，失败会刷屏；而且这是「读不到」不是「出错了」。
    } finally {
      inflight = false;
    }
  }

  /**
   * 报一次「用户有真实交互」。**节流到 5 秒一次。**
   *
   * ## ⭐ 一个只在需要时做的补刷
   *
   * 上报本身不改 `view`（那是 Rust 的事）。但如果当前显示的是**非 present**
   * （用户刚从 away 回来、或手动离开后动了鼠标），就要**立刻**刷新 ——
   * 否则 badge 要等下一次轮询（最多 10 秒）才灭，而「我回来了却还挂着离开」
   * 是用户最容易注意到的那种错。
   *
   * ⚠️ 手动离开**不会**因此撤销（那是 Rust 的语义，煊拍板的）——
   * 这里只是让界面如实反映「还是 away(manual)」。
   */
  function reportActivity(): void {
    const now = Date.now();
    if (now - lastReportAt < ACTIVITY_THROTTLE_MS) return;
    lastReportAt = now;

    void ipc.call("reportUserActivity", {}).catch(() => {
      // 上报失败无所谓：下一次交互会再报，而且**没有上报 ≠ 用户不在**
      // （Rust 侧是「没收到过信号 ⇒ Unknown」，不是 Away）。
    });

    if (view.presence !== "present") {
      void refresh();
    }
  }

  /**
   * 窗口可见性变了。
   *
   * ⭐ 这里**立刻**上报并且**立刻**刷新 —— 可见性是最强、最实时的信号，
   * 没理由等轮询。
   */
  function reportVisible(visible: boolean | null): void {
    void ipc
      .call("setUserVisible", { visible })
      .then(() => refresh())
      .catch(() => {});
  }

  /** 用户手动切「在场 / 离开」。返回后立刻刷新（不等轮询）。 */
  async function setManualAway(away: boolean): Promise<void> {
    // 乐观更新：先把假想状态画出来，避免手感上的顿挫。
    // ⚠️ 但**随后必须 refresh** —— 以 Rust 的返回为准，
    //    乐观值只活到那一刻（否则兜不住「写入失败」）。
    view = {
      ...view,
      presence: away ? "away" : "present",
      manual: away,
      idleSecs: away ? null : view.idleSecs,
    };
    try {
      await ipc.call("setUserManualAway", { away });
    } catch {
      // 写失败 ⇒ 下面那行 refresh 会把真实值拉回来。
    }
    await refresh();
  }

  /**
   * 改阈值（设置页滑块）。**返回钳制后的实际值**。
   *
   * ⚠️ 不用乐观更新：这里的返回值就是真值（Rust 钳过），直接用。
   */
  async function setThreshold(secs: number): Promise<number> {
    try {
      const actual = await ipc.call("setUserIdleThreshold", { secs });
      view = { ...view, thresholdSecs: actual };
      return actual;
    } catch {
      return view.thresholdSecs;
    }
  }

  /**
   * 挂 DOM 监听 + 起轮询。**返回清理函数**（`onMount` 里直接 `return`）。
   *
   * ## ⚠️ 监听选哪几个事件
   *
   * | 事件 | 为什么 |
   * |---|---|
   * | `pointerdown` / `pointermove` | 鼠标 —— **`pointermove` 覆盖 `mousemove`**（含触控笔/触摸） |
   * | `keydown` | 键盘 |
   * | `wheel` | 滚轮 —— 读长文的主要交互，**不监听它就会误判「读长文=离开」** |
   * | `touchstart` | 触摸屏（将来） |
   *
   * ⚠️ **用 `capture: true` + `passive: true`**：
   * - capture：事件可能在某个组件里被 `stopPropagation` 吃掉
   * - passive：滚动性能（浏览器不会等我们）
   *
   * ## ⚠️ 可见性：两个来源，都要
   *
   * | 来源 | 覆盖什么 |
   * |---|---|
   * | `document.visibilitychange` | 最小化 / 切 tab |
   * | `window.focus` / `blur` | 窗口失焦（被别的 app 抢走） |
   *
   * 只监听前者会漏掉「点开别的窗口但 legion 没最小化」—— 那是**最常见**的离开姿态。
   */
  function bind(): () => void {
    const activity = () => reportActivity();

    // ⚠️ `pointermove` 在快速移动时也会高频触发 —— 但 `reportActivity` 自己有节流，
    //    所以这里不需要再 throttle 一次（两层节流容易互相干扰）。
    const events: (keyof WindowEventMap)[] = [
      "pointerdown",
      "pointermove",
      "keydown",
      "wheel",
      "touchstart",
    ];
    for (const e of events) {
      window.addEventListener(e, activity, { capture: true, passive: true });
    }

    const onVisibility = () => reportVisible(!document.hidden);
    const onFocus = () => reportVisible(true);
    const onBlur = () => reportVisible(false);

    document.addEventListener("visibilitychange", onVisibility);
    window.addEventListener("focus", onFocus);
    window.addEventListener("blur", onBlur);

    // 启动时先报一次当前可见性 + 拉一次状态。
    reportVisible(!document.hidden);
    void refresh();

    const timer = setInterval(() => void refresh(), POLL_MS);

    return () => {
      for (const e of events) {
        window.removeEventListener(e, activity, { capture: true });
      }
      document.removeEventListener("visibilitychange", onVisibility);
      window.removeEventListener("focus", onFocus);
      window.removeEventListener("blur", onBlur);
      clearInterval(timer);
    };
  }

  return {
    /** 当前快照（只读给界面用）。 */
    get view() {
      return view;
    },
    /** 拉过至少一次没。 */
    get loaded() {
      return loaded;
    },
    /**
     * ⭐ **badge 要不要显示** —— 唯一决定它的地方。
     *
     * 判据（煊 2026-11-26）：「active 不显示，其他状态都显示」。
     *
     * ⚠️ `unknown` **不显示** —— 那是「还不知道」，不是「不在」。
     * 显示它会让人以为系统在报「你走了」，而其实它只是还没同步。
     * 同 Rust 侧 `Unknown` 不注入的判据。
     *
     * ⚠️ 这是**三态到「显示/不显示」的投影**，不是第二份判据：
     *   输入只有 `view.presence` 一个字段，没有别的推导。
     */
    get badgeVisible(): boolean {
      return view.presence === "away";
    },
    bind,
    refresh,
    setManualAway,
    setThreshold,
  };
}

export type UserPresenceStore = ReturnType<typeof createUserPresenceStore>;

/**
 * 单例 —— **全 app 一份**（跟 `getSubmitModeStore` 同一个理由）。
 *
 * ⚠️ 不能让 `App.svelte` 和 `GeneralSection.svelte` 各造一个：
 * 那样两边各有自己的 `view` 和轮询定时器 ——
 * badge 和设置页自检行会看到**两个不同时刻**的快照，而且 DOM 监听会被挂两遍
 * （上报翻倍，虽然不致命，但「同一个状态两个实例」本身就是 bug 温床）。
 */
let singleton: UserPresenceStore | null = null;

export function getUserPresenceStore(): UserPresenceStore {
  if (!singleton) singleton = createUserPresenceStore();
  return singleton;
}
