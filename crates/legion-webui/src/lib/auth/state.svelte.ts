/**
 * **登录态**（issue #552 / #594 接线）—— 已经接上真 IPC。
 *
 * ## ⚠️⚠️ 唯一事实源是 `~/.legion/session.toml`，**不是这里**
 *
 * 接真线之前本文件用 `sessionStorage` 存 mock 登录态。**那层已经删掉了**，理由是结构性的：
 *
 * | 留着 sessionStorage | 后果 |
 * |---|---|
 * | 浏览器存一份、磁盘存一份 | **两个事实源** ⇒ 谁先谁后都要处理 |
 * | 用户在别处 logout / refresh_token 过期 | 前端仍显示「已登录」，点什么都报 401 |
 * | 用户手动删了 `session.toml` | 同上 —— 界面在撒谎 |
 *
 * ⇒ 登录态**只从 `authState` 读**（Rust 侧读磁盘）。这里的内存 `$state`
 * 只是「最近一次读到的快照」，不是权威。
 *
 * ## ⚠️ 为什么抽 `AuthApi` 而不是直接 `ipc.call`
 *
 * 跟原来抽 `AuthStorage` 同一个理由：vitest 跑在 node 环境，
 * 直接 `ipc.call` 就得把整套 IPC 打桩进来。抽象一层之后：
 *
 * - 生产：`ipcAuthApi()` → `ipc.call(...)`
 * - 测试：`memoryAuthApi(...)` → 纯内存
 *
 * ## ⚠️ 所有动作都是 async，并且**会真阻塞 2-5 秒**
 *
 * `requestCode` / `signIn` / `signOut` 底下是同步 `ureq`，Rust 侧用
 * `spawn_blocking` 挪走了，但**用户确实要等**。
 * ⇒ 界面必须转圈 / 禁用按钮，不然他会连点三次发三封邮件。
 */

import { getAccountStore } from "$lib/account/store.svelte";
import { ipc } from "$lib/ipc";
import type { AuthChannel, AuthFailureReason, AuthResult } from "$lib/ipc/contract";

/**
 * 渠道类型**只在 `contract.ts` 定义一次**，这里只转发。
 *
 * ⚠️ 曾经这里也写了一份 `export type AuthChannel = "email" | "phone"` ——
 * 两份同形同名，改一处漏一处，这次改 `sms` 正好撞上。
 */
export type { AuthChannel };

/** 登录流程的阶段 */
export type AuthPhase = "email" | "code";

/** 验证码位数（服务端 `POST /v1/auth/{email,sms}/code` 回 `ttl: 300`） */
export const CODE_LENGTH = 6;

/**
 * 重发倒计时秒数。
 *
 * ⚠️ 服务端给的是 **验证码 5 分钟有效**（`ttl: 300`），那是「这个码多久过期」。
 * 60 秒是「多久能再要一条」—— 两件事，别混。
 */
export const RESEND_SECONDS = 60;

/**
 * 邮箱格式校验 —— **只判形状，不判真假**。
 *
 * ⚠️ 刻意的宽松：`a@b.c` 就过。做严格 RFC 5322 是自找麻烦，
 * 而且真正的校验在服务端（发不出去才知道）。
 * 这里唯一的作用是「别让用户点了按钮才被告知少打个 @」。
 */
export function isEmailShaped(v: string): boolean {
  const s = v.trim();
  if (s.length < 3 || s.length > 254) return false;
  return /^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(s);
}

/** 验证码形状校验：恰好 6 位数字 */
export function isCodeShaped(v: string): boolean {
  return new RegExp(`^\\d{${CODE_LENGTH}}$`).test(v.trim());
}

/**
 * 手机号形状校验 —— **只判形状，不判真假**。
 *
 * 接受：
 * - `13800138000`（11 位，1 开头）
 * - `+8613800138000` / `8613800138000`（带区号）
 * - 中间带空格/横线：`138 0013 8000` / `138-0013-8000`
 *
 * ⚠️ 只认中国大陆手机号形态（11 位 / 1 开头）。
 *    国际号留到真有人用时再说 —— 现在放宽成「任意数字」只会让“少打一位”
 *    这种真错误漏过去。真实能否发出，服务端说了算。
 */
export function isPhoneShaped(v: string): boolean {
  const digits = v.replace(/[\s\-()]/g, "");
  // 去掉 +86 / 86 前缀
  const body = digits.replace(/^\+?86/, "");
  return /^1\d{10}$/.test(body);
}

