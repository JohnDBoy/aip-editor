//! Byte-exact `.AIP` parser, serializer, C++-verified condition/action AST,
//! plain-English descriptions, validation, and beginner templates.
//!
//! Layout and struct rules match `src/common/shared/cai_file.h`,
//! `src/common/shared/cai_file.cpp`, `src/sho_gameserver/src/ai_lib/`, and
//! `src/client/ai_lib/` directly.

use std::io::{Cursor, Read};

use anyhow::{bail, Context, Result};
use byteorder::{LittleEndian, ReadBytesExt, WriteBytesExt};
use encoding_rs::EUC_KR;

pub const AICOND_GENERAL: u32 = 0x0400_0000;
pub const AIACT_GENERAL: u32 = 0x0B00_0000;

/// Standard 6 pattern slots from `cai_file.h:972-977`.
pub const STANDARD_PATTERN_NAMES: [&str; 6] = [
    "On Spawn",
    "Idle",
    "Attack / Chase",
    "On Damaged",
    "On Kill",
    "On Death",
];

pub const STANDARD_PATTERN_HINTS: [&str; 6] = [
    "Runs once when the monster or NPC first spawns.",
    "Runs periodically while idle (every 'Idle check interval' seconds). First matching event wins.",
    "Runs when moving to attack a target (for monsters).",
    "Runs when hit (gated by 'Damaged trigger chance %').",
    "Runs when this unit kills its target.",
    "Runs once when this unit dies.",
];

/// An entire `.AIP` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AipFile {
    /// Idle pattern check interval in seconds (`AI_FILE_HEADER.iSecond`).
    pub idle_interval_sec: i32,
    /// Probability (0..=100) for the On Damaged pattern (`AI_FILE_HEADER.iSecondOfAttackMove`).
    pub damaged_rate_pct: i32,
    /// Raw title bytes (`iNumOfTitle` bytes after header).
    pub title_raw: Vec<u8>,
    pub patterns: Vec<AiPattern>,
    /// Any trailing bytes after the last pattern, kept verbatim for byte-exact round-trips.
    pub tail: Vec<u8>,
}

impl Default for AipFile {
    fn default() -> Self {
        Self::blank("New AI")
    }
}

impl AipFile {
    pub fn blank(title: &str) -> Self {
        let patterns = STANDARD_PATTERN_NAMES
            .iter()
            .map(|name| AiPattern {
                name_raw: encode_fixed_32(name),
                events: Vec::new(),
            })
            .collect();
        Self {
            idle_interval_sec: 9,
            damaged_rate_pct: 30,
            title_raw: encode_title_z(title),
            patterns,
            tail: Vec::new(),
        }
    }

    pub fn title_display(&self) -> String {
        decode_cp949_z(&self.title_raw)
    }

    pub fn set_title(&mut self, s: &str) {
        self.title_raw = encode_title_z(s);
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let mut r = Cursor::new(bytes);
        let npat = r.read_i32::<LittleEndian>().context("reading pattern count")?;
        if !(0..=256).contains(&npat) {
            bail!("implausible pattern count: {npat}");
        }
        let idle_interval_sec = r.read_i32::<LittleEndian>().context("reading idle interval")?;
        let damaged_rate_pct = r.read_i32::<LittleEndian>().context("reading damaged rate")?;
        let ntitle = r.read_i32::<LittleEndian>().context("reading title length")?;
        if !(0..=65536).contains(&ntitle) {
            bail!("implausible title length: {ntitle}");
        }
        let mut title_raw = vec![0u8; ntitle as usize];
        r.read_exact(&mut title_raw).context("reading title bytes")?;

        let mut patterns = Vec::with_capacity(npat as usize);
        for pi in 0..npat {
            let mut name_raw = [0u8; 32];
            r.read_exact(&mut name_raw)
                .with_context(|| format!("reading pattern {pi} name"))?;
            let nev = r
                .read_i32::<LittleEndian>()
                .with_context(|| format!("reading pattern {pi} event count"))?;
            if !(0..=4096).contains(&nev) {
                bail!("pattern {pi} has implausible event count: {nev}");
            }
            let mut events = Vec::with_capacity(nev as usize);
            for ei in 0..nev {
                let mut ev_name_raw = [0u8; 32];
                r.read_exact(&mut ev_name_raw)
                    .with_context(|| format!("reading pattern {pi} event {ei} name"))?;
                let ncond = r
                    .read_i32::<LittleEndian>()
                    .with_context(|| format!("reading pattern {pi} event {ei} cond count"))?;
                if !(0..=512).contains(&ncond) {
                    bail!("pattern {pi} event {ei} implausible cond count: {ncond}");
                }
                let mut conditions = Vec::with_capacity(ncond as usize);
                for ci in 0..ncond {
                    let rec = read_raw_record(&mut r)
                        .with_context(|| format!("reading p{pi} e{ei} cond {ci}"))?;
                    conditions.push(AiCondition::from_raw(&rec));
                }

                let nact = r
                    .read_i32::<LittleEndian>()
                    .with_context(|| format!("reading pattern {pi} event {ei} act count"))?;
                if !(0..=512).contains(&nact) {
                    bail!("pattern {pi} event {ei} implausible act count: {nact}");
                }
                let mut actions = Vec::with_capacity(nact as usize);
                for ai in 0..nact {
                    let rec = read_raw_record(&mut r)
                        .with_context(|| format!("reading p{pi} e{ei} act {ai}"))?;
                    actions.push(AiAction::from_raw(&rec));
                }

                events.push(AiEvent {
                    name_raw: ev_name_raw,
                    conditions,
                    actions,
                });
            }
            patterns.push(AiPattern { name_raw, events });
        }

        let pos = r.position() as usize;
        let tail = bytes[pos..].to_vec();

        Ok(Self {
            idle_interval_sec,
            damaged_rate_pct,
            title_raw,
            patterns,
            tail,
        })
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(1024);
        out.write_i32::<LittleEndian>(self.patterns.len() as i32)?;
        out.write_i32::<LittleEndian>(self.idle_interval_sec)?;
        out.write_i32::<LittleEndian>(self.damaged_rate_pct)?;
        out.write_i32::<LittleEndian>(self.title_raw.len() as i32)?;
        out.extend_from_slice(&self.title_raw);

        for pat in &self.patterns {
            out.extend_from_slice(&pat.name_raw);
            out.write_i32::<LittleEndian>(pat.events.len() as i32)?;
            for ev in &pat.events {
                out.extend_from_slice(&ev.name_raw);
                out.write_i32::<LittleEndian>(ev.conditions.len() as i32)?;
                for c in &ev.conditions {
                    out.extend_from_slice(&c.to_bytes());
                }
                out.write_i32::<LittleEndian>(ev.actions.len() as i32)?;
                for a in &ev.actions {
                    out.extend_from_slice(&a.to_bytes());
                }
            }
        }
        out.extend_from_slice(&self.tail);
        Ok(out)
    }

    pub fn validate(&self) -> Vec<ValidationIssue> {
        let mut issues = Vec::new();
        for (pi, pat) in self.patterns.iter().enumerate() {
            for (ei, ev) in pat.events.iter().enumerate() {
                let mut selected_npc: Option<i32> = None;
                for c in &ev.conditions {
                    if let AiCondition::SelectNpc { npc_id } = c {
                        selected_npc = Some(*npc_id);
                    }
                    c.collect_issues(pi, ei, selected_npc, &mut issues);
                }
                for a in &ev.actions {
                    a.collect_issues(pi, ei, selected_npc, &mut issues);
                }
            }
        }
        issues
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiPattern {
    pub name_raw: [u8; 32],
    pub events: Vec<AiEvent>,
}

impl AiPattern {
    pub fn name_display(&self, index: usize) -> String {
        let raw = decode_cp949_z(&self.name_raw);
        let std_name = STANDARD_PATTERN_NAMES.get(index).copied();
        match (std_name, raw.trim().is_empty()) {
            (Some(s), true) => s.to_string(),
            (Some(s), false) => format!("{s} ({raw})"),
            (None, false) => raw,
            (None, true) => format!("Pattern {index}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiEvent {
    pub name_raw: [u8; 32],
    pub conditions: Vec<AiCondition>,
    pub actions: Vec<AiAction>,
}

impl Default for AiEvent {
    fn default() -> Self {
        Self::new("")
    }
}

impl AiEvent {
    pub fn new(name: &str) -> Self {
        Self {
            name_raw: encode_fixed_32(name),
            conditions: Vec::new(),
            actions: Vec::new(),
        }
    }

    pub fn name_display(&self) -> String {
        decode_cp949_z(&self.name_raw)
    }

    pub fn set_name(&mut self, name: &str) {
        self.name_raw = encode_fixed_32(name);
    }
}

// ---------------------------------------------------------------------------
// Shared enums (from cai_file.h)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatType {
    Level = 0,
    AttackPower = 1,
    Defense = 2,
    MagicRes = 3,
    Hp = 4,
    Charm = 5,
}

impl StatType {
    pub const ALL: [StatType; 6] = [
        StatType::Level,
        StatType::AttackPower,
        StatType::Defense,
        StatType::MagicRes,
        StatType::Hp,
        StatType::Charm,
    ];

    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Level),
            1 => Some(Self::AttackPower),
            2 => Some(Self::Defense),
            3 => Some(Self::MagicRes),
            4 => Some(Self::Hp),
            5 => Some(Self::Charm),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Level => "Level",
            Self::AttackPower => "Attack Power",
            Self::Defense => "Defense",
            Self::MagicRes => "Magic Res",
            Self::Hp => "HP",
            Self::Charm => "Charm",
        }
    }
}

/// Comparison operators in `Check_AiOP` (`cai_file.h:1057`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CmpOp {
    Eq = 0,
    Gt = 1,
    Ge = 2,
    Lt = 3,
    Le = 4,
    Ne = 10,
}

impl CmpOp {
    pub const ALL: [CmpOp; 6] = [
        CmpOp::Eq,
        CmpOp::Gt,
        CmpOp::Ge,
        CmpOp::Lt,
        CmpOp::Le,
        CmpOp::Ne,
    ];

    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Eq),
            1 => Some(Self::Gt),
            2 => Some(Self::Ge),
            3 => Some(Self::Lt),
            4 => Some(Self::Le),
            10 => Some(Self::Ne),
            _ => None,
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Self::Eq => "==",
            Self::Gt => ">",
            Self::Ge => ">=",
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Ne => "!=",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Eq => "equals (==)",
            Self::Gt => "greater than (>)",
            Self::Ge => "at least (>=)",
            Self::Lt => "less than (<)",
            Self::Le => "at most (<=)",
            Self::Ne => "not equal (!=)",
        }
    }
}

/// Mutation operators in `Result_AiOP` (`cai_file.h:1087`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MutOp {
    Set = 5,
    Add = 6,
    Sub = 7,
}

impl MutOp {
    pub const ALL: [MutOp; 3] = [MutOp::Set, MutOp::Add, MutOp::Sub];

    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            5 => Some(Self::Set),
            6 => Some(Self::Add),
            7 => Some(Self::Sub),
            _ => None,
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Self::Set => "=",
            Self::Add => "+=",
            Self::Sub => "-=",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Set => "set to (=)",
            Self::Add => "add (+=)",
            Self::Sub => "subtract (-=)",
        }
    }
}

