#!/usr/bin/env python3
"""会死的 MCP server —— **只为验「死因可见」，不是产品代码**。

# 它解决什么问题

2026-11-26 的 attach 失败证据链（`attach失败_证据链_20261126.md`）里最刺眼的
一条是：**用户侧日志里没有子进程 stderr 的任何一个字节**。

于是「它就是退了」和「它是因为 X 退的」在日志里长得一模一样 —— 每次失败都得
人肉重做一遍对照实验。这个 fixture 就是把那件事做成可复现的：它按
`LEGION_FIXTURE_DEATH` 用**四种不同姿势**死掉，测试断言 legion 报出来的文案
能把这四种分开。

# 四种姿势

| `LEGION_FIXTURE_DEATH` | 行为 | legion 侧应当看到 |
|---|---|---|
| `boot_fail` | 往 stderr 写原因，然后 `exit(3)` | EOF + **退出码 3** + stderr 尾部 |
| `die_after_handshake` | 握手成功，`initialize` 回完就 `exit(2)` | 下一次调用吃到 EOF + **退出码 2** |
| `close_stdout` | 关掉 stdout 但**进程继续活着** | EOF 但**进程还在** —— 不能说「进程退了」 |
| `chatty` | 先往 stderr 写 512 KB，然后当正常 server | 握手**照常成功**（stderr 不能堵住子进程） |

# 为什么 `close_stdout` 那一行最要紧

「server 关掉了 stdout（进程退了？）」这句原来的问号，实测**从来没有被回答过**：
代码根本没查过进程死没死。而这两件事的下一步完全不同 ——

- 进程真退了 ⇒ 那条命令/那份配置有问题，去查 argv / 依赖；
- 进程还活着但关了 stdout ⇒ 它把协议流关了，是 server 自己的 bug。

一句话盖住两种，等于两种都不说。

# `chatty` 为什么必须留着

现在实现的 stderr 是 `Stdio::inherit()`（不读也不会堵）。一旦改成 `piped` 而
**没有读线程**，写满管道缓冲（Linux 64 KB / macOS 64 KB）之后，子进程的
`print(..., file=sys.stderr)` 就会**阻塞** —— 那会把「能握手的 server」
变成「握手永远完不成」，比原来的 bug 更糟。

512 KB 是那个缓冲区上限的 8 倍，够把这件事测出来。

用法：
    LEGION_FIXTURE_DEATH=boot_fail python3 dying_mcp_server.py
"""

import os
import sys
import time

# ⭐ 夹具里的「唯一串」—— 测试断言它真出现在错误/日志里。
# 用 env 覆盖是为了让测试能确认「读到的是**这一次**的 stderr」，不是别的进程的。
MARK = os.environ.get("LEGION_FIXTURE_DEATH_MARK", "deafbeef")


def log(*args):
    print(*args, file=sys.stderr, flush=True)


def _boot_fail():
    """还没握手就退：模拟 uvx 冷启动装包失败 / 依赖冲突。

    真实世界里 uv / pip 会把原因打到 stderr（「No solution found」「network
    unreachable」），然后进程带非 0 码退出。legion 侧只看到 stdout EOF。

    ## ⚠️ 那个 `sleep(0.15)` 不是判据，是**形状**

    进程如果在 parent 写 `initialize` 之前就退干净，父进程那次 `write_all`
    拿到的是 **EPIPE**（`Transport` 错），而不是读端 EOF（`Handshake` 错）——
    那测的就不是本文件要测的那件事了。

    所以这里留一个窗口让请求先落到管道里，**之后**再死 ——
    形状变成「请求到了、没回包、进程没了」，跟报告里那次一模一样。

    0.15s 只影响「谁先发生」，不影响任何一条断言（断言的是文案内容）；
    判据本身不靠这个数字。
    """
    time.sleep(0.15)
    log(f"[dying] {MARK} 起不来：模拟的依赖冲突（这条**必须**出现在 legion 的错误里）")
    log(f"[dying] {MARK} 第二行：uv 会打的另一条原因")
    sys.exit(3)


def _die_after_noise():
    """写一大坨 stderr（远超 2 KB）然后死 —— 验「只留末尾」那条。

    开头一个标记、结尾一个标记：测试断言**看到结尾那个、看不到开头那个**。
    只断言「结尾在」是不够的 —— 那不能区分「环形缓冲生效」和「全存了」。
    """
    log(f"[dying] {MARK}-BEGIN 这条应该被挤掉")
    for i in range(80):
        log(f"[dying] 噪声第 {i} 行：{'y' * 60}")
    log(f"[dying] {MARK}-END 这条必须还在")
    time.sleep(0.15)
    sys.exit(4)


def _close_stdout():
    """关掉 stdout 但**不退**。

    ⚠️ 之后不能再 print 到 stdout（已关），也**不能读 stdin** 到 EOF ——
    那样它会自己退出，测试就分不清「活着」和「退了」。
    """
    log(f"[dying] {MARK} 现在关掉 stdout，但进程留着")
    sys.stdout.flush()
    os.close(1)
    # 一直活着，直到被 Drop 杀掉。
    while True:
        time.sleep(0.2)


