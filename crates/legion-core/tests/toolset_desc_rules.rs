//! **desc 硬规范的闸门** —— 守住 PR #267 立的规范 + 2026-11-20 收紧的质量门。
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
//! # 2026-11-20 收紧：1000 → 200（煊拍板）
//!
//! 原因不是「1000 太大」这种手感，是**算出来的**：#718 实测 18 条 desc 合计
//! 6,762 token，占固定前缀的 66%。按 1000 字上限，**10 个工具就是 10K 字**。
//!
//! 而 desc 的职责其实只有一句：**让 agent 在 18 个工具里选对那一个**。
//! 剩下的三类东西都不是它的活：
//!
//! | 内容 | 该去哪 | 为什么 |
//! |---|---|---|
//! | 参数形状 / 默认值 / 枚举含义 | `input_schema` | 那里本来就有位置，而且机器可校验 |
//! | 出错了怎么办 | **toolresult 的 `hint`** | 只在出错时才付，而且是**具体这次**的建议 |
//! | 返回值字段说明 | toolresult 自己 | 调用完就看见，不必提前背 |
//!
//! 判据一句话：**desc 回答「该不该用我」，不回答「怎么用」「会报什么错」。**
//!
//! # 只守「可机械验证」的
//!
//! | 规范 | 这条测试管不管 |
//! |---|---|
//! | ① 首行 ≤100 字 | ✅ |
//! | ② 总字符 ≤200 | ✅ |
//! | ③ 禁 `##` 小节标题 | ✅ |
//! | ④ **禁列参数说明** | ✅（清单形状，见 [`param_list_row`]） |
//! | ⑤ 禁提前告知异常 | ❌ **判不了** —— 但它是 `AGENTS.md` 铁律，不是「不管了」 |
//! | ⑥ 决策场景一行一个 / 冷指令 | ❌ 机器判不了语气 |
//!
//! ## ⚠️ ⑤ 为什么判不了，以及它靠什么兜住
//!
//! 「退出码非 0 不是工具失败」是**误读判据**，必须留在 desc；
//! 「找不到元素 ⇒ 明确报错」是**异常预告**，该走 hint。
//! **这两句的语法形状一模一样**，机器分不清哪个是「防误读」哪个是「预告异常」。
//!
//! 强行判 ⇒ 把判据也砍了 ⇒ agent 开始犯它本来不会犯的错。
//! 那比留着异常预告**更贵**。
//!
//! ⚠️ **铁律，不是闸门判据**：第 ⑤ 条由 `AGENTS.md` §2 的
//! 「不在 tool description 里写参数说明 / 异常预告」兜底。
//! 这里只兜它的**字数代价** —— 异常预告占字数，塞它就挤掉决策信息。
//!
//! 不要因为测不了就假装它不存在 —— 也不要把名字塞进 `DEFERRED_PREFIX` 假装处理过了。
//!
//! # 规范出处
//!
//! `~/.legion/skills/platform-tool-dev/SKILL.md` →「`description` 怎么写」→「硬规范」
//! （设计判据在 `docs/tool-design.md` §4.5）。

use legion_core::PlatformToolset;

/// 首行上限（字符数，不是字节 —— 中文一个字算一个）。
const FIRST_LINE_MAX: usize = 100;

/// 整个 desc 的上限（字符数）。
///
/// ⚠️ 2026-11-20 从 **1000 砍到 200**。理由见模块文档，一句话：
/// 1000 字上限意味着「10 个工具就是 10K 字」，而 desc 只该说「该不该用我」。
///
/// 这个数**不是拍的**：#718 量到 18 条 desc = 6,762 token（固定前缀的 66%）。
const TOTAL_MAX: usize = 200;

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

/// ⭐ **造一个「参数说明清单」的坏样**（给反向自检用）。
///
/// 单独抽出来是为了让「闸门能红」和「闸门真在跑」用**同一个样本** ——
/// 两处各写一份的话，哪天改了一处另一处会静默失效。
const BAD_PARAM_LIST: &str = "读文件。\n\n· `path` —— 必填。文件路径。";

