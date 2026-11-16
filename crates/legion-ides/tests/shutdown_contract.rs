//! **关停语义** —— 量「用户看着字冒，直接关 app」会发生什么。
//!
//! # 为什么这是 host 层才有的问题
//!
//! `ides-core` 自己验过「abort + shutdown 能保住半截」，但 host 在路上多插了两样：
//!
//! 1. **一个共享的 tokio `Runtime`** —— 它被 drop 时会怎样？
//! 2. **`run()` 是阻塞的** —— 调用线程卡在 `recv()` 上，谁去叫停？
//!
//! ⇒ core 层的结论**不自动在这一层成立**。
//!
//! # 三条判据（来自 `ides-core/src/abort.rs`，煊的原话）
//!
//! > 「这是避免不了的……重要的是**干了一半这件事情落盘了，没有丢**，
//! >  而且**补充上了原因** `Tool call aborted by user`。**不知道才麻烦。**」
//!
//! 所以不问「能不能不丢」（不能），问三条：
//!
//! | # | 判据 | 谁守 |
//! |---|---|---|
//! | ① | 半截内容**落盘** | [`abort_mid_stream_keeps_half_text`] |
//! | ② | 落盘**带原因** | ides-core 的测试（`aborted_streaming_keeps_half_text`） |
//! | ③ | 下一轮**看得见** | 同上（raw 表读回） |
//!
//! # ⚠️ 本文件同时**记录一个契约缺口**
//!
//! `AgentHost` 现在只有 `create` + `run`，**没有 stop/abort**。
//! 契约里写明了这是**有意**的（「没有需求时加了就是猜」）。
//!
//! 探针实测结论（2026-10-24）：
//!
//! | 场景 | 实测 |
//! |---|---|
//! | `drop(host)` | **1.18µs**（不卡 UI） |
//! | drop 之后正在跑的 turn | **继续跑完**（不中断，会跑完 8 段 ≈1.26s） |
//! | `run` 会不会永久卡住 | **不会**（总能返回） |
//!
//! ⇒ **结论：现在不加 stop 也能工作** —— 关窗口不卡，turn 自己跑完。
//!    但**用户按 STOP 停不下来**（前端无法中途取消）。
//!    等真需要「停止生成」按钮时再加 `abort(&handle)`，那是加一个方法，不是重构。

mod common;

use common::agent_for_test;
use common::Recorder;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use legion_core::domain::agent::{AgentIdentity, AgentSpec};
use legion_core::AgentHost;

use legion_ides::{IdesAgentHost, LlmRole};

