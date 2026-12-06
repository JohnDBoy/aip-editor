use std::path::Path;

use aip_editor::aip::{AiAction, AiCondition, AipFile, AipTemplateKind, IssueSeverity};
use aip_editor::data::GameData;

fn find_data_root() -> Option<std::path::PathBuf> {
    if let Ok(dir) = std::env::var("ROSE_DATA_DIR") {
        let p = std::path::PathBuf::from(dir);
        if p.join("3DDATA/AI").is_dir() {
            return Some(p);
        }
    }
    let fallback = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    if fallback.join("3DDATA/AI").is_dir() {
        return Some(fallback);
    }
    None
}

fn check_all_aips_in(ai_dir: &Path) {
    assert!(ai_dir.is_dir(), "missing AI dir: {}", ai_dir.display());
    let mut count = 0usize;
    let mut stack = vec![ai_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let p = entry.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else if p
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("aip"))
            {
                let original = std::fs::read(&p).unwrap();
                let parsed = AipFile::parse(&original)
                    .unwrap_or_else(|e| panic!("failed to parse {}: {e:#}", p.display()));
                let rebuilt = parsed
                    .to_bytes()
                    .unwrap_or_else(|e| panic!("failed to serialize {}: {e:#}", p.display()));
                assert_eq!(
                    original,
                    rebuilt,
                    "byte-for-byte mismatch on {}",
                    p.display()
                );
                count += 1;
            }
        }
    }
    assert!(count > 400, "expected >400 .aip files, found {count}");
}

#[test]
fn roundtrip_all_repo_aip_files() {
    let Some(root) = find_data_root() else {
        eprintln!("Skipping roundtrip_all_repo_aip_files (set ROSE_DATA_DIR to run)");
        return;
    };
    check_all_aips_in(&root.join("3DDATA/AI"));
}

#[test]
fn npc_1104_and_1001_decode_and_warn_on_narrow_clock() {
    let Some(root) = find_data_root() else {
        eprintln!("Skipping npc_1104_and_1001_decode_and_warn_on_narrow_clock (set ROSE_DATA_DIR to run)");
        return;
    };
    for (name, npc_id) in [("NPC_1104.aip", 1104), ("NPC_1001.aip", 1001)] {
        let bytes = std::fs::read(root.join("3DDATA/AI").join(name)).unwrap();
        let aip = AipFile::parse(&bytes).unwrap();
        let ev0 = &aip.patterns[1].events[0];
        assert!(ev0
            .conditions
            .iter()
            .any(|c| matches!(c, AiCondition::RealClockDate { .. })));
        assert!(ev0
            .conditions
            .iter()
            .any(|c| matches!(c, AiCondition::SelectNpc { npc_id: id } if *id == npc_id)));
        assert!(ev0
            .actions
            .iter()
            .any(|a| matches!(a, AiAction::SetNpcVar { .. })));

        let issues = aip.validate();
        assert!(
            issues
                .iter()
                .any(|i| i.severity == IssueSeverity::Warning && i.message.contains("Narrow")),
            "expected narrow clock warning on {name}, got: {issues:?}"
        );
    }
}

#[test]
fn templates_roundtrip_and_validate_cleanly() {
    for &kind in &AipTemplateKind::ALL {
        let aip = kind.build(1104);
        let bytes = aip.to_bytes().unwrap();
        let reparsed = AipFile::parse(&bytes).unwrap();
        assert_eq!(aip, reparsed);
        let issues = reparsed.validate();
        assert!(
            issues.is_empty(),
            "template {:?} produced validation issues: {issues:?}",
            kind
        );
    }
}

#[test]
fn loads_game_data_catalog() {
    let Some(root) = find_data_root() else {
        eprintln!("Skipping loads_game_data_catalog (set ROSE_DATA_DIR to run)");
        return;
    };
    let gd = GameData::load(&root).unwrap();
    assert!(gd.npc_name(1104).is_some(), "missing NPC 1104");
    assert!(gd.npc_name(1001).is_some(), "missing NPC 1001");
    assert!(!gd.skills.is_empty(), "expected skills loaded");
    assert!(!gd.ai_strings.is_empty(), "expected AI_S.stb loaded");
    assert!(
        gd.catalog
            .iter()
            .any(|c| c.label.eq_ignore_ascii_case("NPC_1104.aip") && c.file_ai_rows.contains(&226)),
        "expected NPC_1104.aip linked to FILE_AI row 226"
    );
}
