// ============================================================================
// themes.rs — 12 Studio Color Themes + Crisp Typography (NextBurn Standard)
// ============================================================================

use adw::ColorScheme;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ThemeScheme {
    Auto,
    Dark,
    Light,
}

#[derive(Clone, Copy)]
pub struct StudioTheme {
    pub name: &'static str,
    pub scheme: ThemeScheme,
    pub use_custom_palette: bool,
    pub bg: &'static str,
    pub card: &'static str,
    pub header: &'static str,
    pub text: &'static str,
    pub muted: &'static str,
    pub accent: &'static str,
    pub accent_fg: &'static str,
    pub border: &'static str,
}

pub const ALL_THEMES: &[StudioTheme] = &[
    StudioTheme {
        name: "Adwaita Auto",
        scheme: ThemeScheme::Auto,
        use_custom_palette: false,
        bg: "@window_bg_color",
        card: "@card_bg_color",
        header: "@headerbar_bg_color",
        text: "@window_fg_color",
        muted: "alpha(@window_fg_color, 0.72)",
        accent: "@accent_bg_color",
        accent_fg: "@accent_fg_color",
        border: "alpha(@window_fg_color, 0.14)",
    },
    StudioTheme {
        name: "Adwaita Dark",
        scheme: ThemeScheme::Dark,
        use_custom_palette: false,
        bg: "@window_bg_color",
        card: "@card_bg_color",
        header: "@headerbar_bg_color",
        text: "@window_fg_color",
        muted: "alpha(@window_fg_color, 0.72)",
        accent: "@accent_bg_color",
        accent_fg: "@accent_fg_color",
        border: "alpha(@window_fg_color, 0.14)",
    },
    StudioTheme {
        name: "Adwaita Light",
        scheme: ThemeScheme::Light,
        use_custom_palette: false,
        bg: "@window_bg_color",
        card: "@card_bg_color",
        header: "@headerbar_bg_color",
        text: "@window_fg_color",
        muted: "alpha(@window_fg_color, 0.72)",
        accent: "@accent_bg_color",
        accent_fg: "@accent_fg_color",
        border: "alpha(@window_fg_color, 0.14)",
    },
    StudioTheme {
        name: "Catppuccin Mocha",
        scheme: ThemeScheme::Dark,
        use_custom_palette: true,
        bg: "#1e1e2e",
        card: "#282839",
        header: "#181825",
        text: "#cdd6f4",
        muted: "#a6adc8",
        accent: "#89b4fa",
        accent_fg: "#11111b",
        border: "#36384d",
    },
    StudioTheme {
        name: "Catppuccin Latte",
        scheme: ThemeScheme::Light,
        use_custom_palette: true,
        bg: "#eff1f5",
        card: "#ffffff",
        header: "#dce0e8",
        text: "#4c4f69",
        muted: "#6c6f85",
        accent: "#1e66f5",
        accent_fg: "#ffffff",
        border: "#ccd0da",
    },
    StudioTheme {
        name: "Nord",
        scheme: ThemeScheme::Dark,
        use_custom_palette: true,
        bg: "#2e3440",
        card: "#3b4252",
        header: "#242933",
        text: "#eceff4",
        muted: "#b8c2d1",
        accent: "#88c0d0",
        accent_fg: "#1e222a",
        border: "#4c566a",
    },
    StudioTheme {
        name: "Tokyo Night",
        scheme: ThemeScheme::Dark,
        use_custom_palette: true,
        bg: "#1a1b26",
        card: "#24283b",
        header: "#13141c",
        text: "#c0caf5",
        muted: "#9aa5ce",
        accent: "#7aa2f7",
        accent_fg: "#15161e",
        border: "#323854",
    },
    StudioTheme {
        name: "Dracula",
        scheme: ThemeScheme::Dark,
        use_custom_palette: true,
        bg: "#282a36",
        card: "#313442",
        header: "#21222c",
        text: "#f8f8f2",
        muted: "#bdbfd1",
        accent: "#bd93f9",
        accent_fg: "#1b1c24",
        border: "#44475a",
    },
    StudioTheme {
        name: "Gruvbox Dark",
        scheme: ThemeScheme::Dark,
        use_custom_palette: true,
        bg: "#282828",
        card: "#32302f",
        header: "#1d2021",
        text: "#ebdbb2",
        muted: "#bdae93",
        accent: "#fe8019",
        accent_fg: "#1d2021",
        border: "#504945",
    },
    StudioTheme {
        name: "Gruvbox Light",
        scheme: ThemeScheme::Light,
        use_custom_palette: true,
        bg: "#fbf1c7",
        card: "#f2e5bc",
        header: "#ebdbb2",
        text: "#3c3836",
        muted: "#665c54",
        accent: "#af3a03",
        accent_fg: "#ffffff",
        border: "#d5c4a1",
    },
    StudioTheme {
        name: "Rose Pine",
        scheme: ThemeScheme::Dark,
        use_custom_palette: true,
        bg: "#191724",
        card: "#211f30",
        header: "#14121d",
        text: "#e0def4",
        muted: "#a9a3c2",
        accent: "#ebbcba",
        accent_fg: "#191724",
        border: "#34304a",
    },
    StudioTheme {
        name: "Sepia Warm",
        scheme: ThemeScheme::Light,
        use_custom_palette: true,
        bg: "#f4ecd8",
        card: "#fbf6ea",
        header: "#e3d6ba",
        text: "#3a2e1f",
        muted: "#6d5c45",
        accent: "#a45c2a",
        accent_fg: "#ffffff",
        border: "#d5c5a3",
    },
];

