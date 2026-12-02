/**
 * 更新 store —— 把 `model.ts` 的纯逻辑接到 `$state` + IPC 上（**薄**）。
 *
 * 按 AGENTS.md §1.4：业务规则在 `model.ts`（纯函数，可单测），
 * 这里只做三件事：持有状态、调 IPC、把结果装进 `$state`。
 */

import { ipc, isTauri } from "$lib/ipc";
import { UPDATE_PROGRESS_EVENT } from "$lib/ipc/contract";
import {
  FIRST_CHECK_DELAY_MS,
  HEARTBEAT_INTERVAL_MS,
  IDLE,
  fromRust,
  hasPendingUpdate,
  shouldAutoCheck,
  type UpdateUiState,
} from "./model";

/** 上次**自动**检查的时间戳（毫秒）。手动检查不写这个。 */
const LAST_AUTO_KEY = "legion.update.lastAutoCheckAt";
/** 用户点过「以后再说」的那个版本 —— 同一个版本不再自动弹。 */
const DISMISSED_KEY = "legion.update.dismissedVersion";

/**
 * localStorage 读写 —— **失败不致命**。
 *
 * 隐私模式 / 无 localStorage 的环境（测试、外部 viewer）下 `localStorage`
 * 可能抛异常。这两条只是「少查一次 / 多弹一次」，不该让整个功能挂掉。
 */
function readStored(key: string): string | null {
  try {
    return globalThis.localStorage?.getItem(key) ?? null;
  } catch {
    return null;
  }
}

function writeStored(key: string, value: string): void {
  try {
    globalThis.localStorage?.setItem(key, value);
  } catch {
    /* 存不进去就存不进去 */
  }
}

function clearStored(key: string): void {
  try {
    globalThis.localStorage?.removeItem(key);
  } catch {
    /* 删不掉就算了 —— 下一次 `check` 还会再试一遍 */
  }
}

/**
 * ⚠️ 导出工厂（不是只导出单例）：单测要能建一个干净的实例 ——
 * 共享单例的 `$state` 会跨用例串。用法跟 `mcp/store.svelte.ts` 的 `createMcpStore` 一样。
 */
