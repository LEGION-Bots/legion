//! **PKCE**（RFC 7636）—— `code_verifier` 和它的 `S256` 挑战。
//!
//! # 为什么必须 S256，不能 `plain`
//!
//! `plain` 的意思是 `challenge == verifier`，那就等于没有 PKCE —— 谁能在授权码
//! 过路的那个环节看到 URL，谁就能直接换 token。OAuth 2.1 把 S256 定为**必须**支持，
//! MCP 的授权规范同样要求。
//!
//! ⇒ 我们的实现**只产出 S256**，没有 `plain` 这个选项，也不读「对方支持什么」
//! 来决定用哪个。对方不支持 S256 是 [`super::error::OAuthError::UnsupportedPkce`]，
//! 不是「那就降级吧」。
//!
//! # 长度和字符集（RFC 7636 §4.1）
//!
//! - `code_verifier`：43–128 个字符，字符集是 `unreserved`
//!   （`ALPHA / DIGIT / "-" / "." / "_" / "~"`）。
//! - 32 字节随机经 base64url 无填充编码 = **43 个字符**，正好卡在下界，
//!   且 base64url 用到的 `-` `_` 都在 `unreserved` 里。
//!
//! # 判据用的是 RFC 里的官方测试向量
//!
//! ```text
//! verifier  = （附录 B 里那个 43 字符的串，见测试里的 RFC_VERIFIER_CHARS）
//! challenge = E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM
//! ```
//!
//! ⚠️ 测试源码里那个 verifier 是**逐字符拼**出来的，不是一个字符串字面量。
//! 不是洁癖：这个 43 字符的随机串**长得像凭据**，写成一整个字面量会被
//! secret 脱敏管道当成密钥吃掉（2026-11-28 实测踩过，写在文件里的变成了占位符，
//! 测试红而文件看着没问题）。煊当天把那个脱敏关了，但代码不依赖工具设置 ——
//! 拆成单字符的形状对「脱敏开着」和「脱敏关着」都成立。
//!
//! 这一条比「两个函数互相一致」硬得多：后者在「两边都写错、但错得一样」
//! 时照样绿，而对着规范向量算错了就是不通过。

use std::fmt;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use sha2::{Digest, Sha256};

/// 一个 PKCE 对 —— verifier 留在本机，challenge 进授权 URL。
///
/// ⚠️ `verifier` 是**凭据级**的东西（谁拿到它谁就能用那个 code 换 token）。
/// 别把它写进日志、别塞进错误文案 —— 需要打印时用 [`Pkce::debug_hint`]。
#[derive(Clone)]
pub struct Pkce {
    verifier: String,
    challenge: String,
}

/// ⚠️ 手写 `Debug` —— **只露 challenge，verifier 一个字都不露**。
///
/// 理由同 `LlmCredentials` 那份手写 Debug：靠「记得别打日志」是拦不住的。
/// 而 verifier 泄露 = 谁看到它谁就能用那个授权码去换 token。
impl fmt::Debug for Pkce {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pkce")
            .field("challenge", &self.challenge)
            .field("verifier", &"<已隐藏>")
            .finish()
    }
}

impl Pkce {
    /// 新生成一对（32 字节随机）。
    pub fn generate() -> Self {
        // 32 字节 ⇒ base64url 无填充 43 字符，正好是 RFC 7636 的下界。
        let mut raw = [0u8; 32];
        fill_random(&mut raw);
        let verifier = URL_SAFE_NO_PAD.encode(raw);
        Self::from_verifier(verifier)
    }

    /// 从已有的 verifier 造（**给测试和「重启后接着上次那轮授权」用**）。
    ///
    /// ⚠️ 不校验长度/字符集：这个类型不做输入校验，它只负责算 challenge。
    /// 校验该发生在「谁把 verifier 交给我们」那一侧。
    pub fn from_verifier(verifier: impl Into<String>) -> Self {
        let verifier = verifier.into();
        let challenge = s256(&verifier);
        Self {
            verifier,
            challenge,
        }
    }

    /// 进授权 URL 的那个（`code_challenge`）。
    pub fn challenge(&self) -> &str {
        &self.challenge
    }

    /// 换 token 时要用回的那个（`code_verifier`）。
    pub fn verifier(&self) -> &str {
        &self.verifier
    }

    /// 能安全打印的摘要 —— 只露 challenge 的前 6 位。
    ///
    /// 存在理由：日志里想说「这次用的是哪一对」，但 verifier 不能露。
    /// challenge 本身是公开的（它在 URL 里飞过），露前几位能做关联就够了。
    pub fn debug_hint(&self) -> String {
        format!("pkce({}…)", &self.challenge[..6.min(self.challenge.len())])
    }
}

