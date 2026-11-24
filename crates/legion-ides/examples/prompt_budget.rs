//! 量 system prompt 的**前缀预算** —— #679「缓存命中 优化」的第一把尺子。
//!
//! ```bash
//! # ① 取记忆库副本
//! #    ⚠️ legion 运行时所有 memory.redb 都被 byte-range lock 占着，
//! #       `Copy-Item` / `[IO.File]::Copy` 都会报「另一个程序已锁定文件的一部分」。
//! #       实测唯一能过的是 robocopy 的备份模式（要管理员）：
//! robocopy "$env:USERPROFILE\.legion\profiles\pax" $env:TEMP memory.redb /b /r:0 /w:0 /njh /njs /ndl /nc /ns
//!
//! # ② 跑
//! cargo run -q -p legion-ides --example prompt_budget -- \
//!     --db "$env:TEMP\memory.redb" --id pax \
//!     --home "$env:USERPROFILE\.legion\profiles\pax" \
//!     --workspace "$env:USERPROFILE\Documents\legion_home\workspace\pax" \
//!     --out "$env:TEMP\prompt-dump.txt"
//! ```
//!
//! ## 为什么要这个
//!
//! #679 要决定四件事，全都得先有个数：
//!
//! 1. 感知块从 system 挪走，能救回多少？
//! 2. 最近 20 条 REM 要不要砍到 5 条？
//! 3. SELF.md 值不值得单独拆出来？
//! 4. 挪完之后，**稳定前缀剩多大**？
//!
//! ## ⚠️⚠️ 它量的是**两个维度**，不是一个
//!
//! 光看「谁最大」会选错抓手 —— 2026-11-19 第一次跑就撞上了：
//!
//! | 块 | 体量占比 | 多久变一次 |
//! |---|---:|---|
//! | L3 感知 | **0.5%** | **每轮** |
//! | L2 经历 | **75%** | 每来一条 REM（一天几次） |
//!
//! 只按体量排 ⇒ 会去动 L2。但**每轮 miss 的触发者是 L3** ——
//! 它虽小，却百分之百每轮都变，一变就把 system 之后的一切
//! （= 全部对话历史）作废。
//!
//! ⇒ 真正的判据是 **期望 miss 量 = 体量 × 变化频率**，不是体量。
//! 这个 probe 两个都打，别只看一列。
//!
//! ## ⚠️ 它量的是**真实实现**，不是复刻
//!
//! | 段 | 调的谁 |
//! |---|---|
//! | L0 静态 | [`legion_ides::system_prompt_for`] |
//! | L1+L2 记忆 | `GnmMemory::recent_experiences()` —— 生产同一条路径 |
//! | L3 感知 | `legion_core::sensing::compose()` + 真 sensors |
//!
//! 复刻「我以为 prompt 长什么样」和量「prompt 真的长什么样」，是两件事。
//!
//! ## ⚠️ 感知块只装了 5 个 sensor（缺 mcp / agents / session-focus）
//!
//! 补齐它们需要复刻 `install_sensing` 的装配（`McpManager` 状态源、agent 名册源）——
//! 那会把 probe 变成「第二个装配点」，两个事实源必然漂移。
//!
//! ⇒ 换成 `--perception-file <path>`：把真实感知块从外面喂进来。
//!   不给就退化成 5 个基础 sensor，**并在输出里明确标出「这是下界」**。
//!
//! ## token 数是**估算**
//!
//! 用实测基准换算（英文/代码 4.1 字符/token、中文 2.0 字符/token）。
//! 要精确值：`--out` 把 dump 落盘，再喂真 API 读 `usage.prompt_tokens`。
//! **别拿估算值当定价依据。**

use std::sync::Arc;

use anyhow::Result;
use ides_core::gnm::{Canon, Chat, MemoryQuery, RedbStore};
use ides_core::{GnmMemory, Memory};
use legion_core::domain::agent::{AgentIdentity, AgentSpec};
use legion_core::sensing::{
    compose, AgentLevelSensor, AgentMemorySource, BuildSensor, HostnameSensor, LegionSensor,
    PlatformSensor, Sensor, TimeSensor,
};
use legion_ides::memory_view::LegionMemoryView;
use legion_ides::system_prompt_for;

// ══════════════════════════════════════════════════════════
//  token 基准（实测，不是抄的经验值）
// ══════════════════════════════════════════════════════════

