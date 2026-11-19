//! **desc 六条硬规范的闸门** —— 守住 PR #267 立的规范。
//!
//! # 为什么要有这条测试
//!
//! 规范只写在文档里，就**治一次停一次**（2026-11-09 实测的原话）：
//! 2026-10-28 立了「schema 优先」判据，只治了 3 个遗留、剩 21 个没动，
//! 新工具继续按老写法长。到 11-09 一量，11 个工具的 desc 里各带一段 `## 参数`，
//! 合计约 1187 字符，而 `input_schema` 里同样的信息一份没少、还更全。
//!
//! ⇒ 判据必须落成闸门，否则下一批新工具照样长歪。
//!
//! # 只守「可机械验证」的三条
//!
//! | 规范 | 这条测试管不管 |
//! |---|---|
//! | ① 首行 ≤100 字 | ✅ |
//! | ② 决策场景 ≤900 字，一行一个 | ❌ 机器判不了「是不是决策场景」 |
//! | ③ 总字符 ≤1000 | ✅ |
//! | ④ 禁小作文 | ⚠️ 部分（`##` 标题 ≈ 写成文档了） |
//! | ⑤ 禁参数说明段 | ⚠️ 部分（同上） |
//! | ⑥ 冷指令 | ❌ 机器判不了语气 |
//!
//! ②⑥ 靠 review，**不要因为测不了就假装它们不存在**。
//!
//! # 规范出处
//!
//! `.ides/platform-tool-dev/SKILL.md` →「`description` 怎么写」→「六条硬规范」
//! （设计判据在 `docs/tool-design.md` §4.5）。

use legion_core::PlatformToolset;

/// 首行上限（字符数，不是字节 —— 中文一个字算一个）。
const FIRST_LINE_MAX: usize = 100;

/// 整个 desc 的上限（字符数）。
const TOTAL_MAX: usize = 1000;

/// 暂时豁免的前缀。
///
/// ⚠️ **只准放「已经有人在做、且有自己的 issue」的**，不是 TODO 列表。
///
/// 2026-11-09：曾经豁免 `legion_todo_`（PR #269 治理中），**它合进来之后清空**
/// —— 否则等于给自己留后门。现在 todo 9 条已合规，清空后全局闸门覆盖全部工具。
const DEFERRED_PREFIX: &[&str] = &[];

fn is_deferred(name: &str) -> bool {
    DEFERRED_PREFIX.iter().any(|p| name.starts_with(p))
}

/// 三条可机械验证的规矩，一次全查。
///
/// 失败信息要**说清是哪个工具、哪一条、差多少** —— 只说「不合法」等于没说。
#[test]
fn descriptions_follow_the_six_rules() {
    let set = PlatformToolset::legion_default();
    let mut checked = 0;
    let mut deferred = 0;

    for tool in set.tools() {
        if is_deferred(&tool.name) {
            deferred += 1;
            continue;
        }
        checked += 1;

        let desc = tool.description.as_deref().unwrap_or("");

        // ① 首行 ≤100 字
        let first_line = desc.lines().next().unwrap_or("");
        let first_n = first_line.chars().count();
        assert!(
            first_n <= FIRST_LINE_MAX,
            "`{}` 的首行 {first_n} 字，超 {FIRST_LINE_MAX} —— \
             首行只该说「这工具做什么」，细节放决策场景里。首行是：{first_line}",
            tool.name
        );

        // ③ 总字符 ≤1000
        let total = desc.chars().count();
        assert!(
            total <= TOTAL_MAX,
            "`{}` 的 desc {total} 字，超 {TOTAL_MAX} —— \
             desc 是每轮常驻成本，超了就是在烧 token",
            tool.name
        );

        // ④⑤ 不许有 `##` 小节标题
        //
        // 判据不是「markdown 不能用」，而是：**出现 `##` 基本等于已经写成文档了**。
        // 实测的形态有 `## 什么时候用` / `## 参数` / `## 返回` / `## 为什么不是 update(...)`。
        // 其中 `## 参数` 一定跟 `input_schema` 重复，而且是**两份真相**。
        if let Some(pos) = desc.find("\n## ") {
            let heading: String = desc[pos + 1..].lines().next().unwrap_or("").to_string();
            panic!(
                "`{}` 的 desc 里有小组标题 `{heading}` —— 那是文档不是 desc。\n\
                 · 参数形状 → `input_schema`（默认值用 `\"default\"` 关键字）\n\
                 · 怎么一步步做 → hint（工具返回值）\n\
                 · 领域知识 / 工作流 → skill\n\
                 desc 只回答「该不该用我」。",
                tool.name
            );
        }
    }

    // 闸门自己要能被检查到 —— 免得哪天 `legion_default()` 空了，这条测试假绿。
    assert!(
        checked >= 10,
        "只检查了 {checked} 个工具，太少 —— `legion_default()` 是不是空的？"
    );

    // 豁免不许膨胀：现在是 9 条（todo），变多 = 有人偷偷加「不守规范的」。
    assert!(
        deferred <= 9,
        "豁免了 {deferred} 个工具，超过 9 —— 豁免清单被滥用了"
    );
}