/**
 * 按渠道校验输入框里的东西。
 *
 * ⚠️ **一处定义** —— 提交、按钮可用性、错误文案都读它，
 *    别在组件里再写一份 `channel === "email" ? isEmailShaped : ...`
 *    （两份判断一定会分叉，然后出现「按钮亮了但提交报错」）。
 *
 * ⚠️ 渠道值现在是 `"email" | "sms"`（**不是** `"phone"`），判据是「不是邮箱就是手机」，
 *    所以这里仍然只分两支 —— 加第三条通道（比如语音）时才需要改这里。
 */
export function isIdentifierShaped(channel: AuthChannel, v: string): boolean {
  return channel === "email" ? isEmailShaped(v) : isPhoneShaped(v);
}

/**
 * 登录态变了之后，让**账户信息也重新读一遍**。
 *
 * ## ⚠️⚠️ 这个坑是真的撞到的（2026-11-16 在浏览器里点出来的）
 *
 * 登录成功后 `Root` 切到了主界面，但**侧栏还写着「未登录」**。
 *
 * 原因：这里有**两个** $state —— 本文件的 `signedIn`、以及
 * `account/store.svelte.ts` 里的 `info`。Rust 侧的 `invalidate_cache()`
 * 只清了 Rust 那份缓存，**前端的 `info` 没人动**。
 *
 * ⇒ 登录态和账户信息是**同一条因果链**（换人了 ⇒ 余额/身份都变），
 *    所以刷新也必须一起发生。放在这里而不是让每个组件自己记得调 ——
 *    「记得调」等于等着漏。
 *
 * ⚠️ `load()` 内部有 `if (loading) return`，重复调用是安全的。
 */
function refreshAccount(): void {
  // 不 await：账户信息是侧栏的装饰，不值得让登录流程等它
  void getAccountStore().load();
}

/**
 * 把用户敲的手机号洗干净（只留数字和开头的 `+`）。
 *
 * ⚠️ 只洗**空格和横线**这类分隔符，**不洗掉 `+`**：
 *    区号是它的一部分，抹了会让 `+8613800138000` 变成 `8613800138000`，
 *    后者也是合法写法，但改变了用户输入的东西 —— 不到必要时不动它。
 */
export function normalizePhoneInput(raw: string): string {
  return raw.replace(/[^\d+]/g, "").slice(0, 16);
}

/**
 * 把用户敲进来的验证码洗成「只留数字、最多 6 位」。
 *
 * ⚠️ 在 `oninput` 里用，而不是在提交时校验 —— 用户从邮件里复制
 * 「您的验证码是 123456」粘进来时，洗一遍能直接可用，而不是报错让他自己挑。
 */
export function normalizeCodeInput(raw: string): string {
  return raw.replace(/\D/g, "").slice(0, CODE_LENGTH);
}

// ─────────────────────────────────────────────────────────────
// 与 Rust 之间的那一层（可替身）
// ─────────────────────────────────────────────────────────────

/** Rust 侧报的登录态 */
export type RemoteAuthState = {
  signedIn: boolean;
  identifier: string | null;
};

/**
 * 四件事的最小接口。
 *
 * ⚠️ 形状**照抄 `contract.ts`**，不在这里重新发明：多一层自己的类型，
 * 就得为「两边不一致」写翻译，而翻译迟早会漂。
 */
export type AuthApi = {
  state(): Promise<RemoteAuthState>;
  requestCode(channel: AuthChannel, target: string): Promise<AuthResult>;
  login(identifier: string, code: string): Promise<AuthResult>;
  logout(): Promise<AuthResult>;
};

/**
 * 生产实现 —— 走 Tauri IPC。
 *
 * ⚠️ 这里**不做任何错误翻译**：Rust 已经在 `AuthResult.reason` 里把话说明白了，
 * 前端再包一层就等于给同一件事造第二个说法。
 */
export function ipcAuthApi(): AuthApi {
  return {
    state: () => ipc.call("authState", {}),
    requestCode: (channel, target) => ipc.call("authRequestCode", { channel, target }),
    login: (identifier, code) => ipc.call("authLogin", { identifier, code }),
    logout: () => ipc.call("authLogout", {}),
  };
}