impl StudioTheme {
    pub fn by_index(idx: usize) -> &'static Self {
        &ALL_THEMES[idx % ALL_THEMES.len()]
    }

    pub fn apply_adwaita(&self) {
        let mgr = adw::StyleManager::default();
        mgr.set_color_scheme(match self.scheme {
            ThemeScheme::Auto => ColorScheme::Default,
            ThemeScheme::Dark => ColorScheme::ForceDark,
            ThemeScheme::Light => ColorScheme::ForceLight,
        });
    }

    pub fn to_gtk_css(&self) -> String {
        let palette_rules = if self.use_custom_palette {
            format!(
                r#"
                window.archiver-win,
                dialog.archiver-dialog {{
                    background-color: {bg};
                    color: {text};
                }}
                headerbar.archiver-header {{
                    background-color: {header};
                    color: {text};
                    border-bottom: 1px solid {border};
                }}
                viewswitcher button {{
                    color: {muted};
                }}
                viewswitcher button:checked {{
                    background-color: alpha({accent}, 0.22);
                    color: {text};
                }}
                list.boxed-list,
                .explorer-card {{
                    background-color: {card};
                    border: 1px solid {border};
                    border-radius: 14px;
                }}
                .explorer-header {{
                    background-color: {header};
                    border-bottom: 1px solid {border};
                    border-top-left-radius: 13px;
                    border-top-right-radius: 13px;
                    padding: 4px 10px;
                }}
                list.boxed-list > row {{
                    background-color: {card};
                    color: {text};
                    border-color: {border};
                }}
                list.boxed-list > row:hover {{
                    background-color: alpha({text}, 0.05);
                }}
                listview.archive-list {{
                    background-color: transparent;
                    color: {text};
                }}
                listview.archive-list > row:hover {{
                    background-color: alpha({text}, 0.06);
                }}
                listview.archive-list > row:selected {{
                    background-color: alpha({accent}, 0.24);
                    color: {text};
                }}
                popover > contents {{
                    background-color: {card};
                    color: {text};
                    border: 1px solid {border};
                }}
                dropdown > button,
                entry,
                searchentry {{
                    background-color: {card};
                    color: {text};
                    border: 1px solid {border};
                }}
                scale trough {{
                    background-color: {border};
                }}
                scale trough highlight {{
                    background-color: {accent};
                }}
                scale slider {{
                    background-color: {accent};
                    border: 2px solid {card};
                }}
                .about-dev-card {{
                    background-color: {card};
                    border: 1px solid {border};
                    border-radius: 14px;
                    padding: 16px;
                }}
                progressbar > trough {{
                    background-color: {border};
                    min-height: 10px;
                    border-radius: 99px;
                }}
                progressbar > trough > progress {{
                    background-color: {accent};
                    min-height: 10px;
                    border-radius: 99px;
                }}
                button.primary-action-btn,
                button.suggested-action {{
                    background-color: {accent};
                    color: {accent_fg};
                }}
                button.primary-action-btn:disabled,
                button.suggested-action:disabled {{
                    opacity: 0.45;
                }}
                .telemetry-pill,
                .status-badge {{
                    background-color: {card};
                    color: {text};
                    border: 1px solid {border};
                }}
                .muted-label {{
                    color: {muted};
                }}
                .breadcrumb-bar {{
                    background-color: {card};
                    border: 1px solid {border};
                }}
                "#,
                bg = self.bg,
                card = self.card,
                header = self.header,
                text = self.text,
                muted = self.muted,
                accent = self.accent,
                accent_fg = self.accent_fg,
                border = self.border,
            )
        } else {
            r#"
            .explorer-card {
                background-color: @card_bg_color;
                border: 1px solid alpha(@window_fg_color, 0.12);
                border-radius: 14px;
            }
            .explorer-header {
                background-color: alpha(@window_fg_color, 0.04);
                border-bottom: 1px solid alpha(@window_fg_color, 0.12);
                border-top-left-radius: 13px;
                border-top-right-radius: 13px;
                padding: 4px 10px;
            }
            listview.archive-list {
                background-color: transparent;
            }
            listview.archive-list > row:hover {
                background-color: alpha(@window_fg_color, 0.05);
            }
            listview.archive-list > row:selected {
                background-color: alpha(@accent_bg_color, 0.22);
            }
            .about-dev-card {
                background-color: @card_bg_color;
                border: 1px solid alpha(@window_fg_color, 0.14);
                border-radius: 14px;
                padding: 16px;
            }
            progressbar > trough {
                min-height: 10px;
                border-radius: 99px;
            }
            progressbar > trough > progress {
                min-height: 10px;
                border-radius: 99px;
            }
            .telemetry-pill,
            .status-badge {
                background-color: @card_bg_color;
                border: 1px solid alpha(@window_fg_color, 0.14);
            }
            .muted-label {
                color: alpha(@window_fg_color, 0.70);
            }
            .breadcrumb-bar {
                background-color: @card_bg_color;
                border: 1px solid alpha(@window_fg_color, 0.12);
            }
            "#
            .to_string()
        };

        format!(
            r#"
            window.archiver-win,
            dialog.archiver-dialog {{
                font-family: "Segoe UI", "Adwaita Sans", "Heebo", "Inter", "Noto Sans Hebrew", sans-serif;
                font-weight: 600;
                font-size: 14px;
            }}
            headerbar.archiver-header .title {{
                font-weight: 800;
                font-size: 16px;
            }}
            headerbar.archiver-header .subtitle {{
                font-weight: 600;
                font-size: 12px;
            }}
            preferencesgroup .heading {{
                font-weight: 800;
                font-size: 14.5px;
            }}
            row .title {{
                font-weight: 700;
                font-size: 14px;
            }}
            row .subtitle {{
                font-weight: 500;
                font-size: 12.5px;
            }}
            button {{
                font-weight: 700;
            }}
            button.primary-action-btn {{
                font-weight: 800;
                font-size: 15px;
                min-height: 44px;
                padding: 8px 28px;
                border-radius: 99px;
            }}
            .toolbar-pad {{
                padding: 8px 10px;
            }}
            .telemetry-pad {{
                padding: 10px 14px;
            }}
            .explorer-header button {{
                font-weight: 700;
                font-size: 12.5px;
                min-height: 28px;
                padding: 2px 8px;
            }}
            listview.archive-list > row {{
                min-height: 36px;
                padding: 0 4px;
                border-radius: 8px;
                margin: 1px 4px;
            }}
            .breadcrumb-bar {{
                border-radius: 10px;
                padding: 2px 6px;
                min-height: 34px;
            }}
            .breadcrumb-btn {{
                padding: 2px 6px;
                min-height: 26px;
                font-size: 13px;
            }}
            .telemetry-pill {{
                border-radius: 99px;
                padding: 4px 12px;
                font-size: 12.5px;
                font-weight: 700;
                font-feature-settings: "tnum";
            }}
            .status-badge {{
                border-radius: 99px;
                padding: 3px 10px;
                font-size: 11.5px;
                font-weight: 800;
                letter-spacing: 0.4px;
            }}
            .phase-title {{
                font-weight: 700;
                font-size: 13px;
            }}
            .about-hero-title {{
                font-weight: 800;
                font-size: 22px;
            }}
            .about-dev-name {{
                font-weight: 800;
                font-size: 16px;
            }}
            .tnum {{
                font-feature-settings: "tnum";
            }}
            .drop-active {{
                border: 2px dashed {accent};
                border-radius: 14px;
            }}
            .icon-folder {{
                color: #f59e0b;
            }}
            .icon-archive {{
                color: #8b5cf6;
            }}
            .icon-code {{
                color: #0ea5e9;
            }}
            .icon-image {{
                color: #10b981;
            }}
            .icon-media {{
                color: #ec4899;
            }}
            .icon-doc {{
                color: #3b82f6;
            }}
            .icon-file {{
                opacity: 0.72;
            }}
            .ratio-good {{
                color: #10b981;
                font-weight: 800;
            }}
            .error-text {{
                color: #ef4444;
                font-weight: 700;
            }}
            .success-text {{
                color: #10b981;
                font-weight: 700;
            }}

            {palette_rules}
            "#,
            accent = self.accent,
            palette_rules = palette_rules,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_themes_generate_valid_non_empty_css() {
        assert_eq!(ALL_THEMES.len(), 12);
        for (i, t) in ALL_THEMES.iter().enumerate() {
            let css = StudioTheme::by_index(i).to_gtk_css();
            assert!(!css.is_empty(), "empty CSS for {}", t.name);
            assert!(css.contains("archiver-win"));
            assert!(css.contains("primary-action-btn"));
            assert!(css.contains("archive-list"));
        }
    }
}