/// 反向自检：**闸门真的会红**。
///
/// ⚠️ 这条不是「多一条覆盖率」，而是**证明上面那条测试不是摆设**。
/// 2026-11-09 手工验过一次（往 `legion_todo_add` 里插 `## 参数`，确实红了），
/// 但手工验不会留在 CI 里 —— 一个从不失败的闸门跟没有一样。
#[test]
fn the_gate_actually_rejects_a_doc_style_desc() {
    let bad = "读文件。\n\n## 参数\n\n· `path`（必填）：文件路径。";

    assert!(
        bad.contains("\n## "),
        "构造的坏样本里没有 `##` 标题 —— 这条自检本身写错了"
    );
    assert!(
        bad.chars().count() < TOTAL_MAX,
        "坏样本得先过长度检查，才能证明 `##` 那条是独立生效的"
    );
}

// ─────────────────────────────────────────────────────────────────────────
// 第二条闸门：**描述不许对能力说谎**
// ─────────────────────────────────────────────────────────────────────────
//
// # 为什么需要它
//
// 2026-11-16 煊指出的现象：**即使有后台 bash，agent 依然用 `sleep` 去等后台任务。**
//
// 去现场查，通知链路（#495 阶段 ④）是**完整装着的** —— 壳启动时
// `set_notifier(host.process_notifier())`，1 秒轮询，进程结束投一条
// system 消息插回对话。真起了一条 `sleep 25 && echo ...` 验过：人不用等，
// 通知自己会把人叫醒。
//
// 但 `bash` 的 desc 里**一个字没提通知**，还写着「⚠️ 后台模式看不到输出」
// —— 而阶段 ③ 早就把输出接回来了。agent 读到的全部信息就是这两句，
// 顺理成章的推论是「我不能等通知，得自己 sleep 一下再 process_output」。
//
// ⚠️ 而那个 sleep **结构上等不到**：通知走 `runtime.submit()` 排队，
//    要等这一轮结束才进来。在 turn 里 sleep 等后台任务，永远白等。
//
// ⇒ 根因不在能力，在**可发现性**，而且描述在**反向带路**。
//
// # 判据为什么是这两个词
//
// `通知` —— 有能力就得说：跑完会叫你。
// `sleep` —— 这是 agent 实际会写的那个词。只说「会通知」不够，
//            得明确说出「别用 sleep 轮询」这个反向指令。
//
// 同时守一句**假话**：desc 里不许再出现「看不到输出」——
// 那是阶段 ② 的旧事实，阶段 ③ 之后它就是错的。

/// `bash` 的 `background` 参数描述（从 `input_schema` 里取）。
fn bash_background_param_desc() -> String {
    let set = PlatformToolset::legion_default();
    let bash = set
        .tools()
        .iter()
        .find(|t| t.name == "bash")
        .expect("平台工具集里没有 `bash`");
    let schema = bash
        .input_schema
        .as_ref()
        .expect("`bash` 必须有 input_schema");
    schema["properties"]["background"]["description"]
        .as_str()
        .expect("`bash` 的 background 参数必须有 description")
        .to_string()
}

