# ROSE `.AIP` Visual Editor

A visual, non-coder-friendly editor for ROSE Online `.AIP` AI scripts, written in Rust + `egui`.

It is structured as a reusable library (`aip_editor`) plus a standalone Windows GUI application (`aip-editor.exe`), so it can be run on its own or embedded into a larger all-in-one ROSE development tool.

## Author

Gemini 4 Hydrogen on Extra High

- **Prompt**: I would like, is a way to easily create and edit .AIP files.
It needs to be easy to use for anybody without coding skills.
Visual tools are much easier to use than command line tools.
A properly created .AIP tool would be easily integrated into a future all-in-one development tool.
Using C++ and or Rust keeps in inline with the source code.
The client and server source code is may be more accurate than the .py and .md files. Code always wins, if client and server agree.
.AIP editor should be kept in a new directory under tools.
- **Notes**: This is the response from the single prompt.  No further iterations or refinements were applied. Testing needs to be conducted to ensure correctness and usability.

## Features

- **Visual Event & Pattern Editor**: Edit `On Spawn`, `Idle`, `Attack / Chase`, `On Damaged`, `On Kill`, and `On Death` patterns with plain-English summaries instead of raw hex/binary.
- **Beginner Templates**: Create new NPC/monster AI scripts from ready-to-use templates.
- **Game Data Integration**: Point the editor at your extracted `3DDATA/` folder to browse `.AIP` files alongside `FILE_AI.STB`, `LIST_NPC.STB`, `LIST_SKILL.STB`, `AI_s.STB`, and item tables.
- **Byte-Exact `.AIP` Codec & Validation**: Preserves existing `.AIP` files byte-for-byte on round-trip and flags common issues (such as narrow real-world clock windows or legacy condition sizes).
- **Embeddable UI**: `AipEditorPanel` (`src/ui.rs`) has no `eframe` dependency and exposes `show_panels(&egui::Context)` and `show_embedded(&mut egui::Ui)`.

## Windows Build Instructions

### Prerequisites

1. Install **Rust** via [rustup](https://rustup.rs/) (MSVC toolchain).
2. Ensure the **Visual Studio C++ Build Tools** (or Visual Studio with "Desktop development with C++") are installed.

### Build & Run

Open PowerShell in the repository root and run:

```powershell
# Build and run the visual editor (Release)
cargo run --release
```

To build the standalone executable without running it:

```powershell
cargo build --release
```

The compiled executable will be at:

```text
target\release\aip-editor.exe
```

### Running Tests

```powershell
cargo test
```

To also run the full `.AIP` corpus round-trip and `GameData` tests against your local game data folder, set `ROSE_DATA_DIR` to the folder containing `3DDATA\`:

```powershell
$env:ROSE_DATA_DIR = "C:\path\to\your\data"
cargo test
```
