//! Bee-themed header art and animated holographic logo rendering for HACHI (蜂 = bee)

use std::f32::consts::TAU;

use ratatui::{buffer::Buffer, layout::Rect, style::Color};

use crate::ui::animation::lerp_rgb;
use crate::ui::theme::ThemePalette;

/// Header art lines - Cute bee design using braille characters
pub const HEADER_ART: &[&str] = &[
    "                                                ",
    "                                                ",
    "                                                ",
    "              ⣀⣀⣤⣤⣤⣤⣤⣤⣀⣀                        ",
    "          ⣀⣴⣾⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣷⣦⣄                    ",
    "        ⣠⣾⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣷⣄                  ",
    "       ⣴⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣦                 ",
    "   ⢀⣤⣤⣾⣿⣿⣿⣿⣿⣿⡿⠛⠛⠛⠛⠛⠛⢿⣿⣿⣿⣿⣿⣿⣿⣷⣤⣤⡀             ",
    "  ⣴⣿⣿⣿⣿⣿⣿⣿⣿⣿⡟⠀⠀⣀⣀⣀⣀⠀⠀⢻⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣦            ",
    " ⣼⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⠀⠀⣿⣿⣿⣿⣿⣿⠀⠀⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣧           ",
    " ⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⠀⠀⣿⣿⣿⣿⣿⣿⠀⠀⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿           ",
    " ⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣧⠀⠀⠛⠛⠛⠛⠀⠀⣼⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿           ",
    " ⢿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣷⣄⡀⠀⠀⢀⣠⣾⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⡿           ",
    "  ⠻⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⠟            ",
    "   ⠈⠛⢿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⡿⠛⠁             ",
    "      ⠈⠙⠻⢿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⡿⠟⠋⠁                ",
    "          ⠉⠉⠛⠛⠻⠿⠿⠿⠿⠟⠛⠛⠉⠉                    ",
    "                                                ",
    "        ⣿⣿⣿    ⣿⣿⣿⣿⣿⣿⣿⣿    ⣿⣿⣿                ",
    "       ⣿⣿⣿⣿    ⣿⣿⣿⣿⣿⣿⣿⣿    ⣿⣿⣿⣿               ",
    "      ⣿⣿⣿⣿⣿    ⣿⣿⣿⣿⣿⣿⣿⣿    ⣿⣿⣿⣿⣿              ",
    "     ⣿⣿⣿⣿⣿⣿    ⣿⣿⣿⣿⣿⣿⣿⣿    ⣿⣿⣿⣿⣿⣿             ",
    "    ⣿⣿⣿⣿⣿⣿⣿                    ⣿⣿⣿⣿⣿⣿⣿            ",
    "                                                ",
];

pub const HEADER_ROWS: usize = 24;
pub const HEADER_COLS: usize = 48;

/// Large block text for "HACHI" title
pub const HACHI_BIG_TEXT: &[&str] = &[
    "██   ██  █████   ██████  ██   ██  ██",
    "██   ██ ██   ██ ██       ██   ██  ██",
    "███████ ███████ ██       ███████  ██",
    "██   ██ ██   ██ ██       ██   ██  ██",
    "██   ██ ██   ██  ██████  ██   ██  ██",
];

/// Render the big HACHI logo with an animated diagonal holographic specular sheen.
pub fn render_animated_header_logo(
    buf: &mut Buffer,
    area: Rect,
    phase_secs: f32,
    palette: &ThemePalette,
    reduced_motion: bool,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }

    let shimmer_pos = if reduced_motion {
        -10.0
    } else {
        // Periodic sweep across 0..1.5 every ~4.5 seconds
        ((phase_secs * 0.35) % 1.8) - 0.3
    };

    for (row, line) in HACHI_BIG_TEXT.iter().enumerate() {
        let y = area.y + row as u16;
        if y >= area.bottom() {
            break;
        }
        let line_len = line.chars().count().max(1) as f32;
        for (col, ch) in line.chars().enumerate() {
            let x = area.x + col as u16;
            if x >= area.right() {
                break;
            }
            if ch != ' ' {
                let u = col as f32 / line_len;
                let v = row as f32 / HACHI_BIG_TEXT.len() as f32;
                let diag = u * 0.8 + v * 0.2;
                let base_fg = lerp_rgb(palette.primary, palette.secondary, u);

                let dist = (diag - shimmer_pos).abs();
                let fg = if !reduced_motion && dist < 0.14 {
                    let sheen = 1.0 - (dist / 0.14);
                    lerp_rgb(base_fg, palette.accent, sheen * 0.75)
                } else {
                    base_fg
                };

                if let Some(cell) = buf.cell_mut((x, y)) {
                    cell.set_char(ch).set_fg(fg);
                }
            }
        }
    }
}