/// 英文 / 代码：13 个真实 prompt 文件实测 3.78~4.38，取 4.1。
const CHARS_PER_EN_TOKEN: f64 = 4.1;

/// 中文：4560 字 → 2270 token，实测 2.0。
const CHARS_PER_CN_TOKEN: f64 = 2.0;

// ══════════════════════════════════════════════════════════
//  测试替身
// ══════════════════════════════════════════════════════════

/// 不该被调用的 LLM。
///
/// `recent_experiences()` 是纯读，走不到这里。真走到了 ⇒ 上游把某个「读」
/// 改成了「要提炼」⇒ probe 必须停下来问人，不能自作主张烧 API。
struct NoLlm;

#[async_trait::async_trait]
impl Chat for NoLlm {
    async fn chat(&self, _system: &str, _user: &str) -> Result<String> {
        anyhow::bail!(
            "probe 走到了 LLM 调用 —— recent_experiences 本该是纯读。\
             要么上游改了实现，要么这个 probe 该更新了。**别在这里接真 key**。"
        )
    }
}

/// 空人物关系视图。
///
/// 生产用 `GraphCanon`（`with_entity_personas`），这里故意用空的：
/// `recent_experiences()` **不读 canon**（只有提炼时才读）。
struct NoCanon;

impl Canon for NoCanon {
    fn render(&self) -> Option<String> {
        None
    }
}

/// 真实条数源 —— 就一个数（当前库的 REM 总数）。
///
/// `AgentMemorySource` 的签名带 `agent_id` 是因为生产里一个源要服务多个 agent。
/// probe 只开一个库 ⇒ 不认 id。
struct RealCounts(Option<usize>);

impl AgentMemorySource for RealCounts {
    fn rem_count_of(&self, _agent_id: &str) -> Option<usize> {
        self.0
    }
}

// ══════════════════════════════════════════════════════════
//  量尺
// ══════════════════════════════════════════════════════════

#[derive(Debug, Clone, Copy, Default)]
struct Size {
    chars: usize,
    cjk: usize,
    other: usize,
}

impl Size {
    fn of(s: &str) -> Self {
        let mut out = Self::default();
        for c in s.chars() {
            out.chars += 1;
            // ⚠️ 只按「中日韩统一表意文字」算中文 —— 标点、emoji、全角符号走 other。
            //    粗糙，但两个基准之间的差（2.0 vs 4.1）比这个误差大得多。
            if ('\u{4e00}'..='\u{9fff}').contains(&c) {
                out.cjk += 1;
            } else {
                out.other += 1;
            }
        }
        out
    }

    fn tokens(&self) -> f64 {
        self.cjk as f64 / CHARS_PER_CN_TOKEN + self.other as f64 / CHARS_PER_EN_TOKEN
    }
}

/// 一个块的一行报告。
struct Row {
    name: &'static str,
    size: Size,
    /// 多久变一次（人话）
    freq: &'static str,
    /// 每轮的**变化概率**（0.0~1.0）—— 乘体量就是期望 miss
    p_change: f64,
}

fn print_table(rows: &[Row], history_tokens: f64) {
    let total: f64 = rows.iter().map(|r| r.size.tokens()).sum();

    println!(
        "\n  {:<30} {:>8} {:>8} {:>7}  {:<10} {:>10}",
        "块", "字符", "tok", "体量%", "多久变", "期望miss/轮"
    );
    println!("  {}", "─".repeat(86));

    // 期望 miss：这个块变了，它**以及它之后的一切**都要重算。
    // 这里只算「它自己 + 历史」的保守下界 —— 精确值要算它和历史的相对位置。
    for r in rows {
        let t = r.size.tokens();
        let pct = if total > 0.0 { t / total * 100.0 } else { 0.0 };
        let expect = r.p_change * (t + history_tokens);
        println!(
            "  {:<30} {:>8} {:>8.0} {:>6.1}%  {:<10} {:>10.0}",
            r.name, r.size.chars, t, pct, r.freq, expect
        );
    }
    println!("  {}", "─".repeat(86));
    println!(
        "  {:<30} {:>8} {:>8.0} {:>6}",
        "合计（不含 tools schema）",
        rows.iter().map(|r| r.size.chars).sum::<usize>(),
        total,
        "100%"
    );
}

