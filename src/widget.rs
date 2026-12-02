//! Compact agenda widget shared by the main window and floating window.

use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::*;

use crate::themes::{rgb, rgba};
use crate::{icons, text};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WidgetPosition {
    TopLeft,
    TopCenter,
    TopRight,
    MiddleLeft,
    MiddleRight,
    BottomLeft,
    BottomCenter,
    #[default]
    BottomRight,
}

/// Task shown in the compact agenda widget.
#[derive(Clone, Debug)]
pub struct WidgetTask {
    /// Index into the planner task collection used to dispatch widget actions.
    pub source_index: usize,
    pub time: String,
    pub title: String,
    pub done: bool,
    pub checking: bool,
    pub exiting: bool,
    pub imminent: bool,
}

/// Action requested by a widget control.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WidgetAction {
    ToggleDone(usize),
    AddTask,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WidgetHoverId {
    Task(usize),
    AddTask,
}

/// Render the same completion checkbox in the task list and compact widget.
pub fn task_checkbox(
    id: SharedString,
    done: bool,
    animate_check: bool,
    size: Pixels,
    surface: Rgba,
    hover: Rgba,
    border: Rgba,
    strong_border: Rgba,
    cta: Rgba,
    cta_text: Rgba,
    foreground: Rgba,
    hovered: bool,
) -> impl IntoElement + 'static {
    let face_size = size - px(2.);
    let background_hover = if done { cta } else { hover };
    let hover_text = if done { cta_text } else { foreground };
    let checkmark = if done {
        let checkmark = icons::icon(icons::Icon::Check, size * 0.72).text_color(cta_text);
        if animate_check {
            div()
                .size(size * 0.72)
                .with_animation(
                    SharedString::from(format!("task-checkbox-check-{id}")),
                    Animation::new(Duration::from_millis(450)).with_easing(ease_in_out),
                    move |element, progress| {
                        element.child(
                            canvas(
                                |_, _, _| (),
                                move |bounds, _, window, _| {
                                    let progress = progress.clamp(0., 1.);
                                    if progress <= 0. {
                                        return;
                                    }
                                    let width = bounds.size.width;
                                    let origin = bounds.origin;
                                    let start =
                                        origin + point(width * (5. / 24.), width * (12. / 24.));
                                    let corner =
                                        origin + point(width * (9. / 24.), width * (16. / 24.));
                                    let finish =
                                        origin + point(width * (19. / 24.), width * (6. / 24.));
                                    let first = (progress / (2. / 7.)).min(1.);
                                    let second = ((progress - 2. / 7.) / (5. / 7.)).clamp(0., 1.);
                                    let tip = if second > 0. {
                                        corner + (finish - corner) * second
                                    } else {
                                        start + (corner - start) * first
                                    };
                                    let stroke = width * (3. / 24.);
                                    let mut path = PathBuilder::stroke(stroke);
                                    path.move_to(start);
                                    if second > 0. {
                                        path.line_to(corner);
                                    }
                                    path.line_to(tip);
                                    if let Ok(path) = path.build() {
                                        window.paint_path(path, cta_text);
                                    }
                                    let radius = stroke * 0.5;
                                    for center in [start, tip] {
                                        window.paint_quad(
                                            PaintQuad::new(Bounds::centered_at(
                                                center,
                                                gpui::size(stroke, stroke),
                                            ))
                                            .background(cta_text)
                                            .corner_radii(radius),
                                        );
                                    }
                                },
                            )
                            .size_full(),
                        )
                    },
                )
                .into_any_element()
        } else {
            checkmark.into_any_element()
        }
    } else {
        div().into_any_element()
    };
    let face = div()
        .size(face_size)
        .rounded(px(6.))
        .bg(if done { cta } else { surface })
        .flex()
        .items_center()
        .justify_center()
        .child(checkmark);
    let face = if done && animate_check {
        face.with_animations(
            SharedString::from(format!("task-checkbox-press-{id}")),
            vec![
                Animation::new(Duration::from_millis(70)).with_easing(ease_in_out),
                Animation::new(Duration::from_millis(250)).with_easing(ease_out_back()),
            ],
            move |element, phase, progress| {
                let scale = if phase == 0 {
                    1. - 0.18 * progress
                } else {
                    0.82 + 0.18 * progress
                };
                let fill = if phase == 0 {
                    interpolate_color(surface, cta, progress * 0.35)
                } else {
                    interpolate_color(surface, cta, progress)
                };
                element.size(face_size * scale).bg(fill)
            },
        )
        .into_any_element()
    } else {
        face.into_any_element()
    };
    div()
        .id(id.clone())
        .cursor_pointer()
        .size(size)
        .rounded(px(7.))
        .overflow_hidden()
        .border_1()
        .border_color(if done {
            cta
        } else if hovered {
            strong_border
        } else {
            border
        })
        .bg(if hovered && !done { hover } else { surface })
        .flex()
        .items_center()
        .justify_center()
        .hover(move |style| {
            style
                .border_color(strong_border)
                .bg(background_hover)
                .text_color(hover_text)
        })
        .active(move |style| style.bg(background_hover).border_color(strong_border))
        .child(face)
}

