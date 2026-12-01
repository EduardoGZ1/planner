//! Custom neutral titlebar with draggable empty space and window controls.

use std::time::Duration;
use std::{cell::Cell, rc::Rc};

use gpui::prelude::*;
use gpui::*;

use crate::icons;
use crate::themes::{rgb, rgba};

pub const TITLEBAR_HEIGHT: Pixels = px(48.);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitlebarKeyboardAction {
    ToggleMenu,
    Settings,
    Minimize,
    ToggleMaximize,
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavigationPage {
    Tasks,
    Routines,
    Editor,
    Account,
}

impl NavigationPage {
    fn index(self) -> usize {
        match self {
            Self::Tasks => 0,
            Self::Routines => 1,
            Self::Editor => 2,
            Self::Account => 3,
        }
    }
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
    purple: bool,
    window_width: Pixels,
    menu_open: bool,
    current_page: NavigationPage,
    indicator_from: f32,
    indicator_position: Rc<Cell<f32>>,
    animation_version: u64,
    hovered_page: Option<NavigationPage>,
    on_menu_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_navigate: impl Fn(&NavigationPage, &mut Window, &mut App) + 'static,
    on_navigation_hover: impl Fn(&(NavigationPage, bool), &mut Window, &mut App) + 'static,
    on_settings: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_minimize: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_toggle_maximize: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_keyboard_action: impl Fn(TitlebarKeyboardAction, &mut Window, &mut App) + 'static,
) -> impl IntoElement + 'static {
    let (surface, hover, active, border, fg) = if purple {
        (
            rgb(0x171222),
            rgb(0x382D51),
            rgb(0x29213D),
            rgb(0x473A60),
            rgb(0xF0EBFA),
        )
    } else if dark {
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
    let on_navigate: Rc<dyn Fn(&NavigationPage, &mut Window, &mut App)> = Rc::new(on_navigate);
    let on_navigation_hover: Rc<dyn Fn(&(NavigationPage, bool), &mut Window, &mut App)> =
        Rc::new(on_navigation_hover);
    let menu_width = (window_width - px(330.)).max(px(150.));
    let tab_width = menu_width / 4.;
    let from = indicator_from;
    let to = current_page.index() as f32;
    let selection_color = if purple {
        rgb(0x503D6B)
    } else if dark {
        rgb(0x37434F)
    } else {
        rgb(0xD6DDE6)
    };
    let accent = if purple {
        rgb(0xC5A5F2)
    } else if dark {
        rgb(0xB9CDE0)
    } else {
        rgb(0x687E96)
    };
    let selection = div()
        .absolute()
        .top(px(0.))
        .left(px(0.))
        .w(menu_width)
        .h(px(40.))
        .with_animation(
            SharedString::from(format!("titlebar-selection-{animation_version}")),
            Animation::new(Duration::from_millis(1300)).with_easing(ease_in_out),
            move |element, progress| {
                let motion = (progress / 0.62).min(1.);
                let leading = (motion * 1.4).min(1.);
                let trailing = ((motion - 0.22) / 0.78).clamp(0., 1.);
                let front = from + (to - from) * leading;
                let back = from + (to - from) * trailing;
                let stretch = (front - back).abs();
                let center = (front + back) / 2.;
                let deformation =
                    (std::f32::consts::PI * motion).sin().max(0.) * (stretch * 3.).min(1.);
                let direction = (to - from).signum();
                indicator_position.set(center);
                element.child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, _| {
                            let origin = bounds.origin;
                            let left = tab_width * front.min(back);
                            let right = tab_width * (front.max(back) + 1.);
                            let left_center = left + tab_width * 0.5;
                            let right_center = right - tab_width * 0.5;
                            let distance = right_center - left_center;
                            let pinch = px(8. * deformation);
                            let radius = px(7.);
                            // Pull the upper and lower corners inward while each
                            // side's middle stays out, forming opposing liquid tips.
                            let tip = tab_width * (0.18 * deformation);
                            let left_tip = tip * if direction < 0. { 1. } else { 0.7 };
                            let right_tip = tip * if direction > 0. { 1. } else { 0.7 };
                            let p = |x, y| origin + point(x, y);
                            let mut shape = PathBuilder::fill();
                            shape.move_to(p(left + radius + left_tip, px(0.)));
                            shape.line_to(p(left_center, px(0.)));
                            shape.cubic_bezier_to(
                                p(right_center, px(0.)),
                                p(left_center + distance * 0.35, pinch),
                                p(right_center - distance * 0.35, pinch),
                            );
                            shape.line_to(p(right - radius - right_tip, px(0.)));
                            shape.cubic_bezier_to(
                                p(right - radius - right_tip, px(40.)),
                                p(right + right_tip, px(0.)),
                                p(right + right_tip, px(40.)),
                            );
                            shape.line_to(p(right_center, px(40.)));
                            shape.cubic_bezier_to(
                                p(left_center, px(40.)),
                                p(right_center - distance * 0.35, px(40.) - pinch),
                                p(left_center + distance * 0.35, px(40.) - pinch),
                            );
                            shape.line_to(p(left + radius + left_tip, px(40.)));
                            shape.cubic_bezier_to(
                                p(left + radius + left_tip, px(0.)),
                                p(left - left_tip, px(40.)),
                                p(left - left_tip, px(0.)),
                            );
                            shape.close();
                            if let Ok(path) = shape.build() {
                                window.paint_path(path, selection_color);
                            }
                            if direction != 0. {
                                // The first droplets lag behind the departing edge;
                                // the second group carries on past the arriving edge.
                                let departure_edge =
                                    tab_width * (from + if direction < 0. { 1. } else { 0. });
                                let arrival_edge =
                                    tab_width * (to + if direction > 0. { 1. } else { 0. });
                                for (start, edge, movement) in [
                                    (0.04, departure_edge, -direction),
                                    (0.43, arrival_edge, direction),
                                ] {
                                    for (delay, speed, vertical, diameter) in [
                                        (0., 48., -16., 6.),
                                        (0.04, 70., -8., 5.),
                                        (0.02, 55., 5., 7.),
                                        (0.08, 38., 15., 5.),
                                    ] {
                                        let phase = ((progress - start - delay)
                                            / (1. - start - delay))
                                            .clamp(0., 1.);
                                        if phase <= 0. || phase >= 1. {
                                            continue;
                                        }
                                        let fade = (phase * 8.).min(1.) * (1. - phase).powf(1.2);
                                        let travel = 1. - (1. - phase).powi(2);
                                        let x = edge + px(movement * (4. + speed * travel));
                                        let y = px(20. + vertical * travel);
                                        let diameter = px(diameter * (0.65 + 0.35 * fade));
                                        let color = Rgba::new(
                                            accent.color.red,
                                            accent.color.green,
                                            accent.color.blue,
                                            fade * 0.8,
                                        );
                                        window.paint_quad(
                                            PaintQuad::new(Bounds::centered_at(
                                                p(x, y),
                                                size(diameter, diameter),
                                            ))
                                            .background(color)
                                            .corner_radii(diameter * 0.5),
                                        );
                                    }
                                }
                            }
                            window.paint_quad(
                                PaintQuad::new(Bounds::new(
                                    p(tab_width * front + tab_width * 0.2, px(36.)),
                                    size(tab_width * 0.6, px(3.)),
                                ))
                                .background(accent)
                                .corner_radii(px(1.5)),
                            );
                        },
                    )
                    .size_full(),
                )
            },
        );
    let navigation = div()
        .relative()
        .w(menu_width)
        .flex_shrink_0()
        .flex()
        .items_center()
        .child(selection)
        .children(
            [
                ("Tarefas", NavigationPage::Tasks),
                ("Rotinas", NavigationPage::Routines),
                ("Editor", NavigationPage::Editor),
                ("Conta", NavigationPage::Account),
            ]
            .into_iter()
            .enumerate()
            .map(|(index, (label, page))| {
                let click = on_navigate.clone();
                let keyboard = on_navigate.clone();
                let on_hover = on_navigation_hover.clone();
                let hovered = hovered_page == Some(page) && page != current_page;
                let base = rgba(0x00000000);
                let hover_tint =
                    Rgba::new(hover.color.red, hover.color.green, hover.color.blue, 0.55);
                let button = div()
                    .id(SharedString::from(format!("titlebar-page-{page:?}")))
                    .when(menu_open, |element| element.tab_index(0))
                    .cursor_pointer()
                    .relative()
                    .w(menu_width / 4.)
                    .h(px(40.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(16.))
                    .text_color(fg)
                    .bg(base)
                    .on_hover(move |over, window, cx| on_hover(&(page, *over), window, cx))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        click(&page, window, cx);
                        cx.stop_propagation();
                    })
                    .on_key_down(move |event, window, cx| {
                        if !event.is_held
                            && matches!(event.keystroke.key.as_str(), "enter" | "space" | " ")
                        {
                            keyboard(&page, window, cx);
                            cx.stop_propagation();
                        }
                    })
                    .child(label)
                    .with_animation(
                        SharedString::from(format!("titlebar-page-hover-{page:?}-{hovered}")),
                        Animation::new(Duration::from_millis(180)).with_easing(ease_in_out),
                        move |element, progress| {
                            let amount = if hovered { progress } else { 1. - progress };
                            let underline_width = px(20. + 16. * amount);
                            let underline = if purple {
                                rgb(0xC5A5F2)
                            } else if dark {
                                rgb(0xB9C5D3)
                            } else {
                                rgb(0x687585)
                            };
                            element
                                .bg(crate::lerp_rgba(base, hover_tint, amount))
                                .child(
                                    div()
                                        .absolute()
                                        .bottom(px(3.))
                                        .left(menu_width / 8. - underline_width / 2.)
                                        .w(underline_width)
                                        .h(px(2.))
                                        .rounded_full()
                                        .bg(underline)
                                        .opacity(amount),
                                )
                        },
                    );
                div()
                    .w(menu_width / 4.)
                    .h(px(40.))
                    .flex_shrink_0()
                    .child(button)
                    .with_animation(
                        SharedString::from(format!("titlebar-page-motion-{page:?}-{menu_open}")),
                        Animation::new(Duration::from_millis(320)).with_easing(ease_in_out),
                        move |element, progress| {
                            let amount = if menu_open { progress } else { 1. - progress };
                            let delay = (3 - index) as f32 * 0.07;
                            let visible = ((amount - delay) / (1. - delay)).clamp(0., 1.);
                            element
                                .relative()
                                .left(px(12. * (1. - visible)))
                                .opacity(visible)
                        },
                    )
            }),
        );
    let menu_items = div()
        .h(px(42.))
        .when(!menu_open, |element| element.overflow_hidden())
        .flex()
        .items_center()
        .justify_end()
        .child(navigation)
        .with_animation(
            SharedString::from(format!("titlebar-menu-{menu_open}")),
            Animation::new(Duration::from_millis(320)).with_easing(ease_in_out),
            move |element, progress| {
                let amount = if menu_open { progress } else { 1. - progress };
                element.w(menu_width * amount)
            },
        );

    div()
        .h(TITLEBAR_HEIGHT)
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
        .child(
            div()
                .relative()
                .flex()
                .items_center()
                .child(menu_items)
                .child(
                    div()
                        .id("titlebar-navigation-toggle")
                        .tab_index(0)
                        .cursor_pointer()
                        .size(px(36.))
                        .mx(px(2.))
                        .rounded(px(6.))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .text_color(fg)
                        .hover(move |style| style.bg(hover))
                        .focus(move |style| style.border_1().border_color(fg))
                        .on_click(on_menu_toggle)
                        .on_key_down({
                            let keyboard = on_keyboard_action.clone();
                            move |event, window, cx| {
                                if !event.is_held
                                    && matches!(
                                        event.keystroke.key.as_str(),
                                        "enter" | "space" | " "
                                    )
                                {
                                    keyboard(TitlebarKeyboardAction::ToggleMenu, window, cx);
                                    cx.stop_propagation();
                                }
                            }
                        })
                        .child(animated_hamburger(menu_open, fg)),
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

fn animated_hamburger(open: bool, color: Rgba) -> impl IntoElement {
    div()
        .relative()
        .size(px(32.))
        .children((0..3).map(move |index| {
            icons::icon(icons::Icon::Minus, px(20.))
                .absolute()
                .left(px(6.))
                .top(px(index as f32 * 6.))
                .text_color(color)
                .with_animation(
                    SharedString::from(format!("titlebar-hamburger-{index}-{open}")),
                    Animation::new(Duration::from_millis(260)).with_easing(ease_in_out),
                    move |icon, progress| {
                        let amount = if open { progress } else { 1. - progress };
                        let (offset, angle) = match index {
                            0 => (6. * amount, std::f32::consts::FRAC_PI_4 * amount),
                            2 => (-6. * amount, -std::f32::consts::FRAC_PI_4 * amount),
                            _ => (0., 0.),
                        };
                        icon.opacity(if index == 1 { 1. - amount } else { 1. })
                            .with_transformation(
                                Transformation::translate(point(px(0.), px(offset)))
                                    .with_rotation(radians(angle)),
                            )
                    },
                )
        }))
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