// ---------------------------------------------------------------------------
// Conditions (AICOND_00 .. AICOND_30)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiCondition {
    /// `AICOND_00` (`0x04000001`, 12B) — Unused in C++ (always returns false).
    Unused00 { flag: u8, pad: [u8; 3] },
    /// `AICOND_01` (`0x04000002`, 16B) — Damage received >= threshold.
    DamageAtLeast {
        damage: i32,
        recv_or_give: u8,
        pad: [u8; 3],
    },
    /// `AICOND_02` (`0x04000003`, 20B) — Count of nearby units in level diff range >= `min_count`.
    NearbyCharsCount {
        distance_m: i32,
        is_allied: u8,
        pad1: u8,
        level_diff_min: i16,
        level_diff_max: i16,
        min_count: u16,
    },
    /// Legacy 16-byte `AICOND_02` (`0x04000003`, 16B) — rejected by `CAI_EVENT::Load`!
    LegacyNearbyChars16 {
        distance_m: i32,
        is_allied: u8,
        level_diff: i8,
        min_count: u16,
    },
    /// `AICOND_03` (`0x04000004`, 12B) — Distance from spawn >= `distance_m`.
    DistanceFromSpawnAtLeast { distance_m: i32 },
    /// `AICOND_04` (`0x04000005`, 16B) — Distance to current target `>=` or `<=` `distance_m`.
    TargetDistance {
        distance_m: i32,
        more_less: u8, // 0 = >=, 1 = <=
        pad: [u8; 3],
    },
    /// `AICOND_05` (`0x04000006`, 20B) — Current target stat `>=` or `<=` `value`.
    TargetStat {
        ab_type: u8,
        pad1: [u8; 3],
        diff: i32,
        more_less: u8, // 0 = >=, 1 = <=
        pad2: [u8; 3],
    },
    /// `AICOND_06` (`0x04000007`, 16B) — Self HP% `>=` or `<=` `hp_pct`.
    SelfHpPercent {
        hp_pct: u32,
        more_less: u8, // 0 = >=, 1 = <=
        pad: [u8; 3],
    },
    /// `AICOND_07` (`0x04000008`, 12B) — Random chance `percent`%.
    RandomPercent { percent: u8, pad: [u8; 3] },
    /// `AICOND_08` (`0x04000009`, 20B) — Any character nearby within level diff range.
    FindNearbyChar {
        distance_m: i32,
        level_diff_min: i16,
        level_diff_max: i16,
        is_allied: u8,
        pad: [u8; 3],
    },
    /// `AICOND_09` (`0x0400000A`, 8B) — Attacker differs from current target.
    AttackerNotCurrentTarget,
    /// `AICOND_10` (`0x0400000B`, 12B) — Attacker stat > or < current target stat.
    AttackerVsTargetStat {
        ab_type: u8,
        more_less: u8, // 0 = attacker > target, 1 = attacker < target
        pad: [u8; 2],
    },
    /// `AICOND_11` (`0x0400000C`, 20B) — Attacker stat vs value (only when no current target).
    AttackerStatNoTarget {
        ab_type: u8,
        pad1: [u8; 3],
        value: i32,
        more_less: u8, // 0 = >=, 1 = <=
        pad2: [u8; 3],
    },
    /// `AICOND_12` (`0x0400000D`, 12B) — In-game zone day (`0`) or night (`1`).
    InGameDayNight {
        when: u8, // 0 = Day, 1 = Night
        pad: [u8; 3],
    },
    /// `AICOND_13` (`0x0400000E`, 12B) — Self/Target has/lacks buff/debuff.
    HasStatus {
        check_target: u8, // 0 = self, 1 = target
        status_type: u8,  // 0 = harmful, 1 = beneficial, 2 = any
        have: u8,         // 0 = does not have, 1 = has
        pad: u8,
    },
    /// `AICOND_14` (`0x0400000F`, 20B) — Selected NPC variable check.
    NpcVar {
        var_no: i16,
        pad1: [u8; 2],
        value: i32,
        op: u8,
        pad2: [u8; 3],
    },
    /// `AICOND_15` (`0x04000010`, 20B) — World variable check.
    WorldVar {
        var_no: i16,
        pad1: [u8; 2],
        value: i32,
        op: u8,
        pad2: [u8; 3],
    },
    /// `AICOND_16` (`0x04000011`, 20B) — Zone economy variable check.
    EconomyVar {
        var_no: i16,
        pad1: [u8; 2],
        value: i32,
        op: u8,
        pad2: [u8; 3],
    },
    /// `AICOND_17` (`0x04000012`, 12B) — Select local NPC (`npc_id`) for `NpcVar` / `SetNpcVar`.
    SelectNpc { npc_id: i32 },
    /// `AICOND_18` (`0x04000013`, 16B) — Distance from summoner/owner (`distance_m`).
    OwnerDistance {
        distance_m: i32,
        op: u8,
        pad: [u8; 3],
    },
    /// `AICOND_19` (`0x04000014`, 16B) — In-game zone time range (`start_time ..= end_time`).
    ZoneTimeRange { start_time: u32, end_time: u32 },
    /// `AICOND_20` (`0x04000015`, 20B) — Self stat check.
    SelfStat {
        ab_type: u8,
        pad1: [u8; 3],
        value: i32,
        op: u8,
        pad2: [u8; 3],
    },
    /// `AICOND_21` (`0x04000016`, 8B) — Has no owner/caller (`Get_CALLER() == NULL`).
    NoOwner,
    /// `AICOND_22` (`0x04000017`, 8B) — Owner/caller currently has a target.
    OwnerHasTarget,
    /// `AICOND_23` (`0x04000018`, 16B) — World time range (`start_time ..= end_time`).
    WorldTimeRange { start_time: u32, end_time: u32 },
    /// `AICOND_24` (`0x04000019`, 16B) — Server real-world local date + clock window.
    RealClockDate {
        date: u8, // 0 = every day, 1..=31 = day of month
        hour1: u8,
        min1: u8,
        hour2: u8,
        min2: u8,
        pad: [u8; 3],
    },
    /// `AICOND_25` (`0x0400001A`, 16B) — Server real-world weekday + clock window.
    RealClockWeekday {
        weekday: u8, // 0 = Sunday .. 6 = Saturday
        hour1: u8,
        min1: u8,
        hour2: u8,
        min2: u8,
        pad: [u8; 3],
    },
    /// `AICOND_26` (`0x0400001B`, 12B) — Channel server check.
    ChannelRange { x: u16, y: u16 },
    /// `AICOND_27` (`0x0400001C`, 24B) — Nearby character count with comparison op.
    NearbyCharsCompare {
        distance_m: i32,
        is_allied: u8,
        pad1: u8,
        level_diff_min: i16,
        level_diff_max: i16,
        chr_num: u16,
        op: u8,
        pad2: [u8; 3],
    },
    /// `AICOND_28` (`0x0400001D`, 20B) — Monster AI variable (0..4).
    MobVar {
        var_no: i16,
        pad1: [u8; 2],
        value: i32,
        op: u8,
        pad2: [u8; 3],
    },
    /// `AICOND_29` (`0x0400001E`, 12B) — Attacker or target is clan master.
    IsClanMaster {
        target_type: u8, // 0 = attacker, 1 = current target
        pad: [u8; 3],
    },
    /// `AICOND_30` (`0x0400001F`, 12B) — Monster summon age >= `seconds` (server-only).
    LifetimeAtLeast { seconds: i32 },
    /// Any unknown or null condition record preserved byte-for-byte.
    Raw { typ: u32, payload: Vec<u8> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    TimeAndSchedule,
    NpcAndVariables,
    CombatAndStats,
    NearbyUnits,
    Movement,
    SkillsAndActions,
    SpawningAndDrops,
    MessagesAndTriggers,
    LegacyOrSystem,
}

impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Self::TimeAndSchedule => "Time & Schedule",
            Self::NpcAndVariables => "NPC & Variables",
            Self::CombatAndStats => "Combat & Stats",
            Self::NearbyUnits => "Nearby Units",
            Self::Movement => "Movement",
            Self::SkillsAndActions => "Skills & Combat",
            Self::SpawningAndDrops => "Spawning & Drops",
            Self::MessagesAndTriggers => "Messages & Triggers",
            Self::LegacyOrSystem => "System / Legacy",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ConditionTemplate {
    pub id: &'static str,
    pub label: &'static str,
    pub summary: &'static str,
    pub category: Category,
    pub build: fn() -> AiCondition,
}

pub const CONDITION_PALETTE: &[ConditionTemplate] = &[
    ConditionTemplate {
        id: "in_game_day_night",
        label: "In-Game Day or Night",
        summary: "True when the zone is currently Day or Night (uses game world clock).",
        category: Category::TimeAndSchedule,
        build: || AiCondition::InGameDayNight {
            when: 1,
            pad: [0; 3],
        },
    },
    ConditionTemplate {
        id: "real_clock_date",
        label: "Server Real-World Time (Daily / Date)",
        summary: "Checks the server PC's local clock (GetLocalTime).",
        category: Category::TimeAndSchedule,
        build: || AiCondition::RealClockDate {
            date: 0,
            hour1: 20,
            min1: 0,
            hour2: 23,
            min2: 0,
            pad: [0; 3],
        },
    },
    ConditionTemplate {
        id: "real_clock_weekday",
        label: "Server Real-World Time (Weekday)",
        summary: "Checks weekday + local clock on the server PC.",
        category: Category::TimeAndSchedule,
        build: || AiCondition::RealClockWeekday {
            weekday: 0,
            hour1: 20,
            min1: 0,
            hour2: 23,
            min2: 0,
            pad: [0; 3],
        },
    },
    ConditionTemplate {
        id: "zone_time_range",
        label: "In-Game Zone Time Range",
        summary: "Checks current zone time between Start and End.",
        category: Category::TimeAndSchedule,
        build: || AiCondition::ZoneTimeRange {
            start_time: 0,
            end_time: 1000,
        },
    },
    ConditionTemplate {
        id: "world_time_range",
        label: "In-Game World Time Range",
        summary: "Checks global world time between Start and End.",
        category: Category::TimeAndSchedule,
        build: || AiCondition::WorldTimeRange {
            start_time: 0,
            end_time: 1000,
        },
    },
    ConditionTemplate {
        id: "select_npc",
        label: "Select Local NPC",
        summary: "Selects an NPC by ID so following NPC Var conditions/actions read/write it.",
        category: Category::NpcAndVariables,
        build: || AiCondition::SelectNpc { npc_id: 1104 },
    },
    ConditionTemplate {
        id: "npc_var",
        label: "Check Selected NPC Variable",
        summary: "Compares selected NPC's variable (0..19; var 0 is quest event status).",
        category: Category::NpcAndVariables,
        build: || AiCondition::NpcVar {
            var_no: 0,
            pad1: [0; 2],
            value: 0,
            op: CmpOp::Eq as u8,
            pad2: [0; 3],
        },
    },
    ConditionTemplate {
        id: "mob_var",
        label: "Check Monster AI Variable",
        summary: "Compares this monster's own variable (0..4).",
        category: Category::NpcAndVariables,
        build: || AiCondition::MobVar {
            var_no: 0,
            pad1: [0; 2],
            value: 0,
            op: CmpOp::Eq as u8,
            pad2: [0; 3],
        },
    },
    ConditionTemplate {
        id: "world_var",
        label: "Check World Variable",
        summary: "Compares a global world variable.",
        category: Category::NpcAndVariables,
        build: || AiCondition::WorldVar {
            var_no: 0,
            pad1: [0; 2],
            value: 0,
            op: CmpOp::Eq as u8,
            pad2: [0; 3],
        },
    },
    ConditionTemplate {
        id: "economy_var",
        label: "Check Economy Variable",
        summary: "Compares a zone economy variable.",
        category: Category::NpcAndVariables,
        build: || AiCondition::EconomyVar {
            var_no: 0,
            pad1: [0; 2],
            value: 0,
            op: CmpOp::Eq as u8,
            pad2: [0; 3],
        },
    },
    ConditionTemplate {
        id: "random_percent",
        label: "Random Chance (%)",
        summary: "Passes with a given percentage probability.",
        category: Category::CombatAndStats,
        build: || AiCondition::RandomPercent {
            percent: 30,
            pad: [0; 3],
        },
    },
    ConditionTemplate {
        id: "self_hp_pct",
        label: "Self HP %",
        summary: "Checks if this unit's HP% is at least or at most a threshold.",
        category: Category::CombatAndStats,
        build: || AiCondition::SelfHpPercent {
            hp_pct: 50,
            more_less: 1,
            pad: [0; 3],
        },
    },
    ConditionTemplate {
        id: "self_stat",
        label: "Self Stat Check",
        summary: "Compares one of this unit's stats (Level, ATK, DEF, RES, HP, Charm).",
        category: Category::CombatAndStats,
        build: || AiCondition::SelfStat {
            ab_type: 0,
            pad1: [0; 3],
            value: 10,
            op: CmpOp::Ge as u8,
            pad2: [0; 3],
        },
    },
    ConditionTemplate {
        id: "target_distance",
        label: "Distance to Target",
        summary: "Checks distance (meters) to current combat target.",
        category: Category::CombatAndStats,
        build: || AiCondition::TargetDistance {
            distance_m: 10,
            more_less: 1,
            pad: [0; 3],
        },
    },
    ConditionTemplate {
        id: "target_stat",
        label: "Target Stat Check",
        summary: "Checks current target's stat against a value.",
        category: Category::CombatAndStats,
        build: || AiCondition::TargetStat {
            ab_type: 0,
            pad1: [0; 3],
            diff: 10,
            more_less: 0,
            pad2: [0; 3],
        },
    },
    ConditionTemplate {
        id: "damage_at_least",
        label: "Damage Taken >= Amount",
        summary: "True when damage received in this hit is at least this amount.",
        category: Category::CombatAndStats,
        build: || AiCondition::DamageAtLeast {
            damage: 50,
            recv_or_give: 0,
            pad: [0; 3],
        },
    },
    ConditionTemplate {
        id: "has_status",
        label: "Has Buff / Debuff Status",
        summary: "Checks whether self or target has/lacks beneficial or harmful effects.",
        category: Category::CombatAndStats,
        build: || AiCondition::HasStatus {
            check_target: 0,
            status_type: 0,
            have: 1,
            pad: 0,
        },
    },
    ConditionTemplate {
        id: "attacker_not_target",
        label: "Attacker != Current Target",
        summary: "True when hit by someone other than the current target.",
        category: Category::CombatAndStats,
        build: || AiCondition::AttackerNotCurrentTarget,
    },
    ConditionTemplate {
        id: "attacker_vs_target_stat",
        label: "Attacker Stat vs Target Stat",
        summary: "Compares attacker's stat against current target's stat.",
        category: Category::CombatAndStats,
        build: || AiCondition::AttackerVsTargetStat {
            ab_type: 0,
            more_less: 0,
            pad: [0; 2],
        },
    },
    ConditionTemplate {
        id: "attacker_stat_no_target",
        label: "Attacker Stat (When No Target)",
        summary: "Checks attacker's stat only when this unit has no current target.",
        category: Category::CombatAndStats,
        build: || AiCondition::AttackerStatNoTarget {
            ab_type: 0,
            pad1: [0; 3],
            value: 10,
            more_less: 0,
            pad2: [0; 3],
        },
    },
    ConditionTemplate {
        id: "distance_from_spawn",
        label: "Distance From Spawn >= Meters",
        summary: "True when unit has moved at least this far from its spawn point.",
        category: Category::NearbyUnits,
        build: || AiCondition::DistanceFromSpawnAtLeast { distance_m: 20 },
    },
    ConditionTemplate {
        id: "find_nearby_char",
        label: "Find Nearby Character",
        summary: "Finds an enemy or ally within distance and level-difference bounds.",
        category: Category::NearbyUnits,
        build: || AiCondition::FindNearbyChar {
            distance_m: 15,
            level_diff_min: -100,
            level_diff_max: 100,
            is_allied: 0,
            pad: [0; 3],
        },
    },
    ConditionTemplate {
        id: "nearby_chars_count",
        label: "Nearby Characters >= Count",
        summary: "True when at least Count matching characters are within Distance.",
        category: Category::NearbyUnits,
        build: || AiCondition::NearbyCharsCount {
            distance_m: 15,
            is_allied: 0,
            pad1: 0,
            level_diff_min: -100,
            level_diff_max: 100,
            min_count: 1,
        },
    },
    ConditionTemplate {
        id: "nearby_chars_compare",
        label: "Compare Nearby Character Count",
        summary: "Compares count of matching nearby characters using ==, >, >=, <, <=, !=.",
        category: Category::NearbyUnits,
        build: || AiCondition::NearbyCharsCompare {
            distance_m: 15,
            is_allied: 0,
            pad1: 0,
            level_diff_min: -100,
            level_diff_max: 100,
            chr_num: 1,
            op: CmpOp::Ge as u8,
            pad2: [0; 3],
        },
    },
    ConditionTemplate {
        id: "owner_distance",
        label: "Distance to Summoner",
        summary: "Compares distance (meters) from summoner/caller.",
        category: Category::NearbyUnits,
        build: || AiCondition::OwnerDistance {
            distance_m: 10,
            op: CmpOp::Gt as u8,
            pad: [0; 3],
        },
    },
    ConditionTemplate {
        id: "no_owner",
        label: "Has No Summoner / Owner",
        summary: "True when this monster has no living caller/owner.",
        category: Category::NearbyUnits,
        build: || AiCondition::NoOwner,
    },
    ConditionTemplate {
        id: "owner_has_target",
        label: "Summoner Has Target",
        summary: "True when this summon's owner currently has an attack target.",
        category: Category::NearbyUnits,
        build: || AiCondition::OwnerHasTarget,
    },
    ConditionTemplate {
        id: "lifetime_at_least",
        label: "Monster Summon Age >= Seconds",
        summary: "Server-only: true after monster-summoned pet lives at least N seconds.",
        category: Category::TimeAndSchedule,
        build: || AiCondition::LifetimeAtLeast { seconds: 60 },
    },
    ConditionTemplate {
        id: "is_clan_master",
        label: "Attacker / Target Is Clan Master",
        summary: "Checks if attacker or current target is a clan master.",
        category: Category::LegacyOrSystem,
        build: || AiCondition::IsClanMaster {
            target_type: 0,
            pad: [0; 3],
        },
    },
    ConditionTemplate {
        id: "channel_range",
        label: "Channel Server Check",
        summary: "Checks current channel server number.",
        category: Category::LegacyOrSystem,
        build: || AiCondition::ChannelRange { x: 1, y: 1 },
    },
];