fn ease_out_back() -> impl Fn(f32) -> f32 {
    |progress| {
        let overshoot = 1.70158;
        let shifted = progress - 1.;
        1. + (overshoot + 1.) * shifted.powi(3) + overshoot * shifted.powi(2)
    }
}

fn interpolate_color(from: Rgba, to: Rgba, progress: f32) -> Rgba {
    let progress = progress.clamp(0., 1.);
    Rgba::new(
        from.color.red + (to.color.red - from.color.red) * progress,
        from.color.green + (to.color.green - from.color.green) * progress,
        from.color.blue + (to.color.blue - from.color.blue) * progress,
        from.alpha + (to.alpha - from.alpha) * progress,
    )
}

fn animate_hover<E>(
    element: E,
    animation_key: String,
    hovered: bool,
    base_bg: Rgba,
    hover_bg: Rgba,
    base_border: Rgba,
    hover_border: Rgba,
    base_text: Rgba,
    hover_text: Rgba,
) -> impl IntoElement
where
    E: Styled + IntoElement + 'static,
{
    let (from_bg, to_bg, from_border, to_border, from_text, to_text) = if hovered {
        (
            base_bg,
            hover_bg,
            base_border,
            hover_border,
            base_text,
            hover_text,
        )
    } else {
        (
            hover_bg,
            base_bg,
            hover_border,
            base_border,
            hover_text,
            base_text,
        )
    };
    element.with_animation(
        SharedString::from(format!("widget-hover-{animation_key}-{hovered}")),
        Animation::new(Duration::from_millis(140)).with_easing(ease_in_out),
        move |element, progress| {
            element
                .bg(interpolate_color(from_bg, to_bg, progress))
                .border_color(interpolate_color(from_border, to_border, progress))
                .text_color(interpolate_color(from_text, to_text, progress))
        },
    )
}

fn animate_task<E>(
    element: E,
    animation_key: String,
    hovered: bool,
    exiting: bool,
    exit_height: f32,
    base_bg: Rgba,
    hover_bg: Rgba,
    base_border: Rgba,
    hover_border: Rgba,
    base_text: Rgba,
    hover_text: Rgba,
) -> impl IntoElement
where
    E: Styled + IntoElement + 'static,
{
    let (from_bg, to_bg, from_border, to_border, from_text, to_text) = if hovered {
        (
            base_bg,
            hover_bg,
            base_border,
            hover_border,
            base_text,
            hover_text,
        )
    } else {
        (
            hover_bg,
            base_bg,
            hover_border,
            base_border,
            hover_text,
            base_text,
        )
    };
    let duration = if exiting { 220 } else { 140 };
    element.with_animation(
        SharedString::from(format!("widget-task-{animation_key}-{hovered}-{exiting}")),
        Animation::new(Duration::from_millis(duration)).with_easing(ease_in_out),
        move |element, progress| {
            let element = element
                .bg(interpolate_color(from_bg, to_bg, progress))
                .border_color(interpolate_color(from_border, to_border, progress))
                .text_color(interpolate_color(from_text, to_text, progress));
            if exiting {
                element
                    .opacity(1. - progress)
                    .w(relative(1. - progress * 0.08))
                    .h(px(exit_height * (1. - progress)))
            } else {
                element
            }
        },
    )
}

