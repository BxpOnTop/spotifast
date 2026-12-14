//! Local choices layer over the selected theme. A reset drops the override
//! so that future theme changes reach that part of the interface again.
use super::Palette;
use crate::model::Page;
use egui::Color32;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    Sidebar,
    Player,
    Home,
    Search,
    Library,
    Playlist,
    Album,
    Artist,
    Shows,
    Radio,
    Queue,
    Lyrics,
    Fullscreen,
    Friends,
    Settings,
}

impl Layout {
    pub const ALL: &[Self] = &[
        Self::Sidebar,
        Self::Player,
        Self::Home,
        Self::Search,
        Self::Library,
        Self::Playlist,
        Self::Album,
        Self::Artist,
        Self::Shows,
        Self::Radio,
        Self::Queue,
        Self::Lyrics,
        Self::Fullscreen,
        Self::Friends,
        Self::Settings,
    ];

    pub fn page(page: &Page) -> Self {
        match page {
            Page::Home | Page::NewReleases | Page::TopSongs => Self::Home,
            Page::Search => Self::Search,
            Page::LikedSongs | Page::Albums | Page::Artists | Page::Podcasts | Page::Episodes => {
                Self::Library
            }
            Page::Playlist(_) => Self::Playlist,
            Page::Album(_) => Self::Album,
            Page::Artist(_) => Self::Artist,
            Page::Show(_) => Self::Shows,
            Page::Radio(_) => Self::Radio,
            Page::Queue => Self::Queue,
            Page::Settings => Self::Settings,
        }
    }

