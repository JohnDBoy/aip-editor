//! Game-data lookups and `FILE_AI.STB` registration for the `.AIP` editor.
//!
//! Reads from an extracted game data root (folder containing `3DDATA/`),
//! matching `src/common/include/rose/io/stb.h` and `src/common/shared/cai_file.cpp`.

use std::collections::HashMap;
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use byteorder::{LittleEndian, ReadBytesExt};
use roselib::files::STB;
use roselib::io::RoseFile;

// C++ column indices (`src/common/include/rose/io/stb.h`) -> roselib uses col + 1.
const NPC_COL_NAME: usize = 0;
const NPC_COL_LEVEL: usize = 7;
const NPC_COL_AI_TYPE: usize = 16;
const NPC_COL_TYPE: usize = 27;
const NPC_TYPE_TOWN_NPC: i32 = 999;

const SKILL_COL_NAME: usize = 0;
const SKILL_COL_TYPE: usize = 5;

#[derive(Debug, Clone)]
pub struct NpcEntry {
    pub id: i32,
    pub name: String,
    pub level: i32,
    pub ai_row: i32,
    pub is_town_npc: bool,
}

#[derive(Debug, Clone)]
pub struct SkillEntry {
    pub id: i32,
    pub name: String,
    pub skill_type: i32,
}

#[derive(Debug, Clone)]
pub struct ItemEntry {
    pub packed_id: i32, // type * 1000 + id (legacy packing used by AIACT17 / AIACT34)
    pub category_name: &'static str,
    pub item_type: i32,
    pub item_id: i32,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct AiCatalogEntry {
    /// Filename / path relative to `3DDATA/AI/` (display label, e.g. `NPC_1104.aip`).
    pub label: String,
    /// Full path on disk.
    pub full_path: PathBuf,
    /// Row index(es) in `FILE_AI.STB` pointing at this file.
    pub file_ai_rows: Vec<usize>,
    /// NPCs/monsters in `LIST_NPC.STB` whose AI row points here.
    pub used_by_npcs: Vec<NpcEntry>,
}

pub struct GameData {
    pub root: PathBuf,
    pub data_3d_dir: PathBuf,
    pub ai_dir: PathBuf,
    pub npcs: Vec<NpcEntry>,
    pub npc_by_id: HashMap<i32, NpcEntry>,
    pub skills: Vec<SkillEntry>,
    pub skill_by_id: HashMap<i32, SkillEntry>,
    /// 0-based `AI_s.STB` rows (English col 1, fallback col 0).
    pub ai_strings: Vec<String>,
    pub items: Vec<ItemEntry>,
    pub item_by_packed: HashMap<i32, ItemEntry>,
    pub file_ai_rows: Vec<String>,
    pub catalog: Vec<AiCatalogEntry>,
}

impl GameData {
    pub fn load(root: &Path) -> Result<Self> {
        let data_3d_dir = resolve_3ddata_dir(root)?;
        let stb_dir = find_ci(&data_3d_dir, "STB")
            .ok_or_else(|| anyhow!("missing STB folder under {}", data_3d_dir.display()))?;
        let ai_dir = find_ci(&data_3d_dir, "AI")
            .ok_or_else(|| anyhow!("missing AI folder under {}", data_3d_dir.display()))?;

        let npcs = load_npcs(&stb_dir).unwrap_or_default();
        let npc_by_id: HashMap<i32, NpcEntry> = npcs.iter().map(|n| (n.id, n.clone())).collect();

        let skills = load_skills(&stb_dir).unwrap_or_default();
        let skill_by_id: HashMap<i32, SkillEntry> =
            skills.iter().map(|s| (s.id, s.clone())).collect();

        let ai_strings = load_ai_strings(&ai_dir).unwrap_or_default();
        let items = load_items(&stb_dir);
        let item_by_packed: HashMap<i32, ItemEntry> =
            items.iter().map(|i| (i.packed_id, i.clone())).collect();

        let file_ai_rows = load_file_ai_rows(&stb_dir).unwrap_or_default();
        let catalog = build_catalog(&ai_dir, &file_ai_rows, &npcs);

        Ok(Self {
            root: root.to_path_buf(),
            data_3d_dir,
            ai_dir,
            npcs,
            npc_by_id,
            skills,
            skill_by_id,
            ai_strings,
            items,
            item_by_packed,
            file_ai_rows,
            catalog,
        })
    }

