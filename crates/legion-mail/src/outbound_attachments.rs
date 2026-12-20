//! 出站附件的路径安全边界（#1336 §六⑨）。
//!
//! ## 这道门凭什么存在
//!
//! `fs_tools.rs` 的 `FsScope` 注释自己写着「不是沙箱：绝对路径仍然能出去（刻意的）」。
//! 那是**本地动作** —— 字节进 agent 上下文、留在本机。**出站附件是另一类动作**：
//! 把字节交给外部人，数据离开这台机器。判据不能跟 read 共用一条。
//!
//! ## 顺序是结构性的，不是实现细节
//!
//! ```text
//! 1. canonicalize → 拿真实路径（软链接在这里被拆穿）
//! 2. 判「是否在免检根下」——用 canonicalize 之后的真实路径
//! 3. 都不中 → 走 R1..R6
//! ```
//!
//! 免检根判在黑名单之前，因为 `~/.legion/attachments/` 本身就在 `.legion`（点目录）下，
//! 不先短路就会被 R1 拒掉 —— 那正好是这个功能的唯一合法来源。
//!
//! 免检短路的是 **R1–R4（位置类规则）**，**不短路 R5 目录 / R6 大小**：
//! 免检只解决「这是我们的合法落盘位置」，不是「任意大小、任意类型都放行」。
//!
//! ⚠️ 免检与黑名单必须用**同一把尺**：都建在 canonicalize 之后。
//! 字面在免检根、真实指向 `.ssh` 的软链接，必须拒。

use std::path::{Component, Path, PathBuf};

/// 两条免检根（#1336 §六⑨）：我们自己的附件落盘根 + agent 自己的家。
///
/// 这两条**故意不能配**：配置错误会让「免检」变成万能放行。它们由装配层
/// 从 `Roots::detect()` 现算，调用方传进来。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboundRoots {
    pub attachments: PathBuf,
    pub agent_home: PathBuf,
}

/// 路径判定结果 —— 三种**下一步动作不同**的情形，不能合并成一个 `bool`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathVerdict {
    /// 可以发。带 canonicalize 后的真实路径（调用方读这个，不读字面）。
    Allowed { canonical: PathBuf },
    /// 命中黑名单。`rule` 是规则号（R1..R6），`hint` 说清怎么办。
    Rejected { rule: &'static str, hint: String },
    /// 路径根本不存在 / 读不出真实路径。**不是**安全拒绝 —— 下一步是「检查路径」，
    /// 不是「申请授权」。合并成一个会误导调用方（error-semantics：错误要指向该谁动手）。
    Missing { hint: String },
}

/// 我方出站大小上限：**25 MiB**。写死字面量，别写 `25_000_000`（那是 25 MB）。
/// 对**原始字节**量，不对 base64 / CDN 加密后的体积。
pub const MAX_OUTBOUND_BYTES: u64 = 25 * 1024 * 1024; // 26214400

/// `path` 是否落在 `root` 下。**两者都必须已经 canonicalize**（同一把尺）。
///
/// 关键点：Windows 的 `canonicalize` 会给路径加 `\\?\` 前缀。我们不手搓去前缀
/// （那会引入「同一个文件两个字符串」的错，#912 那次 `FsScope::resolve` 分叉就是这么来的），
/// 而是把**免检根也 canonicalize** —— 两边都带前缀，`starts_with` 自然匹配。
///
/// 用 `Path::starts_with`（按 Component 比，不是字符串包含），避免
/// `C:\home2` 被 `C:\home` 误命中。
fn is_under(path: &Path, root: &Path) -> bool {
    path.starts_with(root)
}

/// 把装配层传来的根也 canonicalize，跟待测路径用同一把尺。
/// 根不存在（装配异常）时退回原样 —— 那样最多是免检失效（更保守），不 fail-open。
fn canonical_root(root: &Path) -> PathBuf {
    std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf())
}

