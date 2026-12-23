//! **profile → `AgentSpec`** —— 入口共用的那一份（#1738）。
//!
//! 从壳的 `agent_cmds.rs` 搬来（`spec_for_in` / `with_profile_git_identity` 原来是
//! 壳里的私有 fn）。壳还留着一个 `spec_for(agent_id, workbenches)`（多调一次
//! `Roots::detect()` 的 3 行壳包装）；CLI 直接拿 `Roots` 进 [`spec_for_in`]。
//!
//! ⚠️ 下面两个函数是 **2026-11-26 断链事故**后专门抽出来可测的（#848 / #1078）——
//! 搬家时**连同那 5 条测试一起搬**：判据要能走完 `spec_for_in` 全程（「装字段那行
//! 被删掉」当场红），只测搬运函数是会漏的。

use legion_core::domain::agent::AgentSpec;
use legion_core::{FsProfileStore, PlatformToolset, ProfileStore};

/// **根目录是参数，不是环境** —— 从 profile 拼一个 [`AgentSpec`]。
///
/// ## ⚠️ 为什么必须拆开
///
/// `Roots::detect()` 读 `HOME`，而 `set_var` 在多线程测试里不安全
/// （`paths.rs:608` 的注释就是为这件事写的）。不拆的话，这个函数
/// **没法被任何判据覆盖** —— 而 2026-11-26 断掉的那一环恰好就在它里面
/// （profile 的三个 git 字段只搬了一个）。
///
/// 拆开之后判据能拿 `Roots::new(data, output)` 造一棵临时树，**走完
/// 整个 `spec_for_in`**：建 spec → 读 profile → 装字段。所以「装字段那行
/// 被删掉」会当场红，而不是像只测搬运函数那样绕过去（那次变异 5 全绿，
/// 漏掉的正是原 bug 本身）。
pub fn spec_for_in(
    roots: &legion_core::paths::Roots,
    agent_id: &str,
    workbenches: Vec<legion_core::domain::agent::WorkbenchMount>,
) -> Result<AgentSpec, String> {
    // ⚠️ `profile()` = **本体**（gnm 记忆 / 配置），不是 cwd。
    //    cwd 是 `workspace()` —— 所有工具的默认目标，命门不能摆那儿（v5 三层模型）。
    let home = roots.profile(agent_id);
    if !home.exists() {
        return Err(format!("没有这个 agent：{agent_id}（{home:?} 不存在）"));
    }
    // ⭐ **读它的个性底色 + 评价标签** —— 这是 system prompt 里「你 <tags>」的来源。
    //
    // ⚠️ 读失败不当错误（老 profile 可能没有 legion.toml / 文件坏了）：
    //    拿不到 ⇒ `None` ⇒ prompt 里**不提个性这一段**，绝不编默认值。
    // ⚠️ 只读一次列表（个性）。两次读会多一遍磁盘扫描，而且两次之间
    //    profile 可能被改 —— 那就拿到一半新一半旧的 spec。
    let profile = FsProfileStore::new(roots.profiles())
        .list()
        .ok()
        .and_then(|all| all.into_iter().find(|p| p.id == agent_id));
    let personality = profile.as_ref().and_then(|p| p.personality.clone());
    // ⭐⭐ **三个 git 身份字段**（`legion.toml` 的 `git_email` /
    //    `git_username` / `git_remote_base`）**统一交给
    //    [`with_profile_git_identity`]**，不在这里各自读一遍。
    //
    // 判据跟 `personality` 同源、同一条：拿不到就是 `None`，**不编默认值**。
    //
    // ⚠️ 三者**都推不出来**：`pax` ↔ 凭据记录名 `tckm.paxc` ↔ 邮箱
    //    `tckm_paxc@…` 之间没有规则；`git_remote_base` 还必须写
    //    `insteadOf` 改写**之后**的地址（写域名不生效、也不报错）。
    //
    // ⚠️ 为什么抽成一个函数：这条链断过一次（2026-11-26 实测）。当时只接了
    //    `git_email`，另外两个既没读也没装，而**下游整条管道都通着**
    //    （`AgentSpec` → `AssembleOpts` → `LegionScope` → `BashTool` →
    //    `GIT_CONFIG_*`）⇒ 用户在 `legion.toml` 里配了也一律 `None` ⇒
    //    bash 一条凭据配置都不注 ⇒ 静默继续借共享凭据库里别人的身份，
    //    同时每条 git 远程命令还顶着「你没配」的警告。
    //    ⇒ 抽出来的那个函数**能被测试直接喂 profile**，断链会当场红。
    // ⚠️ **这里刻意不把 `model` 递给 `AgentSpec`**（#641 删掉的）。
    //
    // 那个字段曾经存在，注释写「模型（逻辑名）」——但它装的是 profile 里的
    // **真模型名**（`auto/deepseek-flash`），而 `route_name()` 拿它当逻辑名查表，
    // 于是配了 model 的 agent 三样配置全失效。
    //
    // 现在真模型名的路只有一条：`legion.toml` → `load_from_profiles` → `RouteTable`，
    // router 每请求现查（#548 第 2 步），逻辑名恒等于 agent id。

    let config = home.join("config.toml");
    let spec = AgentSpec::new(
        legion_core::domain::AgentIdentity {
            id: agent_id.to_string(),
            home,
            // ⭐ 家 = 工具干活的地方（跟本体分开）
            workspace: roots.workspace(agent_id),
        },
        config,
        // ⭐ 2026-11-02 接线：以前这里是硬编码 `Vec::new()` ——
        //    `McpManager::mount()` 的产出**从来没到过 agent**。
        //    现在由调用方从 manager 收集（见 `ready_mounts`）。
        workbenches,
        PlatformToolset::legion_default().tools().to_vec(),
        personality,
    );
    // ⚠️ 走 builder 而不是第六个参数：**大多数测试/探针不需要邮箱**，
    //    加成必填参数会逼所有调用点写一下（那些地方只能瞎填）。
    //
    // ⭐ 三个 git 身份字段一次装齐（#848）—— 混在这里而不是各写一个 `match`，
    //    是为了让「profile 里有哪些、spec 里就装哪些」在**同一个地方**可读；
    //    分成三处 match 就是三个漏一个的机会。
    Ok(with_profile_git_identity(spec, profile.as_ref()))
}