    pub fn refresh_catalog(&mut self) -> Result<()> {
        let stb_dir = find_ci(&self.data_3d_dir, "STB")
            .ok_or_else(|| anyhow!("missing STB folder under {}", self.data_3d_dir.display()))?;
        self.file_ai_rows = load_file_ai_rows(&stb_dir).unwrap_or_default();
        self.catalog = build_catalog(&self.ai_dir, &self.file_ai_rows, &self.npcs);
        Ok(())
    }

    pub fn npc_name(&self, id: i32) -> Option<String> {
        self.npc_by_id.get(&id).map(|n| n.name.clone())
    }

    pub fn skill_name(&self, id: i32) -> Option<String> {
        self.skill_by_id.get(&id).map(|s| s.name.clone())
    }

    /// Look up the string `AIACT_02` / `AIACT_28` will actually load in `CAI_EVENT::Load`,
    /// which indexes `AI_s.STB` at `iStrID - 1` (`cai_file.cpp:212, 315`).
    pub fn ai_string_for_id(&self, str_id: i32) -> Option<String> {
        if str_id <= 0 {
            return None;
        }
        self.ai_strings
            .get((str_id - 1) as usize)
            .filter(|s| !s.is_empty())
            .cloned()
    }

    pub fn item_label(&self, packed_id: i32) -> Option<String> {
        self.item_by_packed
            .get(&packed_id)
            .map(|it| format!("{} ({}:{:03})", it.name, it.item_type, it.item_id))
    }