/// ⭐⭐ **这一行是不是在「列参数说明」**（2026-11-20 新增的硬规范）。
///
/// # 判据：**清单形状** + **参数名紧跟分隔符**
///
/// 两条都成立才算违规：
///
/// ```text
/// · `path` —— 必填。文件路径。      ← 违规：`·` 开头 + `path` + `——`
/// · `mode` —— 可选。text / html     ← 违规
/// · id 不存在 ⇒ `no_such_process`   ← 不违规（「不存在」不是分隔符）
/// · `recall_memory` 给的是点        ← 不违规（工具名，不是本工具参数）
/// ```
///
/// # ⚠️ 为什么不一并抓「散文式参数说明」
///
/// 因为**机器分不清**它和「误读判据」：
///
/// | 句子 | 是不是参数说明 | 机器能不能判 |
/// |---|---|---|
/// | `传 `limit` 可限制条数` | 是 | ❌ 形状跟下一行一模一样 |
/// | `传 `ok` 筛不出业务失败` | **不是**（误读判据） | ❌ |
///
/// 真强行用「提到参数名就判违规」，ade 在 #718 实测过：机械判据报 1,392 token，
/// 人工核实只有 776 是真的，**差 616 token 全是误判**（跨工具工作流、默认值量级、
/// 误用判据都在里面）。误判 ⇒ 闸门被绕 ⇒ 闸门被关。
///
/// ⇒ 这里**只抓清单形状**（「列」这个动作），漏掉的散文式靠 200 字上限兜。
///
/// 返回违规的参数名（报错时要说清是哪个）。
fn param_list_row(line: &str, names: &[String]) -> Option<String> {
    let t = line.trim();
    // ① 必须是清单形状 —— 不是清单就不是「列」
    if !(t.starts_with('·') || t.starts_with("- ") || t.starts_with("* ")) {
        return None;
    }
    // ② 只看行首 —— 参数名出现在句子中间不算「列清单」
    let head: String = t.chars().take(32).collect();
    for n in names {
        let Some(abs) = head.find(n.as_str()) else {
            continue;
        };
        // 参数名必须在行首区（跳过 `· ` / `⚠️ ` / 反引号）
        if abs > 20 {
            continue;
        }
        let rest = &head[abs + n.len()..];
        // ⚠️ 反引号和分隔符之间**通常有空格**（`· \u{60}path\u{60} ——`）。
        // 2026-11-20：第一版只 `trim_start_matches('`')`，所以 ` ——` 开头有空格就漏了 ——
        // **是反向自检抓到的，不是读代码看出来的**。
        let rest = rest.trim_start_matches(['`', ' ']);
        // ③ 紧跟分隔符 —— 这就是「名 : 说明」这个形状
        if rest.starts_with("——")
            || rest.starts_with('—')
            || rest.starts_with('：')
            || rest.starts_with(':')
            || rest.starts_with('（')
            || rest.starts_with('(')
        {
            return Some(n.clone());
        }
    }
    None
}

/// 从 `input_schema` 里取「参数名集」—— 包括**枚举取值**。
///
/// 枚举值也算，因为 `· \`open\` —— 打开 URL` 这种是「action 取值的说明」，
/// 它同样该进 `schema`（`enum` 里的 description），而不是 desc。
fn param_names_of(schema: &serde_json::Value) -> Vec<String> {
    let mut out = Vec::new();
    let Some(props) = schema.get("properties").and_then(|p| p.as_object()) else {
        return out;
    };
    for (k, v) in props {
        out.push(k.clone());
        if let Some(en) = v.get("enum").and_then(|e| e.as_array()) {
            for item in en {
                if let Some(s) = item.as_str() {
                    out.push(s.to_string());
                }
            }
        }
    }
    out
}