/// 把 profile 里的三个 git 身份字段装到 spec 上（`None` 就跳过，**不编默认值**）。
///
/// ## 为什么要单独成函数
///
/// 这条链断过一次（2026-11-26）：`git_email` 接了，`git_username` /
/// `git_remote_base` 没接，而 `#1039` 的 PR 正文写着「两个新字段跟 `git_email`
/// 同族，住 `AgentSpec` / `AgentProfile`」——**字段确实在，但没人搬**。
/// 下游全通、上游不通，表现是「配了跟没配一样」。
///
/// 拆出来是为了**能被测试直接喂 profile**：`spec_for`（壳里的包装）自己去 `Roots::detect()`
/// 扫真磁盘，测试没法在不起别名、不写进程环境的前提下覆盖它（#1015 / #1038
/// 的纪律）。而这个函数只做搬运，正是断链发生的那一步。
pub fn with_profile_git_identity(
    mut spec: AgentSpec,
    profile: Option<&legion_core::domain::AgentProfile>,
) -> AgentSpec {
    let Some(p) = profile else {
        return spec;
    };
    if let Some(e) = p.git_email.clone() {
        spec = spec.with_git_email(e);
    }
    if let Some(u) = p.git_username.clone() {
        spec = spec.with_git_username(u);
    }
    if let Some(b) = p.git_remote_base.clone() {
        spec = spec.with_git_remote_base(b);
    }
    spec
}
// ══════════════════════════════════════════════════════════════
//  profile → AgentSpec 的 git 身份搬运（#848 / #1078，2026-11-26 断链）
// ══════════════════════════════════════════════════════════════

#[cfg(test)]
mod git_identity_wiring_tests {
    use super::*;
    use legion_core::paths::Roots;