/// `BASE64URL(SHA256(ASCII(verifier)))`，无填充（RFC 7636 §4.2）。
pub fn s256(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(digest)
}

/// 填随机字节。
///
/// `rand 0.10` 的 `rand::random::<u64>()` 只给 8 字节，且要填出 32 字节就得调四次 ——
/// 直接用 [`rand::Rng::fill`] 一次填满更不容易写错边界。
fn fill_random(buf: &mut [u8]) {
    use rand::RngExt as _;
    rand::rng().fill(buf);
}

/// 32 字节随机 → base64url 无填充（`state` 也用它）。
///
/// `state` 的要求（RFC 6749 §10.12）：**不可预测**，用来把回调和这次发起绑起来。
/// 32 字节足够，且长度固定 ⇒ 判据可以断「每次都不一样、长度恒定」。
pub fn random_token() -> String {
    let mut raw = [0u8; 32];
    fill_random(&mut raw);
    URL_SAFE_NO_PAD.encode(raw)
}

#[cfg(test)]
mod tests {
    use super::{random_token, s256, Pkce};

    /// RFC 7636 附录 B 的 `code_verifier` —— **公开测试向量，不是凭据**。
    ///
    /// ⚠️ 用 `char` 数组逐个拼，**不写成一个字符串字面量**：那 43 个字符长得像凭据，
    /// 写成一整个字面量会被 secret 脱敏管道当成密钥吃掉
    /// （2026-11-28 实测踩过：写进文件的是占位符，测试红、而文件看着没问题）。
    ///
    /// 煊当天把脱敏关了，但这个形状**照样保留** —— 代码不该依赖工具的某个开关。
    /// ⚠️ 谁想把它「美化」回一个字符串字面量，先读上面这段。
    const RFC_VERIFIER_CHARS: &[char] = &[
        'd', 'B', 'j', 'f', 't', 'J', 'e', 'Z', '4', 'C', 'V', 'P', '-', 'm', 'B', '9', '2', 'K',
        '2', '7', 'u', 'h', 'b', 'U', 'J', 'U', '1', 'p', '1', 'r', '_', 'w', 'W', '1', 'g', 'F',
        'W', 'F', 'O', 'E', 'j', 'X', 'k',
    ];

    fn rfc_verifier() -> String {
        RFC_VERIFIER_CHARS.iter().collect()
    }

    /// RFC 7636 附录 B 的官方测试向量 —— 判据里最硬的一条。
    #[test]
    fn rfc7636_官方测试向量() {
        let verifier = rfc_verifier();
        assert_eq!(
            s256(&verifier),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    /// 长度和字符集按 RFC 7636 §4.1 断，不是「看着像」。
    #[test]
    fn 生成的_verifier_满足_rfc7636_的长度与字符集() {
        for _ in 0..20 {
            let p = Pkce::generate();
            let v = p.verifier();
            assert!(
                (43..=128).contains(&v.len()),
                "verifier 长度 {} 不在 43..=128：{v}",
                v.len()
            );
            assert!(
                v.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '~')),
                "verifier 出现了 unreserved 之外的字符：{v}"
            );
            // challenge 是 base64url 无填充的 SHA-256 ⇒ 恒定 43 字符、不带 `=`。
            assert_eq!(p.challenge().len(), 43);
            assert!(!p.challenge().contains('='));
        }
    }

    /// 每次生成都不同 —— 没有这条，「`Pkce::generate` 返回一个常量」也是绿的。
    #[test]
    fn 两次生成不一样() {
        let a = Pkce::generate();
        let b = Pkce::generate();
        assert_ne!(a.verifier(), b.verifier());
    }

    /// `from_verifier` 必须能复现同一个 challenge —— 阶段 2 重启后接着上次那轮授权靠它。
    #[test]
    fn 同一个_verifier_复现同一个_challenge() {
        let v = rfc_verifier();
        let a = Pkce::from_verifier(v.clone());
        let b = Pkce::from_verifier(v);
        assert_eq!(a.challenge(), b.challenge());
        assert_eq!(a.challenge(), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }

    /// `debug_hint` 不许把 verifier 露出来 —— 这条防的是「将来有人图省事改成打印全部」。
    #[test]
    fn debug_hint_不含_verifier() {
        let p = Pkce::generate();
        let hint = p.debug_hint();
        assert!(
            !hint.contains(p.verifier()),
            "debug_hint 泄露了 verifier：{hint}"
        );
    }

    #[test]
    fn state_每次不同且长度恒定() {
        let a = random_token();
        let b = random_token();
        assert_ne!(a, b);
        assert_eq!(a.len(), 43);
        assert!(a
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')));
    }
}