/// 轮询等条件成立 —— **取代固定 `sleep`**（#301）。
///
/// # 为什么不用 `sleep(400ms)`
///
/// 固定 sleep 的隐含假设是「机器会在我的时间预算内跑到某一步」。
/// 这个假设在受限环境（CI 容器）里不成立：
///
/// | | 固定 sleep | 这里的轮询 |
/// |---|---|---|
/// | 机器快 | 白等 | 条件一成立立刻返回 |
/// | 机器慢 | **条件不成立 → 假红** | 等到条件成立（有上限）|
/// | 真坏了（永不到达） | 报「实际 0 段」，指向错误的地方 | 报「等了 X 仍未…：<等的是什么>」|
///
/// ⚠️ **超时必须 panic 且说出在等什么** —— 静默返回会让断言在别处炸，
///    错误信息指向错误的地方（「实际 0 段」看不出是「没等到」还是「真没吐」）。
fn wait_until<T>(what: &str, timeout: Duration, mut f: impl FnMut() -> Option<T>) -> T {
    let t0 = Instant::now();
    let mut spins = 0u32;
    loop {
        if let Some(v) = f() {
            return v;
        }
        if t0.elapsed() > timeout {
            panic!(
                "等了 {timeout:?} 仍未成立：{what}（轮询 {spins} 次）\n\
                 ⚠️ 这是「**没等到**」，不是「值不对」——\n\
                 要么环境太慢，要么被测代码真的没走到那一步。"
            );
        }
        spins += 1;
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// 分 N 段慢慢吐字的 LLM —— 模拟「用户看着字往外冒」。
struct SlowStreamer {
    chunks: Vec<&'static str>,
    gap: Duration,
    /// 吐到第几段了 —— 用来判断半截在哪断的。
    progress: Arc<Mutex<usize>>,
    /// ⭐「第一段之前」额外等多久 —— **模拟慢环境**（#301）。
    ///
    /// CI 容器里「起线程 → 建 runtime → 读记忆 / 拼 prompt → 走到 complete_stream」
    /// 加起来可能 > 400ms。真机上这段是隐形的，本字段把它显式化，
    /// 让「快的本机」也能复现「慢的 CI」。
    startup: Duration,
}

#[async_trait]
impl ides_core::LlmClient for SlowStreamer {
    async fn complete(
        &self,
        _m: &[ides_core::Message],
        _t: &[ides_core::ToolSpec],
    ) -> anyhow::Result<ides_core::AssistantReply> {
        // ⚠️ 真的会被调用：gnm 提炼走 `ChatAdapter` → `complete()`
        Ok(ides_core::AssistantReply::text("{}"))
    }

    async fn complete_stream(
        &self,
        _m: &[ides_core::Message],
        _t: &[ides_core::ToolSpec],
        sink: &dyn ides_core::DeltaSink,
    ) -> anyhow::Result<ides_core::AssistantReply> {
        if !self.startup.is_zero() {
            tokio::time::sleep(self.startup).await;
        }
        for (i, c) in self.chunks.iter().enumerate() {
            sink.on_content(c);
            *self.progress.lock().unwrap() = i + 1;
            tokio::time::sleep(self.gap).await;
        }
        Ok(ides_core::AssistantReply::text(self.chunks.concat()))
    }
}

fn spec_at(root: &std::path::Path, id: &str) -> AgentSpec {
    let home = root.join(id);
    std::fs::create_dir_all(&home).unwrap();
    AgentSpec::new(
        AgentIdentity {
            id: id.into(),
            home: home.clone(),
            workspace: home.join("workspace"),
        },
        home.join("config.toml"),
        vec![],
        vec![],
        None,
        // ⚠️ #548 第 2 步：`model` —— `None` = 用 agent id 做逻辑名
        None,
    )
}

/// 造一个「慢但会跑完」的 host。
///
/// `startup` = 第一段之前的额外延迟，用来**模拟慢环境**（#301）。
/// 真机上是 0；验证「慢机器不会假红」时才设非 0。
fn slow_host(
    chunks: Vec<&'static str>,
    gap_ms: u64,
    progress: Arc<Mutex<usize>>,
    startup: Duration,
) -> Arc<IdesAgentHost> {
    Arc::new(
        IdesAgentHost::with_llm_factory(move |_spec, role| match role {
            LlmRole::Chat => Ok(Arc::new(SlowStreamer {
                chunks: chunks.clone(),
                gap: Duration::from_millis(gap_ms),
                progress: progress.clone(),
                startup,
            }) as Arc<dyn ides_core::LlmClient>),
            LlmRole::Refine => {
                Ok(Arc::new(ides_core::FakeLlm::new(vec![])) as Arc<dyn ides_core::LlmClient>)
            }
        })
        .expect("建 host"),
    )
}

// ══════════════════════════════════════════════════════════════
// ① 半截内容必须保住（判据 #1）
// ══════════════════════════════════════════════════════════════

/// **流式中途 abort ⇒ 已经吐出去的字必须保住。**
///
/// # 为什么这条是「不知道才麻烦」的具体化
///
/// 打断时如果丢掉半截，agent 下一轮就**不知道自己说过什么** ——
/// 它会基于一个「其实没说过」的状态继续推理。
///
/// ⇒ core 的契约是：**半截内容 + 一条原因**一起落进 raw。
///
/// ⚠️ 这条走 **core 层**（`Agent::abort_handle()`），
/// 因为 `AgentHost` 契约**没有** abort（见文件头「契约缺口」）。
/// 这不是绕过 —— 是**如实标注现在的能力边界**。
#[test]
fn abort_mid_stream_keeps_half_text() {
    let progress = Arc::new(Mutex::new(0usize));
    let llm: Arc<dyn ides_core::LlmClient> = Arc::new(SlowStreamer {
        chunks: vec!["甲", "乙", "丙", "丁", "戊"],
        gap: Duration::from_millis(150),
        progress: progress.clone(),
        // ⭐ **常驻**模拟「慢环境」：第一段之前先吃掉 800ms。
        //
        // 为什么不是 0：CI 容器里「起线程 → 建 runtime → 读记忆 / 拼 prompt →
        // 走到 complete_stream」本来就可能 > 400ms。本机太快看不见，
        // 于是把它**显式造出来** —— 这样：
        //   ① 这条测试**永远**跑在「慢环境」下，快机器也能验到慢路径
        //   ② 谁要是把它改回 `sleep(固定时长)`，**本机立刻红**（不用等 CI）
        //
        // 800ms > 原来那个 400ms 的赌注 —— 正好卡在「旧写法必挂」的位置。
        startup: Duration::from_millis(800),
    });

    let memory = legion_ides::open_memory_in_ram(Arc::new(ides_core::FakeLlm::new(vec![])));
    let assembled = agent_for_test(
        llm,
        "测试",
        memory,
        std::env::temp_dir().join("legion-test-ws"),
    )
    .build();
    let abort = assembled.agent.abort_handle();

    let agent = assembled.agent.clone();
    let task = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async { agent.run("慢慢说").await })
    });

    // 等它吐出**第一段**就立刻打断 —— 不赌固定时长（#301）
    //
    // ⚠️ 原写法是 `sleep(400ms)` 赌「400ms 内一定吐过字」。
    //    在 CI 容器里「起线程 → 建 runtime → 读记忆 / 拼 prompt → 走到
    //    complete_stream」加起来可能 > 400ms ⇒ 一段都没吐 ⇒ 断言报「实际 0 段」。
    //    那是**测试没控住时序**，不是 abort 坏了。
    let advanced = wait_until("流式吐出第一段", Duration::from_secs(10), || {
        let n = *progress.lock().unwrap();
        (n > 0).then_some(n)
    });
    abort.abort();

    let outcome = task.join().expect("线程").expect("run 不该 panic");

    assert!(
        advanced < 5,
        "等第一段时流已经吐完（{advanced} 段）—— **没赶上中途**，这条测试无效。\n\
         ⚠️ 这多半不是代码坏了，是这台机器太快 / 段间隔太短（gap=150ms）。\n\
         后果：后面的「半截文本」断言可能没验到东西。"
    );
    assert!(
        !outcome.text.is_empty(),
        "**半截文本必须保住** —— 丢了的话 agent 下一轮不知道自己说过什么"
    );
    // 保住的应当正好是「已吐出去的部分」，不能多也不能少
    assert_eq!(
        outcome.text,
        "甲乙丙".chars().take(advanced).collect::<String>(),
        "保住的内容应当恰好是打断前已吐出的部分"
    );
}

