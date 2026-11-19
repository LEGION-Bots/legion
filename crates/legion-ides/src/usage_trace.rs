//! **UsageTrace** —— LLM 每次迭代的缓存命中观测。
//!
//! ## 它回答一个问题
//!
//! > `legion#679`：turn 之间起步的 prompt 缓存命中，从 0 变成非 0 了吗？
//!
//! 2026-11-19 那次改动（`ides-core#63` / `legion#691`）把 `perception` 从
//! system prompt 挪进了 tail，理论上 system 前缀可以跨 turn 命中了。
//!
//! ⚠️ **「理论上」不算数。** 要量出来才算 —— 而这个模块就是那把尺子。
//!
//! ## 数据从哪来：`IterDone.usage`（ides-core#72）
//!
//! 一开始我打算写一个 `LlmClient` 装饰器读 `reply.usage`，**已经删了**。
//! 理由（`ides-core#72` 里 shi 的说法，我同意）：
//!
//! | | 装饰器（我原来的） | `IterDone.usage`（现在的） |
//! |---|---|---|
//! | 归属 `(turn_id, iter)` | 自己数「第几次调用」= **第二份真相** | **在同一结构体里，不可能传错** |
//! | 装配点 | 要包一层 + 装一个 hook 共享状态 | **零**（已经装了 EventSink） |
//! | 流式风险 | 只实现 `complete` 会让流式静默消失 | **没有包装，不可能有** |
//!
//! ⚠️ 那个「流式静默消失」不是假想 —— `ides-core/src/agent.rs:890` 记着实测：
//! 一个只实现 `complete` 的装饰器（原 `FitLlm`）包上去之后，上层看到的
//! 就不再是逐字流。用 `IterDone` 就绕开了这个风险，因为**压根没有装饰器**。
//!
//! ## ⚠️⚠️ release 里也在，但**默认不落盘**（靠级别，不靠编译期删代码）
//!
//! 判据（煊 2026-11-19 定的）：**「凭空刷用户的硬盘」不做。**
//!
//! 我第一版理解成「release 里不该存在」，用了 `#[cfg(debug_assertions)]`。
//! **那是个错误方向**：要量效果的人跑的就是 release 包，而 release 里连模块都没有 ⇒
//! 这把尺子只能在自己机器的 `cargo test` 里用，**量不到真问题**。
//!
//! 正确解法是跟全栈**同一套机制**：
//!
//! | 层 | 做什么 |
//! |---|---|
//! | `tracing::info!` | 发事件（`debug!` 用于「没拿到 usage」） |
//! | `LegionLayer::enabled` → `LogWriter::enabled` | release 默认 `Warn` ⇒ **info 走不到序列化** |
//! | `LogLevel::resolve()` | `LEGION_LOG=info` 可开 —— **不新造开关** |
//!
//! ⇒ 保证从「编译期不存在」换成「运行期级别挡住」。
//!   守这条保证的测试：`tests/usage_trace_e2e.rs::info_is_silent_at_release_default_level`。
//!
//! 怎么开（macOS 双击 .app 不传环境变量，要命令行起）：
//!
//! ```bash
//! LEGION_LOG=info /Applications/legion.app/Contents/MacOS/legion-webui
//! ```
//!
//! ## ⚠️ `None` 有三层，压成一层就是撒谎
//!
//! | 值 | 意思 | 该记成什么 |
//! |---|---|---|
//! | `usage: None` | 这 iter 被 abort（请求没拿到结果）/ provider 没给 | **「不知道」** |
//! | `Some(u)` + `cached_tokens = None` | provider 说了 token 数，但没说缓存 | **「不知道缓存量」** |
//! | `Some(u)` + `cached_tokens = Some(0)` | provider **明确**说一个都没命中 | **0%** |
//!
//! ⛔ 把第一种记成「命中 0%」最坏 —— 那次请求可能**根本没发生**，
//! 而 0% 会把人引去查一个不存在的缓存问题。
//!
//! ## 怎么读这份日志
//!
//! ```bash
//! grep '"target":"legion::usage"' ~/.legion/logs/*.jsonl | tail -20
//! ```
//!
//! 一条长这样：
//!
//! ```json
//! {"agent":"adai","turn":42,"iter":1,"prompt_tokens":18420,"cached_tokens":17664,"hit_pct":95.9}
//! ```
//!
//! ## ⚠️⚠️ 为什么要带 `agent`（逻辑名）—— 2026-11-19 加了它
//!
//! 不带的时候，一份日志里 306 条 usage **完全分不清是谁的**：
//! 同一个 session 里 `turn=1, iter=1` 出现了**两次**（不同 agent 的起点），
//! 只能靠「turn 号回退」去猜流的边界。实测就出过这个事故：
//! 同一份 Windows 日志里，「起步命中 42%」和「起步命中 11.63%」都是真的，
//! **它们是两条不同的流**，差 6 倍，靠肉眼对不出来。
//!
//! ## 逻辑名 ≠ provider 侧看到的任何东西
//!
//! ⚠️ **别指望在 provider 后台按逻辑名分组** —— 网关看到的是 HTTP 请求，
//! 上面只有模型 id 和客户端库名（`ureq` 之类）。逻辑名**只存在于 legion 本地**
//! （`model_routes::RouteTable` + `AgentSpec::route_name()`）。
//! ⇒ 想在日志里按逻辑名分组，**只能在 legion 侧记**。
//!
//! ## ⚠️ refine 不在本日志里（别以为它混进来了）
//!
//! 本函数只挂在 `IterDone` 上，而 refine 是 gnm 记忆提炼、不走 iter ⇒
//! **refine 一条记录都没有**。
//!
//! 真正「混」的地方是 **provider 的用量界面**：那儿 chat 和 refine 都在，
//! 而且只能按模型 id 分组（`adai` 和 `adai:refine` 如果配了同一个真模型，
//! 在那儿完全合成一条）。
//!
//! ⇒ 本日志的 `agent` 字段解决的是「chat 之间互相分得清」；
//!   「refine 的账」是**另一个缺口**，要补得让上游把 refine 的 usage 报出来
//!   （或在 `llm_router` 那一层记），不在这里假装已经有。
//!
//! ⭐ **`iter == 1` 且 `hit_pct` 高** = turn 之间起步命中了（这就是目标）。
//! ⚠️ **`iter == 1` 且 `hit_pct == 0`** = 起步还是全 miss，改动没起效。