impl AiCondition {
    pub fn from_raw(rec: &[u8]) -> Self {
        let mut r = Cursor::new(rec);
        let size = r.read_u32::<LittleEndian>().unwrap_or(0);
        let typ = r.read_u32::<LittleEndian>().unwrap_or(0);
        let payload = &rec[8..];

        match (typ, size) {
            (0x0400_0001, 12) => Self::Unused00 {
                flag: payload[0],
                pad: [payload[1], payload[2], payload[3]],
            },
            (0x0400_0002, 16) => Self::DamageAtLeast {
                damage: i32::from_le_bytes(payload[0..4].try_into().unwrap()),
                recv_or_give: payload[4],
                pad: [payload[5], payload[6], payload[7]],
            },
            (0x0400_0003, 20) => Self::NearbyCharsCount {
                distance_m: i32::from_le_bytes(payload[0..4].try_into().unwrap()),
                is_allied: payload[4],
                pad1: payload[5],
                level_diff_min: i16::from_le_bytes(payload[6..8].try_into().unwrap()),
                level_diff_max: i16::from_le_bytes(payload[8..10].try_into().unwrap()),
                min_count: u16::from_le_bytes(payload[10..12].try_into().unwrap()),
            },
            (0x0400_0003, 16) => Self::LegacyNearbyChars16 {
                distance_m: i32::from_le_bytes(payload[0..4].try_into().unwrap()),
                is_allied: payload[4],
                level_diff: payload[5] as i8,
                min_count: u16::from_le_bytes(payload[6..8].try_into().unwrap()),
            },
            (0x0400_0004, 12) => Self::DistanceFromSpawnAtLeast {
                distance_m: i32::from_le_bytes(payload[0..4].try_into().unwrap()),
            },
            (0x0400_0005, 16) => Self::TargetDistance {
                distance_m: i32::from_le_bytes(payload[0..4].try_into().unwrap()),
                more_less: payload[4],
                pad: [payload[5], payload[6], payload[7]],
            },
            (0x0400_0006, 20) => Self::TargetStat {
                ab_type: payload[0],
                pad1: [payload[1], payload[2], payload[3]],
                diff: i32::from_le_bytes(payload[4..8].try_into().unwrap()),
                more_less: payload[8],
                pad2: [payload[9], payload[10], payload[11]],
            },
            (0x0400_0007, 16) => Self::SelfHpPercent {
                hp_pct: u32::from_le_bytes(payload[0..4].try_into().unwrap()),
                more_less: payload[4],
                pad: [payload[5], payload[6], payload[7]],
            },
            (0x0400_0008, 12) => Self::RandomPercent {
                percent: payload[0],
                pad: [payload[1], payload[2], payload[3]],
            },
            (0x0400_0009, 20) => Self::FindNearbyChar {
                distance_m: i32::from_le_bytes(payload[0..4].try_into().unwrap()),
                level_diff_min: i16::from_le_bytes(payload[4..6].try_into().unwrap()),
                level_diff_max: i16::from_le_bytes(payload[6..8].try_into().unwrap()),
                is_allied: payload[8],
                pad: [payload[9], payload[10], payload[11]],
            },
            (0x0400_000A, 8) => Self::AttackerNotCurrentTarget,
            (0x0400_000B, 12) => Self::AttackerVsTargetStat {
                ab_type: payload[0],
                more_less: payload[1],
                pad: [payload[2], payload[3]],
            },
            (0x0400_000C, 20) => Self::AttackerStatNoTarget {
                ab_type: payload[0],
                pad1: [payload[1], payload[2], payload[3]],
                value: i32::from_le_bytes(payload[4..8].try_into().unwrap()),
                more_less: payload[8],
                pad2: [payload[9], payload[10], payload[11]],
            },
            (0x0400_000D, 12) => Self::InGameDayNight {
                when: payload[0],
                pad: [payload[1], payload[2], payload[3]],
            },
            (0x0400_000E, 12) => Self::HasStatus {
                check_target: payload[0],
                status_type: payload[1],
                have: payload[2],
                pad: payload[3],
            },
            (0x0400_000F, 20) => Self::NpcVar {
                var_no: i16::from_le_bytes(payload[0..2].try_into().unwrap()),
                pad1: [payload[2], payload[3]],
                value: i32::from_le_bytes(payload[4..8].try_into().unwrap()),
                op: payload[8],
                pad2: [payload[9], payload[10], payload[11]],
            },
            (0x0400_0010, 20) => Self::WorldVar {
                var_no: i16::from_le_bytes(payload[0..2].try_into().unwrap()),
                pad1: [payload[2], payload[3]],
                value: i32::from_le_bytes(payload[4..8].try_into().unwrap()),
                op: payload[8],
                pad2: [payload[9], payload[10], payload[11]],
            },
            (0x0400_0011, 20) => Self::EconomyVar {
                var_no: i16::from_le_bytes(payload[0..2].try_into().unwrap()),
                pad1: [payload[2], payload[3]],
                value: i32::from_le_bytes(payload[4..8].try_into().unwrap()),
                op: payload[8],
                pad2: [payload[9], payload[10], payload[11]],
            },
            (0x0400_0012, 12) => Self::SelectNpc {
                npc_id: i32::from_le_bytes(payload[0..4].try_into().unwrap()),
            },
            (0x0400_0013, 16) => Self::OwnerDistance {
                distance_m: i32::from_le_bytes(payload[0..4].try_into().unwrap()),
                op: payload[4],
                pad: [payload[5], payload[6], payload[7]],
            },
            (0x0400_0014, 16) => Self::ZoneTimeRange {
                start_time: u32::from_le_bytes(payload[0..4].try_into().unwrap()),
                end_time: u32::from_le_bytes(payload[4..8].try_into().unwrap()),
            },
            (0x0400_0015, 20) => Self::SelfStat {
                ab_type: payload[0],
                pad1: [payload[1], payload[2], payload[3]],
                value: i32::from_le_bytes(payload[4..8].try_into().unwrap()),
                op: payload[8],
                pad2: [payload[9], payload[10], payload[11]],
            },
            (0x0400_0016, 8) => Self::NoOwner,
            (0x0400_0017, 8) => Self::OwnerHasTarget,
            (0x0400_0018, 16) => Self::WorldTimeRange {
                start_time: u32::from_le_bytes(payload[0..4].try_into().unwrap()),
                end_time: u32::from_le_bytes(payload[4..8].try_into().unwrap()),
            },
            (0x0400_0019, 16) => Self::RealClockDate {
                date: payload[0],
                hour1: payload[1],
                min1: payload[2],
                hour2: payload[3],
                min2: payload[4],
                pad: [payload[5], payload[6], payload[7]],
            },
            (0x0400_001A, 16) => Self::RealClockWeekday {
                weekday: payload[0],
                hour1: payload[1],
                min1: payload[2],
                hour2: payload[3],
                min2: payload[4],
                pad: [payload[5], payload[6], payload[7]],
            },
            (0x0400_001B, 12) => Self::ChannelRange {
                x: u16::from_le_bytes(payload[0..2].try_into().unwrap()),
                y: u16::from_le_bytes(payload[2..4].try_into().unwrap()),
            },
            (0x0400_001C, 24) => Self::NearbyCharsCompare {
                distance_m: i32::from_le_bytes(payload[0..4].try_into().unwrap()),
                is_allied: payload[4],
                pad1: payload[5],
                level_diff_min: i16::from_le_bytes(payload[6..8].try_into().unwrap()),
                level_diff_max: i16::from_le_bytes(payload[8..10].try_into().unwrap()),
                chr_num: u16::from_le_bytes(payload[10..12].try_into().unwrap()),
                op: payload[12],
                pad2: [payload[13], payload[14], payload[15]],
            },
            (0x0400_001D, 20) => Self::MobVar {
                var_no: i16::from_le_bytes(payload[0..2].try_into().unwrap()),
                pad1: [payload[2], payload[3]],
                value: i32::from_le_bytes(payload[4..8].try_into().unwrap()),
                op: payload[8],
                pad2: [payload[9], payload[10], payload[11]],
            },
            (0x0400_001E, 12) => Self::IsClanMaster {
                target_type: payload[0],
                pad: [payload[1], payload[2], payload[3]],
            },
            (0x0400_001F, 12) => Self::LifetimeAtLeast {
                seconds: i32::from_le_bytes(payload[0..4].try_into().unwrap()),
            },
            _ => Self::Raw {
                typ,
                payload: payload.to_vec(),
            },
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut payload = Vec::new();
        let typ = match self {
            Self::Unused00 { flag, pad } => {
                payload.push(*flag);
                payload.extend_from_slice(pad);
                0x0400_0001
            }
            Self::DamageAtLeast {
                damage,
                recv_or_give,
                pad,
            } => {
                payload.extend_from_slice(&damage.to_le_bytes());
                payload.push(*recv_or_give);
                payload.extend_from_slice(pad);
                0x0400_0002
            }
            Self::NearbyCharsCount {
                distance_m,
                is_allied,
                pad1,
                level_diff_min,
                level_diff_max,
                min_count,
            } => {
                payload.extend_from_slice(&distance_m.to_le_bytes());
                payload.push(*is_allied);
                payload.push(*pad1);
                payload.extend_from_slice(&level_diff_min.to_le_bytes());
                payload.extend_from_slice(&level_diff_max.to_le_bytes());
                payload.extend_from_slice(&min_count.to_le_bytes());
                0x0400_0003
            }
            Self::LegacyNearbyChars16 {
                distance_m,
                is_allied,
                level_diff,
                min_count,
            } => {
                payload.extend_from_slice(&distance_m.to_le_bytes());
                payload.push(*is_allied);
                payload.push(*level_diff as u8);
                payload.extend_from_slice(&min_count.to_le_bytes());
                0x0400_0003
            }
            Self::DistanceFromSpawnAtLeast { distance_m } => {
                payload.extend_from_slice(&distance_m.to_le_bytes());
                0x0400_0004
            }
            Self::TargetDistance {
                distance_m,
                more_less,
                pad,
            } => {
                payload.extend_from_slice(&distance_m.to_le_bytes());
                payload.push(*more_less);
                payload.extend_from_slice(pad);
                0x0400_0005
            }
            Self::TargetStat {
                ab_type,
                pad1,
                diff,
                more_less,
                pad2,
            } => {
                payload.push(*ab_type);
                payload.extend_from_slice(pad1);
                payload.extend_from_slice(&diff.to_le_bytes());
                payload.push(*more_less);
                payload.extend_from_slice(pad2);
                0x0400_0006
            }
            Self::SelfHpPercent {
                hp_pct,
                more_less,
                pad,
            } => {
                payload.extend_from_slice(&hp_pct.to_le_bytes());
                payload.push(*more_less);
                payload.extend_from_slice(pad);
                0x0400_0007
            }
            Self::RandomPercent { percent, pad } => {
                payload.push(*percent);
                payload.extend_from_slice(pad);
                0x0400_0008
            }
            Self::FindNearbyChar {
                distance_m,
                level_diff_min,
                level_diff_max,
                is_allied,
                pad,
            } => {
                payload.extend_from_slice(&distance_m.to_le_bytes());
                payload.extend_from_slice(&level_diff_min.to_le_bytes());
                payload.extend_from_slice(&level_diff_max.to_le_bytes());
                payload.push(*is_allied);
                payload.extend_from_slice(pad);
                0x0400_0009
            }
            Self::AttackerNotCurrentTarget => 0x0400_000A,
            Self::AttackerVsTargetStat {
                ab_type,
                more_less,
                pad,
            } => {
                payload.push(*ab_type);
                payload.push(*more_less);
                payload.extend_from_slice(pad);
                0x0400_000B
            }
            Self::AttackerStatNoTarget {
                ab_type,
                pad1,
                value,
                more_less,
                pad2,
            } => {
                payload.push(*ab_type);
                payload.extend_from_slice(pad1);
                payload.extend_from_slice(&value.to_le_bytes());
                payload.push(*more_less);
                payload.extend_from_slice(pad2);
                0x0400_000C
            }
            Self::InGameDayNight { when, pad } => {
                payload.push(*when);
                payload.extend_from_slice(pad);
                0x0400_000D
            }
            Self::HasStatus {
                check_target,
                status_type,
                have,
                pad,
            } => {
                payload.push(*check_target);
                payload.push(*status_type);
                payload.push(*have);
                payload.push(*pad);
                0x0400_000E
            }
            Self::NpcVar {
                var_no,
                pad1,
                value,
                op,
                pad2,
            } => {
                payload.extend_from_slice(&var_no.to_le_bytes());
                payload.extend_from_slice(pad1);
                payload.extend_from_slice(&value.to_le_bytes());
                payload.push(*op);
                payload.extend_from_slice(pad2);
                0x0400_000F
            }
            Self::WorldVar {
                var_no,
                pad1,
                value,
                op,
                pad2,
            } => {
                payload.extend_from_slice(&var_no.to_le_bytes());
                payload.extend_from_slice(pad1);
                payload.extend_from_slice(&value.to_le_bytes());
                payload.push(*op);
                payload.extend_from_slice(pad2);
                0x0400_0010
            }
            Self::EconomyVar {
                var_no,
                pad1,
                value,
                op,
                pad2,
            } => {
                payload.extend_from_slice(&var_no.to_le_bytes());
                payload.extend_from_slice(pad1);
                payload.extend_from_slice(&value.to_le_bytes());
                payload.push(*op);
                payload.extend_from_slice(pad2);
                0x0400_0011
            }
            Self::SelectNpc { npc_id } => {
                payload.extend_from_slice(&npc_id.to_le_bytes());
                0x0400_0012
            }
            Self::OwnerDistance {
                distance_m,
                op,
                pad,
            } => {
                payload.extend_from_slice(&distance_m.to_le_bytes());
                payload.push(*op);
                payload.extend_from_slice(pad);
                0x0400_0013
            }
            Self::ZoneTimeRange {
                start_time,
                end_time,
            } => {
                payload.extend_from_slice(&start_time.to_le_bytes());
                payload.extend_from_slice(&end_time.to_le_bytes());
                0x0400_0014
            }
            Self::SelfStat {
                ab_type,
                pad1,
                value,
                op,
                pad2,
            } => {
                payload.push(*ab_type);
                payload.extend_from_slice(pad1);
                payload.extend_from_slice(&value.to_le_bytes());
                payload.push(*op);
                payload.extend_from_slice(pad2);
                0x0400_0015
            }
            Self::NoOwner => 0x0400_0016,
            Self::OwnerHasTarget => 0x0400_0017,
            Self::WorldTimeRange {
                start_time,
                end_time,
            } => {
                payload.extend_from_slice(&start_time.to_le_bytes());
                payload.extend_from_slice(&end_time.to_le_bytes());
                0x0400_0018
            }
            Self::RealClockDate {
                date,
                hour1,
                min1,
                hour2,
                min2,
                pad,
            } => {
                payload.push(*date);
                payload.push(*hour1);
                payload.push(*min1);
                payload.push(*hour2);
                payload.push(*min2);
                payload.extend_from_slice(pad);
                0x0400_0019
            }
            Self::RealClockWeekday {
                weekday,
                hour1,
                min1,
                hour2,
                min2,
                pad,
            } => {
                payload.push(*weekday);
                payload.push(*hour1);
                payload.push(*min1);
                payload.push(*hour2);
                payload.push(*min2);
                payload.extend_from_slice(pad);
                0x0400_001A
            }
            Self::ChannelRange { x, y } => {
                payload.extend_from_slice(&x.to_le_bytes());
                payload.extend_from_slice(&y.to_le_bytes());
                0x0400_001B
            }
            Self::NearbyCharsCompare {
                distance_m,
                is_allied,
                pad1,
                level_diff_min,
                level_diff_max,
                chr_num,
                op,
                pad2,
            } => {
                payload.extend_from_slice(&distance_m.to_le_bytes());
                payload.push(*is_allied);
                payload.push(*pad1);
                payload.extend_from_slice(&level_diff_min.to_le_bytes());
                payload.extend_from_slice(&level_diff_max.to_le_bytes());
                payload.extend_from_slice(&chr_num.to_le_bytes());
                payload.push(*op);
                payload.extend_from_slice(pad2);
                0x0400_001C
            }
            Self::MobVar {
                var_no,
                pad1,
                value,
                op,
                pad2,
            } => {
                payload.extend_from_slice(&var_no.to_le_bytes());
                payload.extend_from_slice(pad1);
                payload.extend_from_slice(&value.to_le_bytes());
                payload.push(*op);
                payload.extend_from_slice(pad2);
                0x0400_001D
            }
            Self::IsClanMaster { target_type, pad } => {
                payload.push(*target_type);
                payload.extend_from_slice(pad);
                0x0400_001E
            }
            Self::LifetimeAtLeast { seconds } => {
                payload.extend_from_slice(&seconds.to_le_bytes());
                0x0400_001F
            }
            Self::Raw { typ, payload: raw } => {
                payload.extend_from_slice(raw);
                *typ
            }
        };

        let size = (8 + payload.len()) as u32;
        let mut out = Vec::with_capacity(size as usize);
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&typ.to_le_bytes());
        out.extend_from_slice(&payload);
        out
    }