/// 查一个路径分量是否命中点目录（R1）：以 `.` 开头，且不是 `.` / `..`。
///
/// `.` / `..` 在 canonicalize 之后不会出现，但保险起见不当成点目录。
fn is_dot_component(c: &Component<'_>) -> bool {
    match c {
        Component::Normal(s) => {
            let t = s.to_string_lossy();
            t.starts_with('.') && t != "." && t != ".."
        }
        _ => false,
    }
}

fn component_eq_ignore_ascii(c: &Component<'_>, names: &[&str]) -> bool {
    match c {
        Component::Normal(s) => {
            let t = s.to_string_lossy();
            names.iter().any(|n| t.eq_ignore_ascii_case(n))
        }
        _ => false,
    }
}

/// 出站附件路径守卫。
///
/// `path` 是调用方（邮局层）从库里 blob_path 拼出的绝对路径；`size` 是**原始字节数**。
/// 返回 [`PathVerdict`]：Allowed 带真实路径，Rejected 带规则号，Missing 带路径问题。
pub fn guard_outbound_path(path: &Path, roots: &OutboundRoots, size: u64) -> PathVerdict {
    // ① canonicalize —— 软链接在这里被拆穿。失败当 Missing（不是安全拒绝）。
    let canonical = match std::fs::canonicalize(path) {
        Ok(p) => p,
        Err(e) => {
            return PathVerdict::Missing {
                hint: format!("路径不存在或读不出真实路径（{}）：{}", path.display(), e),
            }
        }
    };

    // ② 免检根，判在黑名单之前（否则 attachments 根因 .legion 被 R1 拒）。
    //    根也 canonicalize —— 跟待测路径同一把尺（都带 \\?\ 前缀或都不带）。
    //    只短路位置类 R1–R4；R5（目录）/ R6（大小）下面照判。
    let att_root = canonical_root(&roots.attachments);
    let home_root = canonical_root(&roots.agent_home);
    let exempt = is_under(&canonical, &att_root) || is_under(&canonical, &home_root);

    if !exempt {
        // ③ 黑名单 —— 按 canonical 之后的分量判，不是字符串包含。
        //    Windows 的 \\?\ 前缀是 Prefix 分量，不影响后面的 Normal 分量判定。
        let comps: Vec<Component<'_>> = canonical.components().collect();

        // R4 盘符根 / 家目录根本身。
        // Windows canonicalize 出 `\\?\C:\` ⇒ [Prefix(C:), RootDir]（2 个）；
        // Unix `/` ⇒ [RootDir]（1 个）。两种都算「根」。
        let is_fs_root = comps.len() == 1
            || (comps.len() == 2
                && matches!(comps.first(), Some(Component::Prefix(_)))
                && matches!(comps.get(1), Some(Component::RootDir)));
        if is_fs_root {
            return PathVerdict::Rejected {
                rule: "R4",
                hint: "这是一个根目录，不是文件；要发目录得先打包（本功能不做隐式打包）".into(),
            };
        }
        if canonical == home_root {
            return PathVerdict::Rejected {
                rule: "R4",
                hint: "家目录根本身不发；请指定具体文件".into(),
            };
        }

        // R1 点目录（那 114 个凭据目录一条规则全覆盖）
        if comps.iter().any(is_dot_component) {
            return PathVerdict::Rejected {
                rule: "R1",
                hint: "路径里有以 . 开头的目录（可能是凭据目录）—— 发它需要用户显式授权".into(),
            };
        }
        // R2 AppData（它不是点目录，按名字列最容易漏）
        if comps
            .iter()
            .any(|c| component_eq_ignore_ascii(c, &["AppData", "Application Data"]))
        {
            return PathVerdict::Rejected {
                rule: "R2",
                hint: "AppData 下全是 token / 配置 —— 发它需要用户显式授权".into(),
            };
        }
        // R3 系统目录
        if comps.iter().any(|c| {
            component_eq_ignore_ascii(
                c,
                &[
                    "Windows",
                    "Program Files",
                    "Program Files (x86)",
                    "ProgramData",
                ],
            )
        }) {
            return PathVerdict::Rejected {
                rule: "R3",
                hint: "系统目录里没有正当的可发文件 —— 发它需要用户显式授权".into(),
            };
        }
    }

    // R5 目录（canonicalize 成功但目标是目录）—— 免检也不豁免
    if canonical.is_dir() {
        return PathVerdict::Rejected {
            rule: "R5",
            hint: "这是一个目录；要发得先打包（本功能不做隐式打包）".into(),
        };
    }

    // R6 大小（原始字节）—— 免检也不豁免
    if size > MAX_OUTBOUND_BYTES {
        return PathVerdict::Rejected {
            rule: "R6",
            hint: format!(
                "文件 {size} 字节，超过出站上限 {MAX_OUTBOUND_BYTES} 字节（25 MiB）—— 换个更小的文件"
            ),
        };
    }

    PathVerdict::Allowed { canonical }
}