    pub fn panel(self) -> bool {
        matches!(
            self,
            Self::Sidebar | Self::Player | Self::Queue | Self::Lyrics | Self::Friends
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    Background,
    Text,
    Secondary,
    Accent,
    Detail,
    Surface,
    Hover,
    Selection,
    Divider,
    OnAccent,
}

impl Tone {
    pub fn value(self, layout: Layout, p: Palette) -> Color32 {
        match self {
            Self::Background if layout.panel() => p.panel,
            Self::Background => p.window,
            Self::Text => p.text,
            Self::Secondary => p.secondary,
            Self::Accent => p.accent,
            Self::Detail => p.dim,
            Self::Surface => p.surface,
            Self::Hover => p.surface_hover,
            Self::Selection => p.surface_active,
            Self::Divider => p.outline,
            Self::OnAccent => p.on_accent,
        }
    }

    fn apply(self, layout: Layout, p: &mut Palette, color: Color32) {
        match self {
            Self::Background => {
                if layout.panel() {
                    p.panel = color;
                }
                if !layout.panel() || layout == Layout::Queue {
                    p.window = color;
                }
            }
            Self::Text => p.text = color,
            Self::Secondary => p.secondary = color,
            Self::Accent => {
                p.accent = color;
                p.accent_hover = color.lerp_to_gamma(Color32::WHITE, 0.16);
            }
            Self::Detail => p.dim = color,
            Self::Surface => p.surface = color,
            Self::Hover => p.surface_hover = color,
            Self::Selection => p.surface_active = color,
            Self::Divider => p.outline = color,
            Self::OnAccent => p.on_accent = color,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LayoutColors(BTreeMap<Layout, BTreeMap<Tone, [u8; 3]>>);

/// An absent percentage inherits the ordinary background. In particular,
/// pages with a wallpaper still follow the global wallpaper opacity.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LayoutTransparency(BTreeMap<Layout, u8>);

impl LayoutTransparency {
    pub fn read<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        let json = serde_json::Value::deserialize(input)?;
        Ok(serde_json::from_value(json).unwrap_or_default())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn get(&self, area: Layout) -> Option<u8> {
        self.0.get(&area).copied().map(|n| n.min(100))
    }

    pub fn set(&mut self, area: Layout, percent: Option<u8>) {
        if let Some(value) = percent {
            self.0.insert(area, value.min(100));
        } else {
            self.0.remove(&area);
        }
    }

    pub fn fill(&self, area: Layout, color: Color32, inherited: u8) -> Color32 {
        let percent = self.get(area).unwrap_or(inherited).min(100);
        color.gamma_multiply(f32::from(100 - percent) / 100.0)
    }

    pub fn needs_backdrop(&self) -> bool {
        self.0
            .iter()
            .any(|(&area, &percent)| area != Layout::Fullscreen && percent > 0)
    }
}

impl LayoutColors {
    /// An invalid override must not make the whole settings file unreadable.
    pub fn read<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        let json = serde_json::Value::deserialize(input)?;
        Ok(serde_json::from_value(json).unwrap_or_default())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn has(&self, layout: Layout, tone: Tone) -> bool {
        self.0
            .get(&layout)
            .is_some_and(|map| map.contains_key(&tone))
    }

    pub fn customized(&self, layout: Layout) -> bool {
        self.0.contains_key(&layout)
    }

    pub fn set(&mut self, layout: Layout, tone: Tone, value: Option<Color32>) {
        if let Some(c) = value {
            self.0
                .entry(layout)
                .or_default()
                .insert(tone, [c.r(), c.g(), c.b()]);
        } else if let Some(map) = self.0.get_mut(&layout) {
            map.remove(&tone);
            if map.is_empty() {
                self.reset(layout);
            }
        }
    }

    pub fn reset(&mut self, layout: Layout) {
        self.0.remove(&layout);
    }

    pub fn resolve(&self, layout: Layout, base: Palette) -> Palette {
        let mut p = if layout == Layout::Fullscreen {
            Palette {
                accent: base.accent,
                text: Color32::WHITE,
                secondary: Color32::from_gray(220),
                dim: Color32::from_gray(203),
                ..Palette::dark()
            }
        } else {
            base
        };
        if let Some(tones) = self.0.get(&layout) {
            for (&tone, &[r, g, b]) in tones {
                tone.apply(layout, &mut p, Color32::from_rgb(r, g, b));
            }
        }
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_transparency_handles_endpoints_inheritance_and_reset() {
        let mut settings = LayoutTransparency::default();
        let c = Color32::from_rgb(210, 120, 80);
        assert_eq!(settings.fill(Layout::Player, c, 0), c);
        settings.set(Layout::Player, Some(100));
        assert_eq!(settings.fill(Layout::Player, c, 0), Color32::TRANSPARENT);
        assert_eq!(settings.fill(Layout::Sidebar, c, 0), c);
        settings.set(Layout::Home, Some(0));
        assert_eq!(settings.fill(Layout::Home, c, 65), c);
        settings.set(Layout::Home, None);
        assert_eq!(settings.fill(Layout::Home, c, 65), c.gamma_multiply(0.35));
        settings.set(Layout::Player, None);
        assert!(settings.is_empty());
    }

    #[test]
    fn layout_colors_follow_the_base_until_overridden_and_reset_independently() {
        let mut colors = LayoutColors::default();
        colors.set(Layout::Sidebar, Tone::Background, Some(Color32::BLUE));
        colors.set(Layout::Player, Tone::Background, Some(Color32::RED));
        colors.set(Layout::Fullscreen, Tone::Accent, Some(Color32::WHITE));
        for base in [Palette::dark(), Palette::light()] {
            assert_eq!(colors.resolve(Layout::Sidebar, base).panel, Color32::BLUE);
            assert_eq!(colors.resolve(Layout::Sidebar, base).text, base.text);
            assert_eq!(colors.resolve(Layout::Player, base).panel, Color32::RED);
            assert_eq!(
                colors.resolve(Layout::Fullscreen, base).accent,
                Color32::WHITE
            );
            assert_eq!(colors.resolve(Layout::Home, base), base);
        }
        colors.set(Layout::Sidebar, Tone::Background, None);
        colors.reset(Layout::Fullscreen);
        assert!(!colors.customized(Layout::Sidebar));
        assert!(colors.customized(Layout::Player));
        colors.reset(Layout::Player);
        assert!(colors.is_empty());
    }
}
