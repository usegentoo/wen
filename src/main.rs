use arboard::Clipboard;
use crossterm::{
    cursor::{Hide, MoveTo, Show},
    event::{
        self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
        KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    },
    execute, queue,
    style::{Attribute, Color, Print, ResetColor, SetAttribute, SetForegroundColor},
    terminal::{self, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen},
};
use std::{
    collections::HashSet,
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const TAB_WIDTH: usize = 4;

struct CleanUp;

impl Drop for CleanUp {
    fn drop(&mut self) {
        let _ = terminal::disable_raw_mode();
        let _ = execute!(io::stdout(), DisableMouseCapture, LeaveAlternateScreen, Show);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Pos {
    row: usize,
    col: usize,
}

#[derive(Clone)]
struct Tab {
    title: String,
    path: Option<PathBuf>,
    lines: Vec<String>,
    cursor_row: usize,
    cursor_col: usize,
    selection_anchor: Option<Pos>,
    scroll_row: usize,
    scroll_col: usize,
    modified: bool,
    read_only: bool,
    is_welcome: bool,
}

impl Tab {
    fn welcome() -> Self {
        Self {
            title: String::from("welcome.txt"),
            path: None,
            lines: vec![
                String::from("Welcome to wen!"),
                String::from("GitHub: https://github.com/usegentoo/wen"),
                String::from(""),
                String::from("Mouse & Selection Controls:"),
                String::from("  - Click and drag with the mouse to highlight text"),
                String::from("  - Ctrl+C : Copy ONLY the highlighted text"),
                String::from("  - Ctrl+V : Paste at cursor (or replace highlighted text)"),
                String::from("  - Ctrl+A : Highlight and copy the entire file"),
                String::from("  - Click any folder on the right (like Pictures) to expand/collapse"),
                String::from("  - Click any file on the right to open it in a top tab"),
                String::from("  - Scroll mouse wheel over the editor OR the right file menu"),
                String::from(""),
                String::from("Keyboard Shortcuts:"),
                String::from("  Ctrl+S : Save file      Ctrl+T : New tab      Ctrl+W : Close tab"),
                String::from("  Ctrl+B : Toggle menu    Ctrl+H : Hidden       Ctrl+Q : Quit"),
            ],
            cursor_row: 0,
            cursor_col: 0,
            selection_anchor: None,
            scroll_row: 0,
            scroll_col: 0,
            modified: false,
            read_only: false,
            is_welcome: true,
        }
    }

    fn blank(index: usize) -> Self {
        Self {
            title: format!("untitled-{}.txt", index),
            path: None,
            lines: vec![String::new()],
            cursor_row: 0,
            cursor_col: 0,
            selection_anchor: None,
            scroll_row: 0,
            scroll_col: 0,
            modified: false,
            read_only: false,
            is_welcome: false,
        }
    }

    fn from_file(path: &Path) -> io::Result<Self> {
        let title = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| String::from("file"));

        let bytes = fs::read(path)?;
        match String::from_utf8(bytes) {
            Ok(text) => {
                let mut lines: Vec<String> = text.lines().map(String::from).collect();
                if text.ends_with('\n') || lines.is_empty() {
                    lines.push(String::new());
                }
                Ok(Self {
                    title,
                    path: Some(path.to_path_buf()),
                    lines,
                    cursor_row: 0,
                    cursor_col: 0,
                    selection_anchor: None,
                    scroll_row: 0,
                    scroll_col: 0,
                    modified: false,
                    read_only: false,
                    is_welcome: false,
                })
            }
            Err(err) => {
                let raw = err.into_bytes();
                let mut lines = vec![
                    format!("[Binary / Image Preview: {} ({} bytes) - Read Only]", title, raw.len()),
                    String::new(),
                ];
                for (i, chunk) in raw.chunks(16).take(128).enumerate() {
                    let hex: Vec<String> = chunk.iter().map(|b| format!("{:02X}", b)).collect();
                    let ascii: String = chunk
                        .iter()
                        .map(|&b| if b.is_ascii_graphic() || b == b' ' { b as char } else { '.' })
                        .collect();
                    lines.push(format!("{:04X}: {:<47}  {}", i * 16, hex.join(" "), ascii));
                }
                Ok(Self {
                    title,
                    path: Some(path.to_path_buf()),
                    lines,
                    cursor_row: 0,
                    cursor_col: 0,
                    selection_anchor: None,
                    scroll_row: 0,
                    scroll_col: 0,
                    modified: false,
                    read_only: true,
                    is_welcome: false,
                })
            }
        }
    }

    fn needs_save_prompt(&self) -> bool {
        self.modified && !self.read_only && !self.is_welcome
    }

    fn cursor_pos(&self) -> Pos {
        Pos {
            row: self.cursor_row,
            col: self.cursor_col,
        }
    }

    fn selection_range(&self) -> Option<(Pos, Pos)> {
        let anchor = self.selection_anchor?;
        let cursor = self.cursor_pos();
        if anchor == cursor {
            None
        } else {
            Some((anchor.min(cursor), anchor.max(cursor)))
        }
    }

    fn selected_text(&self) -> Option<String> {
        let (start, end) = self.selection_range()?;
        if start.row == end.row {
            let line = &self.lines[start.row];
            let s: String = line
                .chars()
                .skip(start.col)
                .take(end.col.saturating_sub(start.col))
                .collect();
            Some(s)
        } else {
            let mut out = String::new();
            let first: String = self.lines[start.row].chars().skip(start.col).collect();
            out.push_str(&first);
            out.push('\n');

            for r in (start.row + 1)..end.row {
                out.push_str(&self.lines[r]);
                out.push('\n');
            }

            let last: String = self.lines[end.row].chars().take(end.col).collect();
            out.push_str(&last);
            Some(out)
        }
    }

    fn delete_selection(&mut self) -> bool {
        let Some((start, end)) = self.selection_range() else {
            self.selection_anchor = None;
            return false;
        };

        if start.row == end.row {
            let start_byte = char_to_byte_idx(&self.lines[start.row], start.col);
            let end_byte = char_to_byte_idx(&self.lines[start.row], end.col);
            self.lines[start.row].replace_range(start_byte..end_byte, "");
        } else {
            let start_byte = char_to_byte_idx(&self.lines[start.row], start.col);
            self.lines[start.row].truncate(start_byte);

            let end_byte = char_to_byte_idx(&self.lines[end.row], end.col);
            let tail = self.lines[end.row][end_byte..].to_string();
            self.lines[start.row].push_str(&tail);

            self.lines.drain((start.row + 1)..=end.row);
        }

        self.cursor_row = start.row;
        self.cursor_col = start.col;
        self.selection_anchor = None;
        self.modified = true;
        true
    }

    fn insert_text(&mut self, raw_text: &str) {
        if self.read_only {
            return;
        }
        self.delete_selection();

        let normalized = raw_text.replace("\r\n", "\n").replace('\r', "\n");
        let parts: Vec<&str> = normalized.split('\n').collect();

        if parts.len() == 1 {
            let byte_idx = char_to_byte_idx(&self.lines[self.cursor_row], self.cursor_col);
            self.lines[self.cursor_row].insert_str(byte_idx, parts[0]);
            self.cursor_col += parts[0].chars().count();
        } else {
            let byte_idx = char_to_byte_idx(&self.lines[self.cursor_row], self.cursor_col);
            let suffix = self.lines[self.cursor_row].split_off(byte_idx);
            self.lines[self.cursor_row].push_str(parts[0]);

            for (i, mid) in parts[1..parts.len() - 1].iter().enumerate() {
                self.lines.insert(self.cursor_row + 1 + i, (*mid).to_string());
            }

            let last = parts[parts.len() - 1];
            let last_row = self.cursor_row + parts.len() - 1;
            self.lines.insert(last_row, format!("{}{}", last, suffix));
            self.cursor_row = last_row;
            self.cursor_col = last.chars().count();
        }

        self.modified = true;
    }

    fn ensure_cursor_visible(&mut self, view_rows: usize, view_cols: usize) {
        if self.lines.is_empty() {
            self.lines.push(String::new());
        }
        if self.cursor_row >= self.lines.len() {
            self.cursor_row = self.lines.len() - 1;
        }
        let line_len = self.lines[self.cursor_row].chars().count();
        if self.cursor_col > line_len {
            self.cursor_col = line_len;
        }

        if view_rows > 0 {
            if self.cursor_row < self.scroll_row {
                self.scroll_row = self.cursor_row;
            } else if self.cursor_row >= self.scroll_row + view_rows {
                self.scroll_row = self.cursor_row + 1 - view_rows;
            }
        }

        let cursor_vcol = logical_to_visual_col(&self.lines[self.cursor_row], self.cursor_col);
        if view_cols > 0 {
            if cursor_vcol < self.scroll_col {
                self.scroll_col = cursor_vcol;
            } else if cursor_vcol >= self.scroll_col + view_cols {
                self.scroll_col = cursor_vcol + 1 - view_cols;
            }
        }
    }
}

#[derive(Clone)]
struct TreeNode {
    path: PathBuf,
    name: String,
    depth: usize,
    is_dir: bool,
    expanded: bool,
}

#[derive(Clone)]
enum TabAction {
    Select(usize),
    Close(usize),
    New,
    ToggleSidebar,
}

#[derive(Clone, Copy)]
enum ConfirmAction {
    CloseTab(usize),
    Quit,
}

#[derive(Clone, Copy)]
enum ConfirmChoice {
    Save,
    Discard,
    Cancel,
}

struct App {
    tabs: Vec<Tab>,
    active_tab: usize,
    tab_hitboxes: Vec<(u16, u16, TabAction)>,
    confirm_action: Option<ConfirmAction>,
    modal_hitboxes: Vec<(u16, u16, u16, ConfirmChoice)>,
    home_dir: PathBuf,
    work_dir: PathBuf,
    use_home: bool,
    show_hidden: bool,
    expanded_dirs: HashSet<PathBuf>,
    visible_nodes: Vec<TreeNode>,
    tree_scroll: usize,
    show_sidebar: bool,
    is_selecting: bool,
    use_color: bool,
    clipboard: Option<Clipboard>,
    internal_clipboard: String,
    untitled_counter: usize,
    status: String,
}

impl App {
    fn new() -> Self {
        let home_dir = env::var("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("."));
        let work_dir = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let use_color = env::var("NO_COLOR").map(|v| v.is_empty()).unwrap_or(true);

        let mut app = Self {
            tabs: vec![Tab::welcome()],
            active_tab: 0,
            tab_hitboxes: Vec::new(),
            confirm_action: None,
            modal_hitboxes: Vec::new(),
            home_dir,
            work_dir,
            use_home: true,
            show_hidden: false,
            expanded_dirs: HashSet::new(),
            visible_nodes: Vec::new(),
            tree_scroll: 0,
            show_sidebar: true,
            is_selecting: false,
            use_color,
            clipboard: Clipboard::new().ok(),
            internal_clipboard: String::new(),
            untitled_counter: 1,
            status: String::from("Ctrl+T New Tab | Ctrl+C Copy | Ctrl+V Paste | Ctrl+A All"),
        };
        app.rebuild_tree();
        app
    }

    fn set_clipboard(&mut self, text: &str) {
        self.internal_clipboard = text.to_string();
        if let Some(cb) = self.clipboard.as_mut() {
            let _ = cb.set_text(text.to_string());
        }
        let _ = write_linux_cli_clipboard(text);
    }

    fn get_clipboard(&mut self) -> Option<String> {
        if let Some(cb) = self.clipboard.as_mut() {
            if let Ok(text) = cb.get_text() {
                if !text.is_empty() {
                    return Some(text);
                }
            }
        }
        if let Some(text) = read_linux_cli_clipboard() {
            if !text.is_empty() {
                return Some(text);
            }
        }
        if !self.internal_clipboard.is_empty() {
            Some(self.internal_clipboard.clone())
        } else {
            None
        }
    }

    fn current_root(&self) -> &Path {
        if self.use_home {
            &self.home_dir
        } else {
            &self.work_dir
        }
    }

    fn rebuild_tree(&mut self) {
        self.visible_nodes.clear();
        let root = self.current_root().to_path_buf();
        self.collect_dir(&root, 0);
        if self.tree_scroll >= self.visible_nodes.len() {
            self.tree_scroll = self.visible_nodes.len().saturating_sub(1);
        }
    }

    fn collect_dir(&mut self, dir: &Path, depth: usize) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };

        let mut items: Vec<(bool, String, PathBuf)> = entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !self.show_hidden && name.starts_with('.') {
                    return None;
                }
                let path = entry.path();
                let is_dir = path.is_dir();
                Some((is_dir, name, path))
            })
            .collect();

        items.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
        });

        for (is_dir, name, path) in items {
            let expanded = is_dir && self.expanded_dirs.contains(&path);
            self.visible_nodes.push(TreeNode {
                path: path.clone(),
                name,
                depth,
                is_dir,
                expanded,
            });
            if expanded {
                self.collect_dir(&path, depth + 1);
            }
        }
    }

    fn open_file(&mut self, path: &Path) {
        if let Some(existing_idx) = self
            .tabs
            .iter()
            .position(|t| t.path.as_deref() == Some(path))
        {
            self.active_tab = existing_idx;
            self.status = format!("Switched to {}", path.display());
            return;
        }

        match Tab::from_file(path) {
            Ok(tab) => {
                self.tabs.push(tab);
                self.active_tab = self.tabs.len() - 1;
                self.status = format!("Opened {}", path.display());
            }
            Err(e) => {
                self.status = format!("Cannot open {}: {}", path.display(), e);
            }
        }
    }

    fn request_close_tab(&mut self, idx: usize) {
        if idx >= self.tabs.len() {
            return;
        }
        if self.tabs[idx].needs_save_prompt() {
            self.active_tab = idx;
            self.confirm_action = Some(ConfirmAction::CloseTab(idx));
            self.status = format!(
                "Save changes to \"{}\"? Progress may be lost! [Y] Save [N] Discard [Esc] Cancel",
                self.tabs[idx].title
            );
        } else {
            self.force_close_tab(idx);
        }
    }

    fn force_close_tab(&mut self, idx: usize) {
        if idx >= self.tabs.len() {
            return;
        }
        self.tabs.remove(idx);
        if self.tabs.is_empty() {
            self.tabs.push(Tab::welcome());
            self.active_tab = 0;
            self.status = String::from("Welcome back to wen!");
        } else if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        }
    }

    fn request_quit(&mut self) -> bool {
        if let Some(first_dirty) = self.tabs.iter().position(|t| t.needs_save_prompt()) {
            self.active_tab = first_dirty;
            self.confirm_action = Some(ConfirmAction::Quit);
            let dirty_count = self.tabs.iter().filter(|t| t.needs_save_prompt()).count();
            if dirty_count == 1 {
                self.status = format!(
                    "Save changes to \"{}\"? Progress may be lost! [Y] Save [N] Discard [Esc] Cancel",
                    self.tabs[first_dirty].title
                );
            } else {
                self.status = format!(
                    "Save changes to {} unsaved tabs? Progress may be lost! [Y] Save [N] Discard [Esc] Cancel",
                    dirty_count
                );
            }
            true
        } else {
            false
        }
    }

    fn resolve_confirm(&mut self, choice: ConfirmChoice) -> bool {
        let Some(action) = self.confirm_action.take() else {
            return true;
        };

        match (action, choice) {
            (_, ConfirmChoice::Cancel) => {
                self.status = String::from("Cancelled");
                true
            }
            (ConfirmAction::CloseTab(idx), ConfirmChoice::Save) => {
                if self.save_tab(idx) {
                    self.force_close_tab(idx);
                }
                true
            }
            (ConfirmAction::CloseTab(idx), ConfirmChoice::Discard) => {
                self.force_close_tab(idx);
                true
            }
            (ConfirmAction::Quit, ConfirmChoice::Save) => {
                for i in 0..self.tabs.len() {
                    if self.tabs[i].needs_save_prompt() && !self.save_tab(i) {
                        self.active_tab = i;
                        return true;
                    }
                }
                false
            }
            (ConfirmAction::Quit, ConfirmChoice::Discard) => false,
        }
    }

    fn save_tab(&mut self, idx: usize) -> bool {
        if idx >= self.tabs.len() {
            return false;
        }
        let tab = &mut self.tabs[idx];
        if tab.read_only {
            self.status = String::from("File is read-only");
            return false;
        }
        let target = tab
            .path
            .clone()
            .unwrap_or_else(|| self.work_dir.join(&tab.title));
        let content = tab.lines.join("\n");
        match fs::write(&target, content) {
            Ok(()) => {
                tab.path = Some(target.clone());
                tab.modified = false;
                tab.is_welcome = false;
                self.status = format!("Saved {}", target.display());
                self.rebuild_tree();
                true
            }
            Err(e) => {
                self.status = format!("Save failed: {}", e);
                false
            }
        }
    }

    fn save_active_tab(&mut self) {
        self.save_tab(self.active_tab);
    }

    fn layout(&self, cols: u16, rows: u16) -> (u16, u16, usize, usize) {
        let sidebar_width = if self.show_sidebar && cols >= 44 {
            (cols / 3).clamp(22, 36)
        } else {
            0
        };
        let editor_width = cols.saturating_sub(sidebar_width);
        let body_rows = rows.saturating_sub(2) as usize;
        let text_cols = (editor_width as usize).saturating_sub(5);
        (editor_width, sidebar_width, body_rows, text_cols)
    }

    fn screen_to_text_pos(&self, col: u16, row: u16, editor_width: u16, rows: u16) -> Pos {
        let tab = &self.tabs[self.active_tab];
        let clamped_row = row.clamp(1, rows.saturating_sub(2).max(1));
        let clamped_col = col.clamp(5, editor_width.saturating_sub(1).max(5));

        let target_row =
            (tab.scroll_row + (clamped_row as usize - 1)).min(tab.lines.len().saturating_sub(1));
        let clicked_vcol = tab.scroll_col + (clamped_col as usize).saturating_sub(5);
        let target_col = visual_to_logical_col(&tab.lines[target_row], clicked_vcol);
        Pos {
            row: target_row,
            col: target_col,
        }
    }

    fn render(&mut self, stdout: &mut io::Stdout) -> io::Result<()> {
        let (cols, rows) = terminal::size()?;
        if cols < 20 || rows < 5 {
            return Ok(());
        }

        let (editor_width, sidebar_width, body_rows, text_cols) = self.layout(cols, rows);
        if !self.is_selecting {
            self.tabs[self.active_tab].ensure_cursor_visible(body_rows, text_cols);
        }

        queue!(stdout, Hide, MoveTo(0, 0), ResetColor, SetAttribute(Attribute::Reset))?;

        // 1. Top Tab Bar (Row 0)
        self.tab_hitboxes.clear();
        queue!(
            stdout,
            SetAttribute(Attribute::Reverse),
            Print(" ".repeat(cols as usize)),
            MoveTo(0, 0)
        )?;

        let mut col_cursor: u16 = 0;
        let toggle_label = if self.show_sidebar { " [Files] " } else { " [Files+] " };
        let toggle_len = toggle_label.chars().count() as u16;
        let max_tab_bar = cols.saturating_sub(toggle_len + 4);

        let mut start_tab = 0;
        while start_tab < self.active_tab {
            let needed: u16 = (start_tab..=self.active_tab)
                .map(|idx| {
                    let dirty = if self.tabs[idx].needs_save_prompt() { 1 } else { 0 };
                    (self.tabs[idx].title.chars().count() + dirty + 5) as u16
                })
                .sum();
            if needed <= max_tab_bar {
                break;
            }
            start_tab += 1;
        }

        for i in start_tab..self.tabs.len() {
            let is_active = i == self.active_tab;
            let dirty = if self.tabs[i].needs_save_prompt() { "*" } else { "" };
            let label = format!(" {}{} ", self.tabs[i].title, dirty);
            let close_btn = "x ";
            let total_len = (label.chars().count() + close_btn.chars().count() + 1) as u16;

            if col_cursor + total_len > max_tab_bar {
                break;
            }

            if is_active {
                queue!(
                    stdout,
                    SetAttribute(Attribute::Reset),
                    SetAttribute(Attribute::Bold)
                )?;
            } else {
                queue!(
                    stdout,
                    SetAttribute(Attribute::Reset),
                    SetAttribute(Attribute::Reverse)
                )?;
            }

            let label_start = col_cursor;
            let label_end = label_start + label.chars().count() as u16;
            queue!(stdout, Print(&label))?;
            self.tab_hitboxes
                .push((label_start, label_end, TabAction::Select(i)));

            let close_start = label_end;
            let close_end = close_start + close_btn.chars().count() as u16;
            queue!(stdout, Print(close_btn))?;
            self.tab_hitboxes
                .push((close_start, close_end, TabAction::Close(i)));

            queue!(
                stdout,
                SetAttribute(Attribute::Reset),
                SetAttribute(Attribute::Reverse),
                Print("│")
            )?;

            col_cursor = close_end + 1;
        }

        if col_cursor + 3 <= cols.saturating_sub(toggle_len) {
            queue!(
                stdout,
                SetAttribute(Attribute::Reset),
                SetAttribute(Attribute::Reverse),
                Print(" + ")
            )?;
            self.tab_hitboxes
                .push((col_cursor, col_cursor + 3, TabAction::New));
        }

        if cols > toggle_len {
            let toggle_start = cols - toggle_len;
            queue!(
                stdout,
                MoveTo(toggle_start, 0),
                SetAttribute(Attribute::Reset),
                SetAttribute(Attribute::Reverse),
                SetAttribute(Attribute::Bold),
                Print(toggle_label)
            )?;
            self.tab_hitboxes
                .push((toggle_start, cols, TabAction::ToggleSidebar));
        }
        queue!(stdout, ResetColor, SetAttribute(Attribute::Reset))?;

        // 2. Editor Body + Right File Explorer
        let tab = &self.tabs[self.active_tab];
        let selection = tab.selection_range();
        let sidebar_inner = (sidebar_width as usize).saturating_sub(1);

        for r in 0..body_rows {
            let screen_row = (r + 1) as u16;
            queue!(stdout, MoveTo(0, screen_row), Clear(ClearType::CurrentLine))?;

            let line_idx = tab.scroll_row + r;
            if line_idx < tab.lines.len() {
                if line_idx == tab.cursor_row {
                    queue!(stdout, SetAttribute(Attribute::Bold))?;
                } else if self.use_color {
                    queue!(stdout, SetForegroundColor(Color::DarkGrey))?;
                }
                queue!(
                    stdout,
                    Print(format!("{:>4} ", line_idx + 1)),
                    ResetColor,
                    SetAttribute(Attribute::Reset)
                )?;

                let line_str = &tab.lines[line_idx];
                let line_len = line_str.chars().count();

                let line_sel = selection.and_then(|(start, end)| {
                    if line_idx < start.row || line_idx > end.row {
                        None
                    } else {
                        let s = if line_idx == start.row { start.col } else { 0 };
                        let e = if line_idx == end.row {
                            end.col
                        } else {
                            line_len + 1
                        };
                        Some((s, e))
                    }
                });

                let mut in_highlight = false;
                let mut vcol = 0usize;
                let mut printed_cols = 0usize;

                for (char_idx, ch) in line_str.chars().enumerate() {
                    let w = char_display_width(ch, vcol);
                    let is_highlighted = line_sel
                        .map(|(s, e)| char_idx >= s && char_idx < e)
                        .unwrap_or(false);

                    for offset in 0..w {
                        let cell_vcol = vcol + offset;
                        if cell_vcol >= tab.scroll_col && printed_cols < text_cols {
                            if is_highlighted && !in_highlight {
                                queue!(stdout, SetAttribute(Attribute::Reverse))?;
                                in_highlight = true;
                            } else if !is_highlighted && in_highlight {
                                queue!(stdout, SetAttribute(Attribute::Reset))?;
                                in_highlight = false;
                            }

                            let display_ch = if ch == '\t' { ' ' } else { ch };
                            queue!(stdout, Print(display_ch))?;
                            printed_cols += 1;
                        }
                    }
                    vcol += w;
                }

                while printed_cols < text_cols {
                    let cell_vcol = tab.scroll_col + printed_cols;
                    let is_highlighted = cell_vcol == vcol
                        && line_sel
                            .map(|(s, e)| line_len >= s && line_len < e)
                            .unwrap_or(false);

                    if is_highlighted && !in_highlight {
                        queue!(stdout, SetAttribute(Attribute::Reverse))?;
                        in_highlight = true;
                    } else if !is_highlighted && in_highlight {
                        queue!(stdout, SetAttribute(Attribute::Reset))?;
                        in_highlight = false;
                    }

                    queue!(stdout, Print(' '))?;
                    printed_cols += 1;
                }

                if in_highlight {
                    queue!(stdout, SetAttribute(Attribute::Reset))?;
                }
            } else {
                if self.use_color {
                    queue!(stdout, SetForegroundColor(Color::DarkGrey))?;
                }
                queue!(
                    stdout,
                    Print("   ~ "),
                    ResetColor,
                    Print(" ".repeat(text_cols))
                )?;
            }

            // Right-Hand File Explorer Menu
            if sidebar_width > 0 {
                queue!(stdout, Print("│"))?;

                if r == 0 {
                    let root_tag = if self.use_home { "~" } else { "." };
                    let hidden_tag = if self.show_hidden { "hidden " } else { "" };
                    let header = format!(
                        " FILES ({}) {}[{}/{}]",
                        root_tag,
                        hidden_tag,
                        if self.visible_nodes.is_empty() {
                            0
                        } else {
                            self.tree_scroll + 1
                        },
                        self.visible_nodes.len()
                    );
                    let clipped = fit_width(&header, sidebar_inner);
                    queue!(
                        stdout,
                        SetAttribute(Attribute::Reverse),
                        SetAttribute(Attribute::Bold),
                        Print(clipped),
                        SetAttribute(Attribute::Reset)
                    )?;
                } else {
                    let node_idx = self.tree_scroll + (r - 1);
                    if let Some(node) = self.visible_nodes.get(node_idx) {
                        let indent = "  ".repeat(node.depth.min(6));
                        let icon = if node.is_dir {
                            if node.expanded {
                                "▾ "
                            } else {
                                "▸ "
                            }
                        } else {
                            "  "
                        };
                        let suffix = if node.is_dir { "/" } else { "" };
                        let entry = format!(" {}{}{}{}", indent, icon, node.name, suffix);
                        let clipped = fit_width(&entry, sidebar_inner);

                        let is_open_file = !node.is_dir
                            && self.tabs[self.active_tab].path.as_deref() == Some(node.path.as_path());

                        if node.is_dir {
                            if self.use_color {
                                queue!(stdout, SetForegroundColor(Color::Cyan))?;
                            }
                            queue!(
                                stdout,
                                SetAttribute(Attribute::Bold),
                                Print(clipped),
                                ResetColor,
                                SetAttribute(Attribute::Reset)
                            )?;
                        } else if is_open_file {
                            queue!(
                                stdout,
                                SetAttribute(Attribute::Reverse),
                                Print(clipped),
                                SetAttribute(Attribute::Reset)
                            )?;
                        } else {
                            queue!(stdout, Print(clipped))?;
                        }
                    } else {
                        queue!(stdout, Print(" ".repeat(sidebar_inner)))?;
                    }
                }
            }
        }

        // 3. Bottom Status Bar
        let tab = &self.tabs[self.active_tab];
        let sel_badge = match tab.selected_text() {
            Some(s) => format!(" ({} selected)", s.chars().count()),
            None => String::new(),
        };
        let right_info = format!(
            "Ln {}, Col {}{} | Ctrl+S Save | Ctrl+Q Quit ",
            tab.cursor_row + 1,
            tab.cursor_col + 1,
            sel_badge
        );
        let left_space = (cols as usize).saturating_sub(right_info.chars().count() + 1);
        let left_status = fit_width(&self.status, left_space);

        queue!(
            stdout,
            MoveTo(0, rows - 1),
            SetAttribute(Attribute::Reverse),
            Print(format!(" {}{}", left_status, right_info)),
            SetAttribute(Attribute::Reset),
            ResetColor
        )?;

        // 4. Unsaved Changes Confirmation Modal (if active)
        self.modal_hitboxes.clear();
        if let Some(action) = self.confirm_action {
            if cols >= 44 && rows >= 9 {
                let (line1, line2) = match action {
                    ConfirmAction::CloseTab(idx) => {
                        let name = self
                            .tabs
                            .get(idx)
                            .map(|t| t.title.as_str())
                            .unwrap_or("file");
                        (
                            format!("Save changes to \"{}\" before closing?", name),
                            String::from("Your progress may be lost."),
                        )
                    }
                    ConfirmAction::Quit => {
                        let dirty: Vec<&Tab> = self
                            .tabs
                            .iter()
                            .filter(|t| t.needs_save_prompt())
                            .collect();
                        let l1 = if dirty.len() == 1 {
                            format!("Save changes to \"{}\" before exiting?", dirty[0].title)
                        } else {
                            format!("Save changes to {} unsaved tabs before exiting?", dirty.len())
                        };
                        (l1, String::from("Your progress may be lost."))
                    }
                };

                let box_w = (cols.saturating_sub(4)).min(64) as usize;
                let inner_w = box_w - 2;
                let left = ((cols as usize - box_w) / 2) as u16;
                let top = ((rows as usize - 7) / 2) as u16;

                let header = " Unsaved Changes ";
                let dash_total = inner_w.saturating_sub(header.chars().count());
                let dash_left = dash_total / 2;
                let dash_right = dash_total - dash_left;

                let top_border = format!(
                    "┌{}{}{}┐",
                    "─".repeat(dash_left),
                    header,
                    "─".repeat(dash_right)
                );
                let empty_row = format!("│{}│", " ".repeat(inner_w));
                let row_l1 = format!("│{}│", center_text(&line1, inner_w));
                let row_l2 = format!("│{}│", center_text(&line2, inner_w));

                let btn_save = "[Y] Save";
                let btn_discard = "[N] Don't Save";
                let btn_cancel = "[Esc] Cancel";
                let btn_bar = format!("{}   {}   {}", btn_save, btn_discard, btn_cancel);
                let row_btns = format!("│{}│", center_text(&btn_bar, inner_w));
                let bot_border = format!("└{}┘", "─".repeat(inner_w));

                let btn_row_y = top + 5;
                let bar_len = btn_bar.chars().count();
                let bar_left_pad = inner_w.saturating_sub(bar_len) / 2;
                let inner_start = left + 1;
                let inner_end = left + 1 + inner_w as u16;

                let save_start = inner_start + bar_left_pad as u16;
                let save_end = save_start + btn_save.chars().count() as u16;
                let discard_start = save_end + 3;
                let discard_end = discard_start + btn_discard.chars().count() as u16;
                let cancel_start = discard_end + 3;
                let cancel_end = cancel_start + btn_cancel.chars().count() as u16;

                self.modal_hitboxes.push((
                    btn_row_y,
                    save_start.min(inner_end),
                    save_end.min(inner_end),
                    ConfirmChoice::Save,
                ));
                self.modal_hitboxes.push((
                    btn_row_y,
                    discard_start.min(inner_end),
                    discard_end.min(inner_end),
                    ConfirmChoice::Discard,
                ));
                self.modal_hitboxes.push((
                    btn_row_y,
                    cancel_start.min(inner_end),
                    cancel_end.min(inner_end),
                    ConfirmChoice::Cancel,
                ));

                queue!(
                    stdout,
                    SetAttribute(Attribute::Reverse),
                    SetAttribute(Attribute::Bold),
                    MoveTo(left, top),
                    Print(top_border),
                    MoveTo(left, top + 1),
                    Print(&empty_row),
                    MoveTo(left, top + 2),
                    Print(row_l1),
                    MoveTo(left, top + 3),
                    Print(row_l2),
                    MoveTo(left, top + 4),
                    Print(&empty_row),
                    MoveTo(left, btn_row_y),
                    Print(row_btns),
                    MoveTo(left, top + 6),
                    Print(bot_border),
                    SetAttribute(Attribute::Reset),
                    ResetColor
                )?;
            }
        } else {
            let cursor_vcol = logical_to_visual_col(&tab.lines[tab.cursor_row], tab.cursor_col);
            if tab.cursor_row >= tab.scroll_row && cursor_vcol >= tab.scroll_col {
                let cursor_screen_row = (tab.cursor_row - tab.scroll_row + 1) as u16;
                let cursor_screen_col = (cursor_vcol - tab.scroll_col + 5) as u16;
                if cursor_screen_row < rows - 1 && cursor_screen_col < editor_width {
                    queue!(stdout, MoveTo(cursor_screen_col, cursor_screen_row), Show)?;
                }
            }
        }

        stdout.flush()
    }

    fn handle_mouse(&mut self, mouse: MouseEvent, cols: u16, rows: u16) {
        if self.confirm_action.is_some() {
            if let MouseEventKind::Down(MouseButton::Left) = mouse.kind {
                let clicked = self
                    .modal_hitboxes
                    .iter()
                    .find(|(r, start, end, _)| {
                        mouse.row == *r && mouse.column >= *start && mouse.column < *end
                    })
                    .map(|(_, _, _, choice)| *choice);

                if let Some(choice) = clicked {
                    let _ = self.resolve_confirm(choice);
                }
            }
            return;
        }

        let (editor_width, sidebar_width, body_rows, _) = self.layout(cols, rows);

        if self.is_selecting {
            match mouse.kind {
                MouseEventKind::Drag(MouseButton::Left) => {
                    if mouse.row == 0 {
                        let tab = &mut self.tabs[self.active_tab];
                        tab.scroll_row = tab.scroll_row.saturating_sub(1);
                    } else if mouse.row >= rows - 1 {
                        let tab = &mut self.tabs[self.active_tab];
                        let max_scroll = tab.lines.len().saturating_sub(1);
                        tab.scroll_row = (tab.scroll_row + 1).min(max_scroll);
                    }
                    let pos = self.screen_to_text_pos(mouse.column, mouse.row, editor_width, rows);
                    let tab = &mut self.tabs[self.active_tab];
                    tab.cursor_row = pos.row;
                    tab.cursor_col = pos.col;
                    return;
                }
                MouseEventKind::Up(MouseButton::Left) => {
                    self.is_selecting = false;
                    let tab = &mut self.tabs[self.active_tab];
                    if tab.selection_anchor == Some(tab.cursor_pos()) {
                        tab.selection_anchor = None;
                    }
                    return;
                }
                _ => {}
            }
        }

        if let MouseEventKind::Up(MouseButton::Left) = mouse.kind {
            self.is_selecting = false;
            return;
        }

        if mouse.row == 0 {
            if let MouseEventKind::Down(MouseButton::Left) = mouse.kind {
                let clicked_action = self
                    .tab_hitboxes
                    .iter()
                    .find(|(start, end, _)| mouse.column >= *start && mouse.column < *end)
                    .map(|(_, _, action)| action.clone());

                if let Some(action) = clicked_action {
                    match action {
                        TabAction::Select(idx) => {
                            self.active_tab = idx;
                            self.status = format!("Tab: {}", self.tabs[idx].title);
                        }
                        TabAction::Close(idx) => {
                            self.request_close_tab(idx);
                        }
                        TabAction::New => {
                            self.tabs.push(Tab::blank(self.untitled_counter));
                            self.untitled_counter += 1;
                            self.active_tab = self.tabs.len() - 1;
                        }
                        TabAction::ToggleSidebar => {
                            self.show_sidebar = !self.show_sidebar;
                        }
                    }
                }
            }
            return;
        }

        if sidebar_width > 0 && mouse.column >= editor_width && mouse.row < rows - 1 {
            let list_rows = body_rows.saturating_sub(1);
            match mouse.kind {
                MouseEventKind::ScrollUp => {
                    self.tree_scroll = self.tree_scroll.saturating_sub(3);
                }
                MouseEventKind::ScrollDown => {
                    let max_scroll = self.visible_nodes.len().saturating_sub(list_rows);
                    self.tree_scroll = (self.tree_scroll + 3).min(max_scroll);
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    if mouse.row == 1 {
                        self.use_home = !self.use_home;
                        self.tree_scroll = 0;
                        self.rebuild_tree();
                        self.status = format!("Explorer root: {}", self.current_root().display());
                    } else if mouse.row >= 2 {
                        let clicked_idx = self.tree_scroll + (mouse.row as usize - 2);
                        if let Some(node) = self.visible_nodes.get(clicked_idx).cloned() {
                            if node.is_dir {
                                if self.expanded_dirs.contains(&node.path) {
                                    self.expanded_dirs.remove(&node.path);
                                } else {
                                    self.expanded_dirs.insert(node.path.clone());
                                }
                                self.rebuild_tree();
                            } else {
                                self.open_file(&node.path);
                            }
                        }
                    }
                }
                _ => {}
            }
            return;
        }

        if mouse.column < editor_width && mouse.row >= 1 && mouse.row < rows - 1 {
            match mouse.kind {
                MouseEventKind::ScrollUp => {
                    let tab = &mut self.tabs[self.active_tab];
                    tab.scroll_row = tab.scroll_row.saturating_sub(3);
                }
                MouseEventKind::ScrollDown => {
                    let tab = &mut self.tabs[self.active_tab];
                    let max_scroll = tab.lines.len().saturating_sub(1);
                    tab.scroll_row = (tab.scroll_row + 3).min(max_scroll);
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    let pos = self.screen_to_text_pos(mouse.column, mouse.row, editor_width, rows);
                    let tab = &mut self.tabs[self.active_tab];
                    tab.cursor_row = pos.row;
                    tab.cursor_col = pos.col;
                    tab.selection_anchor = Some(pos);
                    self.is_selecting = true;
                }
                _ => {}
            }
        }
    }

    fn handle_key(&mut self, key: KeyEvent, rows: u16) -> bool {
        if !matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
            return true;
        }

        if self.confirm_action.is_some() {
            return match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                    self.resolve_confirm(ConfirmChoice::Save)
                }
                KeyCode::Char('n') | KeyCode::Char('N') => {
                    self.resolve_confirm(ConfirmChoice::Discard)
                }
                KeyCode::Esc | KeyCode::Char('c') | KeyCode::Char('C') => {
                    self.resolve_confirm(ConfirmChoice::Cancel)
                }
                _ => true,
            };
        }

        let body_rows = rows.saturating_sub(2) as usize;

        match (key.code, key.modifiers) {
            (KeyCode::Char('q'), KeyModifiers::CONTROL) => return self.request_quit(),
            (KeyCode::Char('c'), KeyModifiers::CONTROL) => {
                if let Some(selected) = self.tabs[self.active_tab].selected_text() {
                    let count = selected.chars().count();
                    self.set_clipboard(&selected);
                    self.status = format!("Copied {} chars", count);
                } else {
                    self.status = String::from("Nothing highlighted — drag with mouse first, then Ctrl+C");
                }
                return true;
            }
            (KeyCode::Char('v'), KeyModifiers::CONTROL) => {
                if self.tabs[self.active_tab].read_only {
                    self.status = String::from("File is read-only");
                } else if let Some(text) = self.get_clipboard() {
                    let count = text.chars().count();
                    self.tabs[self.active_tab].insert_text(&text);
                    self.status = format!("Pasted {} chars", count);
                } else {
                    self.status = String::from("Clipboard is empty");
                }
                return true;
            }
            (KeyCode::Char('a'), KeyModifiers::CONTROL) => {
                let tab = &mut self.tabs[self.active_tab];
                let last_row = tab.lines.len().saturating_sub(1);
                let last_col = tab.lines[last_row].chars().count();
                tab.selection_anchor = Some(Pos { row: 0, col: 0 });
                tab.cursor_row = last_row;
                tab.cursor_col = last_col;
                if let Some(all_text) = tab.selected_text() {
                    let count = all_text.chars().count();
                    self.set_clipboard(&all_text);
                    self.status = format!("Selected & copied all ({} chars)", count);
                }
                return true;
            }
            (KeyCode::Char('s'), KeyModifiers::CONTROL) => {
                self.save_active_tab();
                return true;
            }
            (KeyCode::Char('b'), KeyModifiers::CONTROL) => {
                self.show_sidebar = !self.show_sidebar;
                return true;
            }
            (KeyCode::Char('t'), KeyModifiers::CONTROL) => {
                self.tabs.push(Tab::blank(self.untitled_counter));
                self.untitled_counter += 1;
                self.active_tab = self.tabs.len() - 1;
                return true;
            }
            (KeyCode::Char('w'), KeyModifiers::CONTROL) => {
                self.request_close_tab(self.active_tab);
                return true;
            }
            (KeyCode::Char('h'), KeyModifiers::CONTROL) => {
                self.show_hidden = !self.show_hidden;
                self.rebuild_tree();
                self.status = if self.show_hidden {
                    String::from("Hidden files: shown")
                } else {
                    String::from("Hidden files: hidden")
                };
                return true;
            }
            _ => {}
        }

        let tab = &mut self.tabs[self.active_tab];
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);

        match key.code {
            KeyCode::Esc => {
                tab.selection_anchor = None;
            }
            KeyCode::Up => {
                if shift {
                    if tab.selection_anchor.is_none() {
                        tab.selection_anchor = Some(tab.cursor_pos());
                    }
                } else {
                    tab.selection_anchor = None;
                }
                tab.cursor_row = tab.cursor_row.saturating_sub(1);
            }
            KeyCode::Down => {
                if shift {
                    if tab.selection_anchor.is_none() {
                        tab.selection_anchor = Some(tab.cursor_pos());
                    }
                } else {
                    tab.selection_anchor = None;
                }
                if tab.cursor_row + 1 < tab.lines.len() {
                    tab.cursor_row += 1;
                }
            }
            KeyCode::Left => {
                if shift {
                    if tab.selection_anchor.is_none() {
                        tab.selection_anchor = Some(tab.cursor_pos());
                    }
                } else {
                    tab.selection_anchor = None;
                }
                if tab.cursor_col > 0 {
                    tab.cursor_col -= 1;
                } else if tab.cursor_row > 0 {
                    tab.cursor_row -= 1;
                    tab.cursor_col = tab.lines[tab.cursor_row].chars().count();
                }
            }
            KeyCode::Right => {
                if shift {
                    if tab.selection_anchor.is_none() {
                        tab.selection_anchor = Some(tab.cursor_pos());
                    }
                } else {
                    tab.selection_anchor = None;
                }
                let line_len = tab.lines[tab.cursor_row].chars().count();
                if tab.cursor_col < line_len {
                    tab.cursor_col += 1;
                } else if tab.cursor_row + 1 < tab.lines.len() {
                    tab.cursor_row += 1;
                    tab.cursor_col = 0;
                }
            }
            KeyCode::Home => {
                if shift {
                    if tab.selection_anchor.is_none() {
                        tab.selection_anchor = Some(tab.cursor_pos());
                    }
                } else {
                    tab.selection_anchor = None;
                }
                tab.cursor_col = 0;
            }
            KeyCode::End => {
                if shift {
                    if tab.selection_anchor.is_none() {
                        tab.selection_anchor = Some(tab.cursor_pos());
                    }
                } else {
                    tab.selection_anchor = None;
                }
                tab.cursor_col = tab.lines[tab.cursor_row].chars().count();
            }
            KeyCode::PageUp => {
                tab.selection_anchor = None;
                tab.cursor_row = tab.cursor_row.saturating_sub(body_rows.max(1));
            }
            KeyCode::PageDown => {
                tab.selection_anchor = None;
                tab.cursor_row = (tab.cursor_row + body_rows.max(1)).min(tab.lines.len() - 1);
            }
            KeyCode::Enter if !tab.read_only => {
                tab.delete_selection();
                let byte_idx = char_to_byte_idx(&tab.lines[tab.cursor_row], tab.cursor_col);
                let remainder = tab.lines[tab.cursor_row].split_off(byte_idx);
                tab.cursor_row += 1;
                tab.cursor_col = 0;
                tab.lines.insert(tab.cursor_row, remainder);
                tab.modified = true;
            }
            KeyCode::Backspace if !tab.read_only => {
                if !tab.delete_selection() {
                    if tab.cursor_col > 0 {
                        let remove_idx =
                            char_to_byte_idx(&tab.lines[tab.cursor_row], tab.cursor_col - 1);
                        tab.lines[tab.cursor_row].remove(remove_idx);
                        tab.cursor_col -= 1;
                        tab.modified = true;
                    } else if tab.cursor_row > 0 {
                        let current = tab.lines.remove(tab.cursor_row);
                        tab.cursor_row -= 1;
                        tab.cursor_col = tab.lines[tab.cursor_row].chars().count();
                        tab.lines[tab.cursor_row].push_str(&current);
                        tab.modified = true;
                    }
                }
            }
            KeyCode::Delete if !tab.read_only => {
                if !tab.delete_selection() {
                    let line_len = tab.lines[tab.cursor_row].chars().count();
                    if tab.cursor_col < line_len {
                        let remove_idx =
                            char_to_byte_idx(&tab.lines[tab.cursor_row], tab.cursor_col);
                        tab.lines[tab.cursor_row].remove(remove_idx);
                        tab.modified = true;
                    } else if tab.cursor_row + 1 < tab.lines.len() {
                        let next = tab.lines.remove(tab.cursor_row + 1);
                        tab.lines[tab.cursor_row].push_str(&next);
                        tab.modified = true;
                    }
                }
            }
            KeyCode::Tab if !tab.read_only => {
                tab.delete_selection();
                let byte_idx = char_to_byte_idx(&tab.lines[tab.cursor_row], tab.cursor_col);
                tab.lines[tab.cursor_row].insert_str(byte_idx, "    ");
                tab.cursor_col += 4;
                tab.modified = true;
            }
            KeyCode::Char(c)
                if !tab.read_only
                    && matches!(key.modifiers, KeyModifiers::NONE | KeyModifiers::SHIFT) =>
            {
                tab.delete_selection();
                let byte_idx = char_to_byte_idx(&tab.lines[tab.cursor_row], tab.cursor_col);
                tab.lines[tab.cursor_row].insert(byte_idx, c);
                tab.cursor_col += 1;
                tab.modified = true;
            }
            _ => {}
        }

        true
    }
}