/// 把 `recent_experiences()` 的输出按 `## 自我认知` / `## 经历` 切开。
///
/// ⚠️ `SELF.md` 本身就以 `## 自我认知` 开头（见 `gnm_memory.rs` 的注释），
///    所以这里不自己加标题，只找分界。
fn split_memory(block: &str) -> (String, String) {
    match block.find("\n## 经历") {
        Some(i) => (block[..i].to_string(), block[i..].to_string()),
        None => (block.to_string(), String::new()),
    }
}

fn arg(args: &[String], key: &str) -> Option<String> {
    args.iter()
        .position(|a| a == key)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let db = arg(&args, "--db").expect("用法见文件头：--db <copy.redb>");
    let id = arg(&args, "--id").unwrap_or_else(|| "agent".to_string());
    let home = arg(&args, "--home").unwrap_or_else(|| ".".to_string());
    let workspace = arg(&args, "--workspace").unwrap_or_else(|| ".".to_string());
    let out_path = arg(&args, "--out");
    let perception_file = arg(&args, "--perception-file");

    // 历史长度：默认按 3 万 token 估（#679 里的口径），可改。
    let history_tokens: f64 = arg(&args, "--history-tok")
        .and_then(|s| s.parse().ok())
        .unwrap_or(30_000.0);

    println!("═══ prompt_budget（#679）═══");
    println!("库       = {db}");
    println!("agent    = {id}");
    println!("历史假设 = {history_tokens:.0} tok（--history-tok 可改）\n");

    // ── ① L0 静态块：生产同一个函数 ──
    //
    // ⚠️ workbenches / platform_tools 传空：它们在 API 里是**独立的 `tools` 字段**，
    //    不进 system prompt 正文。但两者同样参与前缀缓存（前缀 = tools + system +
    //    messages 的整条序列）⇒ 真实前缀比这里量出来的**更大**。见结尾「没量的」。
    let spec = AgentSpec::new(
        AgentIdentity {
            id: id.clone(),
            home: home.clone().into(),
            workspace: workspace.clone().into(),
        },
        std::path::PathBuf::from(&home).join("legion.toml"),
        Vec::new(),
        Vec::new(),
        None, // 个性由 legion.toml 决定，probe 不猜
    );
    let l0 = system_prompt_for(&spec);

    // ── ② L1 + L2：真的记忆路径 ──
    let store = Arc::new(RedbStore::open_without_maintenance(&db)?);
    let view = LegionMemoryView::new(store.clone());
    let rem_total = view.rem_count()?;
    let memory = GnmMemory::new(
        store.clone() as Arc<dyn ides_core::gnm::Store>,
        Arc::new(NoLlm),
        Arc::new(NoCanon),
    );
    let memory_block = memory.recent_experiences().await?.unwrap_or_default();
    let (self_md, experience_block) = split_memory(&memory_block);

    // ── ③ L3 感知 ──
    let (perception, perception_src) = match &perception_file {
        Some(p) => (std::fs::read_to_string(p)?, "外部喂入（真实）".to_string()),
        None => {
            let sensors: Vec<Box<dyn Sensor>> = vec![
                Box::new(LegionSensor),
                Box::new(BuildSensor),
                Box::new(PlatformSensor),
                Box::new(HostnameSensor),
                Box::new(AgentLevelSensor::new(
                    &id,
                    Arc::new(RealCounts(Some(rem_total))),
                )),
                Box::new(TimeSensor),
            ];
            let mut readings = Vec::new();
            for s in &sensors {
                readings.extend(s.read());
            }
            let names: Vec<&str> = sensors.iter().map(|s| s.name()).collect();
            (
                compose(&readings).unwrap_or_default(),
                format!("{} 个基础 sensor（下界）", names.len()),
            )
        }
    };
    if perception_file.is_none() {
        println!("⚠️ 感知块 = 基础 5 个 sensor（legion / platform / hostname / level / time）");
        println!("   缺 mcp / agents / session-focus / agent-status ⇒ **下面的 L3 是下界**");
        println!("   要精确值：--perception-file <把真实感知块存成的文件>\n");
    }

    // ── ④ 逐块 ──
    // ⚠️⚠️ **2026-11-19 改**：ides-core#63 把 L2（经历）/ L3（感知）**挪出了 system**。
    //
    //   system 现在 = `l0 + SELF`（L1）；L2/L3 进了 tail。
    //
    //   所以 `whole` 不能再把 perception 拼进去 —— 那量的是**改之前的结构**，
    //   拿去喂 API 会对不上实际发出去的报文。
    //   两个都要落盘，因为它们是**两个不同的位置**、两个不同的 prefix。
    let system_after = format!("{l0}{self_md}");
    let tail_after = format!("{experience_block}\n<perception>\n{perception}\n</perception>\n");
    // 兼容旧行为：把两者拼起来（想量「全部加起来多大」时用）
    let whole = format!("{system_after}{tail_after}");

    let rows = vec![
        Row {
            name: "L0 静态（身份+whereabouts+guide）",
            size: Size::of(&l0),
            freq: "attach/detach",
            p_change: 0.0,
        },
        Row {
            name: "L1 自我认知（SELF.md）",
            size: Size::of(&self_md),
            freq: "每天几次",
            p_change: 0.02,
        },
        Row {
            name: "L2 经历（含「共 N 条」）",
            size: Size::of(&experience_block),
            freq: "每条 REM",
            p_change: 0.05,
        },
        Row {
            name: "L3 感知（<perception>）",
            size: Size::of(&perception),
            freq: "**每轮**",
            p_change: 1.0,
        },
    ];

    println!("=== 逐块（token 为估算：中文 2.0 字符 / 英文 4.1 字符）===");
    println!(
        "  感知块来源: {perception_src}，{} 字符",
        Size::of(&perception).chars
    );
    print_table(&rows, history_tokens);

    // ── ⑤ 决策点：经历 20 条 → 5 条 ──
    println!("\n=== 决策点 0：raw 窗口（历史层）=== ");
    // ⚠️ 这一节是后补的：raw_based 阶梯式必须先知道 **raw 到底还剩多少**。
    //    raw 是 TTL 表（已提炼后 8 小时过期）⇒ 「最近 20 条」实际拿到的
    //    可能远少于 20 条，也可能跨代好几天的空档。
    let all_raw = store.recent_raw(usize::MAX / 2)?;
    let raw_sizes: Vec<usize> = all_raw
        .iter()
        .map(|t| t.messages.iter().map(|m| m.content.chars().count()).sum())
        .collect();
    let raw_tok: f64 = all_raw
        .iter()
        .flat_map(|t| t.messages.iter())
        .map(|m| Size::of(&m.content).tokens())
        .sum::<f64>()
        // ⚠️ 空集求和是 `-0.0`，`{:.0}` 会印成「-0 tok」—— 看着像 bug。
        //    `max(0.0)` 把 -0.0 归一成 +0.0（IEEE 754：-0.0 < +0.0 为 false，
        //    但 max 在两个相等时返回后者，所以这里确实拿回 +0.0）。
        .max(0.0);
    println!(
        "  库里**未过期**的 raw: {} 条（已提炼的只有 8h 寿命）",
        all_raw.len()
    );
    println!("  它们一共 {raw_tok:.0} tok  ← 这就是「历史层」的真实体量");
    if !raw_sizes.is_empty() {
        println!(
            "  单条 raw 字符数: 最小 {} / 均 {:.0} / 最大 {}",
            raw_sizes.iter().min().unwrap_or(&0),
            raw_sizes.iter().sum::<usize>() as f64 / raw_sizes.len() as f64,
            raw_sizes.iter().max().unwrap_or(&0)
        );
    }
    let last20: f64 = {
        let start = all_raw.len().saturating_sub(20);
        all_raw[start..]
            .iter()
            .flat_map(|t| t.messages.iter())
            .map(|m| Size::of(&m.content).tokens())
            .sum::<f64>()
            .max(0.0)
    };
    println!("  最近 20 条 raw（若够数）≈ {last20:.0} tok");
    if all_raw.len() < 20 {
        println!(
            "  ⚠️ 实际只有 {} 条 < RECENT_RAW_N=20 —— **窗口根本没满**，\n     \
             这种情况下「阶梯式」和「滑动窗口」行为一样（1 条就满，每轮都滑）",
            all_raw.len()
        );
    }

    // ── ⑤ 决策点：经历 20 条 → 5 条 ──
    println!("\n=== 决策点 1：经历 20 条 → 5 条 ===");
    let recent = view.recent_rem(20)?;
    let texts: Vec<&str> = recent.iter().map(|n| n.text.as_str()).collect();
    let head: f64 = texts.iter().take(5).map(|t| Size::of(t).tokens()).sum();
    let all: f64 = texts.iter().map(|t| Size::of(t).tokens()).sum();
    let head_chars: usize = texts.iter().take(5).map(|t| t.chars().count()).sum();
    let all_chars: usize = texts.iter().map(|t| t.chars().count()).sum();
    println!("  库里 REM 总数: {rem_total}");
    println!(
        "  最近 20 条正文: {all_chars} 字符 ≈ {all:.0} tok（最长一条 {} 字符）",
        texts.iter().map(|t| t.chars().count()).max().unwrap_or(0)
    );
    println!("  最近 5 条正文:  {head_chars} 字符 ≈ {head:.0} tok");
    println!(
        "  ⇒ 砍到 5 条省 **{:.0} tok**（{:.0}% 的经历正文）",
        all - head,
        if all > 0.0 {
            (all - head) / all * 100.0
        } else {
            0.0
        }
    );
    println!("  ⚠️ 这个数只在「经历块变了的那一轮」兑现 —— 不是每轮。");

    // ── ⑥ 决策点：「共 N 条」那行 ──
    println!("\n=== 决策点 2：那个每轮都会变的计数器 ===");
    let counter_line = experience_block
        .lines()
        .find(|l| l.contains("条 REM 记录"))
        .unwrap_or("(没找到 —— probe 该更新了)");
    println!("  行: {counter_line:?}");
    println!(
        "  它只有 {} 字符，但**一个数字变了它下面 20 条全部作废**",
        counter_line.chars().count()
    );
    println!("  ⇒ 它和感知里的 `level: Lv.N (X / Y 条)` 是同一个数的两个投影");

    // ── ⑦ 决策点：挪走 L2+L3 之后，每轮还剩多少 miss ──
    //
    // ⚠️ 这里的算法是「**每轮新消息**」而不是「块体量」：
    //    L2/L3 挪到尾部之后**并没有消失**，它们变成历史的一部分 ——
    //    成本还在，但**命中了**。所以每轮 miss 只剩用户那句新话。
    //    把块体量加到「修后的 miss」里是错的（第一版就这么错的）。
    let stable = Size::of(&l0).tokens() + Size::of(&self_md).tokens();
    let l2 = Size::of(&experience_block).tokens();
    let l3 = Size::of(&perception).tokens();
    let now_miss = l2 + l3 + history_tokens;
    let new_msg_tok = 200.0; // 一句用户新话的量级
    println!("\n=== 决策点 3：把 L2+L3 挪出 system 之后 ===");
    println!("  稳定前缀（L0 + L1）= {stable:.0} tok  ← 这部分**永远命中**");
    println!("  现状每轮 miss ≈ {now_miss:.0} tok（L3 一变，L2 + 历史全废）");
    println!("  修后每轮 miss ≈ {new_msg_tok:.0} tok（只有用户那句新话）");
    println!(
        "  ⇒ 每轮省 **{:.0} tok**（{:.0} 倍）",
        now_miss - new_msg_tok,
        now_miss / new_msg_tok
    );
    println!("  按 DeepSeek 口径（hit $0.014/M、miss $0.14/M，差 10 倍）：");
    println!(
        "     现状 ≈ ${:.2}/天（100 轮全 miss）",
        now_miss * 100.0 / 1e6 * 0.14
    );
    println!(
        "     修后 ≈ ${:.2}/天（绝大多数命中）",
        now_miss * 100.0 / 1e6 * 0.014 + new_msg_tok * 100.0 / 1e6 * 0.14
    );

    // ── ⑧ 落盘 ──
    if let Some(p) = out_path {
        std::fs::write(&p, &whole)?;
        println!("\n已落盘: {p}");
        println!("精确 token 数请喂真 API（别信上面的估算）：当 system 消息发一次，读 usage.prompt_tokens");
    }

    println!("\n─── 判读（两个维度要一起看，别只看体量）───");
    println!("· 体量最大的是 L2 ⇒ 它决定「一次 miss 有多贵」");
    println!("· 频率最高的是 L3 ⇒ 它决定「多久 miss 一次」");
    println!("· 期望 miss 那一列谁大，谁才是**这一轮该先动的**");
    println!("· 决策点 3 那个数 = 优化后的**保底命中量**，越大越值");
    Ok(())
}
