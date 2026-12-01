use arboard::Clipboard;
use crossterm::{
    cursor::{Hide, MoveTo, Show},
    event::{
        self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
        KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    },
    execute, queue,
    style::{Attribute, Color, Print, ResetColor, SetAttribute, SetBackgroundColor, SetForegroundColor},
    terminal::{self, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen},
};
use std::{
    collections::HashSet,
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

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
}

impl Tab {
    fn welcome() -> Self {
        Self {
            title: String::from("welcome.txt"),
            path: None,
            lines: vec![
                String::from("Welcome to wen!"),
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
                String::from("  Ctrl+S : Save file      Ctrl+N : New tab      Ctrl+W : Close tab"),
                String::from("  Ctrl+B : Toggle menu    Ctrl+H : Dotfiles     Ctrl+Q : Quit"),
            ],
            cursor_row: 0,
            cursor_col: 0,
            selection_anchor: None,
            scroll_row: 0,
            scroll_col: 0,
            modified: false,
            read_only: false,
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
                })
            }
        }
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

        if view_cols > 0 {
            if self.cursor_col < self.scroll_col {
                self.scroll_col = self.cursor_col;
            } else if self.cursor_col >= self.scroll_col + view_cols {
                self.scroll_col = self.cursor_col + 1 - view_cols;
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

struct App {
    tabs: Vec<Tab>,
    active_tab: usize,
    tab_hitboxes: Vec<(u16, u16, TabAction)>,
    home_dir: PathBuf,
    work_dir: PathBuf,
    use_home: bool,
    show_hidden: bool,
    expanded_dirs: HashSet<PathBuf>,
    visible_nodes: Vec<TreeNode>,
    tree_scroll: usize,
    show_sidebar: bool,
    is_selecting: bool,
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

        let mut app = Self {
            tabs: vec![Tab::welcome()],
            active_tab: 0,
            tab_hitboxes: Vec::new(),
            home_dir,
            work_dir,
            use_home: true,
            show_hidden: false,
            expanded_dirs: HashSet::new(),
            visible_nodes: Vec::new(),
            tree_scroll: 0,
            show_sidebar: true,
            is_selecting: false,
            clipboard: Clipboard::new().ok(),
            internal_clipboard: String::new(),
            untitled_counter: 1,
            status: String::from("Drag mouse to highlight | Ctrl+C Copy | Ctrl+V Paste | Ctrl+A Copy All"),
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

    fn close_tab(&mut self, idx: usize) {
        if idx >= self.tabs.len() {
            return;
        }
        self.tabs.remove(idx);
        if self.tabs.is_empty() {
            self.tabs.push(Tab::blank(self.untitled_counter));
            self.untitled_counter += 1;
            self.active_tab = 0;
        } else if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        }
    }

    fn save_active_tab(&mut self) {
        let tab = &mut self.tabs[self.active_tab];
        if tab.read_only {
            self.status = String::from("File is read-only");
            return;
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
                self.status = format!("Saved {}", target.display());
                self.rebuild_tree();
            }
            Err(e) => {
                self.status = format!("Save failed: {}", e);
            }
        }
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
        let clicked_text_col = (clamped_col as usize).saturating_sub(5);
        let target_col =
            (tab.scroll_col + clicked_text_col).min(tab.lines[target_row].chars().count());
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

        queue!(stdout, Hide, MoveTo(0, 0))?;

        // 1. Top Tab Bar (Row 0)
        self.tab_hitboxes.clear();
        queue!(
            stdout,
            SetBackgroundColor(Color::DarkGrey),
            SetForegroundColor(Color::White),
            Clear(ClearType::CurrentLine)
        )?;

        let mut col_cursor: u16 = 0;
        let max_tab_bar = cols.saturating_sub(11);

        for i in 0..self.tabs.len() {
            let is_active = i == self.active_tab;
            let dirty = if self.tabs[i].modified { "*" } else { "" };
            let label = format!(" {}{} ", self.tabs[i].title, dirty);
            let close_btn = "x ";
            let total_len = (label.chars().count() + close_btn.chars().count()) as u16;

            if col_cursor + total_len > max_tab_bar {
                break;
            }

            if is_active {
                queue!(
                    stdout,
                    SetBackgroundColor(Color::Blue),
                    SetForegroundColor(Color::White),
                    SetAttribute(Attribute::Bold)
                )?;
            } else {
                queue!(
                    stdout,
                    SetAttribute(Attribute::Reset),
                    SetBackgroundColor(Color::Black),
                    SetForegroundColor(Color::Grey)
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
                SetBackgroundColor(Color::DarkGrey),
                SetForegroundColor(Color::White)
            )?;

            col_cursor = close_end + 1;
            if col_cursor < max_tab_bar {
                queue!(stdout, Print(" "))?;
            }
        }

        if col_cursor + 3 <= max_tab_bar {
            queue!(
                stdout,
                SetBackgroundColor(Color::DarkGrey),
                SetForegroundColor(Color::White),
                Print(" + ")
            )?;
            self.tab_hitboxes
                .push((col_cursor, col_cursor + 3, TabAction::New));
        }

        let toggle_label = if self.show_sidebar { " [Files] " } else { " [Files+] " };
        let toggle_len = toggle_label.chars().count() as u16;
        if cols > toggle_len {
            let toggle_start = cols - toggle_len;
            queue!(
                stdout,
                MoveTo(toggle_start, 0),
                SetBackgroundColor(Color::Blue),
                SetForegroundColor(Color::White),
                Print(toggle_label)
            )?;
            self.tab_hitboxes
                .push((toggle_start, cols, TabAction::ToggleSidebar));
        }
        queue!(stdout, ResetColor)?;

        // 2. Editor Body (with Mouse Highlight Rendering) + Right File Explorer
        let tab = &self.tabs[self.active_tab];
        let selection = tab.selection_range();
        let sidebar_inner = (sidebar_width as usize).saturating_sub(1);

        for r in 0..body_rows {
            let screen_row = (r + 1) as u16;
            queue!(stdout, MoveTo(0, screen_row), Clear(ClearType::CurrentLine))?;

            let line_idx = tab.scroll_row + r;
            if line_idx < tab.lines.len() {
                let gutter_fg = if line_idx == tab.cursor_row {
                    Color::White
                } else {
                    Color::DarkGrey
                };
                queue!(
                    stdout,
                    SetForegroundColor(gutter_fg),
                    Print(format!("{:>4} ", line_idx + 1)),
                    ResetColor
                )?;

                let line_chars: Vec<char> = tab.lines[line_idx].chars().collect();
                let line_len = line_chars.len();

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
                for vis_col in 0..text_cols {
                    let char_idx = tab.scroll_col + vis_col;
                    let is_highlighted = line_sel
                        .map(|(s, e)| char_idx >= s && char_idx < e)
                        .unwrap_or(false);

                    if is_highlighted && !in_highlight {
                        queue!(
                            stdout,
                            SetBackgroundColor(Color::Cyan),
                            SetForegroundColor(Color::Black)
                        )?;
                        in_highlight = true;
                    } else if !is_highlighted && in_highlight {
                        queue!(stdout, ResetColor)?;
                        in_highlight = false;
                    }

                    let ch = if char_idx < line_len {
                        line_chars[char_idx]
                    } else {
                        ' '
                    };
                    queue!(stdout, Print(ch))?;
                }
                if in_highlight {
                    queue!(stdout, ResetColor)?;
                }
            } else {
                queue!(
                    stdout,
                    SetForegroundColor(Color::DarkGrey),
                    Print("   ~ "),
                    ResetColor,
                    Print(" ".repeat(text_cols))
                )?;
            }

            // Right-Hand File Explorer Menu
            if sidebar_width > 0 {
                queue!(
                    stdout,
                    SetForegroundColor(Color::DarkGrey),
                    Print("│"),
                    ResetColor
                )?;

                if r == 0 {
                    let root_tag = if self.use_home { "~" } else { "." };
                    let hidden_tag = if self.show_hidden { ".*" } else { "" };
                    let header = format!(
                        " FILES ({}) {} [{}/{}]",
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
                        SetBackgroundColor(Color::DarkGrey),
                        SetForegroundColor(Color::White),
                        Print(clipped),
                        ResetColor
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
                            queue!(
                                stdout,
                                SetForegroundColor(Color::Cyan),
                                Print(clipped),
                                ResetColor
                            )?;
                        } else if is_open_file {
                            queue!(
                                stdout,
                                SetBackgroundColor(Color::Blue),
                                SetForegroundColor(Color::White),
                                Print(clipped),
                                ResetColor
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
            "Ln {}, Col {}{} | Ctrl+C Copy | Ctrl+V Paste | Ctrl+A All ",
            tab.cursor_row + 1,
            tab.cursor_col + 1,
            sel_badge
        );
        let left_space = (cols as usize).saturating_sub(right_info.chars().count() + 1);
        let left_status = fit_width(&self.status, left_space);

        queue!(
            stdout,
            MoveTo(0, rows - 1),
            SetBackgroundColor(Color::Blue),
            SetForegroundColor(Color::White),
            Print(format!(" {}{}", left_status, right_info)),
            ResetColor
        )?;

        if tab.cursor_row >= tab.scroll_row && tab.cursor_col >= tab.scroll_col {
            let cursor_screen_row = (tab.cursor_row - tab.scroll_row + 1) as u16;
            let cursor_screen_col = (tab.cursor_col - tab.scroll_col + 5) as u16;
            if cursor_screen_row < rows - 1 && cursor_screen_col < editor_width {
                queue!(stdout, MoveTo(cursor_screen_col, cursor_screen_row), Show)?;
            }
        }

        stdout.flush()
    }

    fn handle_mouse(&mut self, mouse: MouseEvent, cols: u16, rows: u16) {
        let (editor_width, sidebar_width, body_rows, _) = self.layout(cols, rows);

        // Handle active mouse drag highlighting anywhere across the screen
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

        // Top Tab Bar Clicks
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
                            self.close_tab(idx);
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

        // Right File Explorer Menu Interaction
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

        // Main Editor Area Interaction (Scroll + Click & Drag Highlight)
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

        let body_rows = rows.saturating_sub(2) as usize;

        match (key.code, key.modifiers) {
            (KeyCode::Char('q'), KeyModifiers::CONTROL) => return false,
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
            (KeyCode::Char('n'), KeyModifiers::CONTROL) => {
                self.tabs.push(Tab::blank(self.untitled_counter));
                self.untitled_counter += 1;
                self.active_tab = self.tabs.len() - 1;
                return true;
            }
            (KeyCode::Char('w'), KeyModifiers::CONTROL) => {
                self.close_tab(self.active_tab);
                return true;
            }
            (KeyCode::Char('h'), KeyModifiers::CONTROL) => {
                self.show_hidden = !self.show_hidden;
                self.rebuild_tree();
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