fn char_display_width(ch: char, visual_col: usize) -> usize {
    if ch == '\t' {
        TAB_WIDTH - (visual_col % TAB_WIDTH)
    } else if ch.is_control() {
        0
    } else {
        1
    }
}

fn logical_to_visual_col(line: &str, logical_col: usize) -> usize {
    let mut vcol = 0;
    for ch in line.chars().take(logical_col) {
        vcol += char_display_width(ch, vcol);
    }
    vcol
}

fn visual_to_logical_col(line: &str, target_vcol: usize) -> usize {
    let mut vcol = 0;
    for (idx, ch) in line.chars().enumerate() {
        let w = char_display_width(ch, vcol);
        if target_vcol < vcol + w {
            return idx;
        }
        vcol += w;
    }
    line.chars().count()
}

fn write_linux_cli_clipboard(text: &str) -> bool {
    for (cmd, args) in [("wl-copy", &[][..]), ("xclip", &["-selection", "clipboard"][..])] {
        if let Ok(mut child) = Command::new(cmd)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(text.as_bytes());
            }
            if child.wait().map(|s| s.success()).unwrap_or(false) {
                return true;
            }
        }
    }
    false
}

fn read_linux_cli_clipboard() -> Option<String> {
    for (cmd, args) in [
        ("wl-paste", &["-n"][..]),
        ("xclip", &["-o", "-selection", "clipboard"][..]),
    ] {
        if let Ok(out) = Command::new(cmd).args(args).output() {
            if out.status.success() {
                if let Ok(s) = String::from_utf8(out.stdout) {
                    return Some(s);
                }
            }
        }
    }
    None
}

fn char_to_byte_idx(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(idx, _)| idx)
        .unwrap_or(s.len())
}

fn fit_width(s: &str, width: usize) -> String {
    let clipped: String = s.chars().take(width).collect();
    let pad = width.saturating_sub(clipped.chars().count());
    format!("{}{}", clipped, " ".repeat(pad))
}

fn center_text(s: &str, width: usize) -> String {
    let clipped: String = s.chars().take(width).collect();
    let len = clipped.chars().count();
    let total_pad = width.saturating_sub(len);
    let left_pad = total_pad / 2;
    let right_pad = total_pad - left_pad;
    format!("{}{}{}", " ".repeat(left_pad), clipped, " ".repeat(right_pad))
}

fn main() -> io::Result<()> {
    let _cleanup = CleanUp;
    terminal::enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;

    let mut app = App::new();

    loop {
        app.render(&mut stdout)?;
        let (cols, rows) = terminal::size()?;

        match event::read()? {
            Event::Key(key) => {
                if !app.handle_key(key, rows) {
                    break;
                }
            }
            Event::Mouse(mouse) => {
                app.handle_mouse(mouse, cols, rows);
            }
            Event::Resize(_, _) => {}
            _ => {}
        }
    }

    Ok(())
}
