//! `x-ides-agent` 在**当前这个 ides-core rev** 上真的打得进去。
//!
//! # 为什么这条测试要在 legion 侧
//!
//! ides-core#49 的交付面是「下游写一行 `with_agent_tag` 就能打标」。
//! 但 legion 到 ides-core 是 **pin 死 rev 的 git 依赖**，升级时那个 rev 换了，
//! 「还能打标」这件事就没人验过 —— 而它坏掉是**完全静默**的：
//! 请求照样成功，只是网关后台里所有 agent 合成一条。
//!
//! ⇒ 这里不测 ides-core 的实现（它自己测了报文层），测的是
//!   **legion 打标的那个写法在当前依赖版本上还成立**。
//!
//! # ⚠️ 它守不住什么（说清楚，别当它守住了）
//!
//! 它**不**证明 `host.rs::build_llm` 真的调了 `with_agent_tag` ——
//! 那需要真起一个上游、真走一遍 `CredentialSource`，成本远高于收益。
//! 调用点靠 review + 实机看网关后台（`legion/<agent>` 那个节点）。
//!
//! 它也**不**证明 `llm_router` 把它们转发了 —— 那个在
//! `legion-core/tests/llm_router.rs::forwards_x_ides_agent_header_upstream`。

/// legion 打的 tag 形状：`legion/<逻辑名>`。
///
/// ⚠️ 这里刻意**不**从 `host.rs` 里 import 那个拼法 —— 那条路是私有的，
/// 为了测试而把它 pub 出来等于让测试反过来改产品代码的形状。
/// 两边各自写一次是**故意的**：哪边改了，这条就会红，逼人去看另一边。
const TAG: &str = "legion/er";

#[test]
fn agent_tag_reaches_the_client_config() {
    let client = ides_llm_chat::ChatClient::with_endpoint(
        "k",
        "http://127.0.0.1:1/v1",
        ides_llm_chat::ChatConfig::new("m").with_agent_tag(TAG),
    )
    .expect("with_endpoint 不该失败 —— 这是下游的标准写法");

    let headers = client.headers_for_debug();

    // ⚠️ 先证明探针活着：headers 本身非空（否则下面失败分不清
    //    「没打标」和「读不到 headers」）。
    assert!(
        !headers.is_empty(),
        "读不到任何 header —— 这条测试失去判据（headers_for_debug 的语义变了？）"
    );

    let found = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(ides_llm_chat::AGENT_HEADER));
    let Some((_, v)) = found else {
        panic!(
            "`{}` 不在 client 的 header 里 —— legion 打标失效了（ides-core 升级后 API 变了？）。\
             现有 header：{headers:?}",
            ides_llm_chat::AGENT_HEADER
        );
    };
    assert_eq!(v, TAG, "agent 标识被改写了");
}

/// ⚠️ 负向：**不设** `agent_tag` 时不能凭空出现那个 header。
///
/// 凭空出现意味着「所有 agent 都会被标成同一个东西」——
/// 那比不标更坏：网关上看着有归属，其实全是错的。
#[test]
fn no_tag_no_header() {
    let client = ides_llm_chat::ChatClient::with_endpoint(
        "k",
        "http://127.0.0.1:1/v1",
        ides_llm_chat::ChatConfig::new("m"),
    )
    .expect("with_endpoint 不该失败");

    let headers = client.headers_for_debug();
    assert!(!headers.is_empty(), "读不到任何 header —— 这条测试失去判据");
    assert!(
        !headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case(ides_llm_chat::AGENT_HEADER)),
        "没设 agent_tag 却出现了 `{}`。现有 header：{headers:?}",
        ides_llm_chat::AGENT_HEADER
    );
}

/// ⚠️ 中文 agent 标识必须在**构造期**就被拒 —— 不能发出去变乱码。
///
/// legion 侧会先筛一遍（`agent_tag_sendable`），但那是我们的判断；
/// 这条钉的是「就算筛漏了，ides-core 也会拦」。
/// 两边都拦是**故意的**：漏一边都不该发到网上。
#[test]
fn chinese_tag_is_rejected_at_construction() {
    let out = ides_llm_chat::ChatClient::with_endpoint(
        "k",
        "http://127.0.0.1:1/v1",
        ides_llm_chat::ChatConfig::new("m").with_agent_tag("legion/阿德"),
    );
    assert!(
        out.is_err(),
        "中文 agent 标识被接受了 —— 发出去会是乱码，且客户端毫无异常"
    );
}