/** 内存实现（单测用）—— 行为可编程，不碰 IPC。 */
export function memoryAuthApi(seed: Partial<RemoteAuthState> = {}): AuthApi & {
  /** 当前假的「磁盘状态」，测试里可直接改它模拟「别处改了」 */
  readonly remote: RemoteAuthState;
  /** 记下每次调用，供断言 */
  readonly calls: Array<{ op: string; args: unknown[] }>;
  /** 下一次某个动作返回的失败原因（用过一次就清） */
  failNext(op: "requestCode" | "login" | "logout", reason: AuthFailureReason): void;
} {
  const remote: RemoteAuthState = {
    signedIn: seed.signedIn ?? false,
    identifier: seed.identifier ?? null,
  };
  const calls: Array<{ op: string; args: unknown[] }> = [];
  const pending = new Map<string, AuthFailureReason>();

  function takeFail(op: string): AuthResult | null {
    const reason = pending.get(op);
    if (!reason) return null;
    pending.delete(op);
    // i18n-exempt: 测试替身的内部标记，永远到不了界面（生产实现是 ipcAuthApi）
    return { ok: false, reason, message: `(test-injected) ${reason}` };
  }

  return {
    remote,
    calls,
    failNext(op, reason) {
      pending.set(op, reason);
    },
    async state() {
      calls.push({ op: "state", args: [] });
      return { ...remote };
    },
    async requestCode(channel, target) {
      calls.push({ op: "requestCode", args: [channel, target] });
      return takeFail("requestCode") ?? { ok: true };
    },
    async login(identifier, code) {
      calls.push({ op: "login", args: [identifier, code] });
      const failure = takeFail("login");
      if (failure) return failure;
      // ⚠️ 成功之后**远端状态要真的变** —— 否则「登录完刷新又变未登录」
      //    这种 bug 在测试里复现不出来
      remote.signedIn = true;
      remote.identifier = identifier;
      return { ok: true };
    },
    async logout() {
      calls.push({ op: "logout", args: [] });
      const failure = takeFail("logout");
      // ⚠️ 失败时**不改远端状态** —— 这正是 Rust 侧「网络失败保留 session」
      //    的镜像行为，测试要能验到前端也没把界面切成已退出
      if (failure) return failure;
      remote.signedIn = false;
      remote.identifier = null;
      return { ok: true };
    },
  };
}

// ─────────────────────────────────────────────────────────────
// store
// ─────────────────────────────────────────────────────────────