def _close_stdout_then_log():
    """**先**关 stdout，**过一会儿**才说为什么 —— 就这么个顺序。

    为什么非要造这种顺序：「父进程去取 stderr 尾巴时，读线程还没被调度」
    这个竞态，靠加压是**撞不出来**的（实测 32 路忙循环、满载 91% 下旧实现
    20/20 全绿）。碰不出来的东西不该假装验过 —— 所以把顺序**摆成确定**的：

      - 父进程看到 stdout EOF 的那一刻，stderr 里**一个字节都还没有**（事实，
        不是运气）⇒ 实现若「拿到就没收工」，尾巴必然是空的；
      - 120ms 后字节才到 ⇒ 只有**等事件**的实现才看得见。

    ⚠️ 120ms 不是判据，是为了摆出顺序；判据是「等事件 vs 不等事件」。
    上界仍由 `STDERR_TAIL_WAIT`（300ms）把着，余量 180ms。
    """
    sys.stdout.flush()
    os.close(1)
    time.sleep(0.12)
    log(f"[dying] {MARK} 关掉 stdout 之后才说的这句原因")
    while True:
        time.sleep(0.2)


def _chatty():
    """先往 stderr 灌声明的那么多字节，再当正常 server。

    默认 512 KB = 管道缓冲上限（64 KB）的 8 倍。没有读线程时，这里会**写阻塞**，
    子进程永远走不到握手那一步。

    # #1127：写多少**由父进程声明**，不是本夹具自己说了算

    以前这里的 512KB 只写在本文件里，父进程手里只有一个 `total`，
    没有分母 —— 所以「夹具真没写」与「drain 线程没读」的读数都是 `0`，
    完全同形。现在两个数**读同一个环境变量**（`LEGION_EXPECT_STDERR_BYTES`），
    不再有第二处写死的值可以漂。

    读不懂就**直接报错退出**（不是默默用默认值）—— 默默用默认值等于
    父进程拿 A 当分母、子进程写了 B，两边都以为自己在说同一个数。
    """
    raw = os.environ.get("LEGION_EXPECT_STDERR_BYTES")
    if raw is None:
        # 没声明就跑 ⇒ 还是能跑（手工调夹具时不折腾），但按旧默认写，
        # 而父进程那边会是 None（没有分母）—— 两者一致，不算说谎。
        total = 512 * 1024
    else:
        try:
            total = int(raw.strip())
        except ValueError:
            sys.stderr.write(
                f"[dying] LEGION_EXPECT_STDERR_BYTES={raw!r} 读不懂，拒绝启动\n"
            )
            sys.exit(9)
        if total < 0:
            sys.stderr.write(
                f"[dying] LEGION_EXPECT_STDERR_BYTES={total} 不能是负数，拒绝启动\n"
            )
            sys.exit(9)

    chunk = "x" * 1023 + "\n"  # 1024 字节
    written = 0
    while written < total:
        n = min(len(chunk), total - written)
        sys.stderr.write(chunk[:n])
        written += n
    sys.stderr.write(f"[dying] {MARK} 灌完了 {total} bytes（声明值已兑现）\n")
    sys.stderr.flush()


def main():
    mode = os.environ.get("LEGION_FIXTURE_DEATH", "boot_fail")

    if mode == "boot_fail":
        _boot_fail()

    if mode == "die_after_noise":
        _die_after_noise()

    if mode == "close_stdout":
        _close_stdout()

    if mode == "chatty":
        _chatty()

    if mode == "close_stdout_then_log":
        _close_stdout_then_log()

    # ── 正常协议（复用手写的最小实现，避免与 minimal 夹具漂两份）──
    sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
    from minimal_mcp_server import handle  # noqa: E402

    log(f"[dying] {MARK} 起来了（mode={mode}）")
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        import json

        try:
            req = json.loads(line)
        except json.JSONDecodeError:
            continue

        resp = handle(req)

        if mode == "die_after_handshake" and req.get("method") == "initialize":
            # ⭐ 回包**已经写出去**再退 —— 模拟「握手过了，用着用着就没了」。
            # 若在回包前退，测的就是 boot_fail 那件事，不是这一件。
            sys.stdout.write(json.dumps(resp, ensure_ascii=False) + "\n")
            sys.stdout.flush()
            log(f"[dying] {MARK} 握手回完了，现在 exit(2)")
            # ⚠️ 等到**下一条请求真的到达**才退，不靠 sleep：
            #    那样第二次调用「写」一定成功、死在「读」上，错误类型才确定是
            #    Handshake（EOF），不会是 EPIPE（Transport）。
            sys.stdin.readline()
            sys.exit(2)

        if resp is not None:
            sys.stdout.write(json.dumps(resp, ensure_ascii=False) + "\n")
            sys.stdout.flush()

    log(f"[dying] {MARK} stdin 关了，退出")


if __name__ == "__main__":
    main()