use ides_core::llm::Usage;

/// tracing 的 target —— 日志里靠它筛出这一路。
pub const TARGET: &str = "legion::usage";

/// 记一条逐迭代的 usage。
///
/// `agent` 是**逻辑名**（`AgentSpec::route_name()` = agent id）。它必须由调用方给，
/// **不能在这里反查** —— 本模块不认识 profile 存储，也不该认识。
///
/// ## 为什么是自由函数而不是装饰器
///
/// 归属 `(turn_id, iter)` 由内核在 `IterDone` 里给准了，**这边只负责写**。
/// 一个函数就不会有「状态没对上」这种事。
///
/// ⚠️ **不许 panic、不许返回 Err** —— 观测不能影响主流程。
/// 记不下来就少一条日志，绝不能让对话失败。
pub fn log_iter_usage(agent: &str, turn_id: u64, iter: usize, usage: Option<&Usage>) {
    let Some(u) = usage else {
        // ⚠️ 这是「不知道」，不是「0 命中」—— 不许当成 0 记。
        //
        // 最典型的来源：这个 iter 被 abort 了，请求根本没拿到结果。
        tracing::debug!(
            target: TARGET,
            agent,
            turn = turn_id,
            iter,
            "这个 iter 没拿到 usage（被 abort / 网关不返 / 测试替身）—— 不记命中率"
        );
        return;
    };

    match u.cached_tokens {
        // ⭐ provider 明确说了命中多少
        Some(cached) => {
            // ⚠️ `prompt_tokens == 0` 时不除 —— 除零会变 inf/NaN，
            //    那个值看起来像个正常的数，会一路流进日志没人发现。
            let hit_pct = if u.prompt_tokens > 0 {
                cached as f64 / u.prompt_tokens as f64 * 100.0
            } else {
                0.0
            };
            tracing::info!(
                target: TARGET,
                agent,
                turn = turn_id,
                iter,
                prompt_tokens = u.prompt_tokens,
                cached_tokens = cached,
                completion_tokens = u.completion_tokens,
                hit_pct,
                "iter 缓存命中"
            );
        }
        // ⚠️ provider 说了 prompt_tokens，但没说缓存 —— 同样不许填 0
        None => {
            tracing::info!(
                target: TARGET,
                agent,
                turn = turn_id,
                iter,
                prompt_tokens = u.prompt_tokens,
                completion_tokens = u.completion_tokens,
                "iter 记账（provider 没说 cached_tokens）"
            );
        }
    }
}

