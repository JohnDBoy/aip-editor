//! ROSE Next visual `.AIP` editor — reusable library crate.
//!
//! Designed so both the standalone `aip-editor` binary and a future all-in-one
//! ROSE development tool can reuse:
//! - [`aip`]: byte-exact `.AIP` binary codec, C++-verified conditions/actions,
//!   human-readable descriptions, templates, and validation.
//! - [`data`]: game-data lookups (`FILE_AI.STB`, `LIST_NPC.STB`, `LIST_SKILL.STB`,
//!   `AI_s.STB`, item tables) and `FILE_AI.STB` registration helpers.
//! - [`ui`]: embeddable [`ui::AipEditorPanel`] `egui` widget.

pub mod aip;
pub mod data;
pub mod ui;