export function createUpdateStore() {
  let state = $state<UpdateUiState>(IDLE);
  /** 弹窗开关 —— 跟 `state` 分开：同一个相位可能「弹窗关着但状态还在」 */
  let dialogOpen = $state(false);
  /** 有 IPC 在飞（防连点） */
  let busy = $state(false);

  /** 下载进度的取消订阅句柄 */
  let unlisten: (() => void) | null = null;

  /**
   * 本次会话里**最后一次确认可用**的版本号。
   *
   * ⚠️ 跟 `state` 分开存，因为 `discard()`（「以后再说」）会把 `state` 清成 `idle`，
   * 但「我知道有个新版」这个事实**没变** —— 角标靠它继续亮。
   * 详见 `model.ts` 的 `hasPendingUpdate()`。
   */
  let knownVersion = $state<string | null>(null);

  /**
   * ⚠️ **外部浏览器 viewer 里没有更新这回事**。
   *
   * 那个页面由 `local_server` 供，`ipc` 是 http 适配器 —— 后端根本没有
   * `update_check` 这条路由。而且「一个标签页检查桌面应用的更新」语义上就不成立。
   */
  const supported = isTauri;

  async function subscribeProgress(): Promise<void> {
    if (unlisten) return;
    unlisten = await ipc.listen(UPDATE_PROGRESS_EVENT, (p) => {
      // 只在「下载中」这个相位更新进度 —— 其它相位收到进度事件说明状态错位了
      if (state.phase !== "downloading") return;
      state = { ...state, downloaded: p.downloaded, total: p.total };
    });
  }

  function unsubscribeProgress(): void {
    unlisten?.();
    unlisten = null;
  }

  /**
   * 检查更新。
   *
   * @param manual 用户在菜单里点的。**手动检查永远真查**（不受 24h 节流），
   *               也不写 `lastAutoCheckAt` —— 那个戳只记「自动」那一路。
   */
  async function check(manual: boolean): Promise<void> {
    if (!supported || busy) return;
    busy = true;
    state = { phase: "checking" };
    if (manual) dialogOpen = true;
    try {
      const result = await ipc.call("updateCheck", {});
      state = fromRust(result);

      // ⚠️ `knownVersion` 必须在这里跟 `state` 一起维护 —— 它是「有没有未处理的更新」
      //    的第二份输入，漏了它就只有「available 那一瞬间」有角标。
      if (state.phase === "available") {
        knownVersion = state.version;
      } else if (state.phase === "up-to-date") {
        // 已经是最新 ⇒ 之前「以后再说」记下的版本号作废。
        // 不清的话，用户装上新版重启后角标会一直亮着（假提醒，比不提醒更坏）。
        knownVersion = null;
        clearStored(DISMISSED_KEY);
      }

      if (manual) {
        dialogOpen = true;
      } else if (state.phase === "available") {
        // 自动检查发现新版本 ⇒ 弹一次（用户要的「提示」）。
        // 但他点过「以后再说」的这个版本就不再打扰 —— 手动点菜单项仍然能看到。
        const dismissed = readStored(DISMISSED_KEY);
        if (dismissed !== state.version) dialogOpen = true;
      }
      // ⚠️ 自动检查**失败不弹窗**：启动时冒一个「检查更新失败」的对话框
      //    比不提示更烦，而且用户此刻也做不了什么。红点/菜单文案照样反映失败。
    } catch (err) {
      // 走到这里说明 IPC 本身炸了（命令没注册 / 序列化失败），不是更新器报的错。
      state = { phase: "failed", reason: "unknown", message: String(err) };
      if (manual) dialogOpen = true;
    } finally {
      busy = false;
      if (!manual) writeStored(LAST_AUTO_KEY, String(Date.now()));
    }
  }

  /**
   * 启动时的自动检查。
   *
   * ⚠️ **延迟调用**（调用方负责 `setTimeout`）：启动那几秒要留给
   * 「读记忆 / 起 agent / 连 MCP」，一个更新查询抢在前面会拖慢首屏。
   */
  async function autoCheck(): Promise<void> {
    if (!supported) return;
    const raw = readStored(LAST_AUTO_KEY);
    const last = raw === null ? null : Number(raw);
    if (!shouldAutoCheck(Number.isFinite(last) ? last : null, Date.now())) return;
    await check(false);
  }

  /**
   * 启动自动检查循环（**心跳**）—— 返回 teardown。
   *
   * ## 为什么要有「循环」而不是只查一次
   *
   * legion 是**常驻应用**：一个进程开着好几天。只查一次 = 这个月只查一次，
   * 发版当天根本到不了用户。
   *
   * ## 两层间隔（别混）
   *
   * | 层 | 间隔 | 用于什么 |
   * |---|---|---|
   * | tick（心跳） | `HEARTBEAT_INTERVAL_MS` = 5min | 读一次 localStorage 时间戳，**不发请求** |
   * | 真检查 | `AUTO_CHECK_INTERVAL_MS` = 30min | 由 `shouldAutoCheck` 把关 |
   *
   * tick 必须短于检查间隔（否则 `>=` 边界会把实际间隔撑成两倍），
   * 推导在 `model.ts` 的 `HEARTBEAT_INTERVAL_MS` 注释里。
   *
   * ## 两个触发点
   *
   * ① `setInterval` 心跳；
   * ② `visibilitychange` → 窗口重新可见时立刻补一次。
   *    防的是 WebView2 在窗口最小化时把后台定时器节流/冻结 ——
   *    ⚠️ 这条是**推断，没实测过**（把窗口最小化放 30 分钟再恢复，看有没有补查）。
   *    即使没节流，它也只是一个空跑的 `shouldAutoCheck()`，无害。
   *
   * ⚠️ 为什么不把「首次检查」也交给心跳：首次要**晚 8 秒**（避开读记忆 / 起 agent 的高峰），
   *    而心跳是等间隔的。两者分开写更直白。
   */
  function startAutoCheckLoop(): () => void {
    if (!supported) return () => {};

    const firstTimer = setTimeout(() => void autoCheck(), FIRST_CHECK_DELAY_MS);

    const tick = (): void => {
      // `autoCheck()` 内部有 `shouldAutoCheck` 把关，这里无脑叫 ——
      // 没到 30 分钟它就立刻返回，不发请求。
      void autoCheck();
    };
    const heartbeat = setInterval(tick, HEARTBEAT_INTERVAL_MS);

    const onVisible = (): void => {
      if (globalThis.document?.visibilityState === "visible") tick();
    };
    globalThis.document?.addEventListener("visibilitychange", onVisible);

    return () => {
      clearTimeout(firstTimer);
      clearInterval(heartbeat);
      globalThis.document?.removeEventListener("visibilitychange", onVisible);
    };
  }

  /** 下载已检查出来的那一版（**下完已经验过签名**）。 */
  async function download(): Promise<void> {
    if (!supported || busy) return;
    if (state.phase !== "available") return;
    const version = state.version;
    busy = true;
    state = { phase: "downloading", version, downloaded: 0, total: null };
    await subscribeProgress();
    try {
      const result = await ipc.call("updateDownload", { expectedVersion: version });
      state = fromRust(result);
    } catch (err) {
      state = { phase: "failed", reason: "unknown", message: String(err) };
    } finally {
      busy = false;
      unsubscribeProgress();
    }
  }

  /**
   * 安装。
   *
   * ## ⚠️ Windows 上这个 `await` **永远不会回来**
   *
   * 插件拉起 msi 安装器之后直接 `process::exit(0)` —— 整个 webview 也没了。
   * 所以这里的 `catch` 在 Windows 上正常情况下**不会**执行；
   * 它只在「真失败」（写盘失败 / deb 装不上）时跑。
   *
   * ⇒ 界面在调用之后就该显示「正在安装，应用将关闭」，**不要**挂一个
   *   「安装中…」的转圈等它回来。
   */
  async function install(): Promise<void> {
    if (!supported || busy) return;
    if (state.phase !== "downloaded") return;
    const version = state.version;
    busy = true;
    state = { phase: "installing", version };
    try {
      const result = await ipc.call("updateInstall", { expectedVersion: version });
      state = fromRust(result);
      // `installed` ⇒ macOS / Linux：提示「重启生效」（界面给按钮）。
      // Windows 走不到这里。
    } catch (err) {
      state = { phase: "failed", reason: "install_failed", message: String(err) };
    } finally {
      busy = false;
    }
  }

  /** 丢掉手上的更新（「以后再说」）—— 把后端那几十 MB 字节还回去。 */
  async function discard(): Promise<void> {
    const version = state.phase === "available" || state.phase === "downloaded" ? state.version : null;
    if (supported) {
      void ipc.call("updateDiscard", {}).catch(() => {
        /* 丢不掉就算了，进程退出时自然释放 */
      });
    }
    if (version) writeStored(DISMISSED_KEY, version);
    // ⚠️ `knownVersion` **不清**：丢掉的是下载缓存，「有新版本」这个事实没变。
    //    角标会继续亮着（只是不再弹窗）—— 否则下一次自动检查发现
    //    `dismissed === version` 不弹窗、相位又回到 idle，用户彻底不知道新版还在。
    dialogOpen = false;
    state = IDLE;
  }

  /** 重启到新版本（macOS / Linux 装完之后）。 */
  function relaunch(): void {
    if (!supported) return;
    void ipc.call("updateRelaunch", {}).catch(() => {
      /* 进程都要退了，报错没人看得到 */
    });
  }

  function open(): void {
    dialogOpen = true;
  }

  function close(): void {
    // ⚠️ 关窗**不等于**放弃：`downloaded` 相位关掉弹窗，包还在内存里，
    //    再点菜单项还能继续装。真放弃要走 `discard()`。
    dialogOpen = false;
  }

  return {
    /** 当前相位 */
    get state() {
      return state;
    },
    /** 弹窗开着没（⚠️ 叫 `isOpen` 不叫 `open` —— 下面那个 `open()` 是动作，同名会撞） */
    get isOpen() {
      return dialogOpen;
    },
    /** 有 IPC 在飞 */
    get busy() {
      return busy;
    },
    /** 这个环境支不支持更新（外部浏览器 viewer 里为 false） */
    get supported() {
      return supported;
    },
    /** 菜单项 / 账户条目要不要加一个小红点 */
    get hasPendingUpdate() {
      return hasPendingUpdate(state, knownVersion);
    },
    check,
    autoCheck,
    startAutoCheckLoop,
    download,
    install,
    discard,
    relaunch,
    open,
    close,
  };
}

/**
 * ⚠️ 全局单例：`App.svelte` 的菜单项和 `UpdateDialog.svelte` 必须是**同一份**状态，
 * 否则「菜单里点了检查，弹窗不更新」。
 */
export const updater = createUpdateStore();
