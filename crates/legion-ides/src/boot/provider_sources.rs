//! **provider → 已解析的凭据**（#487 / #622）—— 入口共用的那一份（#1738）。
//!
//! 从壳的 `main.rs` 搬来（原来叫 `resolve_provider_sources`，是 `pub(crate)` 私有 fn）。
//! 它要**在两个时机**跑：启动时（custom provider 不用登录就该能用）、**登录成功后**
//! （dgc 那条这时才拿得到凭据）。壳的 `auth_cmds` / `model_cmds` / `providers_cmds`
//! 与将来的 CLI 都调这里 —— 「dgc 登录了没」只判一处，两份必然漂。
//!
//! ⚠️ 它**不碰网络**（只读 `providers.toml` / `secrets/` / 本地登录态）。

/// ⭐ **provider → 已解析的凭据**（#487 / #622）。
///
/// # ⚠️⚠️ 为什么它是独立函数，不是 `main()` 里的闭包
///
/// 它要在**两个时机**跑：
///
/// | 时机 | 为什么 |
/// |---|---|
/// | 启动时 | custom provider（用户自己配的 key）不需要登录，启动就该能用 |
/// | **登录成功后** | dgc 那条这时才拿得到凭据（#622）|
///
/// 写两份必然漂 —— 两份「dgc 登录了没」的判断会在不同时刻得出不同答案，
/// 表现为「上游用一组凭据、模型清单用另一组」。
///
/// # 返回
///
/// **有凭据的** provider 列表（顺序 = `providers.toml` 的顺序）。
/// 空列表 = 一条都没有（首次安装、还没登录）—— 那是**合法状态**。
///
/// # ⚠️ dgc 那条拿不到凭据时**跳过，不是报错**
///
/// 「还没登录」不是故障。真把它当错误，首次安装的用户一启动就看见一堆红字。
/// 调用方（`Server::sync_llm_providers`）拿到空表时自己会吭声（503 那条日志）。
pub fn resolve_provider_sources(
    data_root: &std::path::Path,
) -> Vec<legion_core::model_catalog::ProviderSource> {
    use legion_core::credentials::CredentialSource as _;
    let prov_list = legion_core::providers::load(data_root)
        .map_err(|e| eprintln!("[providers] ⚠️ providers.toml 读不了：{e}"))
        .ok()
        .flatten()
        .unwrap_or_else(legion_core::providers::default_list);

    // ⚠️⚠️ **不能直接遍历 `prov_list`**（#646）。
    //
    // `providers.toml` 存在时，`load()` 给的就是**文件里那几条**（整体替换，
    // 不是追加）—— 于是用户为了用 BYOK 加一条 magpie，dgc 就没了。
    // 而模型清单那边（`available-models`，走登录态）照常给 dgc 的模型
    // ⇒ 用户能选到一个**永远发不出去的模型** ⇒ 502。
    //
    // ⇒ 过 [`legion_core::providers::with_platform_entries`]：dgc 恒在最前。
    let entries = legion_core::providers::with_platform_entries(&prov_list);

    let mut out = Vec::new();
    let secrets_dir = data_root.join("secrets");

    for p in &entries {
        match p.kind {
            // dgc：凭据来自登录态（运行时换的临时 sk）
            legion_core::providers::ProviderKind::Dgc => {
                match crate::dgc_account::DgcAccount::from_env() {
                    Ok(acc) if acc.is_signed_in() => match acc.llm_credentials() {
                        Ok(c) => out.push(legion_core::model_catalog::ProviderSource {
                            id: p.id.clone(),
                            base_url: c.base_url,
                            api_key: c.api_key,
                            // dgc 的模型清单由平台下发，不用手工清单
                            manual_models: Vec::new(),
                        }),
                        // ⚠️ 这条以前是静静吞掉的 —— 而它的现象就是「菜单里有 dgc 的模型、
                        //    但一发就 502」，排障时会往网络/网关方向查半天。
                        Err(e) => eprintln!(
                            "[providers] ⚠️ 已登录但拿不到 dgc 的凭据（{e}）⇒ 云端模型这次发不出去"
                        ),
                    },
                    // 没登录不是错 —— 首次安装的用户就是这样。
                    _ => {}
                }
            }
            // custom：凭据来自 provider 自己（明文 key 或 secrets/，二选一 —— #630）
            legion_core::providers::ProviderKind::Custom => {
                let Some(base) = p.base_url.clone() else {
                    continue;
                };
                // ⚠️ 取 key 的判据**只在 `ProviderEntry::resolve_api_key` 一处**。
                //    以前这里是手写的 `read_from(&secrets_dir, &secret)`，
                //    而 `legion-ides/src/account.rs` 里另有一份 ——
                //    两份分叉的现象是「装配用了一个 key、拉清单用了另一个」。
                match p.resolve_api_key(&secrets_dir) {
                    Ok(Some(key)) => out.push(legion_core::model_catalog::ProviderSource {
                        id: p.id.clone(),
                        base_url: base,
                        api_key: key,
                        // ⭐ 手工模型清单（#902）：火山这类数据面没有 `/models` 的上游
                        //    只能靠它 —— 不给传下去，用户填了也白填。
                        manual_models: p.models.clone().unwrap_or_default(),
                    }),
                    // 「本来就没配 key」—— `validate` 已拦，这里是防御
                    Ok(None) => {}
                    // ⚠️ 这里跟 `account.rs` 不同：那边要报错（它是兜底路径，
                    //    拿不到就得明确失败）；这边是**一条 provider 失败不影响其它**，
                    //    所以只吭一声就跳。
                    Err(msg) => eprintln!("[providers] ⚠️ {msg} ⇒ 跳过"),
                }
            }
        }
    }
    eprintln!(
        "[providers] 目录 {} 条（dgc 恒在）⇒ 拿到凭据的：{:?}",
        entries.len(),
        out.iter().map(|s| s.id.as_str()).collect::<Vec<_>>()
    );
    out
}