/// Animated bee emblem with subtle wing flutter (`⟨蜂⟩` / `«蜂»`).
pub fn bee_badge(phase_secs: f32, reduced_motion: bool) -> (&'static str, &'static str) {
    if reduced_motion {
        return ("⟨", "⟩");
    }
    let s = (phase_secs * 2.2 * TAU).sin();
    if s > 0.35 {
        ("«", "»")
    } else if s < -0.35 {
        ("‹", "›")
    } else {
        ("⟨", "⟩")
    }
}

const BEE_GOLD: (u8, u8, u8) = (255, 200, 50);
const BEE_AMBER: (u8, u8, u8) = (255, 180, 30);
const BEE_DARK: (u8, u8, u8) = (40, 35, 30);
const BEE_BLACK: (u8, u8, u8) = (20, 18, 15);
const BEE_WHITE: (u8, u8, u8) = (255, 255, 255);
const WING_CYAN: (u8, u8, u8) = (150, 220, 255);
const WING_BLUE: (u8, u8, u8) = (100, 180, 230);

pub fn header_color(idx: usize) -> Color {
    let row = idx / HEADER_COLS;
    let col = idx % HEADER_COLS;
    let (r, g, b) = get_bee_color(row, col);
    Color::Rgb(r, g, b)
}

fn get_bee_color(row: usize, col: usize) -> (u8, u8, u8) {
    if row < 3 {
        return BEE_BLACK;
    }
    if (3..=16).contains(&row) {
        if (10..=36).contains(&col) {
            let body_row = row - 3;
            if (9..=11).contains(&row) && ((16..=20).contains(&col) || (26..=30).contains(&col)) {
                return BEE_WHITE;
            }
            match body_row % 5 {
                0 | 1 => BEE_GOLD,
                2 => BEE_DARK,
                _ => BEE_AMBER,
            }
        } else {
            BEE_BLACK
        }
    } else if row == 17 {
        BEE_BLACK
    } else if (18..=22).contains(&row) {
        if (7..=17).contains(&col) {
            if col < 10 {
                WING_BLUE
            } else {
                WING_CYAN
            }
        } else if (29..=39).contains(&col) {
            if col > 36 {
                WING_BLUE
            } else {
                WING_CYAN
            }
        } else if (18..=28).contains(&col) {
            BEE_DARK
        } else {
            BEE_BLACK
        }
    } else {
        BEE_BLACK
    }
}

pub const HEADER_COLORS: [(u8, u8, u8); 1256] = generate_colors();

const fn generate_colors() -> [(u8, u8, u8); 1256] {
    let mut colors = [(0u8, 0u8, 0u8); 1256];
    let mut i = 0;
    while i < 1256 {
        let row = i / HEADER_COLS;
        let col = i % HEADER_COLS;
        colors[i] = get_bee_color_const(row, col);
        i += 1;
    }
    colors
}

const fn get_bee_color_const(row: usize, col: usize) -> (u8, u8, u8) {
    if row < 3 || row > 22 {
        return (20, 18, 15);
    }
    if row >= 3 && row <= 16 && col >= 10 && col <= 36 {
        if row >= 9 && row <= 11 && ((col >= 16 && col <= 20) || (col >= 26 && col <= 30)) {
            return (255, 255, 255);
        }
        let body_row = row - 3;
        let stripe_phase = body_row % 5;
        if stripe_phase == 0 || stripe_phase == 1 {
            (255, 200, 50)
        } else if stripe_phase == 2 {
            (40, 35, 30)
        } else {
            (255, 180, 30)
        }
    } else if row >= 18 && row <= 22 {
        if (col >= 7 && col <= 17) || (col >= 29 && col <= 39) {
            (150, 220, 255)
        } else if col >= 18 && col <= 28 {
            (40, 35, 30)
        } else {
            (20, 18, 15)
        }
    } else {
        (20, 18, 15)
    }
}
