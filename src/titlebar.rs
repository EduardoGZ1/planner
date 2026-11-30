//! Custom neutral titlebar with draggable empty space and window controls.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::*;

use crate::icons;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitlebarKeyboardAction {
    Settings,
    Minimize,
    ToggleMaximize,
    Close,
}

struct ControlTooltip {
    label: &'static str,
    dark: bool,
}

impl Render for ControlTooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (background, border, foreground) = if self.dark {
            (rgb(0x24282D), rgb(0x383D44), rgb(0xECEEF1))
        } else {
            (rgb(0xFFFFFF), rgb(0xD9DDE2), rgb(0x22252A))
        };

        div()
            .px(px(8.))
            .py(px(5.))
            .rounded(px(6.))
            .border_1()
            .border_color(border)
            .bg(background)
            .text_color(foreground)
            .text_size(px(11.))
            .child(self.label)
    }
}

/// Render settings and native window controls in a draggable titlebar.
pub fn titlebar(
    maximized: bool,
    dark: bool,
    on_settings: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_minimize: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_toggle_maximize: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_keyboard_action: impl Fn(TitlebarKeyboardAction, &mut Window, &mut App) + 'static,
) -> impl IntoElement + 'static {
    let (surface, hover, active, border, fg) = if dark {
        (
            rgb(0x15171A),
            rgb(0x2E3339),
            rgb(0x24282D),
            rgb(0x383D44),
            rgb(0xECEEF1),
        )
    } else {
        (
            rgb(0xFAFAFB),
            rgb(0xE7E9EC),
            rgb(0xF0F1F3),
            rgb(0xD9DDE2),
            rgb(0x22252A),
        )
    };
    let on_keyboard_action: Rc<dyn Fn(TitlebarKeyboardAction, &mut Window, &mut App)> =
        Rc::new(on_keyboard_action);

    div()
        .h(px(36.))
        .w_full()
        .bg(surface)
        .border_b_1()
        .border_color(border)
        .flex()
        .items_center()
        .child(
            div()
                .id("titlebar-drag-region")
                .window_control_area(WindowControlArea::Drag)
                .flex_1()
                .h_full()
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(8.))
                .text_color(fg)
                .child(icons::icon(icons::Icon::Logo, px(20.)).text_color(fg))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Daymark"),
                ),
        )
        .child(icon_button(
            "titlebar-settings",
            icons::Icon::Settings,
            hover,
            active,
            fg,
            dark,
            "Configurações",
            TitlebarKeyboardAction::Settings,
            on_keyboard_action.clone(),
            on_settings,
        ))
        .child(icon_button(
            "titlebar-minimize",
            icons::Icon::Minus,
            hover,
            active,
            fg,
            dark,
            "Minimizar",
            TitlebarKeyboardAction::Minimize,
            on_keyboard_action.clone(),
            on_minimize,
        ))
        .child(icon_button(
            "titlebar-maximize",
            if maximized {
                icons::Icon::Copy
            } else {
                icons::Icon::Square
            },
            hover,
            active,
            fg,
            dark,
            if maximized { "Restaurar" } else { "Maximizar" },
            TitlebarKeyboardAction::ToggleMaximize,
            on_keyboard_action.clone(),
            on_toggle_maximize,
        ))
        .child(icon_button(
            "titlebar-close",
            icons::Icon::X,
            hover,
            active,
            fg,
            dark,
            "Fechar",
            TitlebarKeyboardAction::Close,
            on_keyboard_action,
            on_close,
        ))
}

fn icon_button(
    id: &'static str,
    icon: icons::Icon,
    hover: Rgba,
    active: Rgba,
    fg: Rgba,
    dark: bool,
    tooltip_label: &'static str,
    keyboard_action: TitlebarKeyboardAction,
    on_keyboard_action: Rc<dyn Fn(TitlebarKeyboardAction, &mut Window, &mut App)>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement + 'static {
    div()
        .id(id)
        .occlude()
        .tab_index(0)
        .size(px(32.))
        .mx(px(2.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .text_color(fg)
        .tooltip(move |_, cx| {
            cx.new(|_| ControlTooltip {
                label: tooltip_label,
                dark,
            })
            .into()
        })
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(active))
        .focus(move |style| style.bg(hover).border_1().border_color(fg))
        .on_key_down(move |event, window, cx| {
            if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space" | " ") {
                on_keyboard_action(keyboard_action, window, cx);
                cx.stop_propagation();
            }
        })
        .on_click(on_click)
        .child(icons::icon(icon, px(16.)).text_color(fg))
}