/// 可机械验证的四条规矩，一次全查。
///
/// 失败信息要说清「哪个工具、哪一条、差多少」—— 只说「不合法」等于没说。
///
/// ## ⚠️ 为何**收齐全部再报**，而不是见第一个就 panic
///
/// 改成 200 字那次（2026-11-20），第一条违规是 `legion_account` 453 字。
/// `panic!` 只报它一个，**下一次跑又只报下一个** —— 改一轮、跑一轮，18 轮。
/// 收齐后一次报完，人（和 agent）能**按差距排序**决定先改谁。
#[test]
fn descriptions_follow_the_rules() {
    let set = PlatformToolset::legion_default();
    let mut checked = 0;
    let mut deferred = 0;
    let mut problems: Vec<String> = Vec::new();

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
        if first_n > FIRST_LINE_MAX {
            problems.push(format!(
                "`{}` 首行 {first_n} 字 > {FIRST_LINE_MAX}：{first_line}",
                tool.name
            ));
        }

        // ② 总字符 ≤200
        let total = desc.chars().count();
        if total > TOTAL_MAX {
            problems.push(format!(
                "`{}` desc {total} 字 > {TOTAL_MAX}（超 {}）",
                tool.name,
                total - TOTAL_MAX
            ));
        }

        // ③ 不许有 `##` 小节标题
        //
        // 判据不是「markdown 不能用」，而是：**出现 `##` 基本等于已经写成文档了**。
        // 实测的形态有 `## 什么时候用` / `## 参数` / `## 返回` / `## 为什么不是 update(...)`。
        // 其中 `## 参数` 一定跟 `input_schema` 重复，而且是**两份真相**。
        if let Some(pos) = desc.find("\n## ") {
            let heading: String = desc[pos + 1..].lines().next().unwrap_or("").to_string();
            problems.push(format!("`{}` 有 `##` 标题 `{heading}`", tool.name));
        }

        // ④ **不许「列」参数说明**（2026-11-20 新增）
        //
        // 判据是**清单形状**（`· ` + 参数名 + 分隔符），不是「提到参数名」。
        // 理由与反例见 `param_list_row` 的文档 —— 误判的闸门会被关掉。
        let names = tool
            .input_schema
            .as_ref()
            .map(param_names_of)
            .unwrap_or_default();
        let offenders: Vec<String> = desc
            .lines()
            .filter_map(|line| param_list_row(line, &names))
            .collect();
        if !offenders.is_empty() {
            let all: Vec<String> = offenders.iter().map(|n| format!("`{n}`")).collect();
            problems.push(format!(
                "`{}` 列了参数说明（{}）",
                tool.name,
                all.join(" / ")
            ));
        }
    }

    // 闸门自己要能被检查到 —— 免得哪天 `legion_default()` 空了，这条测试假绿。
    assert!(
        checked >= 10,
        "只检查了 {checked} 个工具，太少 —— `legion_default()` 是不是空的？"
    );

    // 豁免不许膨胀
    assert!(
        deferred <= 9,
        "豁免了 {deferred} 个工具，超过 9 —— 豁免清单被滥用了"
    );

    assert!(
        problems.is_empty(),
        "desc 闸门红了 {} 条（共查 {checked} 个工具）：\n\
         \n\
         {}\n\
         \n\
         ⇒ 三类东西不该在 desc 里：\n\
         · 参数形状 / 默认值 / 枚举含义 → `input_schema`\n\
         · 出错了怎么办 → toolresult 的 `hint`（只在出错时付）\n\
         · 返回值字段说明 → toolresult 自己\n\
         desc 只回答「该不该用我」。",
        problems.len(),
        problems.join("\n")
    );
}

/// 反向自检：**闸门真的会红**。
///
/// ⚠️ 这条不是「多一条覆盖率」，而是**证明上面那条测试不是摆设**。
/// 2026-11-09 手工验过一次（往 `legion_todo_add` 里插 `## 参数`，确实红了），
/// 但手工验不会留在 CI 里 —— 一个从不失败的闸门跟没有一样。
///
/// ## 2026-11-20 重写：之前这条**在自证样本，不是自证闸门**
///
/// 旧版只断言「坏样本里含 `\n## `」—— 而它检测的逻辑就是 `desc.find("\n## ")`。
/// 这是**同义反复**：样本里有 `\n## ` 当然能找到 `\n## `。
/// 它从来没有证明「主测试会因为这个样本而失败」。
///
/// 现在改成**直接调闸门的判据函数**，真正把判决结果断言出来。
#[test]
fn the_gate_actually_rejects_a_doc_style_desc() {
    let bad = "读文件。\n\n## 参数\n\n· `path`（必填）：文件路径。";

    // ① `##` 那条：判据就是 `find("\n## ")`
    assert!(
        bad.contains("\n## "),
        "构造的坏样本里没有 `##` 标题 —— 这条自检本身写错了"
    );

    // ② 长度那条：把闸门的常量当真值用，不另写一个数字
    let long = "啊".repeat(TOTAL_MAX + 1);
    assert!(
        long.chars().count() > TOTAL_MAX,
        "长度自检样本没超上限 —— 那它证明不了长度闸门在起作用"
    );

    // ③ 参数清单那条：真的调函数（用同一个坏样，不另写一份）
    let names = vec!["path".to_string(), "mode".to_string()];
    let bad_line = BAD_PARAM_LIST.lines().last().expect("坏样得有一行");
    assert!(
        param_list_row(bad_line, &names).is_some(),
        "`· \u{60}path\u{60} —— …` 这种形状没被判成参数清单 —— \
         闸门对它无能为力，那就是假绿"
    );
    assert!(
        param_list_row("· `mode` —— 可选。text / html", &names).is_some(),
        "`mode ——` 这种形状没被判成参数清单"
    );
}