export function createAuthStore(
  api: AuthApi = ipcAuthApi(),
  /**
   * 登录态变了之后的副作用（默认刷新账户信息）。
   *
   * ⚠️ 做成参数是为了**能被测试看见** —— 全局单例不好 spy，
   * 而「登录完侧栏还说未登录」正是这条副作用漏了造成的真 bug（见 [`refreshAccount`]）。
   */
  onAuthChanged: () => void = refreshAccount,
) {
  /**
   * 登录态 —— 界面读它。
   *
   * ⚠️ 它是**快照不是权威**：权威在 `~/.legion/session.toml`。
   * 别在别处再存一份 `isLoggedIn`（两份一定会分叉）。
   */
  let signedIn = $state(false);
  /** 登录用的邮箱 / 手机号（未登录 = 空串） */
  let identifier = $state("");
  /** 当前选的是哪条路（邮箱 / 手机）—— 就在第一步的 tab 里切 */
  let channel = $state<AuthChannel>("email");
  /** 流程阶段（登录页内部用） */
  let phase = $state<AuthPhase>("email");
  /** 是否已经从磁盘读过一次（区分「还没读」和「读了但没有」） */
  let ready = $state(false);
  /** 正在等 Rust 回来（**真会等 2-5 秒**）—— 界面据此禁用按钮 */
  let busy = $state(false);
  /** 上一次动作的失败原因（`null` = 没有错误） */
  let error = $state<AuthFailureReason | null>(null);

  /**
   * 从磁盘读一次登录态。
   *
   * ⚠️ **启动时必须有结果才渲染主界面**（`Root.svelte` 的 `{#if auth.signedIn}`），
   * 所以这个函数是 async，`ready` 就成了「读没读过」的唯一判据。
   * 没读过的时候 `signedIn` 是 `false` —— 那是安全的默认（宁可显示登录页，
   * 也不要把没登录的人放进主界面）。
   */
  async function load(): Promise<void> {
    try {
      const s = await api.state();
      signedIn = s.signedIn;
      identifier = s.identifier ?? "";
    } catch {
      // ⚠️ 读不到就按未登录 —— 把异常往上抛会让整个应用白屏，
      //    而「显示登录页」永远是个可用的降级
      signedIn = false;
      identifier = "";
    } finally {
      ready = true;
      // ⭐ 读到「已登录」⇒ 侧栏要立刻是对的，不能等用户点开设置才拉。
      //    这一句同时覆盖两条路径：**启动**（首次 load）和 **登录成功**（`signIn` 里再 load）。
      //
      // ⚠️ 为什么只 `if (signedIn)`：登出后 `signedIn` 是 false，这里不会刷 ——
      //    所以 `signOut()` 里**必须自己调一次**（否则侧栏一直挂着上一个人的名字）。
      if (signedIn) onAuthChanged();
    }
  }

  /** 切到邮箱/手机 —— 只影响第一步的输入形式 */
  function setChannel(next: AuthChannel): void {
    channel = next;
    error = null;
  }

  /**
   * 发验证码。
   *
   * 返回 `true` = 真的发出去了（界面才该进入下一步、开始倒计时）。
   *
   * ⚠️ **发码失败时不能进下一步**：进去以后用户看着一个空的验证码框，
   * 等一条永远不会来的短信。
   */
  async function requestCode(target: string): Promise<boolean> {
    if (busy) return false;
    busy = true;
    error = null;
    const trimmed = target.trim();
    try {
      const r = await api.requestCode(channel, trimmed);
      if (!r.ok) {
        error = r.reason;
        return false;
      }
      identifier = trimmed;
      phase = "code";
      return true;
    } catch (e) {
      // 只有 IPC 本身炸了（命令没注册 / 序列化失败）才会到这 —— 那是我们的 bug
      error = "unknown";
      console.error("[auth] 发验证码 IPC 失败", e);
      return false;
    } finally {
      busy = false;
    }
  }

  /**
   * 登录。
   *
   * ⚠️ 成功后**从磁盘重读一次**，而不是直接 `signedIn = true` ——
   * 读回来才算数（万一 Rust 侧写盘失败，这里就会察觉）。
   */
  async function signIn(code: string): Promise<boolean> {
    if (busy) return false;
    busy = true;
    error = null;
    try {
      const r = await api.login(identifier, code);
      if (!r.ok) {
        error = r.reason;
        return false;
      }
      // ⚠️ **这里不单独调 `onAuthChanged()`** —— 上面那句 `await load()`
      // 在 `signedIn` 变真时已经调过了。补一句就是「同一个上游打两次」。
      await load();
      phase = "email";
      return signedIn;
    } catch (e) {
      error = "unknown";
      console.error("[auth] 登录 IPC 失败", e);
      return false;
    } finally {
      busy = false;
    }
  }

  /**
   * 退出登录。
   *
   * ## ⚠️ 失败时**不改界面** —— 这不是 bug，是契约要求的
   *
   * Rust 侧的网络失败会**保留本地 session**（留一把已知作废的钥匙，
   * 比留一把「不知道还活着的」安全）。此时如果前端把界面切成登录页：
   *
   * - 用户以为自己退了，实际上磁盘里还有 token
   * - 下次启动又「莫名其妙登录着」
   *
   * ⇒ 保持已登录 + 报错，让用户知道「没退成」。
   */
  async function signOut(): Promise<boolean> {
    if (busy) return false;
    busy = true;
    error = null;
    try {
      const r = await api.logout();
      if (!r.ok) {
        error = r.reason;
        return false;
      }
      signedIn = false;
      identifier = "";
      onAuthChanged();
      phase = "email";
      // ⚠️ 渠道**不重置** —— 它是个习惯，不是会话状态。
      //    上一回用手机登的，退出后默认还是手机（少点一次）。
      return true;
    } catch (e) {
      error = "unknown";
      console.error("[auth] 登出 IPC 失败", e);
      return false;
    } finally {
      busy = false;
    }
  }

  /** 换一个号码 / 邮箱重来 */
  function backToIdentifier(): void {
    phase = "email";
    error = null;
  }

  /** 清掉错误（用户开始重新输入时） */
  function clearError(): void {
    error = null;
  }

  return {
    get signedIn() {
      return signedIn;
    },
    get identifier() {
      return identifier;
    },
    get channel() {
      return channel;
    },
    get phase() {
      return phase;
    },
    get ready() {
      return ready;
    },
    get busy() {
      return busy;
    },
    get error() {
      return error;
    },
    load,
    setChannel,
    requestCode,
    signIn,
    signOut,
    backToIdentifier,
    clearError,
  };
}

export type AuthStore = ReturnType<typeof createAuthStore>;

let singleton: AuthStore | null = null;

/**
 * 全局单例（跟 `getAccountStore()` 同一个手法：全应用一份）。
 *
 * ⚠️ 第一次取的时候**发起**一次 `load()`（不 await）—— 组件里读
 * `auth.ready` 决定「还在读」还是「读完了没登录」。
 * 不做成同步，是因为真值在磁盘上，要过 IPC。
 */
export function getAuth(): AuthStore {
  singleton ??= createAuthStore();
  if (!singleton.ready) void singleton.load();
  return singleton;
}

/**
 * 给单测用的重置（**只该在测试里调**）。
 *
 * ⚠️ 单例存在是为了「全应用一份」，但测试之间需要干净的起点。
 */
export function resetAuthForTest(): void {
  singleton = null;
}
