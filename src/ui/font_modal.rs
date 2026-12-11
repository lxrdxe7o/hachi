use ratatui::{
    buffer::Buffer,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear, Widget},
};

use crate::fonts::{format_pt_size, FontItem, FontTarget, FontsState, InstallJobState};
use crate::ui::animation::{draw_scrollbar, rotor_glyph, truncate_chars};
use crate::ui::header_art::HeaderLogoStyle;
use crate::ui::icons::{GlyphMode, IconSet};
use crate::ui::theme::{dim_backdrop, ThemePalette, UiDensity};

/// Catalog filter pill inside the Nerd Font Studio modal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FontFilterTab {
    #[default]
    All,
    Installed,
    Downloadable,
}

impl FontFilterTab {
    pub fn next(self) -> Self {
        match self {
            Self::All => Self::Installed,
            Self::Installed => Self::Downloadable,
            Self::Downloadable => Self::All,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::All => Self::Downloadable,
            Self::Installed => Self::All,
            Self::Downloadable => Self::Installed,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Installed => "Installed",
            Self::Downloadable => "Download",
        }
    }
}

/// Interactive state for the Nerd Font Studio modal.
#[derive(Debug, Clone, Default)]
pub struct FontModalState {
    pub open: bool,
    pub query: String,
    pub search_focused: bool,
    pub filter_tab: FontFilterTab,
    pub selected: usize,
    pub scroll: usize,
    pub visible_rows: usize,
}

impl FontModalState {
    pub fn sync_selection(&mut self, total: usize) {
        if total == 0 {
            self.selected = 0;
            self.scroll = 0;
            return;
        }
        self.selected = self.selected.min(total - 1);
        let page = self.visible_rows.max(1);
        if self.selected < self.scroll {
            self.scroll = self.selected;
        } else if self.selected >= self.scroll + page {
            self.scroll = self.selected.saturating_sub(page - 1);
        }
        self.scroll = self.scroll.min(total.saturating_sub(page));
    }
}

/// Filter font catalog entries by tab and search query.
pub fn filter_font_entries<'a>(
    entries: &'a [FontItem],
    filter_tab: FontFilterTab,
    query: &str,
) -> Vec<&'a FontItem> {
    let q = query.trim().to_ascii_lowercase();
    let base = entries.iter().filter(|item| match filter_tab {
        FontFilterTab::All => true,
        FontFilterTab::Installed => item.installed,
        FontFilterTab::Downloadable => !item.installed && item.archive_name.is_some(),
    });

    if q.is_empty() {
        return base.collect();
    }

    let mut scored: Vec<(i32, &'a FontItem)> = base
        .filter_map(|item| {
            let name_lc = item.display_name.to_ascii_lowercase();
            let fam_lc = item.family_name.to_ascii_lowercase();
            let hay = format!(
                "{} {} {} {}",
                name_lc,
                fam_lc,
                item.style_tag.to_ascii_lowercase(),
                item.description.to_ascii_lowercase()
            );
            if name_lc.starts_with(&q) || fam_lc.starts_with(&q) {
                Some((100, item))
            } else if hay.contains(&q) {
                Some((50, item))
            } else if is_subsequence(&q, &hay) {
                Some((10, item))
            } else {
                None
            }
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0));
    scored.into_iter().map(|(_, item)| item).collect()
}

fn is_subsequence(needle: &str, haystack: &str) -> bool {
    let mut chars = needle.chars();
    let Some(mut cur) = chars.next() else {
        return true;
    };
    for hc in haystack.chars() {
        if hc == cur {
            if let Some(next) = chars.next() {
                cur = next;
            } else {
                return true;
            }
        }
    }
    false
}

pub struct FontStudioPopup<'a> {
    pub fonts: &'a FontsState,
    pub modal: &'a FontModalState,
    pub palette: &'a ThemePalette,
    pub icons: &'a IconSet,
    pub glyph_mode: GlyphMode,
    pub header_style: HeaderLogoStyle,
    pub density: UiDensity,
    pub phase_secs: f32,
    pub reduced_motion: bool,
}

