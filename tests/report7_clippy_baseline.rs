//! 第七份报告 clippy 基线的文本一致性。
//!
//! 只查《开发指南.md》写没写当前基线，**不扫描 clippy 输出**：告警行号与顺序随工具链
//! 变化，拿日志当判据只会制造不稳定测试。

use std::path::Path;

fn dev_guide() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("docs")
        .join("开发指南.md");
    std::fs::read_to_string(&path).expect("开发指南.md 应可读")
}

#[test]
fn dev_guide_records_current_doc_list_baseline() {
    let text = dev_guide();
    assert!(
        text.contains("350"),
        "开发指南应记录当前基线数量（350 条 doc list item without indentation）"
    );
    assert!(
        text.contains("doc list item without indentation"),
        "开发指南应写明基线告警的类型"
    );
}

/// 数字只是快照，真正要守的是口径：判据 = 改动文件零新告警，不是总数封顶。
///
/// 只查「350」会让文档退化成「总数不超过 350 就行」——那样删几个历史文件的告警
/// 就能给新文件的告警腾额度。基线还必须可复现：工具链版本 + 采集命令缺一不可。
#[test]
fn dev_guide_defines_criterion_as_zero_new_warnings_not_a_total_cap() {
    let text = dev_guide();
    for fact in ["零新告警", "不是「总数不超过"] {
        assert!(
            text.contains(fact),
            "开发指南缺少判据表述「{fact}」——判据必须是改动文件零新告警，不是总数封顶"
        );
    }
    assert!(
        text.contains("clippy 0.1."),
        "开发指南必须写明基线的工具链（clippy 版本），否则数字无法复现"
    );
    assert!(
        text.contains("cargo clippy --release --tests --locked"),
        "开发指南必须写明基线的采集命令（基线来源）"
    );
    assert!(
        text.contains("实测"),
        "开发指南必须标明基线是实测快照，而不是估算数字"
    );
}

#[test]
fn dev_guide_requires_zero_warnings_for_new_files() {
    let text = dev_guide();
    assert!(
        text.contains("零告警"),
        "开发指南应强调新增/改动的文件必须零告警"
    );
    assert!(
        text.contains("gpu_sprite.rs"),
        "开发指南应点名本轮核查过的新文件，避免基线被当成新文件的豁免"
    );
}