    /// 造一棵**临时**的 legion 树，返回 (roots, 清理句柄)。
    ///
    /// ⚠️ 全程**不写进程环境**（#1015 / #1038 的纪律）：`Roots::new(data, output)`
    /// 是纯函数，不读 `HOME`。这是 `spec_for` 能被判据覆盖的前提。
    fn temp_tree(tag: &str) -> (Roots, std::path::PathBuf) {
        let base = std::env::temp_dir().join(format!(
            "legion-git-wiring-{}-{}-{}",
            std::process::id(),
            tag,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let roots = Roots::new(base.join("data"), base.join("out"));
        (roots, base)
    }

    /// 在临时树里造一个带 `legion.toml` 的 agent。
    fn write_profile(roots: &Roots, id: &str, toml: &str) {
        let home = roots.profile(id);
        std::fs::create_dir_all(&home).expect("建 profile 目录");
        std::fs::write(home.join("legion.toml"), toml).expect("写 legion.toml");
    }

    /// ⭐⭐ 走完 `spec_for_in` 全程：`legion.toml` 的三个 git 字段都要到 spec 上。
    ///
    /// ## 这条守的是哪件事
    ///
    /// **不是**搬运函数写得对不对（那个有自己的一条），是 **`spec_for` 有没有调它**。
    /// 2026-11-26 的断链现场就是这个：`git_email` 接了，`git_username` /
    /// `git_remote_base` 既没读也没装，而下游（`AssembleOpts` → `LegionScope` →
    /// `BashTool` → `GIT_CONFIG_*`）每一个环节都通着 —— 用户在 `legion.toml`
    /// 里配了也一律 `None`，bash 一条凭据配置都不注，静默继续借共享凭据库里
    /// 别人的身份，同时每条 git 远程命令还顶着「你没配」的警告。
    ///
    /// ⚠️ 第一版判据直接调搬运函数、绕开了 `spec_for_in`，于是「把调用删掉」
    /// 这个变异**全绿** —— 漏掉的正是原 bug 本身。所以这里必须从 `spec_for_in`
    /// 进，宁可多建一棵临时树。
    #[test]
    fn spec_for_wires_all_three_git_fields() {
        let (roots, base) = temp_tree("full");
        write_profile(
            &roots,
            "t1",
            "git_email = \"t1@legion.local\"\n\
             git_username = \"t1\"\n\
             git_remote_base = \"http://gitea.example:3000\"\n",
        );

        let s = spec_for_in(&roots, "t1", Vec::new()).expect("该能造出 spec");
        assert_eq!(s.git_email(), Some("t1@legion.local"));
        assert_eq!(
            s.git_username(),
            Some("t1"),
            "git_username 没从 profile 走到 spec —— bash 里永远注不出凭据，配置等于白写"
        );
        assert_eq!(
            s.git_remote_base(),
            Some("http://gitea.example:3000"),
            "git_remote_base 没走到 spec —— 拼不出 credential.<host>.username 段名"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// ⚠️ 反向控制：`legion.toml` 里一个都没写 ⇒ spec 上一个都不许有。
    ///
    /// 判据必须能分清「没搬」和「搬了个默认值」—— 编一个「看起来对」的用户名
    /// 正是 #848 的病根：它会静默命中凭据库里别人的那条记录。
    #[test]
    fn spec_for_invents_nothing_when_profile_is_silent() {
        let (roots, base) = temp_tree("empty");
        write_profile(&roots, "t1", "model = \"auto/deepseek-flash\"\n");

        let s = spec_for_in(&roots, "t1", Vec::new()).expect("该能造出 spec");
        assert_eq!(s.git_email(), None);
        assert_eq!(s.git_username(), None, "编了默认用户名 = 静默借人凭据");
        assert_eq!(s.git_remote_base(), None, "编了默认 host 段 = 静默借人凭据");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// 只配了一半 ⇒ 原样装上去，**不替它补齐另一半**。
    ///
    /// 「配不齐就一条都不注」是 `git_identity_env` 的判断；这里要是先补齐，
    /// 下游那条「不配齐就不碰」就永远走不到 —— 而且补出来的 host 段会把
    /// 别的站点的凭据一起改掉（#1039 实测踩过）。
    #[test]
    fn spec_for_does_not_complete_a_half_configured_pair() {
        let (roots, base) = temp_tree("half");
        write_profile(&roots, "t1", "git_username = \"t1\"\n");

        let s = spec_for_in(&roots, "t1", Vec::new()).expect("该能造出 spec");
        assert_eq!(s.git_username(), Some("t1"));
        assert_eq!(
            s.git_remote_base(),
            None,
            "不许替用户编一个 host 段 —— 编出来的会静默改掉别的站点的凭据"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// 搬运函数本身的三条边界（它是判据的**辅助**，不是替代）。
    ///
    /// ⚠️ 这三条**守不住 `spec_for` 断链**（直接调函数，绕开调用点）——
    /// 上面第一条才守得住。留着是因为它能分清是「哪一半」错的：
    /// 搬运错了 vs 根本没调用。两条都红 = 搬运错；只有上面红 = 没调用。
    #[test]
    fn helper_skips_none_and_never_invents() {
        let spec = AgentSpec::new(
            legion_core::domain::AgentIdentity {
                id: "t1".into(),
                home: std::path::PathBuf::from("/nonexistent/profiles/t1"),
                workspace: std::path::PathBuf::from("/nonexistent/workspace/t1"),
            },
            std::path::PathBuf::from("/nonexistent/profiles/t1/config.toml"),
            Vec::new(),
            Vec::new(),
            None,
        );
        let plain = with_profile_git_identity(spec, None);
        assert_eq!(plain.git_username(), None);
        assert_eq!(plain.git_remote_base(), None);
        assert_eq!(plain.git_email(), None);
    }
}