// ══════════════════════════════════════════════════════════════
// send_msg 的附件入口（#1336 阶段 F）
// ══════════════════════════════════════════════════════════════

/// 一条**已就绪、可以落库**的出站附件（#1336 阶段 F）。
///
/// `blob_path` 是**相对附件根**的路径（`/` 分隔）—— 直接写进 `mail_attachment.blob_path`
/// （§七.5：库里存相对根，读时拼根）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedAttachment {
    pub blob_path: String,
    /// 原始字节数（写 `size_bytes`）
    pub size: u64,
    /// 这次准备**新造**了盘上的一个文件吗 —— `true` ⇒ 调用方（`send_msg`）失败时要删它。
    ///
    /// ⚠️ 引用来的（`false`）**不能删**：那份文件是别人的（入站 blob / 另一封信），
    /// 删了就是「库里有、盘上没有」（§五.4）。
    pub created_new_file: bool,
}

/// [`prepare_outbound_attachment`] 的三种失败。**分开** —— 下一步动作不同
/// （[`PathVerdict`] 同一条判据）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrepareError {
    /// 守卫命中黑名单（带规则号 R1..R6）
    Rejected { rule: &'static str, hint: String },
    /// 路径不存在 / 读不出属性 —— **不是**安全拒绝
    Missing { hint: String },
    /// 读 / 写盘失败
    Io { detail: String },
}

impl std::fmt::Display for PrepareError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PrepareError::Rejected { rule, hint } => {
                write!(f, "命中出站安全规则 {rule} —— {hint}")
            }
            PrepareError::Missing { hint } => {
                write!(f, "路径不存在或读不出来（不是安全拒绝）：{hint}")
            }
            PrepareError::Io { detail } => write!(f, "读写附件失败：{detail}"),
        }
    }
}

impl std::error::Error for PrepareError {}

/// `send_msg` 的一条附件：**守卫 → 落库形态**（#1336 阶段 F）。
///
/// 两条路径：
/// - 已在附件根下 ⇒ **引用**，不拷贝（§六⑪ 转发 = 引用）。`created_new_file = false`
/// - 否则（agent 家 / 别处）⇒ 拷进附件根（`legion-mail-*`，§六⑥），新 blob
///
/// ⚠️ 守卫跟出站循环那条是**同一份实现**（[`guard_outbound_path`]）—— 不能一处收一处放。
pub fn prepare_outbound_attachment(
    path: &Path,
    roots: &OutboundRoots,
) -> Result<PreparedAttachment, PrepareError> {
    // ① 大小：守卫要 size 参数 ⇒ 先 stat；stat 失败是 Missing（不是安全拒绝）
    let size = match std::fs::metadata(path) {
        Ok(m) => m.len(),
        Err(e) => {
            return Err(PrepareError::Missing {
                hint: format!("路径不存在或读不出属性（{}）：{e}", path.display()),
            })
        }
    };

    // ② 守卫（§六⑨）
    let canonical = match guard_outbound_path(path, roots, size) {
        PathVerdict::Allowed { canonical } => canonical,
        PathVerdict::Rejected { rule, hint } => return Err(PrepareError::Rejected { rule, hint }),
        PathVerdict::Missing { hint } => return Err(PrepareError::Missing { hint }),
    };

    // ③ 已在附件根下 ⇒ 引用（§六⑪）
    if let Some(blob_path) = relative_blob_path(&canonical, &roots.attachments) {
        return Ok(PreparedAttachment {
            blob_path,
            size,
            created_new_file: false,
        });
    }

    // ④ 其余 ⇒ 拷进附件根。`blob_path` 的语义是「相对附件根的路径」——
    //    指向根外面的路径落进去就成了「库里写着、读时拼根拼不出」。
    let bytes = std::fs::read(&canonical).map_err(|e| PrepareError::Io {
        detail: format!("读 {} 失败：{e}", canonical.display()),
    })?;
    let ext = canonical
        .file_name()
        .and_then(|n| legion_core::attachment_store::safe_ext_from_filename(&n.to_string_lossy()));
    let blob_path =
        legion_core::attachment_store::save_mail_blob(&roots.attachments, &bytes, ext.as_deref())
            .map_err(|e| PrepareError::Io {
            detail: format!("写进附件根失败：{e}"),
        })?;
    Ok(PreparedAttachment {
        blob_path,
        size: bytes.len() as u64,
        created_new_file: true,
    })
}

