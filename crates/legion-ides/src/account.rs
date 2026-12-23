//! **凭据从 `~/.legion/providers.toml` 来**（#487）。
//!
//! # 这个文件以前叫 `FakeAccount`，读 `.env`
//!
//! ```text
//! 以前：.env 里的 IDES_API_KEY / IDES_BASE_URL  →  只有一组，撑不起多 provider
//! 现在：providers.toml 的 provider 目录          →  N 个，各带自己的地址与 key 引用
//! ```
//!
//! `IDES_*` 三个环境变量**已经退役**（煊 2026-11-16 拍板：「都退役了，
//! 以后全靠 providers.toml」）。
//!
//! # ⚠️ 这里**不加载 `.env`**
//!
//! 以前 `FakeAccount::from_file()` 会顺手把 `.env` 注进进程环境 ——
//! **副作用藏在类型构造里**，而且「读哪个文件」这件事被一个叫 account 的类型决定了。
//!
//! 现在 `.env` 的加载归**入口**（`main.rs`），用编译期 cfg 门控。
//! 这个类型只回答一个问题：**「此刻该用哪组凭据」**。
//!
//! # ⚠️⚠️ 两类 provider 的凭据**机制完全不同**，不能混
//!
//! | kind | key 从哪来 | 落盘 | 谁实现 |
//! |---|---|---|---|
//! | `Dgc` | 登录后 `/v1/llm/token` 现换的**临时 sk** | ❌ **不落盘** | `DgcAccount` |
//! | `Custom` | `secrets/<api_key_secret>` 里的**长期 key** | ✅ 存 600 文件 | **本类型** |
//!
//! ⇒ 本类型**只处理 custom**。dgc 那条走 `DgcAccount`（它管登录态）。
//! 把两类塞进同一个存储会造出「把 JWT 塞进 secrets/」那类错误结构。

use std::path::PathBuf;

use legion_core::credentials::{CredentialError, CredentialSource, LlmCredentials};
use legion_core::providers::{self, ProviderKind};

/// 从 `providers.toml` 里读 **custom provider** 的凭据。
///
/// ⚠️ 只认 `kind = "custom"` 的。dgc 那条**跳过**（它的 key 是运行时换的，
/// 见模块注释那张表）—— 不是「没实现」，是**机制不同不该在这里实现**。
pub struct ProvidersCredentials {
    /// `providers.toml` 所在的 data 根（`<data>/providers.toml`）。
    ///
    /// ⚠️ 从外面传进来而不是自己 `Roots::detect()`：
    /// 测试要能造一个假的 home，否则「你机器上有没有配 provider」
    /// 会决定单测红不红。
    data_root: PathBuf,
    /// ⭐ **BYOK 开关**（#487）—— 跟 [`providers::BYOK_ENABLED`] 是**同一个事实**。
    ///
    /// ⚠️ 存一份而不是每次读常量：测试要能显式说「这次开关是开的」。
    /// 编译期常量在 `cargo test`（默认不带 feature）里是 `false`，
    /// 那样所有读取用例都会短路 ⇒ 白测。
    byok: bool,
}

impl ProvidersCredentials {
    /// 生产路径 —— 开关跟着构建走。
    pub fn new(data_root: impl Into<PathBuf>) -> Self {
        Self {
            data_root: data_root.into(),
            byok: providers::BYOK_ENABLED,
        }
    }

    /// 显式指定开关（测试用）。
    pub fn with_byok(data_root: impl Into<PathBuf>, byok: bool) -> Self {
        Self {
            data_root: data_root.into(),
            byok,
        }
    }

    /// 按 `Roots::detect()` 造一个（生产路径）。
    pub fn from_env() -> Self {
        Self::new(legion_core::Roots::detect().data())
    }
}

