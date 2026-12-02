use crate::themes::rgb;
use gpui::{InteractiveElement, IntoElement, ParentElement, Styled, div, px};

/// Wrap existing settings content in a compact card for a caller-owned overlay.
/// The caller controls centering, backdrop, dismissal, and the content handlers.
pub fn settings_popup(
    content: impl IntoElement + 'static,
    dark: bool,
    compact: bool,
) -> impl IntoElement + 'static {
    let surface = if dark { rgb(0x1B1E22) } else { rgb(0xFFFFFF) };
    let border = if dark { rgb(0x383D44) } else { rgb(0xD9DDE2) };
    let foreground = if dark { rgb(0xECEEF1) } else { rgb(0x22252A) };

    div()
        .id("settings-popup-card")
        .w_full()
        .max_w(px(780.))
        .h_full()
        .max_h(px(if compact { 500. } else { 640. }))
        .flex()
        .overflow_hidden()
        .rounded(px(16.))
        .border_1()
        .border_color(border)
        .bg(surface)
        .text_color(foreground)
        .child(
            div()
                .id("settings-popup-scroll")
                .size_full()
                .overflow_hidden()
                .child(content),
        )
}