/// Calculate widget bounds for the current density.
/// `screen` is the available display size in GPUI logical pixels.
pub fn widget_bounds(
    screen: Size<Pixels>,
    position: WidgetPosition,
    compact: bool,
) -> Bounds<Pixels> {
    let size = size(px(320.), px(if compact { 190. } else { 228. }));
    let margin = px(24.);
    let right = (screen.width - size.width - margin).max(px(0.));
    let bottom = (screen.height - size.height - margin).max(px(0.));
    let center_x = ((screen.width - size.width) / 2.).max(px(0.));
    let center_y = ((screen.height - size.height) / 2.).max(px(0.));
    let origin = match position {
        WidgetPosition::TopLeft => point(margin, margin),
        WidgetPosition::TopCenter => point(center_x, margin),
        WidgetPosition::TopRight => point(right, margin),
        WidgetPosition::MiddleLeft => point(margin, center_y),
        WidgetPosition::MiddleRight => point(right, center_y),
        WidgetPosition::BottomLeft => point(margin, bottom),
        WidgetPosition::BottomCenter => point(center_x, bottom),
        WidgetPosition::BottomRight => point(right, bottom),
    };
    Bounds::new(origin, size)
}

/// Render the nearest task prominently and up to two following tasks.
///
/// Pass future, incomplete tasks in ascending date/time order. The caller owns
/// task filtering and ordering; this view uses the first item as the nearest.
pub fn compact_widget(
    tasks: Vec<WidgetTask>,
    dark: bool,
    purple: bool,
    compact: bool,
    hovered_control: Option<WidgetHoverId>,
    on_drag_start: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    on_hover: impl Fn(Option<WidgetHoverId>) + 'static,
    on_action: impl Fn(&WidgetAction, &mut Window, &mut App) + 'static,
) -> impl IntoElement + 'static {
    let (
        fg,
        muted,
        canvas,
        surface,
        _raised,
        hover,
        border,
        strong_border,
        cta,
        cta_text,
        cta_hover,
    ) = if purple {
        (
            rgb(0xF0EBFA),
            rgb(0xB5AAC8),
            rgb(0x100D1A),
            rgb(0x1C172B),
            rgb(0x29213D),
            rgb(0x382D51),
            rgb(0x473A60),
            rgb(0x786298),
            rgb(0xD5C3F4),
            rgb(0x171325),
            rgb(0xE6D8FF),
        )
    } else if dark {
        (
            rgb(0xECEEF1),
            rgb(0xA5ABB4),
            rgb(0x101214),
            rgb(0x1B1E22),
            rgb(0x24282D),
            rgb(0x2E3339),
            rgb(0x383D44),
            rgb(0x383D44),
            rgb(0xE3E6EA),
            rgb(0x17191C),
            rgb(0xF2F3F5),
        )
    } else {
        (
            rgb(0x22252A),
            rgb(0x666D77),
            rgb(0xF5F6F7),
            rgb(0xFFFFFF),
            rgb(0xF0F1F3),
            rgb(0xE7E9EC),
            rgb(0xD9DDE2),
            rgb(0xC8CDD4),
            rgb(0xE2E5E9),
            rgb(0x23262B),
            rgb(0xD6DBE1),
        )
    };
    let focus_border = if dark { fg } else { strong_border };
    let on_hover: Rc<dyn Fn(Option<WidgetHoverId>)> = Rc::new(on_hover);
    let on_action: Rc<dyn Fn(&WidgetAction, &mut Window, &mut App)> = Rc::new(on_action);

    let mut tasks = tasks.into_iter();
    let nearest = tasks.next().map(|task| {
        let index = task.source_index;
        let task_action = WidgetAction::ToggleDone(index);
        let action = on_action.clone();
        let hover_id = WidgetHoverId::Task(index);
        let hovered = hovered_control == Some(hover_id);
        let exiting = task.exiting;
        let alert = task.imminent && !task.done && !exiting;
        let alert_bg = if dark { rgb(0x402126) } else { rgb(0xFFF0F0) };
        let alert_hover = if dark { rgb(0x54292E) } else { rgb(0xFFE2E2) };
        let alert_border = rgb(0xD84A4A);
        let hover_callback = on_hover.clone();
        let checkbox = task_checkbox(
            SharedString::from(format!("widget-task-check-{index}")),
            task.done,
            task.checking,
            px(22.),
            surface,
            hover,
            border,
            strong_border,
            cta,
            cta_text,
            fg,
            hovered,
        );
        let card = div()
            .id(SharedString::from(format!("widget-nearest-task-{index}")))
            .cursor_pointer()
            .on_hover(move |is_hovered, _, _| {
                if !exiting {
                    hover_callback(if *is_hovered { Some(hover_id) } else { None });
                }
            })
            .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
            .on_click(move |_, window, cx| {
                action(&task_action, window, cx);
                cx.stop_propagation();
            })
            .rounded(px(11.))
            .h(px(if compact { 68. } else { 80. }))
            .border_1()
            .border_color(border)
            .bg(surface)
            .p(px(if compact { 8. } else { 12. }))
            .flex()
            .flex_col()
            .gap(px(if compact { 3. } else { 6. }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        text(task.time.clone())
                            .text_color(muted)
                            .text_size(px(11.))
                            .font_weight(FontWeight::BOLD),
                    )
                    .child(checkbox),
            )
            .child(
                text(task.title.clone())
                    .w_full()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate(),
            );
        let card = animate_task(
            card,
            format!("nearest-card-{index}"),
            hovered,
            exiting,
            if compact { 68. } else { 80. },
            if alert { alert_bg } else { surface },
            if alert { alert_hover } else { hover },
            if alert { alert_border } else { border },
            if alert { alert_border } else { strong_border },
            muted,
            muted,
        );
        shake_task(card, index, alert)
    });

    let upcoming = tasks.take(2).map(|task| {
        let index = task.source_index;
        let task_action = WidgetAction::ToggleDone(index);
        let action = on_action.clone();
        let hover_id = WidgetHoverId::Task(index);
        let hovered = hovered_control == Some(hover_id);
        let exiting = task.exiting;
        let alert = task.imminent && !task.done && !exiting;
        let alert_bg = if dark { rgb(0x402126) } else { rgb(0xFFF0F0) };
        let alert_hover = if dark { rgb(0x54292E) } else { rgb(0xFFE2E2) };
        let alert_border = rgb(0xD84A4A);
        let hover_callback = on_hover.clone();
        let checkbox = task_checkbox(
            SharedString::from(format!("widget-task-check-{index}")),
            task.done,
            task.checking,
            px(22.),
            canvas,
            hover,
            border,
            strong_border,
            cta,
            cta_text,
            fg,
            hovered,
        );

        let row = div()
            .id(SharedString::from(format!("widget-upcoming-task-{index}")))
            .h(px(if compact { 28. } else { 34. }))
            .cursor_pointer()
            .rounded(px(6.))
            .border_1()
            .px(px(5.))
            .on_hover(move |is_hovered, _, _| {
                if !exiting {
                    hover_callback(if *is_hovered { Some(hover_id) } else { None });
                }
            })
            .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
            .on_click(move |_, window, cx| {
                action(&task_action, window, cx);
                cx.stop_propagation();
            })
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                text(task.time.clone())
                    .w(px(48.))
                    .text_color(muted)
                    .text_size(px(12.)),
            )
            .child(
                text(task.title.clone())
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(12.))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .truncate(),
            )
            .child(checkbox);

        let row = animate_task(
            row,
            format!("upcoming-task-{index}"),
            hovered,
            exiting,
            if compact { 28. } else { 34. },
            if alert { alert_bg } else { canvas },
            if alert { alert_hover } else { hover },
            if alert { alert_border } else { canvas },
            if alert { alert_border } else { strong_border },
            muted,
            fg,
        );
        shake_task(row, index, alert)
    });

    let body = if let Some(nearest) = nearest {
        div()
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(if compact { 4. } else { 9. }))
            .child(nearest)
            .children(upcoming)
    } else {
        let add_action = WidgetAction::AddTask;
        let add = on_action.clone();
        let add_hover_id = WidgetHoverId::AddTask;
        let add_hovered = hovered_control == Some(add_hover_id);
        let add_on_hover = on_hover.clone();
        let add_control = animate_hover(
            div()
                .id("widget-add-task")
                .tab_index(0)
                .cursor_pointer()
                .rounded(px(8.))
                .bg(cta)
                .px(px(12.))
                .py(px(7.))
                .text_color(cta_text)
                .text_size(px(12.))
                .on_hover(move |hovered, _, _| {
                    add_on_hover(if *hovered { Some(add_hover_id) } else { None });
                })
                .active(move |style| style.bg(cta_hover).text_color(cta_text))
                .focus(move |style| style.border_1().border_color(focus_border))
                .on_click(move |_, window, cx| add(&add_action, window, cx))
                .child("Adicionar tarefa"),
            format!("{add_hover_id:?}"),
            add_hovered,
            cta,
            cta_hover,
            border,
            strong_border,
            cta_text,
            cta_text,
        );

        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .child(text("Dia livre").text_color(fg).text_size(px(14.)))
            .child(add_control)
    };

    div()
        .w(px(320.))
        .h(px(if compact { 190. } else { 228. }))
        .rounded(px(14.))
        .border_1()
        .border_color(border)
        .bg(canvas)
        .pb(px(if compact { 6. } else { 12. }))
        .flex()
        .flex_col()
        .gap(px(if compact { 4. } else { 8. }))
        .child(
            div()
                .id("widget-drag-handle")
                .w_full()
                .h(px(if compact { 30. } else { 36. }))
                .px(px(12.))
                .pt(px(if compact { 6. } else { 12. }))
                .flex()
                .items_center()
                .cursor_pointer()
                .capture_any_mouse_down(on_drag_start)
                .child(
                    text("A SEGUIR")
                        .text_color(muted)
                        .text_size(px(10.))
                        .font_weight(FontWeight::BOLD),
                ),
        )
        .child(
            div()
                .mx(px(12.))
                .flex_1()
                .min_h(px(0.))
                .flex()
                .flex_col()
                .child(body),
        )
}

fn shake_task(element: impl IntoElement + 'static, index: usize, imminent: bool) -> AnyElement {
    let wrapper = div().relative().child(element);
    if imminent {
        wrapper
            .with_animation(
                SharedString::from(format!("widget-shake-{index}")),
                Animation::new(Duration::from_millis(500)).repeat(),
                |element, progress| {
                    let (x, y) = if progress < 0.25 {
                        (progress * 20., progress * 20.)
                    } else if progress < 0.5 {
                        ((0.5 - progress) * 20., (0.5 - progress) * 20.)
                    } else if progress < 0.75 {
                        (-(progress - 0.5) * 20., (progress - 0.5) * 20.)
                    } else {
                        (-(1. - progress) * 20., (1. - progress) * 20.)
                    };
                    element.left(px(x)).top(px(y))
                },
            )
            .into_any_element()
    } else {
        wrapper.into_any_element()
    }
}