impl CredentialSource for ProvidersCredentials {
    fn llm_credentials(&self) -> Result<LlmCredentials, CredentialError> {
        // ⚠️ **关掉 BYOK 时给一个专门的错**，不是「没有可用的 provider」。
        //
        // 两种情况的用户动作完全不同：
        //
        // | 情况 | 用户该做什么 |
        // |---|---|
        // | **版本不含 BYOK** | 升级 / 换版本，改配置没用 |
        // | 没配 / 配错 | 去改 providers.toml |
        //
        // 糊成一句「没有可用的 provider」会让第一种人去反复检查配置，
        // 而问题根本不在那儿。
        if !self.byok {
            return Err(CredentialError::NotAvailable(format!(
                "这个 Legion 版本**不含 BYOK**（自定义 provider 功能），\
                 所以 `{}` 不会被读取。\n\
                 ⚠️ 这不是你没配 —— 是这个版本不支持。改配置不会生效。",
                providers::path(&self.data_root).display()
            )));
        }

        let list = match providers::load_with(&self.data_root, self.byok) {
            Ok(Some(l)) => l,
            // 没配过 ⇒ 用默认（只有 dgc 一条）⇒ 下面找不到 custom，会报错
            Ok(None) => providers::default_list(),
            Err(e) => return Err(CredentialError::NotAvailable(e)),
        };

        // ⚠️ 按文件里的**顺序**取第一个可用的 custom。
        //
        //    为什么不问「用户想要哪个」：这个 trait 的语义是
        //    **「此刻用哪一组」**（`credentials.rs` 开头那条），
        //    它没有参数、也没有 provider 概念。真正决定「用哪个 provider」的是
        //    **路由表**（`ModelPreset.provider_id`），不是这里。
        //
        //    ⇒ 这条只是一条**兜底路径**（不起 router 时、测试时）。
        //      主路径上 agent 拿的是虚拟 token + 127.0.0.1，根本不碰真 key。
        for e in &list.providers {
            if e.kind != ProviderKind::Custom {
                continue;
            }
            let Some(base_url) = e.base_url.as_deref().map(str::trim) else {
                continue;
            };
            if base_url.is_empty() {
                continue;
            }
            // ⭐ 取 key **不再在这里判「明文 / secrets」**（#630）——
            //    那个判据在 [`ProviderEntry::resolve_api_key`] 里，
            //    主路径（`legion_ides::boot::provider_sources::resolve_provider_sources`）调的也是同一个函数。
            //
            //    ⚠️ 两处各写一遍时只是「都读 secrets」，很难写得不一致；
            //    加了「二选一」之后，分叉就是必然的 —— 而分叉的现象是
            //    「装配用了一个 key、拉清单用了另一个」，两边各自都能跑。
            let api_key = match e.resolve_api_key(&self.data_root.join("secrets")) {
                Ok(Some(k)) => k,
                // 「这条本来就没配 key」—— `validate` 已经拦过，这里是防御
                Ok(None) => continue,
                // 「配了但读不出来」—— **不能也 continue 掉**：
                // 现象会变成「我明明配了，怎么没有这个模型」，而日志里一个字没有。
                Err(msg) => return Err(CredentialError::NotAvailable(msg)),
            };

            return Ok(LlmCredentials {
                api_key,
                base_url: base_url.to_string(),
            });
        }

        Err(CredentialError::NotAvailable(format!(
            "没有可用的 custom provider。\n\
             ⚠️ `{}` 里只有：{:?}\n\
             （dgc 那条的 key 是登录后现换的，不走这里 —— 请先登录。）\n\
             要用自己的网关：往 providers.toml 里加一条 kind = \"custom\"，\
             模板见仓库根的 providers.toml.example",
            providers::path(&self.data_root).display(),
            list.providers.iter().map(|e| &e.id).collect::<Vec<_>>()
        )))
    }
}

/// **一个永远报错的凭据来源** —— 只用在「给了自定义 LLM 工厂」的场景。
///
/// # 为什么需要它
///
/// 测试用 `with_llm_factory(|spec, role| ...)` 时，工厂自己造 client，
/// **根本不需要凭据**。但 `IdesAgentHost` 结构体里必须有那个字段。
///
/// ⇒ 塞一个「一碰就报错」的进去。
///
/// ⚠️ 这不是多此一举：如果将来谁把代码改成「工厂里忘了造 client、走去用真凭据」，
/// 会**立刻**看到「测试不该要凭据」这个明确错误 ——
/// 而不是静默地读了一个真的 `.env`、然后对外发了真请求。
/// （**静默降级比报错危险**。）
pub struct NeverUsedCredentials;

