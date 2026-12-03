use std::sync::Arc;

use egui::epaint::text::VariationCoords;
use egui::{FontData, FontDefinitions, FontFamily, FontTweak};

/// macOS's SF Pro Rounded, which can't be bundled but is always present there.
const ROUNDED: &str = "/System/Library/Fonts/SFNSRounded.ttf";

/// Switches UI text to a semibold rounded face where the system has one;
/// otherwise egui's bundled font stays in place.
pub fn install(ctx: &egui::Context) {
    let Ok(bytes) = std::fs::read(ROUNDED) else {
        return;
    };
    let tweak = FontTweak { coords: VariationCoords::new([(b"wght", 600.0)]), ..Default::default() };
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert("rounded".into(), Arc::new(FontData::from_owned(bytes).tweak(tweak)));
    fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "rounded".into());
    ctx.set_fonts(fonts);
}