    /// Register `3DDATA\AI\<filename>` in `FILE_AI.STB` if not already present,
    /// returning the row index.
    pub fn ensure_registered_in_file_ai(&mut self, filename: &str) -> Result<usize> {
        let stb_dir = find_ci(&self.data_3d_dir, "STB")
            .ok_or_else(|| anyhow!("missing STB folder under {}", self.data_3d_dir.display()))?;
        let path = find_ci(&stb_dir, "FILE_AI.STB")
            .ok_or_else(|| anyhow!("FILE_AI.STB not found in {}", stb_dir.display()))?;

        let target_rel = format!("3DDATA\\AI\\{filename}");
        let target_norm = normalize_ai_rel(&target_rel);

        let mut stb =
            STB::from_path(&path).map_err(|e| anyhow!("reading FILE_AI.STB: {e}"))?;
        for (idx, row) in stb.data.iter().enumerate() {
            if let Some(cell) = row.get(1) {
                if normalize_ai_rel(cell) == target_norm {
                    return Ok(idx);
                }
            }
        }

        let new_idx = stb.data.len();
        stb.data.push(vec![String::new(), target_rel]);
        stb.write_to_path(&path)
            .map_err(|e| anyhow!("writing FILE_AI.STB: {e}"))?;
        self.refresh_catalog()?;
        Ok(new_idx)
    }
}

/// Find a default data root if launched from inside the repo (`dev/data` or `data`).
pub fn detect_default_root() -> Option<PathBuf> {
    let cwd = std::env::current_dir().ok()?;
    for ancestor in cwd.ancestors() {
        for candidate in [ancestor.join("dev/data"), ancestor.join("data")] {
            if resolve_3ddata_dir(&candidate).is_ok() {
                return Some(candidate);
            }
        }
    }
    None
}

fn resolve_3ddata_dir(root: &Path) -> Result<PathBuf> {
    if let Some(d) = find_ci(root, "3DDATA") {
        if d.is_dir() {
            return Ok(d);
        }
    }
    if find_ci(root, "AI").is_some() && find_ci(root, "STB").is_some() {
        return Ok(root.to_path_buf());
    }
    bail!(
        "{} does not contain 3DDATA/AI and 3DDATA/STB",
        root.display()
    );
}

fn find_ci(dir: &Path, name: &str) -> Option<PathBuf> {
    let direct = dir.join(name);
    if direct.exists() {
        return Some(direct);
    }
    let entries = fs::read_dir(dir).ok()?;
    for e in entries.flatten() {
        if e.file_name().to_string_lossy().eq_ignore_ascii_case(name) {
            return Some(e.path());
        }
    }
    None
}

fn load_npcs(stb_dir: &Path) -> Result<Vec<NpcEntry>> {
    let path = find_ci(stb_dir, "LIST_NPC.STB").context("LIST_NPC.STB not found")?;
    let stb = STB::from_path(&path).map_err(|e| anyhow!("parsing LIST_NPC.STB: {e}"))?;
    let mut out = Vec::new();
    for (i, row) in stb.data.iter().enumerate() {
        let name = row.get(NPC_COL_NAME + 1).cloned().unwrap_or_default();
        if name.trim().is_empty() {
            continue;
        }
        let level = row
            .get(NPC_COL_LEVEL + 1)
            .and_then(|s| s.trim().parse::<i32>().ok())
            .unwrap_or(0);
        let ai_row = row
            .get(NPC_COL_AI_TYPE + 1)
            .and_then(|s| s.trim().parse::<i32>().ok())
            .unwrap_or(0);
        let npc_type = row
            .get(NPC_COL_TYPE + 1)
            .and_then(|s| s.trim().parse::<i32>().ok())
            .unwrap_or(0);
        out.push(NpcEntry {
            id: i as i32,
            name,
            level,
            ai_row,
            is_town_npc: npc_type == NPC_TYPE_TOWN_NPC,
        });
    }
    Ok(out)
}

fn load_skills(stb_dir: &Path) -> Result<Vec<SkillEntry>> {
    let path = find_ci(stb_dir, "LIST_SKILL.STB").context("LIST_SKILL.STB not found")?;
    let stb = STB::from_path(&path).map_err(|e| anyhow!("parsing LIST_SKILL.STB: {e}"))?;
    let mut out = Vec::new();
    for (i, row) in stb.data.iter().enumerate() {
        let name = row.get(SKILL_COL_NAME + 1).cloned().unwrap_or_default();
        let skill_type = row
            .get(SKILL_COL_TYPE + 1)
            .and_then(|s| s.trim().parse::<i32>().ok())
            .unwrap_or(0);
        if name.trim().is_empty() && skill_type == 0 {
            continue;
        }
        out.push(SkillEntry {
            id: i as i32,
            name: if name.trim().is_empty() {
                format!("Skill #{i}")
            } else {
                name
            },
            skill_type,
        });
    }
    Ok(out)
}

fn load_file_ai_rows(stb_dir: &Path) -> Result<Vec<String>> {
    let path = find_ci(stb_dir, "FILE_AI.STB").context("FILE_AI.STB not found")?;
    let stb = STB::from_path(&path).map_err(|e| anyhow!("parsing FILE_AI.STB: {e}"))?;
    Ok(stb
        .data
        .iter()
        .map(|row| row.get(1).cloned().unwrap_or_default())
        .collect())
}

/// Read `AI_s.STB` directly as UTF-8 (fallback Latin-1) so English/CJK strings aren't
/// mangled by EUC-KR STB decoding.
fn load_ai_strings(ai_dir: &Path) -> Result<Vec<String>> {
    let path = find_ci(ai_dir, "AI_S.stb").context("AI_S.stb not found")?;
    let bytes = fs::read(&path)?;
    let mut r = Cursor::new(bytes.as_slice());
    let mut magic = [0u8; 4];
    r.read_exact(&mut magic)?;
    if &magic != b"STB1" {
        bail!("AI_S.stb is not STB1");
    }
    let data_off = r.read_u32::<LittleEndian>()? as u64;
    let raw_rows = r.read_u32::<LittleEndian>()? as usize;
    let raw_cols = r.read_u32::<LittleEndian>()? as usize;
    let rows = raw_rows.saturating_sub(1);
    let cols = raw_cols.saturating_sub(1);
    r.set_position(data_off);

    let mut out = Vec::with_capacity(rows);
    for _ in 0..rows {
        let mut cells = Vec::with_capacity(cols);
        for _ in 0..cols {
            let n = r.read_u16::<LittleEndian>()? as usize;
            let mut buf = vec![0u8; n];
            r.read_exact(&mut buf)?;
            let s = match String::from_utf8(buf) {
                Ok(v) => v,
                Err(e) => encoding_rs::WINDOWS_1252
                    .decode_without_bom_handling(e.as_bytes())
                    .0
                    .into_owned(),
            };
            cells.push(s);
        }
        let chosen = cells
            .get(1)
            .filter(|s| !s.trim().is_empty())
            .or_else(|| cells.first())
            .cloned()
            .unwrap_or_default();
        out.push(chosen);
    }
    Ok(out)
}

fn load_items(stb_dir: &Path) -> Vec<ItemEntry> {
    const TABLES: &[(i32, &str, &str)] = &[
        (1, "Face", "LIST_FACEITEM.STB"),
        (2, "Cap", "LIST_CAP.STB"),
        (3, "Body", "LIST_BODY.STB"),
        (4, "Gloves", "LIST_ARMS.STB"),
        (5, "Boots", "LIST_FOOT.STB"),
        (6, "Back", "LIST_BACK.STB"),
        (7, "Jewel", "LIST_JEWEL.STB"),
        (8, "Weapon", "LIST_WEAPON.STB"),
        (9, "SubWpn", "LIST_SUBWPN.STB"),
        (10, "UseItem", "LIST_USEITEM.STB"),
        (11, "Gem", "LIST_JEMITEM.STB"),
        (12, "Material", "LIST_NATURAL.STB"),
        (13, "Quest", "LIST_QUESTITEM.STB"),
        (14, "Vehicle", "LIST_PAT.STB"),
    ];
    let mut out = Vec::new();
    for &(item_type, cat_name, stb_name) in TABLES {
        let Some(path) = find_ci(stb_dir, stb_name) else {
            continue;
        };
        let Ok(stb) = STB::from_path(&path) else {
            continue;
        };
        for (id, row) in stb.data.iter().enumerate() {
            if id == 0 || id > 999 {
                continue;
            }
            let name = row.get(1).cloned().unwrap_or_default();
            if name.trim().is_empty() {
                continue;
            }
            out.push(ItemEntry {
                packed_id: item_type * 1000 + (id as i32),
                category_name: cat_name,
                item_type,
                item_id: id as i32,
                name,
            });
        }
    }
    out
}

fn build_catalog(ai_dir: &Path, file_ai_rows: &[String], npcs: &[NpcEntry]) -> Vec<AiCatalogEntry> {
    let mut rows_by_norm: HashMap<String, Vec<usize>> = HashMap::new();
    for (idx, rel) in file_ai_rows.iter().enumerate() {
        let norm = normalize_ai_rel(rel);
        if !norm.is_empty() {
            rows_by_norm.entry(norm).or_default().push(idx);
        }
    }

    let mut npcs_by_ai_row: HashMap<usize, Vec<NpcEntry>> = HashMap::new();
    for n in npcs {
        if n.ai_row > 0 {
            npcs_by_ai_row
                .entry(n.ai_row as usize)
                .or_default()
                .push(n.clone());
        }
    }

    let mut disk_files: Vec<(String, PathBuf)> = Vec::new();
    collect_aip_files(ai_dir, ai_dir, &mut disk_files);
    disk_files.sort_by(|a, b| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()));

    let mut out = Vec::with_capacity(disk_files.len());
    for (rel_label, full_path) in disk_files {
        let norm = normalize_ai_rel(&format!("3ddatA/ai/{rel_label}"));
        let file_ai_rows = rows_by_norm.get(&norm).cloned().unwrap_or_default();
        let mut used_by_npcs = Vec::new();
        for &r in &file_ai_rows {
            if let Some(list) = npcs_by_ai_row.get(&r) {
                used_by_npcs.extend(list.iter().cloned());
            }
        }
        out.push(AiCatalogEntry {
            label: rel_label,
            full_path,
            file_ai_rows,
            used_by_npcs,
        });
    }
    out
}

fn collect_aip_files(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect_aip_files(root, &p, out);
        } else if p
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("aip"))
        {
            let rel = p
                .strip_prefix(root)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            out.push((rel, p));
        }
    }
}

fn normalize_ai_rel(s: &str) -> String {
    let clean = s.trim().replace('\\', "/").to_ascii_lowercase();
    clean
        .strip_prefix("3ddata/ai/")
        .unwrap_or(&clean)
        .to_string()
}