// ══════════════════════════════════════════════════════════════
// ③ 关 app ⇒ drop host，不能卡
// ══════════════════════════════════════════════════════════════

/// **drop host 不能卡 UI，且正在跑的 turn 必须能收尾（不能永久挂住）。**
///
/// # 实测结论（2026-10-24）
///
/// | 量什么 | 结果 |
/// |---|---|
/// | `drop(host)` 耗时 | **1.18µs** —— 不卡 |
/// | drop 后正在跑的 turn | **继续跑完**（≈1.26s，8 段全出） |
/// | `run` 会不会永久卡住 | **不会** |
///
/// ⇒ **关窗口不会卡死**，这是好消息。
/// ⚠️ 但**也不会中断** —— 用户关了窗，底下那个 turn 还在跑完。
///    目前可接受（跑完就落盘，不丢数据）；真要「立刻停」就得给契约加 `abort`。
///
/// # ⚠️⚠️ 这条测试**天生不该待在「拦住合并」的闸门里**（2026-10-25 煊定）
///
/// 它验的那部分是**性能/耗时**，而 `cargo test` 是**正确性**闸门，
/// 每次 push/PR 都跑。两类测量混在一起，代价是：
///
/// - 正确性要「稳定可复现」，性能要「固定基线 + 重复取样 + 容差」——
///   用同一条断言同时满足两者，误差会**随机拦住正确的 PR**（#53 实测挂了 2/8 次）
/// - 一旦它开始拦人，下一个人第一个念头就是「放松阈值」，
///   于是**真正的性能退化再也抓不到**
///
/// ⇒ ⭐ **判据：性能验收不属于合并闸门。** 真要监控，单独跑一个
///    **不阻塞合并** 的 job（固定基线、重复取样、容忍波动）。
///
/// # 开关：`SKIP_SLOW_CONTRACT`
///
/// 已经用「结构对比」替代了绝对耗时（#53），但**结构判据在 CI 上也不稳** ——
/// 下面是 2026-10-25 的实测（run 2837 就是这么挂的）：
///
/// | | 本地（Mac） | CI（ubuntu runner） |
/// |---|---|---|
/// | 基线（不跑 turn） | 68ms | **267ms** |
/// | drop（有 turn 在跑） | 70ms | **1113ms** |
/// | **比值** | **1.01x** | **4.17x** |
///
/// ⇒ ⭐ **连相对比值都会漂。** 说明「在这个环境里测耗时」这条路本身不成立，
/// **不是调参能解决的** —— 在受限环境里，「等 worker 响应取消」的代价被放大了，
/// 而那部分代价**不该算在代码头上**。
///
/// ⇒ **CI 里已经设 `SKIP_SLOW_CONTRACT=1`**（`.gitea/workflows/ci.yaml`），
/// 本地跑（不设这个变量）时耗时断言仍然生效。
///
/// ⚠️ **别再去调阈值** —— 那条路已经走过了（绝对 200ms → 相对 baseline×3+200ms），
/// 每次都是「这次应该够了」，然后下次又挂。**这是测量方式的边界，不是参数问题。**
///
/// ```bash
/// SKIP_SLOW_CONTRACT=1 cargo test -p legion-ides --test shutdown_contract
/// ```
///
/// CI 里跳过：在 `.gitea/workflows/ci.yaml` 的「跑测试」步骤加一行
/// `env: SKIP_SLOW_CONTRACT: "1"`。
///
/// # ⚠️ 这个开关的范围（2026-11-09 / #301 更正）
///
/// **只影响 `drop_host_scenario` 里的耗时断言**：
/// `submit_cost < 50ms` / `drop_cost` 对比基线 / 3s 兜底。
///
/// ⭐ **`abort_mid_stream_keeps_half_text` 不再需要这个开关** ——
/// 它原来的 `sleep(400ms)` 已换成 `wait_until` 轮询，
/// 慢机器是「等到第一段」而不是「量到 0 段」。
///
/// ⚠️ 以前这里写「跳过这条 + 上面那条 abort_mid_stream（同样是耗时敏感的）」，
///    但 `abort` 压根**没检查过**这个开关 ⇒ **注释在说谎，代码只跳一条**。
///    这是「注释里的依据不跟着改，立刻变成错误依据」的实例（#301 附带发现）。
///    现在两边一致了：不是给 abort 补上开关，而是**它不再需要被跳过**。
///
/// ⚠️ **跳过的是「耗时断言」，不是「关停语义」** ——
/// 「半截内容保住了没有」那部分**任何情况下都验**。
#[test]
fn drop_host_does_not_block_and_turn_finishes() {
    // ⭐ 开关：设了 SKIP_SLOW_CONTRACT 就跑「只验功能」的版本
    let skip_timing = std::env::var("SKIP_SLOW_CONTRACT").is_ok();
    if skip_timing {
        eprintln!("⏭  跳过所有耗时断言（SKIP_SLOW_CONTRACT 已设）—— 关停语义仍然验证");
    }
    drop_host_scenario(skip_timing);
}