impl FontStudioPopup<'_> {
    /// Render the Nerd Font Studio modal and return the number of visible catalog rows.
    pub fn render_modal(self, screen: Rect, buf: &mut Buffer) -> usize {
        if screen.width < 24 || screen.height < 8 {
            return 1;
        }

        let target_w = ((screen.width as u32 * 84) / 100)
            .clamp(60, 108)
            .min(screen.width as u32) as u16;
        let target_h = ((screen.height as u32 * 80) / 100)
            .clamp(18, 34)
            .min(screen.height as u32) as u16;
        let area = Rect::new(
            screen.x + screen.width.saturating_sub(target_w) / 2,
            screen.y + screen.height.saturating_sub(target_h) / 2,
            target_w,
            target_h,
        );

        dim_backdrop(buf, screen, self.palette);
        Clear.render(area, buf);
        buf.set_style(area, Style::default().bg(self.palette.surface_elevated));

        let matches = filter_font_entries(
            &self.fonts.entries,
            self.modal.filter_tab,
            &self.modal.query,
        );
        let selected_item = matches.get(self.modal.selected).copied();

        let primary_action = match selected_item {
            Some(item) if !item.installed && item.archive_name.is_some() => "Install & Apply",
            _ => "Apply",
        };

        let bottom_hints = Line::from(vec![
            Span::raw(" "),
            Span::styled("Enter", self.palette.keycap_style()),
            Span::styled(format!(" {}  ", primary_action), self.palette.dim_style()),
            Span::styled("i", self.palette.keycap_style()),
            Span::styled(" Install  ", self.palette.dim_style()),
            Span::styled("+/-", self.palette.keycap_style()),
            Span::styled(" Size  ", self.palette.dim_style()),
            Span::styled("t", self.palette.keycap_style()),
            Span::styled(" Target  ", self.palette.dim_style()),
            Span::styled("Tab", self.palette.keycap_style()),
            Span::styled(" Filter  ", self.palette.dim_style()),
            Span::styled("/", self.palette.keycap_style()),
            Span::styled(" Search  ", self.palette.dim_style()),
            Span::styled("Esc", self.palette.keycap_style()),
            Span::styled(" Close ", self.palette.dim_style()),
        ]);

        let block = Block::default()
            .title(Span::styled(
                format!(" {} Nerd Font Studio & Typography ", self.icons.font),
                self.palette.title_style(),
            ))
            .title_bottom(bottom_hints.right_aligned())
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(
                Style::default()
                    .fg(self.palette.primary)
                    .add_modifier(Modifier::BOLD),
            )
            .style(Style::default().bg(self.palette.surface_elevated));

        let inner = block.inner(area);
        block.render(area, buf);

        if inner.width < 20 || inner.height < 4 {
            return 1;
        }

        let show_top_bar = inner.height >= 6;
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints(if show_top_bar {
                vec![
                    Constraint::Length(1), // Row 0: Search + Filter tabs
                    Constraint::Length(1), // Row 1: Target + Size + Install status
                    Constraint::Length(1), // Row 2: Divider
                    Constraint::Min(2),    // Body: List + Preview
                ]
            } else {
                vec![
                    Constraint::Length(0),
                    Constraint::Length(0),
                    Constraint::Length(0),
                    Constraint::Min(2),
                ]
            })
            .split(inner);

        if show_top_bar {
            self.render_top_bar(chunks[0], chunks[1], buf);
            let rule = "─".repeat(chunks[2].width as usize);
            buf.set_string(chunks[2].x, chunks[2].y, rule, self.palette.divider_style());
        }

        let body = chunks[3];
        if body.width >= 66 && body.height >= 8 {
            let cols = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([
                    Constraint::Percentage(54),
                    Constraint::Length(1),
                    Constraint::Min(18),
                ])
                .split(body);

            let vis_rows = self.render_catalog_list(cols[0], buf, &matches);
            for y in cols[1].y..cols[1].bottom() {
                buf.set_string(cols[1].x, y, "│", self.palette.divider_style());
            }
            self.render_preview_pane(cols[2], buf, selected_item);
            vis_rows
        } else {
            self.render_catalog_list(body, buf, &matches)
        }
    }

    fn render_top_bar(&self, row0: Rect, row1: Rect, buf: &mut Buffer) {
        let total_n = self.fonts.entries.len();
        let inst_n = self.fonts.entries.iter().filter(|e| e.installed).count();
        let dl_n = self
            .fonts
            .entries
            .iter()
            .filter(|e| !e.installed && e.archive_name.is_some())
            .count();

        let cursor = if self.modal.search_focused
            && (self.reduced_motion || ((self.phase_secs * 2.5) as u32).is_multiple_of(2))
        {
            "▌"
        } else {
            ""
        };

        let search_span = if self.modal.search_focused || !self.modal.query.is_empty() {
            Line::from(vec![
                Span::styled(
                    " / ",
                    Style::default()
                        .fg(self.palette.secondary)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("{}{}", truncate_chars(&self.modal.query, 24), cursor),
                    self.palette.text_style().add_modifier(Modifier::BOLD),
                ),
            ])
        } else {
            Line::from(vec![
                Span::styled(" [/] ", self.palette.keycap_style()),
                Span::styled("Search fonts…", self.palette.dim_style()),
            ])
        };
        buf.set_line(row0.x, row0.y, &search_span, row0.width);

        // Right-aligned filter tabs
        let tab_pill = |tab: FontFilterTab, count: usize| -> Span<'_> {
            let txt = format!(" {} ({}) ", tab.label(), count);
            if self.modal.filter_tab == tab {
                Span::styled(
                    txt,
                    Style::default()
                        .fg(self.palette.bg)
                        .bg(self.palette.primary)
                        .add_modifier(Modifier::BOLD),
                )
            } else {
                Span::styled(txt, self.palette.muted_badge_style())
            }
        };

        let pills = Line::from(vec![
            tab_pill(FontFilterTab::All, total_n),
            Span::raw(" "),
            tab_pill(FontFilterTab::Installed, inst_n),
            Span::raw(" "),
            tab_pill(FontFilterTab::Downloadable, dl_n),
        ]);
        let pw = pills.width() as u16;
        if row0.width > pw + (search_span.width() as u16) + 2 {
            let px = row0.right().saturating_sub(pw + 1);
            buf.set_line(px, row0.y, &pills, pw);
        }

        // Row 1: Target terminal + Font size + Install status
        let resolved_auto = self.fonts.detected.resolve_auto_target();
        let target_txt = if self.fonts.target == FontTarget::Auto {
            format!("Auto ({})", resolved_auto.short_label())
        } else {
            self.fonts.target.label().to_string()
        };

        let mut row1_spans = vec![
            Span::styled(" Target: ", self.palette.dim_style()),
            Span::styled(
                format!(" < {} > ", target_txt),
                self.palette.badge_style(self.palette.primary),
            ),
            Span::styled("  Size: ", self.palette.dim_style()),
            Span::styled(" - ", self.palette.keycap_style()),
            Span::styled(
                format!(" {}pt ", format_pt_size(self.fonts.active_size)),
                self.palette.text_style().add_modifier(Modifier::BOLD),
            ),
            Span::styled(" + ", self.palette.keycap_style()),
        ];

        if let InstallJobState::Running {
            display_name,
            stage,
            ..
        } = &self.fonts.install_job
        {
            let spin = if self.reduced_motion {
                "◉"
            } else {
                rotor_glyph(self.phase_secs * 6.0)
            };
            row1_spans.push(Span::raw("  "));
            row1_spans.push(Span::styled(
                format!("{} {} — {}", spin, truncate_chars(display_name, 18), stage),
                self.palette.badge_style(self.palette.accent),
            ));
        }

        buf.set_line(row1.x, row1.y, &Line::from(row1_spans), row1.width);
    }

    fn render_catalog_list(&self, area: Rect, buf: &mut Buffer, matches: &[&FontItem]) -> usize {
        if area.height == 0 || area.width < 12 {
            return 1;
        }
        let max_rows = area.height as usize;
        if matches.is_empty() {
            buf.set_string(
                area.x + 2,
                area.y + 1.min(area.height - 1),
                truncate_chars(
                    "No matching fonts found",
                    area.width.saturating_sub(3) as usize,
                ),
                self.palette.dim_style(),
            );
            return max_rows;
        }

        let sel = self.modal.selected.min(matches.len().saturating_sub(1));
        let scroll = self
            .modal
            .scroll
            .min(matches.len().saturating_sub(max_rows));
        let has_sb = matches.len() > max_rows;
        let row_w = area.width.saturating_sub(if has_sb { 1 } else { 0 });

        for (row_idx, item) in matches.iter().skip(scroll).take(max_rows).enumerate() {
            let abs = scroll + row_idx;
            let is_sel = abs == sel;
            let is_active = item
                .family_name
                .eq_ignore_ascii_case(&self.fonts.active_family)
                || item
                    .display_name
                    .eq_ignore_ascii_case(&self.fonts.active_family);
            let y = area.y + row_idx as u16;
            let row_rect = Rect::new(area.x, y, row_w, 1);

            if is_sel {
                buf.set_style(
                    row_rect,
                    Style::default().bg(self.palette.row_highlight_bg()),
                );
            }

            let (status_sym, status_col) = if is_active {
                (self.icons.active_dot, self.palette.success)
            } else if item.installed {
                (self.icons.check, self.palette.primary)
            } else {
                (self.icons.download, self.palette.text_dim)
            };

            let tag_str = format!(" {} ", item.style_tag);
            let tag_w = tag_str.chars().count();
            let show_tag = row_w as usize > tag_w + 18;
            let name_max = if show_tag {
                (row_w as usize).saturating_sub(tag_w + 8)
            } else {
                (row_w as usize).saturating_sub(7)
            };

            let name_txt = truncate_chars(&item.display_name, name_max);
            let pad_gap = if show_tag {
                (row_w as usize).saturating_sub(6 + name_txt.chars().count() + tag_w + 1)
            } else {
                0
            };

            let mut spans = vec![
                Span::styled(
                    if is_sel {
                        format!(" {} ", self.icons.cursor)
                    } else {
                        "   ".into()
                    },
                    self.palette.highlight_style(),
                ),
                Span::styled(
                    format!("{} ", status_sym),
                    Style::default().fg(status_col).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    name_txt,
                    if is_active || is_sel {
                        self.palette.text_style().add_modifier(Modifier::BOLD)
                    } else if item.installed {
                        self.palette.text_style()
                    } else {
                        self.palette.dim_style()
                    },
                ),
            ];

            if show_tag {
                if pad_gap > 0 {
                    spans.push(Span::raw(" ".repeat(pad_gap)));
                }
                spans.push(Span::styled(
                    tag_str,
                    if is_sel {
                        self.palette.badge_style(self.palette.secondary)
                    } else {
                        self.palette.muted_badge_style()
                    },
                ));
            }

            buf.set_line(area.x, y, &Line::from(spans), row_w);
        }

        if has_sb {
            draw_scrollbar(buf, area, matches.len(), max_rows, scroll, self.palette);
        }
        max_rows
    }

    fn render_preview_pane(&self, area: Rect, buf: &mut Buffer, selected: Option<&FontItem>) {
        if area.width < 16 || area.height < 6 {
            return;
        }
        let mut y = area.y;
        let max_w = area.width.saturating_sub(2) as usize;
        let px = area.x + 1;

        if let Some(item) = selected {
            let is_active = item
                .family_name
                .eq_ignore_ascii_case(&self.fonts.active_family)
                || item
                    .display_name
                    .eq_ignore_ascii_case(&self.fonts.active_family);
            let (badge_txt, badge_col) = if is_active {
                (" ACTIVE ", self.palette.success)
            } else if item.installed {
                (" INSTALLED ", self.palette.primary)
            } else {
                (" DOWNLOAD ", self.palette.accent)
            };

            let title_line = Line::from(vec![
                Span::styled(
                    truncate_chars(&item.display_name, max_w.saturating_sub(14)),
                    self.palette.title_style(),
                ),
                Span::raw(" "),
                Span::styled(badge_txt, self.palette.badge_style(badge_col)),
            ]);
            buf.set_line(px, y, &title_line, area.width.saturating_sub(1));
            y += 1;

            if y < area.bottom() {
                let fam_line = Line::from(vec![
                    Span::styled("Family: ", self.palette.dim_style()),
                    Span::styled(
                        truncate_chars(&item.family_name, max_w.saturating_sub(8)),
                        self.palette.text_style(),
                    ),
                ]);
                buf.set_line(px, y, &fam_line, area.width.saturating_sub(1));
                y += 1;
            }
            if y < area.bottom() {
                buf.set_string(
                    px,
                    y,
                    truncate_chars(&item.description, max_w),
                    self.palette.dim_style(),
                );
                y += 1;
            }
            if y < area.bottom() {
                let terms = self.fonts.detected.summary_badges();
                let term_txt = if terms.is_empty() {
                    "None detected".to_string()
                } else {
                    terms.join(" · ")
                };
                let det_line = Line::from(vec![
                    Span::styled("Backends: ", self.palette.dim_style()),
                    Span::styled(
                        truncate_chars(&term_txt, max_w.saturating_sub(10)),
                        Style::default().fg(self.palette.accent),
                    ),
                ]);
                buf.set_line(px, y, &det_line, area.width.saturating_sub(1));
                y += 1;
            }
        }

        if y + 1 < area.bottom() {
            buf.set_string(
                px,
                y,
                "─".repeat(max_w.min(area.width as usize)),
                self.palette.divider_style(),
            );
            y += 1;
        }

        // Specimen 1: Code & Ligatures
        if y + 3 < area.bottom() {
            buf.set_string(
                px,
                y,
                "Code & Ligatures Specimen",
                self.palette.highlight_style(),
            );
            y += 1;
            let code_lines = [
                "fn hachi(rpm: u32) -> Result<()>",
                "let ok = a != b && x >= y || k => v;",
                "0O 1lI :: |> <= >= === !==",
            ];
            for line in code_lines {
                if y >= area.bottom() {
                    break;
                }
                buf.set_string(
                    px,
                    y,
                    truncate_chars(line, max_w),
                    self.palette.text_style(),
                );
                y += 1;
            }
        }

        // Specimen 2: Nerd Font Icons & Powerline
        if y + 3 < area.bottom() {
            y += 1;
            buf.set_string(
                px,
                y,
                "Nerd Font Icons & Telemetry Glyphs",
                self.palette.highlight_style(),
            );
            y += 1;
            if y < area.bottom() {
                buf.set_string(
                    px,
                    y,
                    truncate_chars("󰓅 󰍛 󰕾 󰨇 󰒓 󰦬 󰃠 󰌌 󰖩 󰂱 󰛖 󰏘     ", max_w),
                    Style::default().fg(self.palette.primary),
                );
                y += 1;
            }
            if y < area.bottom() {
                buf.set_string(
                    px,
                    y,
                    truncate_chars("     ▏▎▍▌▋▊▉█  ⣿⣷⣯⣟  «蜂»", max_w),
                    Style::default().fg(self.palette.secondary),
                );
                y += 1;
            }
        }

        // Bottom: In-TUI Appearance Quick Toggles
        let app_rows = 4u16;
        if area.bottom() > y + app_rows {
            let ay = area.bottom() - app_rows;
            buf.set_string(
                px,
                ay,
                "─".repeat(max_w.min(area.width as usize)),
                self.palette.divider_style(),
            );

            let line1 = Line::from(vec![
                Span::styled("g", self.palette.keycap_style()),
                Span::styled(
                    format!(" Glyphs:{}  ", self.glyph_mode.name()),
                    self.palette.text_style(),
                ),
                Span::styled("L", self.palette.keycap_style()),
                Span::styled(
                    format!(" Logo:{}", self.header_style.name()),
                    self.palette.text_style(),
                ),
            ]);
            buf.set_line(px, ay + 1, &line1, area.width.saturating_sub(1));

            let sw = self.palette.preset.swatch_colors();
            let line2 = Line::from(vec![
                Span::styled("d", self.palette.keycap_style()),
                Span::styled(
                    format!(" Density:{}  ", self.density.name()),
                    self.palette.text_style(),
                ),
                Span::styled("c", self.palette.keycap_style()),
                Span::styled(
                    format!(" Theme:{} ", self.palette.preset.name()),
                    self.palette.text_style(),
                ),
                Span::styled("●", Style::default().fg(sw[0])),
                Span::styled("●", Style::default().fg(sw[1])),
                Span::styled("●", Style::default().fg(sw[2])),
                Span::styled("●", Style::default().fg(sw[3])),
            ]);
            buf.set_line(px, ay + 2, &line2, area.width.saturating_sub(1));
        }
    }
}