impl CredentialSource for NeverUsedCredentials {
    fn llm_credentials(&self) -> Result<LlmCredentials, CredentialError> {
        Err(CredentialError::NotAvailable(
            "这个 host 是测试用的（给了自定义 LLM 工厂），不该向凭据来源要东西。\
             如果你看到这条，说明有代码路径绕过了工厂去走真凭据。"
                .into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use legion_core::providers::{ProviderEntry, ProviderList};

    /// 造一个「配好了 providers.toml + secrets」的假 home。
    fn fake_home(providers: Vec<ProviderEntry>, secrets: &[(&str, &str)]) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        // ⚠️ 用 `save_with(_, true)`：这些用例验的是「读到之后怎么解析」，
        //    所以写入时开关必须是开的（生产路径的默认值在 `cargo test` 里是 false）。
        providers::save_with(
            d.path(),
            &ProviderList {
                providers,
                unknown: Default::default(),
            },
            true,
        )
        .unwrap();
        if !secrets.is_empty() {
            std::fs::create_dir_all(d.path().join("secrets")).unwrap();
            for (name, val) in secrets {
                std::fs::write(d.path().join("secrets").join(name), val).unwrap();
            }
        }
        d
    }

    fn custom(id: &str, secret: &str) -> ProviderEntry {
        ProviderEntry {
            id: id.into(),
            display_name: None,
            kind: ProviderKind::Custom,
            base_url: Some("http://127.0.0.1:3425".into()),
            api_key: None,
            api_key_secret: Some(secret.into()),
            models: None,
        }
    }

    /// 新写法（明文 `api_key`，#630）。
    fn custom_plain(id: &str, key: &str) -> ProviderEntry {
        ProviderEntry {
            id: id.into(),
            display_name: None,
            kind: ProviderKind::Custom,
            base_url: Some("http://127.0.0.1:3425".into()),
            api_key: Some(key.into()),
            api_key_secret: None,
            models: None,
        }
    }

    fn dgc() -> ProviderEntry {
        ProviderEntry {
            id: "dgc".into(),
            display_name: None,
            kind: ProviderKind::Dgc,
            base_url: None,
            api_key: None,
            api_key_secret: None,
            models: None,
        }
    }

    #[test]
    fn 从_providers_toml_读出_custom_的凭据() {
        let d = fake_home(
            vec![custom("magpie", "magpie-key")],
            &[("magpie-key", "sk-test")],
        );
        let c = ProvidersCredentials::with_byok(d.path(), true);
        let creds = c.llm_credentials().expect("该拿到凭据");
        assert_eq!(creds.api_key, "sk-test");
        assert_eq!(creds.base_url, "http://127.0.0.1:3425");
    }

    /// ⭐ **明文 key 不需要 secrets/ 目录就能拿到凭据**（#630）。
    ///
    /// ⚠️ `secrets: &[]` —— 故意不建那个目录。一个「还是去读 secrets/」的
    /// 实现会在这里报 NotFound；这才验得到「明文那条路真的通了」，
    /// 而不是「两种写法都能跑就算过」。
    #[test]
    fn 明文_api_key_不需要_secrets_目录() {
        let d = fake_home(vec![custom_plain("magpie", "sk-plain-text-key")], &[]);
        assert!(
            !d.path().join("secrets").exists(),
            "这个用例的前提是 secrets/ 不存在"
        );

        let c = ProvidersCredentials::with_byok(d.path(), true);
        let creds = c.llm_credentials().expect("明文 key 该直接可用");
        assert_eq!(creds.api_key, "sk-plain-text-key");
    }

    #[test]
    fn 明文和_secret_两种写法混在一个文件里_各自生效() {
        // 单条 provider 内部二选一，但**不同 provider 可以各用各的**。
        let d = fake_home(
            vec![
                custom("old", "old-key"),
                custom_plain("new", "sk-new-plain"),
            ],
            &[("old-key", "sk-from-old")],
        );
        let c = ProvidersCredentials::with_byok(d.path(), true);
        // 兜底路径按文件顺序取第一条可用的 ⇒ 拿到老的
        assert_eq!(c.llm_credentials().unwrap().api_key, "sk-from-old");
    }

    #[test]
    fn dgc_那条会被跳过_不是报错() {
        // ⚠️ dgc 的 key 是运行时换的 —— 这里跳过它、继续找 custom，
        //    不是「一看到 dgc 就失败」。
        let d = fake_home(
            vec![dgc(), custom("magpie", "magpie-key")],
            &[("magpie-key", "sk-real")],
        );
        let c = ProvidersCredentials::with_byok(d.path(), true);
        assert_eq!(c.llm_credentials().unwrap().api_key, "sk-real");
    }

    #[test]
    fn 只有_dgc_时报错_并说清该去哪儿配() {
        let d = fake_home(vec![dgc()], &[]);
        let c = ProvidersCredentials::with_byok(d.path(), true);
        let err = match c.llm_credentials() {
            Err(CredentialError::NotAvailable(m)) => m,
            other => panic!("应当是 NotAvailable，实际：{other:?}"),
        };
        assert!(err.contains("custom provider"), "实际：{err}");
        assert!(
            err.contains("providers.toml.example"),
            "错误要指明去哪儿看模板，实际：{err}"
        );
    }

    #[test]
    fn secret_文件不存在时报错_不说_key_是空的() {
        // ⚠️ 「文件不存在」和「文件是空的」要分得开 ——
        //    前者是没建，后者是建了但忘了填。用户要做的事不一样。
        let d = fake_home(vec![custom("magpie", "not-there")], &[]);
        let c = ProvidersCredentials::with_byok(d.path(), true);
        let err = match c.llm_credentials() {
            Err(CredentialError::NotAvailable(m)) => m,
            other => panic!("应当是 NotAvailable，实际：{other:?}"),
        };
        assert!(err.contains("not-there"), "要说清是哪个 secret：{err}");
        assert!(err.contains("修法"), "要给出修法：{err}");
    }

    #[test]
    fn secret_文件为空时报错_说它是空文件() {
        let d = fake_home(vec![custom("magpie", "empty")], &[("empty", "")]);
        let c = ProvidersCredentials::with_byok(d.path(), true);
        let err = match c.llm_credentials() {
            Err(CredentialError::NotAvailable(m)) => m,
            other => panic!("应当是 NotAvailable，实际：{other:?}"),
        };
        // `secrets::read_from` 对空文件给的是 SecretError::Empty（「是空的」）
        assert!(
            err.contains("是空的") || err.contains("空文件"),
            "要说清是「文件存在但没内容」，实际：{err}"
        );
        // ⚠️ 而且修法里的路径必须**带 secrets/ 这一层**
        assert!(
            err.contains("secrets/empty"),
            "修法给的路径必须落到 secrets/ 下，实际：{err}"
        );
    }

    #[test]
    fn 没有_providers_toml_时_报错而不是静默用某个默认() {
        // ⚠️ 没配过 ⇒ default_list 只有 dgc ⇒ 找不到 custom ⇒ 明确报错。
        //    绝不能「没配就随便用个地址」—— 那会往外发真请求。
        let d = tempfile::tempdir().unwrap();
        let c = ProvidersCredentials::with_byok(d.path(), true);
        assert!(c.llm_credentials().is_err());
    }

    #[test]
    fn 不含_byok_的版本要给专门的错_不是_你没配() {
        // ⚠️⚠️ 这两种情况的**用户动作完全不同**：
        //
        // | 情况 | 用户该做什么 |
        // |---|---|
        // | 版本不含 BYOK | 升级 / 换版本，**改配置没用** |
        // | 没配 / 配错 | 去改 providers.toml |
        //
        // 糊成「没有可用的 provider」会让第一种人反复检查配置 —— 而问题不在这儿。
        let d = fake_home(vec![custom("magpie", "k")], &[("k", "sk-x")]);
        // 文件明明配好了，但开关是关的
        let c = ProvidersCredentials::with_byok(d.path(), false);
        let err = match c.llm_credentials() {
            Err(CredentialError::NotAvailable(m)) => m,
            other => panic!("应当是 NotAvailable，实际：{other:?}"),
        };
        assert!(err.contains("不含 BYOK"), "要点名是版本问题：{err}");
        assert!(
            err.contains("这不是你没配"),
            "要明说「不是你没配」，否则用户会去翻配置：{err}"
        );
    }

    #[test]
    fn 错误信息里绝不出现_key_明文() {
        // ⚠️ 这条守的是「凭据不出现在日志/错误里」。
        let d = fake_home(
            vec![custom("magpie", "k")],
            &[("k", "sk-super-secret-value")],
        );
        let c = ProvidersCredentials::with_byok(d.path(), true);
        let creds = c.llm_credentials().unwrap();
        // 用一个 Debug 打出来 —— 它必须被遮蔽
        let shown = format!("{creds:?}");
        assert!(
            !shown.contains("sk-super-secret-value"),
            "Debug 打出了真 key：{shown}"
        );
    }
}