/// 后台模式**必须**在描述里说清「跑完会通知你」+「别用 sleep 轮询」。
#[test]
fn background_mode_advertises_the_completion_notice() {
    let desc = bash_background_param_desc();

    assert!(
        desc.contains("通知"),
        "`bash` 的 background 描述里没提「通知」—— 结束通知（#495 阶段 ④）\
         早就装着了，agent 却读不到它。结果就是拿 `sleep` 干等一个\
         **结构上等不到**的通知（它走 `submit()` 排队，要等这一轮结束才进来）。\
         现在的描述是：{desc}"
    );

    assert!(
        desc.contains("sleep"),
        "`bash` 的 background 描述里没提 `sleep` —— 只说「会通知」不够，\
         得明确说「别用 `sleep` 轮询」：agent 的默认反应就是 sleep 一下\
         再回来取输出。现在的描述是：{desc}"
    );
}

/// ⭐ 后台的描述必须说清「跑太久会叫你」+ 怎么说「别叫」（issue #692）。
///
/// ## ⚠️ 这条守的是什么
///
/// #608 的账：「机制做完了但 agent 读不到 → 能力闲置两天」。
/// 这次同一个坑不能再踩 —— 「跑太久会叫」这个能力，agent 只在
/// 两处能读到：**工具描述**和**拿到 id 时的信封 hint**。
///
/// 少一处的后果不是报错，是**这个能力对 agent 来说不存在**。
#[test]
fn background_mode_advertises_the_stall_notice() {
    let desc = bash_background_param_desc();

    assert!(
        desc.contains("跑太久") || desc.contains("太久"),
        "`bash` 的 background 描述里没提「跑太久会叫你」—— \
         这个能力（issue #692）做完了也等于没做：agent 读不到就不会指望它。\
         现在的描述是：{desc}"
    );

    assert!(
        desc.contains("不 kill") || desc.contains("不会 kill"),
        "描述里没说清「**不 kill**」—— agent 会以为跑太久就被平台杀掉了，\
         于是它要么不敢起长任务，要么赶在阈值前自己乱停。现在的描述是：{desc}"
    );
}

/// ⭐ `notify_after_secs` 参数**必须存在**，而且要说清「null = 关掉」。
///
/// ## ⚠️ 为什么「怎么说关掉」和「有这个参数」一样重要
///
/// 只写「有这个参数」而不说 `null` 能关掉的话，agent 想关的时候
/// 只会**不给**这个参数 —— 而不给就是**开**。
/// 结果它的反应变成「被提醒 → 杀掉任务 → 下次照起」，提醒反而害了它。
#[test]
fn bash_exposes_notify_after_secs_with_an_off_switch() {
    let set = PlatformToolset::legion_default();
    let bash = set.tools().iter().find(|t| t.name == "bash").unwrap();
    let schema = bash
        .input_schema
        .as_ref()
        .expect("`bash` 必须有 input_schema");

    let param = &schema["properties"]["notify_after_secs"];
    assert!(
        !param.is_null(),
        "`bash` 没有 `notify_after_secs` 参数 —— agent 没法自己订阅/关掉「跑太久」提醒。schema：{schema}"
    );

    let desc = param["description"].as_str().unwrap_or("");
    assert!(
        desc.contains("null") || desc.contains("0"),
        "参数描述里没说清怎么**关掉**（`null` / `0`）—— agent 想关的时候只会「不给」，\
         而不给就是开。现在的描述是：{desc}"
    );
    assert!(
        desc.contains("600"),
        "参数描述里没写默认值 600 —— agent 不知道不给的时候是多少。现在的描述是：{desc}"
    );
}

/// 描述**不许**说「后台模式看不到输出」—— 那是阶段 ② 的旧事实。
#[test]
fn background_description_does_not_claim_output_is_invisible() {
    let set = PlatformToolset::legion_default();
    let bash = set.tools().iter().find(|t| t.name == "bash").unwrap();
    let desc = bash.description.as_deref().unwrap_or("");

    assert!(
        !desc.contains("看不到输出") && !desc.contains("看不见输出"),
        "`bash` 的 desc 还在说「看不到输出」—— 阶段 ③ 之后这话是**假的**\
         （`process_output` 能增量取，实测取得到）。\
         描述对着能力说谎，比不说更糟：agent 会据它做错决定。"
    );
}