/// `canonical` 在附件根下的相对路径（`/` 分隔）；不在根下 ⇒ `None`。
///
/// ⚠️ 根也 canonicalize —— 跟 [`guard_outbound_path`] 同一把尺（两边都带 `\\?\` 前缀）。
fn relative_blob_path(canonical: &Path, attachments_root: &Path) -> Option<String> {
    let root = canonical_root(attachments_root);
    let rel = canonical.strip_prefix(&root).ok()?;
    let parts: Vec<String> = rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    if parts.is_empty() {
        return None;
    }
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn tmp_root(tag: &str) -> PathBuf {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("lg-out-guard-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    fn roots(att: &Path, home: &Path) -> OutboundRoots {
        OutboundRoots {
            attachments: att.to_path_buf(),
            agent_home: home.to_path_buf(),
        }
    }

    #[test]
    fn attachment_under_exempt_root_is_allowed_even_with_dot_component() {
        let base = tmp_root("att");
        let att = base.join(".legion").join("attachments");
        fs::create_dir_all(&att).unwrap();
        let f = att.join("legion-mail-x.jpg");
        fs::write(&f, b"jpeg").unwrap();
        let r = roots(&att, &base.join("workspace"));
        assert_eq!(
            guard_outbound_path(&f, &r, 4),
            PathVerdict::Allowed {
                canonical: fs::canonicalize(&f).unwrap()
            }
        );
    }

    #[test]
    fn agent_home_file_without_dot_component_is_allowed() {
        let base = tmp_root("home");
        let home = base.join("workspace").join("xiaoyue");
        fs::create_dir_all(&home).unwrap();
        let f = home.join("report.txt");
        fs::write(&f, b"hello").unwrap();
        let r = roots(&base.join(".legion").join("attachments"), &home);
        assert!(matches!(
            guard_outbound_path(&f, &r, 5),
            PathVerdict::Allowed { .. }
        ));
    }

    #[cfg(unix)]
    #[test]
    fn dot_directory_component_is_rejected_r1() {
        let base = tmp_root("dot");
        let home = base.join("workspace").join("xiaoyue");
        // .ssh 在**用户根**、不在免检根 workspace/<id> 下（真实布局就是这样）。
        let ssh = base.join(".ssh");
        fs::create_dir_all(&ssh).unwrap();
        let f = ssh.join("id_rsa");
        fs::write(&f, b"secret").unwrap();
        let r = roots(&base.join("attachments"), &home);
        assert_eq!(guard_outbound_path(&f, &r, 6).rule_label(), Some("R1"));
    }

    #[cfg(windows)]
    #[test]
    fn appdata_is_rejected_r2_even_though_not_a_dot_dir() {
        let base = tmp_root("appdata");
        let home = base.join("workspace").join("xiaoyue");
        // AppData 在**用户根**、不在免检根下（真实布局）。
        let appdata = base.join("AppData").join("Roaming");
        fs::create_dir_all(&appdata).unwrap();
        let f = appdata.join("token.json");
        fs::write(&f, b"tok").unwrap();
        let r = roots(&base.join("attachments"), &home);
        assert_eq!(guard_outbound_path(&f, &r, 3).rule_label(), Some("R2"));
    }

    #[cfg(windows)]
    #[test]
    fn symlink_that_looks_exempt_but_points_to_dot_dir_is_rejected_r1() {
        // 字面在 attachments 根下，真实指向 .ssh —— canonicalize 之后判，必须拒。
        let base = tmp_root("link");
        let att = base.join(".legion").join("attachments");
        fs::create_dir_all(&att).unwrap();
        let home = base.join("workspace").join("xiaoyue");
        // 真实目标在用户根的 .ssh（免检根之外）—— 软链接字面躺在免检根里，
        // canonicalize 必须把它拆穿，否则就是「字面在免检、真实在凭据目录」的洞。
        let ssh = base.join(".ssh");
        fs::create_dir_all(&ssh).unwrap();
        let secret = ssh.join("id_rsa");
        fs::write(&secret, b"secret").unwrap();
        let link = att.join("innocent.jpg");
        std::os::windows::fs::symlink_file(&secret, &link).unwrap();
        let r = roots(&att, &home);
        assert_eq!(guard_outbound_path(&link, &r, 6).rule_label(), Some("R1"));
    }

    #[test]
    fn directory_is_rejected_r5_even_under_exempt_root() {
        let base = tmp_root("dir");
        let att = base.join(".legion").join("attachments");
        let d = att.join("subdir");
        fs::create_dir_all(&d).unwrap();
        let r = roots(&att, &base.join("workspace"));
        assert_eq!(guard_outbound_path(&d, &r, 0).rule_label(), Some("R5"));
    }

    #[test]
    fn over_25_mib_is_rejected_r6_even_under_exempt_root() {
        let base = tmp_root("big");
        let att = base.join(".legion").join("attachments");
        fs::create_dir_all(&att).unwrap();
        let f = att.join("big.bin");
        fs::write(&f, b"x").unwrap();
        let r = roots(&att, &base.join("workspace"));
        // ⚠️ 用**字面量** 26214400，不引用 MAX_OUTBOUND_BYTES ——
        //    否则把常量改大时用例的 size 跟着涨，永远相等 ⇒ 变异打不红（同源假绿）。
        assert_eq!(
            guard_outbound_path(&f, &r, 26_214_401).rule_label(), // 25 MiB + 1
            Some("R6")
        );
        // 边界内允许（恰好 25 MiB 整）
        assert!(matches!(
            guard_outbound_path(&f, &r, 26_214_400),
            PathVerdict::Allowed { .. }
        ));
    }

    #[test]
    fn missing_path_is_missing_not_rejected() {
        let base = tmp_root("miss");
        let r = roots(&base.join("attachments"), &base.join("home"));
        let v = guard_outbound_path(&base.join("does-not-exist.bin"), &r, 0);
        assert!(matches!(v, PathVerdict::Missing { .. }), "实际：{v:?}");
    }

    // ────────── prepare_outbound_attachment（#1336 阶段 F） ──────────

    #[test]
    fn prepare_copies_agent_home_file_into_attachments_root_and_marks_it_new() {
        let base = tmp_root("prep-copy");
        let att = base.join(".legion").join("attachments");
        let home = base.join("workspace").join("xiaoyue");
        fs::create_dir_all(&att).unwrap();
        fs::create_dir_all(&home).unwrap();
        let f = home.join("report.pdf");
        fs::write(&f, b"%PDF-1.4 payload").unwrap();
        let r = roots(&att, &home);

        let p = prepare_outbound_attachment(&f, &r).expect("workspace 里的文件该放过");
        assert!(p.created_new_file, "workspace 文件要拷进附件根，不是引用");
        assert_eq!(p.size, 16);
        assert!(
            p.blob_path.ends_with(".pdf"),
            "后缀该跟源文件走：{}",
            p.blob_path
        );
        assert!(
            !p.blob_path.contains('\\'),
            "blob_path 用 / 分隔：{}",
            p.blob_path
        );
        let on_disk = att.join(&p.blob_path);
        assert_eq!(
            fs::read(&on_disk).unwrap(),
            b"%PDF-1.4 payload",
            "盘上的字节要跟源文件逐字节相等"
        );
    }

    #[test]
    fn prepare_references_file_already_under_attachments_root_without_copying() {
        let base = tmp_root("prep-ref");
        let att = base.join(".legion").join("attachments");
        let day = att.join("2026-12-20");
        fs::create_dir_all(&day).unwrap();
        let home = base.join("workspace").join("xiaoyue");
        let f = day.join("legion-mail-1-0.jpg");
        fs::write(&f, b"jpegbytes").unwrap();
        let r = roots(&att, &home);

        let before = fs::read_dir(&day).unwrap().count();
        let p = prepare_outbound_attachment(&f, &r).expect("附件根下的文件该放过");
        assert!(!p.created_new_file, "已在附件根下 ⇒ 引用，不拷贝（§六⑪）");
        assert_eq!(p.blob_path, "2026-12-20/legion-mail-1-0.jpg");
        assert_eq!(p.size, 9);
        assert_eq!(
            fs::read_dir(&day).unwrap().count(),
            before,
            "引用不该在盘上多出文件"
        );
    }

    #[test]
    fn prepare_rejects_dot_dir_with_r1() {
        let base = tmp_root("prep-dot");
        let home = base.join("workspace").join("xiaoyue");
        fs::create_dir_all(&home).unwrap();
        let ssh = base.join(".ssh");
        fs::create_dir_all(&ssh).unwrap();
        let f = ssh.join("id_rsa");
        fs::write(&f, b"secret").unwrap();
        let r = roots(&base.join("attachments"), &home);
        match prepare_outbound_attachment(&f, &r) {
            Err(PrepareError::Rejected { rule, .. }) => assert_eq!(rule, "R1"),
            other => panic!("点目录该被 R1 拒：{other:?}"),
        }
    }

    #[test]
    fn prepare_reports_missing_separately_from_rejected() {
        let base = tmp_root("prep-miss");
        let r = roots(&base.join("attachments"), &base.join("workspace"));
        let v = prepare_outbound_attachment(&base.join("nope.bin"), &r);
        assert!(
            matches!(v, Err(PrepareError::Missing { .. })),
            "不存在的路径是 Missing，不是 Rejected：{v:?}"
        );
    }

    #[test]
    fn prepare_rejects_directory_r5_and_oversize_r6() {
        let base = tmp_root("prep-r5r6");
        let att = base.join(".legion").join("attachments");
        let home = base.join("workspace").join("xiaoyue");
        fs::create_dir_all(&att).unwrap();
        fs::create_dir_all(&home).unwrap();
        let r = roots(&att, &home);

        let d = home.join("subdir");
        fs::create_dir_all(&d).unwrap();
        match prepare_outbound_attachment(&d, &r) {
            Err(PrepareError::Rejected { rule, .. }) => assert_eq!(rule, "R5"),
            other => panic!("目录该被 R5 拒：{other:?}"),
        }

        // ⚠️ 用**字面量** 26214401 造（25 MiB + 1），不引用 MAX_OUTBOUND_BYTES ——
        //    同源会把变异吃掉（E 阶段 MUT-B 假绿那个教训）。
        let big = home.join("big.bin");
        let fh = fs::File::create(&big).unwrap();
        fh.set_len(26_214_401).unwrap();
        drop(fh);
        match prepare_outbound_attachment(&big, &r) {
            Err(PrepareError::Rejected { rule, .. }) => assert_eq!(rule, "R6"),
            other => panic!("超 25 MiB 该被 R6 拒：{other:?}"),
        }
    }

    impl PathVerdict {
        fn rule_label(&self) -> Option<&'static str> {
            match self {
                PathVerdict::Rejected { rule, .. } => Some(rule),
                _ => None,
            }
        }
    }
}