#[cfg(test)]
mod tests {
    /// 剥掉 `//` 行注释和 `/* */` 块注释（字符串字面量里的不算）。
    ///
    /// 保留换行、字节位置长度不变 —— 用空格替换，这样后续 `find` 的位置
    /// 仍然对得上原文。
    fn strip_comments(src: &str) -> String {
        let mut out = String::with_capacity(src.len());
        let mut it = src.chars().peekable();
        let (mut in_str, mut in_block, mut in_line) = (false, false, false);
        while let Some(c) = it.next() {
            if in_line {
                if c == '\n' {
                    in_line = false;
                    out.push('\n');
                } else {
                    out.push(' ');
                }
                continue;
            }
            if in_block {
                if c == '*' && it.peek() == Some(&'/') {
                    it.next();
                    in_block = false;
                    out.push_str("  ");
                } else if c == '\n' {
                    out.push('\n');
                } else {
                    out.push(' ');
                }
                continue;
            }
            if in_str {
                out.push(c);
                if c == '\\' {
                    if let Some(n) = it.next() {
                        out.push(n);
                    }
                } else if c == '"' {
                    in_str = false;
                }
                continue;
            }
            match c {
                '"' => {
                    in_str = true;
                    out.push(c);
                }
                '/' if it.peek() == Some(&'/') => {
                    it.next();
                    in_line = true;
                    out.push_str("  ");
                }
                '/' if it.peek() == Some(&'*') => {
                    it.next();
                    in_block = true;
                    out.push_str("  ");
                }
                _ => out.push(c),
            }
        }
        out
    }

    /// 本文件的生产代码那一段（`#[cfg(test)]` 之前，已剥注释）。
    fn prod_src(all: &str) -> String {
        let cut = all.find("#[cfg(test)]").unwrap_or(all.len());
        strip_comments(&all[..cut])
    }

    /// 切出 `fn <name>` 的函数体（花括号配对）。
    fn fn_body(code: &str, name: &str) -> String {
        let pat = format!("fn {name}");
        let at = code
            .find(&pat)
            .unwrap_or_else(|| panic!("生产代码里找不到 `{pat}`"));
        let open = at + code[at..].find('{').expect("函数没有函数体");
        let mut depth = 0i32;
        for (i, ch) in code[open..].char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return code[open..=open + i].to_string();
                    }
                }
                _ => {}
            }
        }
        panic!("`{pat}` 的花括号没闭合");
    }

    /// ⭐⭐ **装配必须把「手工模型清单」传下去**（#902）。
    ///
    /// # 为什么这里是源码闸门而不是行为测试
    ///
    /// `resolve_provider_sources` 里读 `providers.toml` 那句走的是**编译期常量**
    /// `BYOK_ENABLED` —— 默认 feature 下怎么写都读不到 custom provider
    /// （#909 已把这个可测性缺陷记在 PR 里）。于是行为测试覆盖不到这一步，
    /// 只能守源码。
    ///
    /// ⚠️ 从 `legion-webui/src-tauri/src/providers_cmds.rs` 的测试模块搬来（#1738）——
    /// 被扫的函数现在住在**本文件**，闸门跟着搬过来（原来靠 `include_str!("main.rs")` 跨文件扫）。
    ///
    /// # 漏了它的现象
    ///
    /// 用户在设置里填了模型清单 → 保存成功 → `providers.toml` 里也对 →
    /// **菜单里一个模型都没有**。因为装配时把它丢了，`fetch_all` 不知道
    /// 该用清单，只好去拉 `/models`（而那个上游根本没有）。
    #[test]
    fn 闸门_装配必须把手工模型清单传下去() {
        const SRC: &str = include_str!("provider_sources.rs");
        let code = prod_src(SRC);
        let body = fn_body(&code, "resolve_provider_sources");
        // ⚠️⚠️ 判据必须盯**值从哪来**，不能只盯字段名。
        //
        // 第一版写的是 `body.contains("manual_models")` —— 负向注入
        // （把它改成 `manual_models: Vec::new()`）照样**全绿**：
        // 字段名还在，只是值不再来自 `p.models`。那是个空闸门。
        let flat: String = body.split_whitespace().collect();
        assert!(
            flat.contains("manual_models:p.models"),
            "resolve_provider_sources 没把 `p.models` 传下去 —— \
             用户填了也白填，菜单里还是空的（#902）"
        );
    }
}
