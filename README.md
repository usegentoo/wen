# wen

A lightweight, cross-platform terminal code and text editor written in Rust. `wen` brings modern editor ergonomics—top tabs, a clickable right-hand file explorer, mouse drag selection, and system clipboard support—directly to your terminal on Linux, macOS, and Windows.

## Features

- **Top Tab Bar:** Open multiple files at once, click tabs to switch, click `x` to close, or click `+` to create a new file.
- **Right-Hand File Explorer:** Browse folders in a collapsible tree, click any text file to edit it, or click binary/image files for a read-only hex preview. Click the `FILES (~)` header to switch between your home directory (`~`) and current working directory (`.`).
- **Independent Mouse Scrolling:** Scroll the mouse wheel over the editor pane or over the right file menu independently.
- **Mouse Drag Highlighting & Clipboard:** Click and drag with your mouse (or use `Shift + Arrow Keys`) to highlight text, copy only your selection with `Ctrl+C`, paste with `Ctrl+V`, or select and copy the entire file with `Ctrl+A`.
- **Cross-Platform:** Runs natively in Linux, macOS, and Windows terminals.

## Prerequisites

- Rust & Cargo (edition 2021+)
- On Linux, `wl-clipboard` (Wayland) or `xclip` (X11) is recommended for system clipboard integration.

## Installation

### Linux / macOS (with Make)

    git clone https://github.com/YOUR_USERNAME/wen.git
    cd wen
    make install

This builds the release binary and installs `wen` to `~/.local/bin/wen`. Make sure `~/.local/bin` is in your `PATH`:

    export PATH="$HOME/.local/bin:$PATH"

### Windows / Manual Cargo Build

    git clone https://github.com/YOUR_USERNAME/wen.git
    cd wen
    cargo install --path .

## Usage

Launch the editor from any directory:

    wen

### Makefile Commands

| Command | Description |
| :--- | :--- |
| `make` / `make build` | Compile the optimized release binary (`target/release/wen`) |
| `make install` / `make wen` | Build and install `wen` to `~/.local/bin` |
| `make run` | Build and run directly via Cargo |
| `make clean` | Remove build artifacts |

## Controls & Shortcuts

### Mouse Controls

| Action | Behavior |
| :--- | :--- |
| **Click & drag in text** | Highlight text selection |
| **Click in text** | Move cursor to clicked position |
| **Scroll wheel (editor)** | Scroll file contents |
| **Scroll wheel (right menu)** | Scroll file explorer tree |
| **Click folder in menu** | Expand or collapse directory |
| **Click file in menu** | Open file in a new top tab |
| **Click `FILES (~)` header** | Switch explorer root between `~` and `.` |
| **Click top tab / `x` / `+`** | Switch tab, close tab, or open a new blank tab |
| **Click `[Files]`** | Show or hide the right file explorer |

### Keyboard Shortcuts

| Shortcut | Action |
| :--- | :--- |
| `Ctrl+S` | Save current file |
| `Ctrl+C` | Copy highlighted text |
| `Ctrl+V` | Paste from clipboard (replaces selection if active) |
| `Ctrl+A` | Highlight and copy all text in current tab |
| `Ctrl+T` | Open a new blank tab |
| `Ctrl+W` | Close current tab |
| `Ctrl+B` | Toggle right file explorer sidebar |
| `Ctrl+H` | Toggle hidden dotfiles in file explorer |
| `Ctrl+Q` | Quit `wen` |
| `Shift + Arrows` | Extend text selection |
| `Esc` | Clear current text highlight |

## License

This project is open source under the MIT License. See `LICENSE` for details.