    pub fn title(&self) -> &'static str {
        match self {
            Self::Unused00 { .. } => "Unused (AICOND_00)",
            Self::DamageAtLeast { .. } => "Damage Taken",
            Self::NearbyCharsCount { .. } => "Nearby Characters >= Count",
            Self::LegacyNearbyChars16 { .. } => "Nearby Characters (Legacy 16B)",
            Self::DistanceFromSpawnAtLeast { .. } => "Distance From Spawn",
            Self::TargetDistance { .. } => "Distance to Target",
            Self::TargetStat { .. } => "Target Stat",
            Self::SelfHpPercent { .. } => "Self HP %",
            Self::RandomPercent { .. } => "Random Chance %",
            Self::FindNearbyChar { .. } => "Find Nearby Character",
            Self::AttackerNotCurrentTarget => "Attacker != Current Target",
            Self::AttackerVsTargetStat { .. } => "Attacker vs Target Stat",
            Self::AttackerStatNoTarget { .. } => "Attacker Stat (No Target)",
            Self::InGameDayNight { .. } => "In-Game Day / Night",
            Self::HasStatus { .. } => "Buff / Debuff Status",
            Self::NpcVar { .. } => "Selected NPC Variable",
            Self::WorldVar { .. } => "World Variable",
            Self::EconomyVar { .. } => "Economy Variable",
            Self::SelectNpc { .. } => "Select Local NPC",
            Self::OwnerDistance { .. } => "Distance to Summoner",
            Self::ZoneTimeRange { .. } => "Zone Time Range",
            Self::SelfStat { .. } => "Self Stat",
            Self::NoOwner => "Has No Summoner",
            Self::OwnerHasTarget => "Summoner Has Target",
            Self::WorldTimeRange { .. } => "World Time Range",
            Self::RealClockDate { .. } => "Server Real-World Clock (Date)",
            Self::RealClockWeekday { .. } => "Server Real-World Clock (Weekday)",
            Self::ChannelRange { .. } => "Channel Server Range",
            Self::NearbyCharsCompare { .. } => "Compare Nearby Character Count",
            Self::MobVar { .. } => "Monster AI Variable",
            Self::IsClanMaster { .. } => "Is Clan Master",
            Self::LifetimeAtLeast { .. } => "Monster Summon Lifetime",
            Self::Raw { typ, .. } => match *typ {
                0x0400_0020 => "Null Condition (0x20)",
                _ => "Unknown Condition",
            },
        }
    }

    pub fn describe(&self, npc_name: &dyn Fn(i32) -> Option<String>) -> String {
        match self {
            Self::Unused00 { .. } => "Unused condition (always false)".into(),
            Self::DamageAtLeast {
                damage,
                recv_or_give,
                ..
            } => {
                if *recv_or_give == 0 {
                    format!("damage taken >= {damage}")
                } else {
                    format!("damage given >= {damage} (always false in C++)")
                }
            }
            Self::NearbyCharsCount {
                distance_m,
                is_allied,
                level_diff_min,
                level_diff_max,
                min_count,
                ..
            } => {
                let who = if *is_allied != 0 { "allies" } else { "enemies" };
                format!(
                    ">= {min_count} {who} within {distance_m}m (lv diff {level_diff_min}..{level_diff_max})"
                )
            }
            Self::LegacyNearbyChars16 {
                distance_m,
                is_allied,
                level_diff,
                min_count,
            } => {
                let who = if *is_allied != 0 { "allies" } else { "enemies" };
                format!("(LEGACY 16B) >= {min_count} {who} within {distance_m}m (lv diff {level_diff})")
            }
            Self::DistanceFromSpawnAtLeast { distance_m } => {
                format!("moved >= {distance_m}m from spawn")
            }
            Self::TargetDistance {
                distance_m,
                more_less,
                ..
            } => {
                let op = if *more_less != 0 { "<=" } else { ">=" };
                format!("target distance {op} {distance_m}m")
            }
            Self::TargetStat {
                ab_type,
                diff,
                more_less,
                ..
            } => {
                let op = if *more_less != 0 { "<=" } else { ">=" };
                format!("target {} {op} {diff}", fmt_stat(*ab_type))
            }
            Self::SelfHpPercent {
                hp_pct, more_less, ..
            } => {
                let op = if *more_less != 0 { "<=" } else { ">=" };
                format!("self HP {op} {hp_pct}%")
            }
            Self::RandomPercent { percent, .. } => format!("{percent}% random chance"),
            Self::FindNearbyChar {
                distance_m,
                level_diff_min,
                level_diff_max,
                is_allied,
                ..
            } => {
                let who = if *is_allied != 0 { "ally" } else { "enemy" };
                format!("find {who} within {distance_m}m (lv diff {level_diff_min}..{level_diff_max})")
            }
            Self::AttackerNotCurrentTarget => "attacker != current target".into(),
            Self::AttackerVsTargetStat {
                ab_type, more_less, ..
            } => {
                let op = if *more_less != 0 { "<" } else { ">" };
                format!("attacker {} {op} target's", fmt_stat(*ab_type))
            }
            Self::AttackerStatNoTarget {
                ab_type,
                value,
                more_less,
                ..
            } => {
                let op = if *more_less != 0 { "<=" } else { ">=" };
                format!("no target & attacker {} {op} {value}", fmt_stat(*ab_type))
            }
            Self::InGameDayNight { when, .. } => {
                let s = if *when == 0 { "Day" } else { "Night" };
                format!("in-game time is {s}")
            }
            Self::HasStatus {
                check_target,
                status_type,
                have,
                ..
            } => {
                let who = if *check_target != 0 { "target" } else { "self" };
                let kind = match status_type {
                    0 => "harmful effect",
                    1 => "beneficial effect",
                    _ => "any effect",
                };
                let verb = if *have != 0 { "has" } else { "lacks" };
                format!("{who} {verb} {kind}")
            }
            Self::NpcVar {
                var_no, value, op, ..
            } => {
                format!("selected NPC var[{var_no}] {} {value}", fmt_cmp(*op))
            }
            Self::WorldVar {
                var_no, value, op, ..
            } => {
                format!("world var[{var_no}] {} {value}", fmt_cmp(*op))
            }
            Self::EconomyVar {
                var_no, value, op, ..
            } => {
                format!("economy var[{var_no}] {} {value}", fmt_cmp(*op))
            }
            Self::SelectNpc { npc_id } => {
                if let Some(name) = npc_name(*npc_id) {
                    format!("select NPC #{npc_id} ({name})")
                } else {
                    format!("select NPC #{npc_id}")
                }
            }
            Self::OwnerDistance { distance_m, op, .. } => {
                format!("distance to summoner {} {distance_m}m", fmt_cmp(*op))
            }
            Self::ZoneTimeRange {
                start_time,
                end_time,
            } => format!("zone time in {start_time}..={end_time}"),
            Self::SelfStat {
                ab_type, value, op, ..
            } => {
                format!("self {} {} {value}", fmt_stat(*ab_type), fmt_cmp(*op))
            }
            Self::NoOwner => "has no summoner/owner".into(),
            Self::OwnerHasTarget => "summoner has a target".into(),
            Self::WorldTimeRange {
                start_time,
                end_time,
            } => format!("world time in {start_time}..={end_time}"),
            Self::RealClockDate {
                date,
                hour1,
                min1,
                hour2,
                min2,
                ..
            } => {
                let day = if *date == 0 {
                    "daily".to_string()
                } else {
                    format!("day {date}")
                };
                format!("server clock ({day}) {hour1:02}:{min1:02}..{hour2:02}:{min2:02}")
            }
            Self::RealClockWeekday {
                weekday,
                hour1,
                min1,
                hour2,
                min2,
                ..
            } => {
                let wd = weekday_name(*weekday);
                format!("server clock ({wd}) {hour1:02}:{min1:02}..{hour2:02}:{min2:02}")
            }
            Self::ChannelRange { x, y } => format!("channel ({x}..{y})"),
            Self::NearbyCharsCompare {
                distance_m,
                is_allied,
                level_diff_min,
                level_diff_max,
                chr_num,
                op,
                ..
            } => {
                let who = if *is_allied != 0 { "allies" } else { "enemies" };
                format!(
                    "{who} within {distance_m}m (lv {level_diff_min}..{level_diff_max}) {} {chr_num}",
                    fmt_cmp(*op)
                )
            }
            Self::MobVar {
                var_no, value, op, ..
            } => format!("self var[{var_no}] {} {value}", fmt_cmp(*op)),
            Self::IsClanMaster { target_type, .. } => {
                let who = if *target_type == 0 {
                    "attacker"
                } else {
                    "target"
                };
                format!("{who} is clan master")
            }
            Self::LifetimeAtLeast { seconds } => {
                format!("monster-summon age >= {seconds}s")
            }
            Self::Raw { typ, payload } => format!("raw 0x{typ:08X} ({}B)", 8 + payload.len()),
        }
    }

    fn collect_issues(
        &self,
        pattern: usize,
        event: usize,
        selected_npc: Option<i32>,
        out: &mut Vec<ValidationIssue>,
    ) {
        match self {
            Self::LegacyNearbyChars16 { .. } => out.push(ValidationIssue {
                severity: IssueSeverity::Error,
                pattern,
                event,
                message: "Uses legacy 16-byte AICOND_02, which C++ CAI_EVENT::Load rejects (< sizeof(AICOND02)). Replace with Nearby Characters >= Count (20B).".into(),
            }),
            Self::RealClockDate {
                hour1,
                min1,
                hour2,
                min2,
                ..
            }
            | Self::RealClockWeekday {
                hour1,
                min1,
                hour2,
                min2,
                ..
            } => {
                let from = (*hour1 as i32) * 60 + (*min1 as i32);
                let to = (*hour2 as i32) * 60 + (*min2 as i32);
                if to < from {
                    out.push(ValidationIssue {
                        severity: IssueSeverity::Error,
                        pattern,
                        event,
                        message: "End time is earlier than start time; F_AICOND_24/25 checks wMin >= wFrom && wMin <= wTo and will never pass across midnight.".into(),
                    });
                } else if to - from <= 5 {
                    out.push(ValidationIssue {
                        severity: IssueSeverity::Warning,
                        pattern,
                        event,
                        message: format!(
                            "Narrow real-world clock window ({hour1:02}:{min1:02}-{hour2:02}:{min2:02}, {} min). If the server is not running during those exact minutes, this event is skipped.",
                            to - from + 1
                        ),
                    });
                }
            }
            Self::NpcVar { var_no, .. } => {
                if selected_npc.is_none() {
                    out.push(ValidationIssue {
                        severity: IssueSeverity::Error,
                        pattern,
                        event,
                        message: "Check Selected NPC Variable requires a Select Local NPC condition earlier in the same event.".into(),
                    });
                }
                if !(0..20).contains(var_no) {
                    out.push(ValidationIssue {
                        severity: IssueSeverity::Error,
                        pattern,
                        event,
                        message: format!("NPC var {var_no} is out of range (MAX_OBJ_VAR_CNT is 0..19)."),
                    });
                }
            }
            Self::MobVar { var_no, .. } if !(0..5).contains(var_no) => {
                out.push(ValidationIssue {
                    severity: IssueSeverity::Error,
                    pattern,
                    event,
                    message: format!("Monster AI var {var_no} is out of range (MAX_MOB_VAR_CNT is 0..4)."),
                });
            }
            Self::ChannelRange { x, y } if x < y => out.push(ValidationIssue {
                severity: IssueSeverity::Warning,
                pattern,
                event,
                message: format!("Server F_AICOND_26 checks (nX >= ch && nY <= ch): with nX={x} < nY={y}, this is always false on the server."),
            }),
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------
// Actions (AIACT_00 .. AIACT_37)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiAction {
    /// `AIACT_00` (`0x0B000001`, 8B) — Stop moving / idle.
    Stop,
    /// `AIACT_01` (`0x0B000002`, 12B) — Play emotion animation.
    Emotion { action: u8, pad: [u8; 3] },
    /// `AIACT_02` (`0x0B000003`, 12B) — Say local chat line from `AI_s.STB`.
    SayLocal { str_id: i32 },
    /// Legacy inline-string `AIACT_02` (`0x0B000003`, != 12B).
    LegacySayInline { raw: Vec<u8> },
    /// `AIACT_03` (`0x0B000004`, 16B) — Wander near current position (server clamps 1..15m).
    WanderCurrent {
        distance_m: i32,
        speed: u8,
        pad: [u8; 3],
    },
    /// `AIACT_04` (`0x0B000005`, 16B) — Wander near spawn position.
    WanderSpawn {
        distance_m: i32,
        speed: u8,
        pad: [u8; 3],
    },
    /// `AIACT_05` (`0x0B000006`, 12B) — Move near found character (`m_pFindCHAR`).
    MoveToFound { speed: u8, pad: [u8; 3] },
    /// `AIACT_06` (`0x0B000007`, 16B) — Attack enemy with highest/lowest stat in range.
    AttackByStat {
        distance_m: i32,
        ab_type: u8,
        more_less: u8,
        pad: [u8; 2],
    },
    /// `AIACT_07` (`0x0B000008`, 8B) — Special attack.
    SpecialAttack,
    /// `AIACT_08` (`0x0B000009`, 16B) — Flee away from target.
    FleeFromTarget {
        distance_m: i32,
        speed: u8,
        pad: [u8; 3],
    },
    /// `AIACT_09` (`0x0B00000A`, 12B) — Transform into monster `monster_id`.
    TransformInto { monster_id: u16, pad: [u8; 2] },
    /// `AIACT_10` (`0x0B00000B`, 12B) — Summon monster `monster_id` at self (no owner).
    SummonSelf { monster_id: u16, pad: [u8; 2] },
    /// `AIACT_11` (`0x0B00000C`, 16B) — Call up to `count` idle allies in `distance_m` to attack target.
    CallAllies { distance_m: i32, count: i32 },
    /// `AIACT_12` (`0x0B00000D`, 8B) — Attack nearest character (`m_pNearCHAR`).
    AttackNearest,
    /// `AIACT_13` (`0x0B00000E`, 8B) — Attack found character (`m_pFindCHAR`).
    AttackFound,
    /// `AIACT_14` (`0x0B00000F`, 12B) — Call same-type idle allies in `distance_m` to attack target.
    CallSameAllies { distance_m: i32 },
    /// `AIACT_15` (`0x0B000010`, 8B) — Retaliate against attacker (`m_pDestCHAR`).
    Retaliate,
    /// `AIACT_16` (`0x0B000011`, 12B) — Leash / run away toward spawn.
    RunAwayToSpawn { distance_m: i32 },
    /// `AIACT_17` (`0x0B000012`, 20B/24B) — Randomly drop 1 of 5 packed items (`type*1000+id`).
    DropRandomItem {
        items: [i16; 5],
        pad_short: [u8; 2],
        to_owner: Option<i32>,
    },
    /// Legacy 32-byte `AIACT_17` (RoseZA int[5] + int to_owner).
    LegacyDropItem32 { items: [i32; 5], to_owner: i32 },
    /// `AIACT_18` (`0x0B000013`, 16B) — Call `count` idle monsters of `monster_id` within `distance_m`.
    CallSpecificMonster {
        monster_id: u16,
        count: u16,
        distance_m: i32,
    },
    /// `AIACT_19` (`0x0B000014`, 8B) — Attack nearest character (`m_pNearCHAR`).
    AttackNearest19,
    /// `AIACT_20` (`0x0B000015`, 16B) — Summon monster near self/attacker/target.
    SummonNear {
        monster_id: u16,
        pos: u8, // 0 = self, 1 = attacker, 2 = target
        pad: u8,
        distance_m: i32,
    },
    /// `AIACT_21` (`0x0B000016`, 8B) — Unused.
    Unused21,
    /// `AIACT_22` (`0x0B000017`, 8B) — Unused.
    Unused22,
    /// `AIACT_23` (`0x0B000018`, 8B) — Despawn / self-destruct (`Add_DAMAGE(HP + 1)`).
    Suicide,
    /// `AIACT_24` (`0x0B000019`, 16B) — Cast skill (`skill_id`) with motion (`motion_id`).
    CastSkill {
        target: u8, // 0 = found char, 1 = current target, 2 = self
        pad1: u8,
        skill_id: i16,
        motion_id: i16,
        pad2: [u8; 2],
    },
    /// `AIACT_25` (`0x0B00001A`, 20B) — Modify selected NPC variable.
    SetNpcVar {
        var_no: i16,
        pad1: [u8; 2],
        value: i32,
        op: u8,
        pad2: [u8; 3],
    },
    /// `AIACT_26` (`0x0B00001B`, 20B) — Modify world variable.
    SetWorldVar {
        var_no: i16,
        pad1: [u8; 2],
        value: i32,
        op: u8,
        pad2: [u8; 3],
    },
    /// `AIACT_27` (`0x0B00001C`, 20B) — Modify economy variable.
    SetEconomyVar {
        var_no: i16,
        pad1: [u8; 2],
        value: i32,
        op: u8,
        pad2: [u8; 3],
    },
    /// `AIACT_28` (`0x0B00001D`, 16B) — Chat / Shout / World Announce from `AI_s.STB`.
    Announce {
        msg_type: u8, // 0 = local, 1 = zone shout, 2 = world announce
        pad: [u8; 3],
        str_id: i32,
    },
    /// `AIACT_29` (`0x0B00001E`, 8B) — Move to summoner/owner.
    FollowOwner,
    /// `AIACT_30` (`0x0B00001F`, variable) — Execute QSD trigger by name.
    RunTrigger {
        trigger: String,
        trailing_pad: Vec<u8>,
    },
    /// `AIACT_31` (`0x0B000020`, 8B) — Share/attack summoner's target.
    AttackOwnerTarget,
    /// `AIACT_32` (`0x0B000021`, 12B) — Zone PK flag On/Off (commented out in current server).
    SetZonePk {
        zone_no: i16,
        on_off: u8,
        pad: u8,
    },
    /// `AIACT_33` (`0x0B000022`, 12B) — Zone spawn system Off/On/Toggle.
    SetZoneRegen {
        zone_no: i16,
        op: u8, // 0 = Off, 1 = On, 2 = Toggle
        pad: u8,
    },
    /// `AIACT_34` (`0x0B000023`, 12B) — Give item (`type*1000+id`) directly to summoner.
    GiveOwnerItem { item_no: i16, count: i16 },
    /// `AIACT_35` (`0x0B000024`, 20B) — Modify monster AI variable (`0..4`).
    SetMobVar {
        var_no: i16,
        pad1: [u8; 2],
        value: i32,
        op: u8,
        pad2: [u8; 3],
    },
    /// `AIACT_36` (`0x0B000025`, 12B) — Summon monster at self, optionally owned by caller.
    SummonSelfOwned {
        monster_id: u16,
        master: u8, // 0 = independent, 1 = owned by self
        pad: u8,
    },
    /// `AIACT_37` (`0x0B000026`, 20B) — Summon monster near self/attacker/target, optionally owned.
    SummonNearOwned {
        monster_id: u16,
        pos: u8,
        pad1: u8,
        distance: i32, // Note: cai_file.cpp does NOT multiply AIACT_37 distance by 100
        master: u8,
        pad2: [u8; 3],
    },
    Raw { typ: u32, payload: Vec<u8> },
}

#[derive(Debug, Clone, Copy)]
pub struct ActionTemplate {
    pub id: &'static str,
    pub label: &'static str,
    pub summary: &'static str,
    pub category: Category,
    pub build: fn() -> AiAction,
}

pub const ACTION_PALETTE: &[ActionTemplate] = &[
    ActionTemplate {
        id: "set_npc_var",
        label: "Set Selected NPC Variable",
        summary: "Sets/adds/subtracts a variable on the NPC chosen by Select Local NPC (var 0 opens/closes quest).",
        category: Category::NpcAndVariables,
        build: || AiAction::SetNpcVar {
            var_no: 0,
            pad1: [0; 2],
            value: 1,
            op: MutOp::Set as u8,
            pad2: [0; 3],
        },
    },
    ActionTemplate {
        id: "set_mob_var",
        label: "Set Monster AI Variable",
        summary: "Sets/adds/subtracts this monster's own variable (0..4).",
        category: Category::NpcAndVariables,
        build: || AiAction::SetMobVar {
            var_no: 0,
            pad1: [0; 2],
            value: 1,
            op: MutOp::Set as u8,
            pad2: [0; 3],
        },
    },
    ActionTemplate {
        id: "set_world_var",
        label: "Set World Variable",
        summary: "Modifies a global world variable.",
        category: Category::NpcAndVariables,
        build: || AiAction::SetWorldVar {
            var_no: 0,
            pad1: [0; 2],
            value: 1,
            op: MutOp::Set as u8,
            pad2: [0; 3],
        },
    },
    ActionTemplate {
        id: "announce",
        label: "Announce / Shout (AI_s.STB)",
        summary: "Sends local chat, zone shout, or world announcement using AI_s.STB.",
        category: Category::MessagesAndTriggers,
        build: || AiAction::Announce {
            msg_type: 1,
            pad: [0; 3],
            str_id: 1,
        },
    },
    ActionTemplate {
        id: "say_local",
        label: "Say Local Chat (AI_s.STB)",
        summary: "Speaks a line in local chat from AI_s.STB.",
        category: Category::MessagesAndTriggers,
        build: || AiAction::SayLocal { str_id: 1 },
    },
    ActionTemplate {
        id: "run_trigger",
        label: "Run QSD Quest Trigger",
        summary: "Executes a named QSD trigger (AIACT_30).",
        category: Category::MessagesAndTriggers,
        build: || AiAction::RunTrigger {
            trigger: String::new(),
            trailing_pad: Vec::new(),
        },
    },
    ActionTemplate {
        id: "set_zone_regen",
        label: "Toggle Zone Monster Spawns",
        summary: "Turns monster regen on/off/toggle in current or specified zone.",
        category: Category::MessagesAndTriggers,
        build: || AiAction::SetZoneRegen {
            zone_no: 0,
            op: 1,
            pad: 0,
        },
    },
    ActionTemplate {
        id: "cast_skill",
        label: "Cast Skill",
        summary: "Casts a skill from LIST_SKILL on found char, current target, or self.",
        category: Category::SkillsAndActions,
        build: || AiAction::CastSkill {
            target: 1,
            pad1: 0,
            skill_id: 1,
            motion_id: -1,
            pad2: [0; 2],
        },
    },
    ActionTemplate {
        id: "attack_nearest",
        label: "Attack Nearest Character",
        summary: "Attacks the nearest character found by an earlier condition.",
        category: Category::SkillsAndActions,
        build: || AiAction::AttackNearest,
    },
    ActionTemplate {
        id: "attack_found",
        label: "Attack Found Character",
        summary: "Attacks the character matched by an earlier condition.",
        category: Category::SkillsAndActions,
        build: || AiAction::AttackFound,
    },
    ActionTemplate {
        id: "retaliate",
        label: "Attack Attacker (Retaliate)",
        summary: "Switches target to whoever just hit this monster.",
        category: Category::SkillsAndActions,
        build: || AiAction::Retaliate,
    },
    ActionTemplate {
        id: "attack_by_stat",
        label: "Attack Highest/Lowest Stat Enemy",
        summary: "Finds and attacks the enemy with highest or lowest stat within range.",
        category: Category::SkillsAndActions,
        build: || AiAction::AttackByStat {
            distance_m: 15,
            ab_type: 0,
            more_less: 1,
            pad: [0; 2],
        },
    },
    ActionTemplate {
        id: "special_attack",
        label: "Special Attack",
        summary: "Performs the monster's special attack.",
        category: Category::SkillsAndActions,
        build: || AiAction::SpecialAttack,
    },
    ActionTemplate {
        id: "call_allies",
        label: "Call Nearby Allies to Help",
        summary: "Orders idle allies within distance to attack current target.",
        category: Category::SkillsAndActions,
        build: || AiAction::CallAllies {
            distance_m: 15,
            count: 3,
        },
    },
    ActionTemplate {
        id: "call_same_allies",
        label: "Call Same-Type Allies",
        summary: "Orders idle monsters of the same NPC ID within distance to assist.",
        category: Category::SkillsAndActions,
        build: || AiAction::CallSameAllies { distance_m: 15 },
    },
    ActionTemplate {
        id: "call_specific_monster",
        label: "Call Specific Monster ID",
        summary: "Orders idle monsters of a specific NPC ID within distance to assist.",
        category: Category::SkillsAndActions,
        build: || AiAction::CallSpecificMonster {
            monster_id: 1,
            count: 3,
            distance_m: 15,
        },
    },
    ActionTemplate {
        id: "attack_owner_target",
        label: "Attack Summoner's Target",
        summary: "Shares and attacks the summoner/owner's current target.",
        category: Category::SkillsAndActions,
        build: || AiAction::AttackOwnerTarget,
    },
    ActionTemplate {
        id: "wander_current",
        label: "Wander Near Current Pos",
        summary: "Moves randomly within Distance meters of current location.",
        category: Category::Movement,
        build: || AiAction::WanderCurrent {
            distance_m: 5,
            speed: 0,
            pad: [0; 3],
        },
    },
    ActionTemplate {
        id: "wander_spawn",
        label: "Wander Near Spawn Pos",
        summary: "Moves randomly within Distance meters of spawn point.",
        category: Category::Movement,
        build: || AiAction::WanderSpawn {
            distance_m: 6,
            speed: 0,
            pad: [0; 3],
        },
    },
    ActionTemplate {
        id: "move_to_found",
        label: "Move Near Found Character",
        summary: "Moves to within ~2m of the character matched by a condition.",
        category: Category::Movement,
        build: || AiAction::MoveToFound {
            speed: 1,
            pad: [0; 3],
        },
    },
    ActionTemplate {
        id: "flee_from_target",
        label: "Flee From Target",
        summary: "Runs directly away from the current target.",
        category: Category::Movement,
        build: || AiAction::FleeFromTarget {
            distance_m: 10,
            speed: 1,
            pad: [0; 3],
        },
    },
    ActionTemplate {
        id: "run_away_spawn",
        label: "Leash / Run Toward Spawn",
        summary: "Breaks combat and runs back toward spawn.",
        category: Category::Movement,
        build: || AiAction::RunAwayToSpawn { distance_m: 10 },
    },
    ActionTemplate {
        id: "follow_owner",
        label: "Follow Summoner / Owner",
        summary: "Moves toward the character that summoned this monster.",
        category: Category::Movement,
        build: || AiAction::FollowOwner,
    },
    ActionTemplate {
        id: "stop",
        label: "Stop Moving",
        summary: "Sets command to STOP.",
        category: Category::Movement,
        build: || AiAction::Stop,
    },
    ActionTemplate {
        id: "emotion",
        label: "Play Emotion Animation",
        summary: "Plays an emotion index.",
        category: Category::Movement,
        build: || AiAction::Emotion {
            action: 0,
            pad: [0; 3],
        },
    },
    ActionTemplate {
        id: "summon_near",
        label: "Summon Monster Near Target/Self",
        summary: "Spawns a monster near self, attacker, or target.",
        category: Category::SpawningAndDrops,
        build: || AiAction::SummonNear {
            monster_id: 1,
            pos: 0,
            pad: 0,
            distance_m: 3,
        },
    },
    ActionTemplate {
        id: "summon_near_owned",
        label: "Summon Monster Near (With Owner Option)",
        summary: "Spawns a monster near self/attacker/target, optionally owned by caller.",
        category: Category::SpawningAndDrops,
        build: || AiAction::SummonNearOwned {
            monster_id: 1,
            pos: 0,
            pad1: 0,
            distance: 300,
            master: 1,
            pad2: [0; 3],
        },
    },
    ActionTemplate {
        id: "summon_self",
        label: "Summon Monster At Self",
        summary: "Spawns a monster right beside self (no owner).",
        category: Category::SpawningAndDrops,
        build: || AiAction::SummonSelf {
            monster_id: 1,
            pad: [0; 2],
        },
    },
    ActionTemplate {
        id: "summon_self_owned",
        label: "Summon Monster At Self (Owned)",
        summary: "Spawns a monster beside self, optionally owned by caller.",
        category: Category::SpawningAndDrops,
        build: || AiAction::SummonSelfOwned {
            monster_id: 1,
            master: 1,
            pad: 0,
        },
    },
    ActionTemplate {
        id: "transform_into",
        label: "Transform Into Monster",
        summary: "Replaces self with another monster row ID.",
        category: Category::SpawningAndDrops,
        build: || AiAction::TransformInto {
            monster_id: 1,
            pad: [0; 2],
        },
    },
    ActionTemplate {
        id: "suicide",
        label: "Self-Destruct / Despawn",
        summary: "Kills/despawns this monster immediately.",
        category: Category::SpawningAndDrops,
        build: || AiAction::Suicide,
    },
    ActionTemplate {
        id: "drop_random_item",
        label: "Drop Random Item (5 Slots)",
        summary: "Picks 1 of 5 packed item slots (type*1000+id) and drops it.",
        category: Category::SpawningAndDrops,
        build: || AiAction::DropRandomItem {
            items: [-1; 5],
            pad_short: [0; 2],
            to_owner: Some(1),
        },
    },
    ActionTemplate {
        id: "give_owner_item",
        label: "Give Item to Summoner",
        summary: "Grants an item directly to this monster's caller.",
        category: Category::SpawningAndDrops,
        build: || AiAction::GiveOwnerItem {
            item_no: 10001,
            count: 1,
        },
    },
];

impl AiAction {
    pub fn from_raw(rec: &[u8]) -> Self {
        let mut r = Cursor::new(rec);
        let size = r.read_u32::<LittleEndian>().unwrap_or(0);
        let typ = r.read_u32::<LittleEndian>().unwrap_or(0);
        let payload = &rec[8..];

        match (typ, size) {
            (0x0B00_0001, 8) => Self::Stop,
            (0x0B00_0002, 12) => Self::Emotion {
                action: payload[0],
                pad: [payload[1], payload[2], payload[3]],
            },
            (0x0B00_0003, 12) => Self::SayLocal {
                str_id: i32::from_le_bytes(payload[0..4].try_into().unwrap()),
            },
            (0x0B00_0003, _) => Self::LegacySayInline {
                raw: payload.to_vec(),
            },
            (0x0B00_0004, 16) => Self::WanderCurrent {
                distance_m: i32::from_le_bytes(payload[0..4].try_into().unwrap()),
                speed: payload[4],
                pad: [payload[5], payload[6], payload[7]],
            },
            (0x0B00_0005, 16) => Self::WanderSpawn {
                distance_m: i32::from_le_bytes(payload[0..4].try_into().unwrap()),
                speed: payload[4],
                pad: [payload[5], payload[6], payload[7]],
            },
            (0x0B00_0006, 12) => Self::MoveToFound {
                speed: payload[0],
                pad: [payload[1], payload[2], payload[3]],
            },
            (0x0B00_0007, 16) => Self::AttackByStat {
                distance_m: i32::from_le_bytes(payload[0..4].try_into().unwrap()),
                ab_type: payload[4],
                more_less: payload[5],
                pad: [payload[6], payload[7]],
            },
            (0x0B00_0008, 8) => Self::SpecialAttack,
            (0x0B00_0009, 16) => Self::FleeFromTarget {
                distance_m: i32::from_le_bytes(payload[0..4].try_into().unwrap()),
                speed: payload[4],
                pad: [payload[5], payload[6], payload[7]],
            },
            (0x0B00_000A, 12) => Self::TransformInto {
                monster_id: u16::from_le_bytes(payload[0..2].try_into().unwrap()),
                pad: [payload[2], payload[3]],
            },
            (0x0B00_000B, 12) => Self::SummonSelf {
                monster_id: u16::from_le_bytes(payload[0..2].try_into().unwrap()),
                pad: [payload[2], payload[3]],
            },
            (0x0B00_000C, 16) => Self::CallAllies {
                distance_m: i32::from_le_bytes(payload[0..4].try_into().unwrap()),
                count: i32::from_le_bytes(payload[4..8].try_into().unwrap()),
            },
            (0x0B00_000D, 8) => Self::AttackNearest,
            (0x0B00_000E, 8) => Self::AttackFound,
            (0x0B00_000F, 12) => Self::CallSameAllies {
                distance_m: i32::from_le_bytes(payload[0..4].try_into().unwrap()),
            },
            (0x0B00_0010, 8) => Self::Retaliate,
            (0x0B00_0011, 12) => Self::RunAwayToSpawn {
                distance_m: i32::from_le_bytes(payload[0..4].try_into().unwrap()),
            },
            (0x0B00_0012, 20) => {
                let mut items = [0i16; 5];
                for i in 0..5 {
                    items[i] = i16::from_le_bytes(payload[i * 2..i * 2 + 2].try_into().unwrap());
                }
                Self::DropRandomItem {
                    items,
                    pad_short: [payload[10], payload[11]],
                    to_owner: None,
                }
            }
            (0x0B00_0012, 24) => {
                let mut items = [0i16; 5];
                for i in 0..5 {
                    items[i] = i16::from_le_bytes(payload[i * 2..i * 2 + 2].try_into().unwrap());
                }
                Self::DropRandomItem {
                    items,
                    pad_short: [payload[10], payload[11]],
                    to_owner: Some(i32::from_le_bytes(payload[12..16].try_into().unwrap())),
                }
            }
            (0x0B00_0012, 32) => {
                let mut items = [0i32; 5];
                for i in 0..5 {
                    items[i] = i32::from_le_bytes(payload[i * 4..i * 4 + 4].try_into().unwrap());
                }
                Self::LegacyDropItem32 {
                    items,
                    to_owner: i32::from_le_bytes(payload[20..24].try_into().unwrap()),
                }
            }
            (0x0B00_0013, 16) => Self::CallSpecificMonster {
                monster_id: u16::from_le_bytes(payload[0..2].try_into().unwrap()),
                count: u16::from_le_bytes(payload[2..4].try_into().unwrap()),
                distance_m: i32::from_le_bytes(payload[4..8].try_into().unwrap()),
            },
            (0x0B00_0014, 8) => Self::AttackNearest19,
            (0x0B00_0015, 16) => Self::SummonNear {
                monster_id: u16::from_le_bytes(payload[0..2].try_into().unwrap()),
                pos: payload[2],
                pad: payload[3],
                distance_m: i32::from_le_bytes(payload[4..8].try_into().unwrap()),
            },
            (0x0B00_0016, 8) => Self::Unused21,
            (0x0B00_0017, 8) => Self::Unused22,
            (0x0B00_0018, 8) => Self::Suicide,
            (0x0B00_0019, 16) => Self::CastSkill {
                target: payload[0],
                pad1: payload[1],
                skill_id: i16::from_le_bytes(payload[2..4].try_into().unwrap()),
                motion_id: i16::from_le_bytes(payload[4..6].try_into().unwrap()),
                pad2: [payload[6], payload[7]],
            },
            (0x0B00_001A, 20) => Self::SetNpcVar {
                var_no: i16::from_le_bytes(payload[0..2].try_into().unwrap()),
                pad1: [payload[2], payload[3]],
                value: i32::from_le_bytes(payload[4..8].try_into().unwrap()),
                op: payload[8],
                pad2: [payload[9], payload[10], payload[11]],
            },
            (0x0B00_001B, 20) => Self::SetWorldVar {
                var_no: i16::from_le_bytes(payload[0..2].try_into().unwrap()),
                pad1: [payload[2], payload[3]],
                value: i32::from_le_bytes(payload[4..8].try_into().unwrap()),
                op: payload[8],
                pad2: [payload[9], payload[10], payload[11]],
            },
            (0x0B00_001C, 20) => Self::SetEconomyVar {
                var_no: i16::from_le_bytes(payload[0..2].try_into().unwrap()),
                pad1: [payload[2], payload[3]],
                value: i32::from_le_bytes(payload[4..8].try_into().unwrap()),
                op: payload[8],
                pad2: [payload[9], payload[10], payload[11]],
            },
            (0x0B00_001D, 16) => Self::Announce {
                msg_type: payload[0],
                pad: [payload[1], payload[2], payload[3]],
                str_id: i32::from_le_bytes(payload[4..8].try_into().unwrap()),
            },
            (0x0B00_001E, 8) => Self::FollowOwner,
            (0x0B00_001F, _) if payload.len() >= 2 => {
                let len = i16::from_le_bytes(payload[0..2].try_into().unwrap()).max(0) as usize;
                if 2 + len <= payload.len() {
                    let s_bytes = &payload[2..2 + len];
                    let trimmed = s_bytes.split(|&b| b == 0).next().unwrap_or(s_bytes);
                    let trigger = EUC_KR.decode_without_bom_handling(trimmed).0.into_owned();
                    Self::RunTrigger {
                        trigger,
                        trailing_pad: payload[2 + len..].to_vec(),
                    }
                } else {
                    Self::Raw {
                        typ,
                        payload: payload.to_vec(),
                    }
                }
            }
            (0x0B00_0020, 8) => Self::AttackOwnerTarget,
            (0x0B00_0021, 12) => Self::SetZonePk {
                zone_no: i16::from_le_bytes(payload[0..2].try_into().unwrap()),
                on_off: payload[2],
                pad: payload[3],
            },
            (0x0B00_0022, 12) => Self::SetZoneRegen {
                zone_no: i16::from_le_bytes(payload[0..2].try_into().unwrap()),
                op: payload[2],
                pad: payload[3],
            },
            (0x0B00_0023, 12) => Self::GiveOwnerItem {
                item_no: i16::from_le_bytes(payload[0..2].try_into().unwrap()),
                count: i16::from_le_bytes(payload[2..4].try_into().unwrap()),
            },
            (0x0B00_0024, 20) => Self::SetMobVar {
                var_no: i16::from_le_bytes(payload[0..2].try_into().unwrap()),
                pad1: [payload[2], payload[3]],
                value: i32::from_le_bytes(payload[4..8].try_into().unwrap()),
                op: payload[8],
                pad2: [payload[9], payload[10], payload[11]],
            },
            (0x0B00_0025, 12) => Self::SummonSelfOwned {
                monster_id: u16::from_le_bytes(payload[0..2].try_into().unwrap()),
                master: payload[2],
                pad: payload[3],
            },
            (0x0B00_0026, 20) => Self::SummonNearOwned {
                monster_id: u16::from_le_bytes(payload[0..2].try_into().unwrap()),
                pos: payload[2],
                pad1: payload[3],
                distance: i32::from_le_bytes(payload[4..8].try_into().unwrap()),
                master: payload[8],
                pad2: [payload[9], payload[10], payload[11]],
            },
            _ => Self::Raw {
                typ,
                payload: payload.to_vec(),
            },
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut payload = Vec::new();
        let typ = match self {
            Self::Stop => 0x0B00_0001,
            Self::Emotion { action, pad } => {
                payload.push(*action);
                payload.extend_from_slice(pad);
                0x0B00_0002
            }
            Self::SayLocal { str_id } => {
                payload.extend_from_slice(&str_id.to_le_bytes());
                0x0B00_0003
            }
            Self::LegacySayInline { raw } => {
                payload.extend_from_slice(raw);
                0x0B00_0003
            }
            Self::WanderCurrent {
                distance_m,
                speed,
                pad,
            } => {
                payload.extend_from_slice(&distance_m.to_le_bytes());
                payload.push(*speed);
                payload.extend_from_slice(pad);
                0x0B00_0004
            }
            Self::WanderSpawn {
                distance_m,
                speed,
                pad,
            } => {
                payload.extend_from_slice(&distance_m.to_le_bytes());
                payload.push(*speed);
                payload.extend_from_slice(pad);
                0x0B00_0005
            }
            Self::MoveToFound { speed, pad } => {
                payload.push(*speed);
                payload.extend_from_slice(pad);
                0x0B00_0006
            }
            Self::AttackByStat {
                distance_m,
                ab_type,
                more_less,
                pad,
            } => {
                payload.extend_from_slice(&distance_m.to_le_bytes());
                payload.push(*ab_type);
                payload.push(*more_less);
                payload.extend_from_slice(pad);
                0x0B00_0007
            }
            Self::SpecialAttack => 0x0B00_0008,
            Self::FleeFromTarget {
                distance_m,
                speed,
                pad,
            } => {
                payload.extend_from_slice(&distance_m.to_le_bytes());
                payload.push(*speed);
                payload.extend_from_slice(pad);
                0x0B00_0009
            }
            Self::TransformInto { monster_id, pad } => {
                payload.extend_from_slice(&monster_id.to_le_bytes());
                payload.extend_from_slice(pad);
                0x0B00_000A
            }
            Self::SummonSelf { monster_id, pad } => {
                payload.extend_from_slice(&monster_id.to_le_bytes());
                payload.extend_from_slice(pad);
                0x0B00_000B
            }
            Self::CallAllies { distance_m, count } => {
                payload.extend_from_slice(&distance_m.to_le_bytes());
                payload.extend_from_slice(&count.to_le_bytes());
                0x0B00_000C
            }
            Self::AttackNearest => 0x0B00_000D,
            Self::AttackFound => 0x0B00_000E,
            Self::CallSameAllies { distance_m } => {
                payload.extend_from_slice(&distance_m.to_le_bytes());
                0x0B00_000F
            }
            Self::Retaliate => 0x0B00_0010,
            Self::RunAwayToSpawn { distance_m } => {
                payload.extend_from_slice(&distance_m.to_le_bytes());
                0x0B00_0011
            }
            Self::DropRandomItem {
                items,
                pad_short,
                to_owner,
            } => {
                for item in items {
                    payload.extend_from_slice(&item.to_le_bytes());
                }
                payload.extend_from_slice(pad_short);
                if let Some(owner) = to_owner {
                    payload.extend_from_slice(&owner.to_le_bytes());
                }
                0x0B00_0012
            }
            Self::LegacyDropItem32 { items, to_owner } => {
                for item in items {
                    payload.extend_from_slice(&item.to_le_bytes());
                }
                payload.extend_from_slice(&to_owner.to_le_bytes());
                0x0B00_0012
            }
            Self::CallSpecificMonster {
                monster_id,
                count,
                distance_m,
            } => {
                payload.extend_from_slice(&monster_id.to_le_bytes());
                payload.extend_from_slice(&count.to_le_bytes());
                payload.extend_from_slice(&distance_m.to_le_bytes());
                0x0B00_0013
            }
            Self::AttackNearest19 => 0x0B00_0014,
            Self::SummonNear {
                monster_id,
                pos,
                pad,
                distance_m,
            } => {
                payload.extend_from_slice(&monster_id.to_le_bytes());
                payload.push(*pos);
                payload.push(*pad);
                payload.extend_from_slice(&distance_m.to_le_bytes());
                0x0B00_0015
            }
            Self::Unused21 => 0x0B00_0016,
            Self::Unused22 => 0x0B00_0017,
            Self::Suicide => 0x0B00_0018,
            Self::CastSkill {
                target,
                pad1,
                skill_id,
                motion_id,
                pad2,
            } => {
                payload.push(*target);
                payload.push(*pad1);
                payload.extend_from_slice(&skill_id.to_le_bytes());
                payload.extend_from_slice(&motion_id.to_le_bytes());
                payload.extend_from_slice(pad2);
                0x0B00_0019
            }
            Self::SetNpcVar {
                var_no,
                pad1,
                value,
                op,
                pad2,
            } => {
                payload.extend_from_slice(&var_no.to_le_bytes());
                payload.extend_from_slice(pad1);
                payload.extend_from_slice(&value.to_le_bytes());
                payload.push(*op);
                payload.extend_from_slice(pad2);
                0x0B00_001A
            }
            Self::SetWorldVar {
                var_no,
                pad1,
                value,
                op,
                pad2,
            } => {
                payload.extend_from_slice(&var_no.to_le_bytes());
                payload.extend_from_slice(pad1);
                payload.extend_from_slice(&value.to_le_bytes());
                payload.push(*op);
                payload.extend_from_slice(pad2);
                0x0B00_001B
            }
            Self::SetEconomyVar {
                var_no,
                pad1,
                value,
                op,
                pad2,
            } => {
                payload.extend_from_slice(&var_no.to_le_bytes());
                payload.extend_from_slice(pad1);
                payload.extend_from_slice(&value.to_le_bytes());
                payload.push(*op);
                payload.extend_from_slice(pad2);
                0x0B00_001C
            }
            Self::Announce {
                msg_type,
                pad,
                str_id,
            } => {
                payload.push(*msg_type);
                payload.extend_from_slice(pad);
                payload.extend_from_slice(&str_id.to_le_bytes());
                0x0B00_001D
            }
            Self::FollowOwner => 0x0B00_001E,
            Self::RunTrigger {
                trigger,
                trailing_pad,
            } => {
                let (enc, _, _) = EUC_KR.encode(trigger);
                let len = (enc.len() + 1) as i16;
                payload.extend_from_slice(&len.to_le_bytes());
                payload.extend_from_slice(&enc);
                payload.push(0);
                payload.extend_from_slice(trailing_pad);
                0x0B00_001F
            }
            Self::AttackOwnerTarget => 0x0B00_0020,
            Self::SetZonePk {
                zone_no,
                on_off,
                pad,
            } => {
                payload.extend_from_slice(&zone_no.to_le_bytes());
                payload.push(*on_off);
                payload.push(*pad);
                0x0B00_0021
            }
            Self::SetZoneRegen { zone_no, op, pad } => {
                payload.extend_from_slice(&zone_no.to_le_bytes());
                payload.push(*op);
                payload.push(*pad);
                0x0B00_0022
            }
            Self::GiveOwnerItem { item_no, count } => {
                payload.extend_from_slice(&item_no.to_le_bytes());
                payload.extend_from_slice(&count.to_le_bytes());
                0x0B00_0023
            }
            Self::SetMobVar {
                var_no,
                pad1,
                value,
                op,
                pad2,
            } => {
                payload.extend_from_slice(&var_no.to_le_bytes());
                payload.extend_from_slice(pad1);
                payload.extend_from_slice(&value.to_le_bytes());
                payload.push(*op);
                payload.extend_from_slice(pad2);
                0x0B00_0024
            }
            Self::SummonSelfOwned {
                monster_id,
                master,
                pad,
            } => {
                payload.extend_from_slice(&monster_id.to_le_bytes());
                payload.push(*master);
                payload.push(*pad);
                0x0B00_0025
            }
            Self::SummonNearOwned {
                monster_id,
                pos,
                pad1,
                distance,
                master,
                pad2,
            } => {
                payload.extend_from_slice(&monster_id.to_le_bytes());
                payload.push(*pos);
                payload.push(*pad1);
                payload.extend_from_slice(&distance.to_le_bytes());
                payload.push(*master);
                payload.extend_from_slice(pad2);
                0x0B00_0026
            }
            Self::Raw { typ, payload: raw } => {
                payload.extend_from_slice(raw);
                *typ
            }
        };

        let size = (8 + payload.len()) as u32;
        let mut out = Vec::with_capacity(size as usize);
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&typ.to_le_bytes());
        out.extend_from_slice(&payload);
        out
    }

    pub fn title(&self) -> &'static str {
        match self {
            Self::Stop => "Stop Moving",
            Self::Emotion { .. } => "Play Emotion",
            Self::SayLocal { .. } => "Say Local Chat (AI_s.STB)",
            Self::LegacySayInline { .. } => "Say Local Chat (Legacy Inline)",
            Self::WanderCurrent { .. } => "Wander Near Current Position",
            Self::WanderSpawn { .. } => "Wander Near Spawn Position",
            Self::MoveToFound { .. } => "Move Near Found Character",
            Self::AttackByStat { .. } => "Attack by Stat",
            Self::SpecialAttack => "Special Attack",
            Self::FleeFromTarget { .. } => "Flee From Target",
            Self::TransformInto { .. } => "Transform Into Monster",
            Self::SummonSelf { .. } => "Summon Monster At Self",
            Self::CallAllies { .. } => "Call Nearby Allies",
            Self::AttackNearest | Self::AttackNearest19 => "Attack Nearest Character",
            Self::AttackFound => "Attack Found Character",
            Self::CallSameAllies { .. } => "Call Same-Type Allies",
            Self::Retaliate => "Attack Attacker (Retaliate)",
            Self::RunAwayToSpawn { .. } => "Leash / Run to Spawn",
            Self::DropRandomItem { .. } => "Drop Random Item",
            Self::LegacyDropItem32 { .. } => "Drop Random Item (Legacy 32B)",
            Self::CallSpecificMonster { .. } => "Call Specific Monster",
            Self::SummonNear { .. } => "Summon Monster Near",
            Self::Unused21 | Self::Unused22 => "Unused Action",
            Self::Suicide => "Self-Destruct / Despawn",
            Self::CastSkill { .. } => "Cast Skill",
            Self::SetNpcVar { .. } => "Modify Selected NPC Variable",
            Self::SetWorldVar { .. } => "Modify World Variable",
            Self::SetEconomyVar { .. } => "Modify Economy Variable",
            Self::Announce { .. } => "Announce / Shout (AI_s.STB)",
            Self::FollowOwner => "Follow Summoner",
            Self::RunTrigger { .. } => "Run QSD Trigger",
            Self::AttackOwnerTarget => "Attack Summoner's Target",
            Self::SetZonePk { .. } => "Set Zone PK Flag",
            Self::SetZoneRegen { .. } => "Set Zone Spawns",
            Self::GiveOwnerItem { .. } => "Give Item to Summoner",
            Self::SetMobVar { .. } => "Modify Monster AI Variable",
            Self::SummonSelfOwned { .. } => "Summon Monster At Self (Owned)",
            Self::SummonNearOwned { .. } => "Summon Monster Near (Owned)",
            Self::Raw { .. } => "Unknown Action",
        }
    }

    pub fn describe(
        &self,
        npc_name: &dyn Fn(i32) -> Option<String>,
        skill_name: &dyn Fn(i32) -> Option<String>,
        ai_str: &dyn Fn(i32) -> Option<String>,
    ) -> String {
        match self {
            Self::Stop => "stop moving".into(),
            Self::Emotion { action, .. } => format!("play emotion #{action}"),
            Self::SayLocal { str_id } => {
                if let Some(txt) = ai_str(*str_id) {
                    format!("say #{str_id}: \"{}\"", truncate(&txt, 48))
                } else {
                    format!("say AI_s row #{str_id}")
                }
            }
            Self::LegacySayInline { raw } => {
                let s = decode_cp949_z(raw);
                format!("(legacy inline) say \"{}\"", truncate(&s, 48))
            }
            Self::WanderCurrent {
                distance_m, speed, ..
            } => format!("{} randomly within {distance_m}m of current pos", fmt_speed(*speed)),
            Self::WanderSpawn {
                distance_m, speed, ..
            } => format!("{} randomly within {distance_m}m of spawn", fmt_speed(*speed)),
            Self::MoveToFound { speed, .. } => format!("{} near found char", fmt_speed(*speed)),
            Self::AttackByStat {
                distance_m,
                ab_type,
                more_less,
                ..
            } => {
                let rank = if *more_less != 0 { "lowest" } else { "highest" };
                format!(
                    "attack enemy with {rank} {} within {distance_m}m",
                    fmt_stat(*ab_type)
                )
            }
            Self::SpecialAttack => "special attack".into(),
            Self::FleeFromTarget {
                distance_m, speed, ..
            } => format!("flee ({}) {distance_m}m away from target", fmt_speed(*speed)),
            Self::TransformInto { monster_id, .. } => {
                format!("transform into {}", fmt_mon(*monster_id as i32, npc_name))
            }
            Self::SummonSelf { monster_id, .. } => {
                format!("summon {}", fmt_mon(*monster_id as i32, npc_name))
            }
            Self::CallAllies { distance_m, count } => {
                format!("call up to {count} allies within {distance_m}m")
            }
            Self::AttackNearest | Self::AttackNearest19 => "attack nearest char".into(),
            Self::AttackFound => "attack found char".into(),
            Self::CallSameAllies { distance_m } => {
                format!("call same-type allies within {distance_m}m")
            }
            Self::Retaliate => "attack attacker".into(),
            Self::RunAwayToSpawn { distance_m } => format!("run away to spawn ({distance_m}m)"),
            Self::DropRandomItem { items, .. } => {
                let valid: Vec<String> = items
                    .iter()
                    .copied()
                    .filter(|&x| x > 0)
                    .map(|x| x.to_string())
                    .collect();
                format!("drop random item [{}]", valid.join(", "))
            }
            Self::LegacyDropItem32 { items, .. } => {
                let valid: Vec<String> = items
                    .iter()
                    .copied()
                    .filter(|&x| x > 0)
                    .map(|x| x.to_string())
                    .collect();
                format!("drop random item (32B) [{}]", valid.join(", "))
            }
            Self::CallSpecificMonster {
                monster_id,
                count,
                distance_m,
            } => format!(
                "call {count}x {} within {distance_m}m",
                fmt_mon(*monster_id as i32, npc_name)
            ),
            Self::SummonNear {
                monster_id,
                pos,
                distance_m,
                ..
            } => format!(
                "summon {} near {} ({distance_m}m)",
                fmt_mon(*monster_id as i32, npc_name),
                fmt_pos(*pos)
            ),
            Self::Unused21 | Self::Unused22 => "unused action".into(),
            Self::Suicide => "despawn / self-destruct".into(),
            Self::CastSkill {
                target, skill_id, ..
            } => {
                let sk = if let Some(name) = skill_name(*skill_id as i32) {
                    format!("#{skill_id} ({name})")
                } else {
                    format!("#{skill_id}")
                };
                format!("cast skill {sk} on {}", fmt_skill_target(*target))
            }
            Self::SetNpcVar {
                var_no, value, op, ..
            } => format!("selected NPC var[{var_no}] {} {value}", fmt_mut(*op)),
            Self::SetWorldVar {
                var_no, value, op, ..
            } => format!("world var[{var_no}] {} {value}", fmt_mut(*op)),
            Self::SetEconomyVar {
                var_no, value, op, ..
            } => format!("economy var[{var_no}] {} {value}", fmt_mut(*op)),
            Self::Announce {
                msg_type, str_id, ..
            } => {
                let scope = match msg_type {
                    0 => "local",
                    1 => "zone shout",
                    _ => "world announce",
                };
                if let Some(txt) = ai_str(*str_id) {
                    format!("{scope} #{str_id}: \"{}\"", truncate(&txt, 48))
                } else {
                    format!("{scope} AI_s row #{str_id}")
                }
            }
            Self::FollowOwner => "follow summoner".into(),
            Self::RunTrigger { trigger, .. } => format!("run trigger \"{trigger}\""),
            Self::AttackOwnerTarget => "attack summoner's target".into(),
            Self::SetZonePk {
                zone_no, on_off, ..
            } => format!("set zone {zone_no} PK = {on_off}"),
            Self::SetZoneRegen { zone_no, op, .. } => {
                let what = match op {
                    0 => "Off",
                    1 => "On",
                    _ => "Toggle",
                };
                format!("zone {zone_no} spawns {what}")
            }
            Self::GiveOwnerItem { item_no, count } => {
                format!("give summoner {count}x item {item_no}")
            }
            Self::SetMobVar {
                var_no, value, op, ..
            } => format!("self var[{var_no}] {} {value}", fmt_mut(*op)),
            Self::SummonSelfOwned {
                monster_id, master, ..
            } => {
                let own = if *master != 0 { " (owned)" } else { "" };
                format!("summon {}{own}", fmt_mon(*monster_id as i32, npc_name))
            }
            Self::SummonNearOwned {
                monster_id,
                pos,
                distance,
                master,
                ..
            } => {
                let own = if *master != 0 { " (owned)" } else { "" };
                format!(
                    "summon {} near {} (dist={distance}){own}",
                    fmt_mon(*monster_id as i32, npc_name),
                    fmt_pos(*pos)
                )
            }
            Self::Raw { typ, payload } => format!("raw 0x{typ:08X} ({}B)", 8 + payload.len()),
        }
    }

    fn collect_issues(
        &self,
        pattern: usize,
        event: usize,
        selected_npc: Option<i32>,
        out: &mut Vec<ValidationIssue>,
    ) {
        match self {
            Self::SetNpcVar { var_no, .. } => {
                if selected_npc.is_none() {
                    out.push(ValidationIssue {
                        severity: IssueSeverity::Error,
                        pattern,
                        event,
                        message: "Modify Selected NPC Variable requires a Select Local NPC condition in the same event.".into(),
                    });
                }
                if !(0..20).contains(var_no) {
                    out.push(ValidationIssue {
                        severity: IssueSeverity::Error,
                        pattern,
                        event,
                        message: format!("NPC var {var_no} is out of range (0..19)."),
                    });
                }
            }
            Self::SetMobVar { var_no, .. } if !(0..5).contains(var_no) => {
                out.push(ValidationIssue {
                    severity: IssueSeverity::Error,
                    pattern,
                    event,
                    message: format!("Monster AI var {var_no} is out of range (0..4)."),
                });
            }
            Self::SetZonePk { .. } => out.push(ValidationIssue {
                severity: IssueSeverity::Warning,
                pattern,
                event,
                message: "F_AIACT32 (Set Zone PK Flag) is commented out in sho_gameserver and currently does nothing.".into(),
            }),
            Self::LegacySayInline { .. } => out.push(ValidationIssue {
                severity: IssueSeverity::Warning,
                pattern,
                event,
                message: "Legacy inline AIACT_02 string: modern CAI_EVENT::Load reads the first 4 bytes as an AI_s.STB row ID instead of text.".into(),
            }),
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------
// Validation & Templates
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueSeverity {
    Warning,
    Error,
}

#[derive(Debug, Clone)]
pub struct ValidationIssue {
    pub severity: IssueSeverity,
    pub pattern: usize,
    pub event: usize,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AipTemplateKind {
    Blank,
    TimedQuestInGameNight,
    TimedQuestRealClock,
    BasicMonster,
}

impl AipTemplateKind {
    pub const ALL: [AipTemplateKind; 4] = [
        Self::Blank,
        Self::TimedQuestInGameNight,
        Self::TimedQuestRealClock,
        Self::BasicMonster,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Blank => "Blank 6-Pattern AI",
            Self::TimedQuestInGameNight => "Timed Quest NPC (In-Game Night)",
            Self::TimedQuestRealClock => "Timed Quest NPC (Real-World Clock)",
            Self::BasicMonster => "Basic Aggro / Combat Monster",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Blank => "Empty 6-pattern scaffold ready for custom events.",
            Self::TimedQuestInGameNight => {
                "Opens quest (var 0 = 1) automatically at in-game Night and closes at Day."
            }
            Self::TimedQuestRealClock => {
                "Opens quest (var 0 = 1) over a continuous real-world clock window (e.g. 20:50-22:59)."
            }
            Self::BasicMonster => "Idle wander + aggro nearby enemy + retaliate on hit.",
        }
    }

    pub fn build(self, npc_id: i32) -> AipFile {
        match self {
            Self::Blank => AipFile::blank("New AI"),
            Self::TimedQuestInGameNight => {
                let mut f = AipFile::blank(&format!("NPC_{npc_id} In-Game Night Quest"));
                f.idle_interval_sec = 9;
                f.patterns[1].events = vec![
                    AiEvent {
                        name_raw: encode_fixed_32("OpenAtNight"),
                        conditions: vec![
                            AiCondition::InGameDayNight {
                                when: 1,
                                pad: [0; 3],
                            },
                            AiCondition::SelectNpc { npc_id },
                            AiCondition::NpcVar {
                                var_no: 0,
                                pad1: [0; 2],
                                value: 1,
                                op: CmpOp::Ne as u8,
                                pad2: [0; 3],
                            },
                        ],
                        actions: vec![AiAction::SetNpcVar {
                            var_no: 0,
                            pad1: [0; 2],
                            value: 1,
                            op: MutOp::Set as u8,
                            pad2: [0; 3],
                        }],
                    },
                    AiEvent {
                        name_raw: encode_fixed_32("CloseAtDay"),
                        conditions: vec![
                            AiCondition::InGameDayNight {
                                when: 0,
                                pad: [0; 3],
                            },
                            AiCondition::SelectNpc { npc_id },
                            AiCondition::NpcVar {
                                var_no: 0,
                                pad1: [0; 2],
                                value: 0,
                                op: CmpOp::Ne as u8,
                                pad2: [0; 3],
                            },
                        ],
                        actions: vec![AiAction::SetNpcVar {
                            var_no: 0,
                            pad1: [0; 2],
                            value: 0,
                            op: MutOp::Set as u8,
                            pad2: [0; 3],
                        }],
                    },
                ];
                f
            }
            Self::TimedQuestRealClock => {
                let mut f = AipFile::blank(&format!("NPC_{npc_id} Evening Quest"));
                f.idle_interval_sec = 9;
                f.patterns[1].events = vec![
                    AiEvent {
                        name_raw: encode_fixed_32("OpenWindow"),
                        conditions: vec![
                            AiCondition::RealClockDate {
                                date: 0,
                                hour1: 20,
                                min1: 50,
                                hour2: 22,
                                min2: 59,
                                pad: [0; 3],
                            },
                            AiCondition::SelectNpc { npc_id },
                            AiCondition::NpcVar {
                                var_no: 0,
                                pad1: [0; 2],
                                value: 1,
                                op: CmpOp::Ne as u8,
                                pad2: [0; 3],
                            },
                        ],
                        actions: vec![AiAction::SetNpcVar {
                            var_no: 0,
                            pad1: [0; 2],
                            value: 1,
                            op: MutOp::Set as u8,
                            pad2: [0; 3],
                        }],
                    },
                    AiEvent {
                        name_raw: encode_fixed_32("CloseLateNight"),
                        conditions: vec![
                            AiCondition::RealClockDate {
                                date: 0,
                                hour1: 23,
                                min1: 0,
                                hour2: 23,
                                min2: 59,
                                pad: [0; 3],
                            },
                            AiCondition::SelectNpc { npc_id },
                            AiCondition::NpcVar {
                                var_no: 0,
                                pad1: [0; 2],
                                value: 0,
                                op: CmpOp::Ne as u8,
                                pad2: [0; 3],
                            },
                        ],
                        actions: vec![AiAction::SetNpcVar {
                            var_no: 0,
                            pad1: [0; 2],
                            value: 0,
                            op: MutOp::Set as u8,
                            pad2: [0; 3],
                        }],
                    },
                    AiEvent {
                        name_raw: encode_fixed_32("CloseDaytime"),
                        conditions: vec![
                            AiCondition::RealClockDate {
                                date: 0,
                                hour1: 0,
                                min1: 0,
                                hour2: 20,
                                min2: 49,
                                pad: [0; 3],
                            },
                            AiCondition::SelectNpc { npc_id },
                            AiCondition::NpcVar {
                                var_no: 0,
                                pad1: [0; 2],
                                value: 0,
                                op: CmpOp::Ne as u8,
                                pad2: [0; 3],
                            },
                        ],
                        actions: vec![AiAction::SetNpcVar {
                            var_no: 0,
                            pad1: [0; 2],
                            value: 0,
                            op: MutOp::Set as u8,
                            pad2: [0; 3],
                        }],
                    },
                ];
                f
            }
            Self::BasicMonster => {
                let mut f = AipFile::blank("Basic Monster");
                f.idle_interval_sec = 4;
                f.damaged_rate_pct = 30;
                f.patterns[1].events = vec![
                    AiEvent {
                        name_raw: encode_fixed_32("AggroEnemy"),
                        conditions: vec![AiCondition::FindNearbyChar {
                            distance_m: 12,
                            level_diff_min: -100,
                            level_diff_max: 100,
                            is_allied: 0,
                            pad: [0; 3],
                        }],
                        actions: vec![AiAction::AttackFound],
                    },
                    AiEvent {
                        name_raw: encode_fixed_32("IdleWander"),
                        conditions: vec![AiCondition::RandomPercent {
                            percent: 30,
                            pad: [0; 3],
                        }],
                        actions: vec![AiAction::WanderSpawn {
                            distance_m: 6,
                            speed: 0,
                            pad: [0; 3],
                        }],
                    },
                ];
                f.patterns[3].events = vec![AiEvent {
                    name_raw: encode_fixed_32("Retaliate"),
                    conditions: vec![AiCondition::AttackerNotCurrentTarget],
                    actions: vec![AiAction::Retaliate],
                }];
                f
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn read_raw_record(r: &mut Cursor<&[u8]>) -> Result<Vec<u8>> {
    let sz = r.read_u32::<LittleEndian>().context("reading record size")?;
    if !(8..=65536).contains(&sz) {
        bail!("implausible AI record size: {sz}");
    }
    let mut buf = vec![0u8; sz as usize];
    buf[0..4].copy_from_slice(&sz.to_le_bytes());
    r.read_exact(&mut buf[4..])
        .context("reading record body")?;
    Ok(buf)
}

pub fn decode_cp949_z(raw: &[u8]) -> String {
    let trimmed = raw.split(|&b| b == 0).next().unwrap_or(raw);
    EUC_KR.decode_without_bom_handling(trimmed).0.into_owned()
}

pub fn encode_fixed_32(s: &str) -> [u8; 32] {
    let mut out = [0u8; 32];
    let (enc, _, _) = EUC_KR.encode(s);
    let n = enc.len().min(31);
    out[..n].copy_from_slice(&enc[..n]);
    out
}

pub fn encode_title_z(s: &str) -> Vec<u8> {
    let (enc, _, _) = EUC_KR.encode(s);
    let mut out = enc.into_owned();
    out.push(0);
    out
}

fn fmt_stat(v: u8) -> &'static str {
    StatType::from_u8(v)
        .map(|s| s.label())
        .unwrap_or("UnknownStat")
}

fn fmt_cmp(v: u8) -> &'static str {
    CmpOp::from_u8(v).map(|o| o.symbol()).unwrap_or("?op")
}

fn fmt_mut(v: u8) -> &'static str {
    MutOp::from_u8(v).map(|o| o.symbol()).unwrap_or("?op")
}

fn fmt_speed(v: u8) -> &'static str {
    if v != 0 {
        "run"
    } else {
        "walk"
    }
}

fn fmt_pos(v: u8) -> &'static str {
    match v {
        0 => "self",
        1 => "attacker",
        2 => "target",
        _ => "unknown",
    }
}

fn fmt_skill_target(v: u8) -> &'static str {
    match v {
        0 => "found char",
        1 => "current target",
        2 => "self",
        _ => "unknown",
    }
}

fn fmt_mon(id: i32, npc_name: &dyn Fn(i32) -> Option<String>) -> String {
    if let Some(name) = npc_name(id) {
        format!("#{id} ({name})")
    } else {
        format!("#{id}")
    }
}

fn weekday_name(d: u8) -> &'static str {
    match d {
        0 => "Sun",
        1 => "Mon",
        2 => "Tue",
        3 => "Wed",
        4 => "Thu",
        5 => "Fri",
        6 => "Sat",
        _ => "InvalidDay",
    }
}

fn truncate(s: &str, max_chars: usize) -> String {
    let mut out: String = s.chars().take(max_chars).collect();
    if s.chars().count() > max_chars {
        out.push_str("...");
    }
    out
}