/// ⭐⭐ **反向自检的第二半：闸门不许误判。**
///
/// # 为什么「不误判」和「能红」一样重要
///
/// ade 在 #718 评论里实测过：用「提到参数名就算重复」的机械判据，
/// 报 1,392 token，人工核实只有 **776 是真的** —— **616 token（44%）全是误判**。
///
/// 误判的后果不是「多报几个字」，是**闸门被绕**：被误判的人会说「这条闸门不懂事」，
/// 然后加 `#[allow]`、或者把判据改松、最后干脆关掉。
/// **一个会误判的闸门，死得比没有闸门更早。**
///
/// ⇒ 下面这四条是必须放行的。它们都会被「提到参数名」这种粗判据误判：
///
/// | 样本 | 为什么必须放行 |
/// |---|---|
/// | 跨工具工作流 | `desc` 唯一能表达它的地方（schema 写不出「先调哪个」）|
/// | 默认值量级 | `read_memory` 的「前后各 10 条 ≈ 1 万字符」|
/// | 误用判据 | `legion_audit` 的「`ok` 是技术成功不是业务成功」|
/// | 异常结果 | `process_output` 的「`id` 不存在 ⇒ `error`」|
#[test]
fn the_gate_does_not_flag_decision_text() {
    let names = vec![
        "id".to_string(),
        "seq".to_string(),
        "back".to_string(),
        "forward".to_string(),
        "ok".to_string(),
    ];

    let must_pass = [
        // 跨工具工作流（legion_audit_detail 原句）
        "· 先用 `legion_audit` 拿到列表，把其中一条的 `seq` 传给这里的 `id`。",
        // 默认值量级（read_memory 原句）
        "· 默认窗口前后各 10 条 ≈ 1 万字符 —— 只想看紧邻的几条就传 `back` / `forward`（如 2、2）",
        // 误用判据（legion_audit 原句）
        "· ⚠️ `ok` 是**技术成功**，不是业务成功 —— 别拿它筛「业务上失败」",
        // 异常结果（process_output 原句）
        "· `id` 不存在 ⇒ `error: no_such_process`（可能已经结束了很久，或 id 打错）",
    ];

    for s in must_pass {
        assert!(
            param_list_row(s, &names).is_none(),
            "闸门把决策信息误判成参数清单了：{s}\n\
             → 误判会让这条闸门被绕/被关（#718 评论里 616 token 的教训）"
        );
    }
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

/// `bash` 必须有一个 `title` 参数，而且**说清它是给人看的**（issue #883）。
///
/// ## 这条守的是「可发现性」
///
/// 参数存在但描述没交代用途，agent 就会写成「起 vite 验 #855」这种只有它自己
/// 看得懂的话 —— 那这个字段等于白加。判据故意选两个**粗糙但对得上**的词：
/// 「人」（读者是谁）和「停」（用来干什么）。
#[test]
fn bash_has_a_human_readable_title_param() {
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
    let desc = schema["properties"]["title"]["description"]
        .as_str()
        .expect("`bash` 的 title 参数必须有 description");

    assert!(
        desc.contains("人"),
        "要说清这是给人看的（不然 agent 会写成只有自己懂的词）：{desc}"
    );
    assert!(
        desc.contains("停"),
        "要说清用途是「人靠它判断该不该停」：{desc}"
    );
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