/// 算命中率（`None` = 不知道，不是 0）。
///
/// 抽出来是为了**单独可测** —— 日志那行没法断言，这个函数能。
///
/// ⚠️ 三种 `None` 的来源在这一层已经分不清了（`usage` 本身是 `None`，
/// 还是 `cached_tokens` 是 `None`）⇒ 调用方必须先区分再传进来。
pub fn hit_ratio(usage: &Usage) -> Option<f64> {
    let cached = usage.cached_tokens?;
    if usage.prompt_tokens == 0 {
        // 0 个 token 的请求没有「命中率」这个概念 —— 说 0% 是编的
        return None;
    }
    Some(cached as f64 / usage.prompt_tokens as f64 * 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(prompt: u32, cached: Option<u32>) -> Usage {
        Usage {
            prompt_tokens: prompt,
            completion_tokens: 10,
            total_tokens: prompt + 10,
            cached_tokens: cached,
        }
    }

    /// ⭐ 最基本的：命中率算对了。
    #[test]
    fn hit_ratio_is_computed() {
        // 9500 / 10000 = 95%
        let r = hit_ratio(&usage(10000, Some(9500))).expect("该有值");
        assert!((r - 95.0).abs() < 0.01, "算出来是 {r}");
    }

    /// ⚠️ `cached_tokens == None` ⇒ `None`，**不是 0**。
    ///
    /// 「provider 没说」和「明确没命中」是两件事，混了会让人去查
    /// 一个不存在的缓存问题。
    #[test]
    fn unknown_cached_is_none_not_zero() {
        assert_eq!(
            hit_ratio(&usage(10000, None)),
            None,
            "provider 没说缓存量，不许编一个 0 出来"
        );
    }

    /// ⭐ `Some(0)` 是**明确的 0%** —— 这个必须能算出来，跟「不知道」分开。
    #[test]
    fn explicit_zero_is_zero_not_none() {
        let r = hit_ratio(&usage(12000, Some(0))).expect("明确 0 也该有值");
        assert!((r - 0.0).abs() < 0.01, "算出来是 {r}");
    }

    /// ⚠️ `prompt_tokens == 0` 不能除 —— 那会变 inf/NaN 流进日志。
    #[test]
    fn zero_prompt_tokens_does_not_divide() {
        assert_eq!(
            hit_ratio(&usage(0, Some(0))),
            None,
            "0 个 token 的请求没有命中率这个概念，说 0% 是编的"
        );
    }

    /// ⭐⭐ **这个模块的核心用途**：iter2 塌了，必须单独看得出来。
    ///
    /// 这条守的是「聚合会抹平信号」那个病 —— 两个 iter 各自的数不能被合成一个。
    #[test]
    fn collapse_in_later_iter_is_visible() {
        let iter1 = hit_ratio(&usage(10000, Some(9500))).unwrap();
        let iter2 = hit_ratio(&usage(12000, Some(0))).unwrap();

        assert!((iter1 - 95.0).abs() < 0.01);
        assert!((iter2 - 0.0).abs() < 0.01);

        // ⚠️ 聚合会把 95% / 0% 磨成 43% —— 那正是要避免的
        let pooled: f64 = (9500.0 + 0.0) / (10000.0 + 12000.0) * 100.0;
        assert!(
            (pooled - 43.18).abs() < 0.1,
            "聚合后是 {pooled}% —— 看起来「还行」，实际 iter2 全废"
        );
        assert!(
            iter1 - iter2 > 90.0,
            "两个 iter 的差必须能被单独看见，不能被聚合盖住"
        );
    }
}