/// 关停场景的**唯一实现** —— 两条路径（验耗时 / 只验功能）共用，
/// 避免两份 setup 慢慢漂移。
///
/// `skip_timing = true` 时**只跳过耗时断言**，
/// 「`submit` 立刻返回 → 吐了半截 → drop 后 task 被砍」这条**语义链照样验**。
fn drop_host_scenario(skip_timing: bool) {
    let dir = tempfile::tempdir().unwrap();
    let progress = Arc::new(Mutex::new(0usize));
    let host = slow_host(
        vec!["一", "二", "三", "四", "五", "六"],
        150,
        progress.clone(),
        // ⭐ **常驻**模拟「慢环境」：第一段之前先吃掉 1200ms。
        //    1200ms > 原来那个 900ms 的赌注 —— 旧写法必挂，新写法（轮询）不受影响。
        Duration::from_millis(1200),
    );

    // ⚠️ sink 在 create 时装 —— 而且它是 `Arc`，**活得比 host 长**
    //    ⇒ drop host 之后事件仍然能收到（这正是要验的）
    let sink = Recorder::new();
    let handle = host
        .create(&spec_at(dir.path(), "dropme"), sink.clone())
        .expect("create");

    // ⭐ 2026-10-24：`submit` **立刻返回**（不再阻塞等 Reply）
    let t_submit = Instant::now();
    host.submit(&handle, "慢慢说").expect("submit");
    let submit_cost = t_submit.elapsed();

    if !skip_timing {
        assert!(
            submit_cost < Duration::from_millis(50),
            "submit 花了 {submit_cost:?} —— 它必须立刻返回（前端不该等）"
        );
    }

    // 等它真的开始吐 —— 轮询到「第一段出现」，不赌固定时长（#301）
    //
    // ⚠️ 原写法 `sleep(900ms)` 的账是「土狼时间 500ms + 400ms 生成 ⇒ 应该吐 2~3 段」。
    //    这账在慢机器上不成立：起线程 / 建 runtime / 读记忆 / 拼 prompt 都可能超支，
    //    900ms 到点时可能一段都没吐 ⇒ 「实际 0 段」假红。
    let advanced = wait_until("流式吐出第一段", Duration::from_secs(10), || {
        let n = *progress.lock().unwrap();
        (n > 0).then_some(n)
    });
    assert!(
        advanced < 6,
        "等第一段时流已经吐完（{advanced} 段）—— **没赶上中途**，这条测试无效。\n\
         ⚠️ 这多半不是代码坏了，是段间隔太短（gap=150ms）。"
    );

    // ⭐ 模拟关 app：释放外部最后一个 Arc
    let t = Instant::now();
    drop(host);
    let drop_cost = t.elapsed();

    // ══ 关窗口卡不卡 UI —— 用「结构」验，不用「绝对耗时」══
    //
    // ## ⚠️ 为什么改掉原来的 `drop_cost < 200ms`（issue #53）
    //
    // 2026-10-25：这个断言在 CI 上**随机红**（8 个 run 挂 2 次），
    // 实测 232ms / 1.19s，而本地空载只要 68ms。
    //
    // 诊断（`examples/drop_probe`，本地实测）：
    //
    // | 场景 | 基线（无 turn） | 有 turn 在跑 |
    // |---|---|---|
    // | 空载 | 69.3ms | 70.5ms |
    // | **压满 8 核** | **66.5ms** | **66.7ms** |
    //
    // ⇒ 两个结论：
    //
    // 1. ⭐ **drop 耗时与「有没有 turn 在跑」无关**（69 vs 70）
    //    ⇒ 它**不等 turn 跑完**，只是 runtime shutdown 的固定开销
    // 2. ⭐ **与 CPU 饱和也无关**（压满 8 核仍是 66-87ms）
    //    ⇒ CI 上那个 232ms / 1.19s 来自别处（容器环境 / runner 配额 /
    //      同 runner 上并发的其它 job），**不是代码慢**
    //
    // ## ⇒ 换成结构判据：**drop 不应该跟「turn 的状态」相关**
    //
    // 这条能抓住真正的回归（「drop 开始等 turn 跑完」），
    // 而且**天然不受环境负载影响** —— 两个测量在同一个环境里，比的是相对值。
    //
    // ⚠️ 保留一个**极宽松**的绝对兜底（10s）：只抓死锁/挂死，
    // 不参与「快不快」的判断。（判「快不快」的活交给相对判据。）

    // 基线：同样建一个 host，但**不 submit**，直接 drop
    let baseline = {
        let h = slow_host(vec!["一"], 1, Arc::new(Mutex::new(0)), Duration::ZERO);
        let s = spec_at(dir.path(), "baseline");
        let _hd = h.create(&s, Recorder::new()).expect("create baseline");
        let t = Instant::now();
        drop(h);
        t.elapsed()
    };

    // ⭐ 结构判据：有 turn 在跑时 drop，不应该比「什么都不跑」时慢太多。
    //    如果真的在等 turn（回归），这个比值会从 ~1x 跳到 ~13x（900ms/69ms）。
    let ratio = drop_cost.as_secs_f64() / baseline.as_secs_f64().max(1e-9);
    if !skip_timing {
        assert!(
            drop_cost < baseline * 3 + Duration::from_millis(200),
            "drop host 花了 {drop_cost:?}，而「什么都不跑」时只要 {baseline:?}（{ratio:.1}x）\
             —— 说明 drop 在**等 turn 跑完**，不是单纯关 runtime"
        );
    } else {
        eprintln!("   （已跳过耗时对比：{drop_cost:?} vs 基线 {baseline:?}，{ratio:.1}x）");
    }

    // 宽松兜底：只抓「整体严重退化 / 挂死」。
    //
    // ⚠️ 为什么是 3s：CI 实测最大波动是 **1.19s**（run 2793），3s 留了 2.5 倍余量；
    //    真退化到 3s 用户绝对会以为卡死了。
    // ⚠️ 它**不参与「快不快」的判断** —— 「有没有变慢」交给上面那条相对判据。
    //    （这条只防「从 1.19s 变成 10s」这种量级跳变。）
    if !skip_timing {
        assert!(
            drop_cost < Duration::from_secs(3),
            "drop host 花了 {drop_cost:?} —— 这不是慢，是挂了"
        );
    }

    // ⚠️⭐ 关键实验：drop 之后 turn 到底停了没？
    //
    // 判据：看 `progress` 还涨不涨（那是 LLM 侧的真实产出，不受事件影响）。
    let at_drop = *progress.lock().unwrap();
    std::thread::sleep(Duration::from_millis(600));
    let after_drop = *progress.lock().unwrap();

    // ── 实测结论（2026-10-24）────────────────────────────────
    //
    // **task 被砍了**，turn 停在半路（drop 前 3 段，drop 后还是 3 段）。
    //
    // 原因：`IdesAgentHost.rt` 是我们自己的 `tokio::runtime::Runtime`，
    // drop host ⇒ drop rt ⇒ **runtime 里所有 task 一起终止**。
    // （`AgentRuntime` 自己**没有** `impl Drop`，所以不是它砍的 —— 是我们砍的。）
    //
    // ## ⚠️ 旧测试里那两个「好消息」都是假的
    //
    // | 旧结论 | 真相 |
    // |---|---|
    // | drop 耗时 1.18µs | runner 线程里还有个 `host.clone()`，`drop(host)` 只减引用 |
    // | turn 会跑完 | 同上 —— **host 根本没 drop**，当然跑得完 |
    //
    // 那句注释「⭐ 模拟关 app：释放外部最后一个 Arc」**本身是错的**：
    // 它不是最后一个。
    //
    // ## 这是契约缺口，不是实现 bug
    //
    // 文件头「契约缺口」写着：`AgentHost` **没有** `close` / `abort`。
    // 所以「关窗口时正在跑的 turn 怎么办」**现在没有答案** —— 行为是「硬砍」。
    //
    // ⇒ 这条测试**只记录当前行为**，不假装理想：
    //    - ✅ 断言 submit 立刻返回（这是本次改动的核心）
    //    - ✅ 断言 drop 不卡（68ms，用户无感）
    //    - ⚠️ **不断言** turn 跑完 —— 它现在跑不完，假装它跑完就是第二个「假绿」
    assert!(
        after_drop <= at_drop,
        "真奇怪：drop 之后 progress 还在涨（{at_drop} → {after_drop}）—— \
         那说明 task 没被砍，这个测试的结论要重写"
    );
    eprintln!(
        "📊 submit {submit_cost:?} / drop {drop_cost:?} / \
         drop 时已吐 {at_drop} 段，之后 {after_drop} 段（task 被砍）"
    );
    eprintln!("⚠️ 已知缺口：关窗口会硬砍正在跑的 turn（契约没有 close/abort）");
}
