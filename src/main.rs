#![cfg_attr(windows, windows_subsystem = "windows")]

use chrono::{Datelike, Duration, Local, NaiveDate};
use std::time::Duration as StdDuration;
use std::{cell::Cell, collections::HashMap, rc::Rc};

use gpui::prelude::*;
use gpui::*;
use gpui_ce_elements::editable_text::{
    EditableTextState, StringStorage, TextChanged,
    actions::{DEFAULT_INPUT_CONTEXT, default_bindings},
    text_area, text_input,
};
use gpui_ce_elements::switch::BaseSwitch;
#[cfg(windows)]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde::{Deserialize, Serialize};
mod icons;
mod persistence;
mod preferences;
#[cfg(windows)]
mod profile_photo_picker;
mod settings_popup;
mod startup;
mod task_cli;
mod task_input;
mod themes;
use themes::{rgb, rgba};
#[cfg(windows)]
mod task_ipc;
mod titlebar;
#[cfg(windows)]
mod tray_widget;
mod widget;
use widget::{
    WidgetAction, WidgetHoverId, WidgetPosition, WidgetTask, compact_widget, task_checkbox,
    widget_bounds,
};

const MAX_TASK_TITLE_CHARS: usize = 48;
const MAX_TASK_DESCRIPTION_CHARS: usize = 500;
const PAGE_SIZE: usize = 20;

actions!(daymark_navigation, [FocusNext, FocusPrevious]);

pub(crate) fn text(content: impl IntoElement) -> Div {
    div().child(content)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        #[cfg(windows)]
        unsafe {
            windows_sys::Win32::System::Console::AttachConsole(
                windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS,
            );
        }
        std::process::exit(task_cli::run_cli(&args));
    }
    #[cfg(windows)]
    let _instance_guard = match task_ipc::acquire_instance() {
        Some(guard) => guard,
        None => {
            let _ = task_ipc::send(&task_cli::Command::ShowMain);
            return;
        }
    };
    let start_hidden = cfg!(windows) && startup::starts_in_tray();
    gpui_platform::application()
        .with_assets(icons::Assets)
        .run(move |cx| {
            cx.bind_keys(default_bindings().as_keybindings(Some(DEFAULT_INPUT_CONTEXT)));
            cx.bind_keys([
                KeyBinding::new("tab", FocusNext, None),
                KeyBinding::new("shift-tab", FocusPrevious, None),
                KeyBinding::new("tab", FocusNext, Some(DEFAULT_INPUT_CONTEXT)),
                KeyBinding::new("shift-tab", FocusPrevious, Some(DEFAULT_INPUT_CONTEXT)),
            ]);
            let display_bounds = cx
                .primary_display()
                .map(|display| display.bounds())
                .unwrap_or(Bounds::centered(None, size(px(1440.), px(900.)), cx));
            let usable_bounds = cx
                .primary_display()
                .map(|display| display.visible_bounds())
                .unwrap_or(display_bounds);
            let margin = px(24.);
            let minimum_size = size(
                (usable_bounds.size.width - margin * 2.).max(px(360.)),
                (usable_bounds.size.height - margin * 2.).max(px(520.)),
            );
            let planner = cx.new(|cx| Planner::new(cx));
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    usable_bounds.origin + point(margin, margin),
                    minimum_size,
                ))),
                window_min_size: Some(minimum_size),
                titlebar: None,
                show: !start_hidden,
                ..Default::default()
            };
            let main_window = cx
                .open_window(options, |window, cx| {
                    #[cfg(windows)]
                    let tray = {
                        let hwnd = match HasWindowHandle::window_handle(window)
                            .expect("get GPUI window handle")
                            .as_raw()
                        {
                            RawWindowHandle::Win32(handle) => {
                                handle.hwnd.get() as *mut std::ffi::c_void
                            }
                            _ => std::ptr::null_mut(),
                        };
                        let tray = tray_widget::WindowsTray::install(hwnd).ok();
                        if start_hidden && tray.is_none() {
                            show_native_window(window);
                            window.activate();
                        }
                        tray
                    };
                    let system_dark = matches!(
                        window.appearance(),
                        WindowAppearance::Dark | WindowAppearance::VibrantDark
                    );
                    let _ = planner.update(cx, |this, cx| {
                        this.apply_system_appearance(system_dark, cx);
                        this.system_appearance_subscription =
                            Some(cx.observe_window_appearance(window, |this, window, cx| {
                                let system_dark = matches!(
                                    window.appearance(),
                                    WindowAppearance::Dark | WindowAppearance::VibrantDark
                                );
                                this.apply_system_appearance(system_dark, cx);
                            }));
                    });
                    #[cfg(windows)]
                    let _ = planner.update(cx, |this, _| this._tray = tray);
                    planner.clone()
                })
                .expect("open planner");
            if cfg!(windows) {
                let position = planner.read(cx).widget_position;
                let bounds =
                    widget_bounds(display_bounds.size, position, planner.read(cx).compact_mode);
                let bounds = Bounds::new(display_bounds.origin + bounds.origin, bounds.size);
                let widget_options = WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(320.), px(190.))),
                    titlebar: None,
                    is_resizable: false,
                    windows_window_background: WindowsWindowBackground::Transparent,
                    kind: WindowKind::PopUp,
                    show: false,
                    ..Default::default()
                };
                let planner_for_widget = planner.clone();
                let widget_result = cx.open_window(widget_options, move |_, cx| {
                    cx.new(|cx| WidgetWindow::new(planner_for_widget, display_bounds, cx))
                });
                match widget_result {
                    Ok(widget_window) => {
                        #[cfg(windows)]
                        {
                            let main_hwnd = main_window
                                .update(cx, |_, window, _| native_window_handle(window))
                                .ok()
                                .flatten();
                            let widget_hwnd = widget_window
                                .update(cx, |_, window, _| native_window_handle(window))
                                .ok()
                                .flatten();
                            if let Some(widget_hwnd) = widget_hwnd {
                                hide_widget_from_taskbar(widget_hwnd);
                                hide_native_window_border(widget_hwnd);
                                set_native_window_topmost(
                                    widget_hwnd,
                                    planner.read(cx).widget_always_on_top,
                                );
                                let _ = planner.update(cx, |this, _| {
                                    this.widget_hwnd = widget_hwnd as usize;
                                });
                            }
                            let attached =
                                widget_hwnd.zip(main_hwnd).is_some_and(|(hwnd, main_hwnd)| {
                                    planner.read(cx)._tray.as_ref().is_some_and(|tray| {
                                        protect_widget_window(hwnd, main_hwnd)
                                            && tray.attach_companion_window(hwnd).is_ok()
                                    })
                                });
                            if attached && start_hidden {
                                if let Some(hwnd) = widget_hwnd {
                                    show_native_handle(hwnd);
                                }
                            }
                            if start_hidden && !attached {
                                let _ = main_window.update(cx, |_, window, _| {
                                    show_native_window(window);
                                    window.activate();
                                });
                            }
                        }
                        #[cfg(not(windows))]
                        let _ = widget_window;
                    }
                    Err(_) =>
                    {
                        #[cfg(windows)]
                        if start_hidden {
                            let _ = main_window.update(cx, |_, window, _| {
                                show_native_window(window);
                                window.activate();
                            });
                        }
                    }
                }
            }
        });
}

#[derive(Clone, Serialize, Deserialize)]
struct Task {
    #[serde(default = "uuid::Uuid::new_v4")]
    id: uuid::Uuid,
    title: String,
    #[serde(default)]
    description: String,
    date: Option<NaiveDate>,
    time: String,
    duration: u16,
    space: Space,
    done: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    routine: Option<Routine>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    routine_id: Option<uuid::Uuid>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Routine {
    end: String,
    interval: u16,
    weekdays: Vec<u32>,
    last_generated: Option<NaiveDate>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Space {
    #[default]
    Work,
    Personal,
}
#[derive(Clone, Copy, PartialEq)]
enum Field {
    Idle,
    Title,
    Description,
    Date,
    Time,
    Duration,
    RoutineEnd,
    RoutineInterval,
}

#[derive(Clone, Copy, PartialEq)]
enum EditorStop {
    Field(Field),
    Day(usize),
    Frequency,
    Routine,
    Space,
    Save,
    Cancel,
}
#[derive(Clone, Copy, PartialEq)]
enum TaskStatusFilter {
    All,
    Open,
    Done,
}

#[derive(Clone, Copy, PartialEq)]
enum TaskSpaceFilter {
    All,
    Work,
    Personal,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CompletionPhase {
    Checking,
    Exiting,
}

#[derive(Clone, Copy)]
struct CompletionAnimation {
    id: u64,
    phase: CompletionPhase,
    remove_after: bool,
}

#[derive(Clone, Copy)]
enum WindowControlAction {
    Minimize,
    Maximize,
    Close,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AddButtonKind {
    Task,
    Theme,
}

struct Planner {
    startup_animation: bool,
    add_button_hovered: Option<AddButtonKind>,
    add_button_pressed: Option<AddButtonKind>,
    current_page: titlebar::NavigationPage,
    navigation_indicator_from: f32,
    navigation_indicator_position: Rc<Cell<f32>>,
    navigation_animation_version: u64,
    navigation_hovered: Option<titlebar::NavigationPage>,
    profile_name: String,
    profile_email: String,
    profile_uid: uuid::Uuid,
    profile_photo: Option<String>,
    account_photo_loading: bool,
    account_name_input: Entity<EditableTextState>,
    account_email_input: Entity<EditableTextState>,
    account_error: Option<String>,
    account_saved: bool,
    dark: bool,
    compact_mode: bool,
    purple_theme_migrated: bool,
    theme_mode: preferences::ThemeMode,
    custom_themes: Vec<themes::CustomTheme>,
    active_custom_theme: Option<uuid::Uuid>,
    active_theme_snapshot: Option<themes::CustomTheme>,
    theme_draft: Option<themes::CustomTheme>,
    theme_error: Option<String>,
    theme_color_selected: u32,
    theme_name_input: Entity<EditableTextState>,
    theme_color_input: Entity<EditableTextState>,
    theme_color_programmatic: usize,
    theme_hsv: (f32, f32, f32),
    theme_wheel_bounds: Rc<Cell<Bounds<Pixels>>>,
    theme_brightness_bounds: Rc<Cell<Bounds<Pixels>>>,
    theme_drag_wheel: Option<bool>,
    tasks: Vec<Task>,
    agenda_scroll: ScrollHandle,
    task_page: usize,
    routine_page: usize,
    routine_scroll: ScrollHandle,
    agenda_drag: Option<(Pixels, Pixels)>,
    agenda_dragged: bool,
    agenda_drag_sample: Option<(Pixels, std::time::Instant)>,
    agenda_drag_velocity: Pixels,
    agenda_scrollbar_drag: Option<(Pixels, Pixels, Pixels)>,
    agenda_scroll_target: Option<Pixels>,
    agenda_scroll_animating: bool,
    settings_open: bool,
    settings_overlay: Option<Entity<SettingsOverlay>>,
    system_appearance_subscription: Option<Subscription>,
    editor_open: bool,
    editor: Option<usize>,
    editor_tab_stop: Option<EditorStop>,
    draft_title: String,
    draft_description: String,
    title_input: Entity<EditableTextState>,
    description_input: Entity<EditableTextState>,
    description_scroll: ScrollHandle,
    description_scroll_drag: Option<(Pixels, Pixels, Pixels)>,
    _text_input_subscriptions: Vec<Subscription>,
    draft_date: String,
    draft_time: String,
    draft_duration: String,
    draft_routine: bool,
    draft_routine_once: bool,
    draft_routine_end: String,
    draft_routine_interval: String,
    draft_routine_days: [bool; 7],
    draft_space: Space,
    draft_cursor: usize,
    draft_select_all: bool,
    task_status_filter: TaskStatusFilter,
    task_space_filter: TaskSpaceFilter,
    agenda_selected_date: NaiveDate,
    agenda_calendar_month: NaiveDate,
    agenda_calendar_open: bool,
    agenda_month_motion: i32,
    agenda_month_revision: u64,
    agenda_previous_month: Option<NaiveDate>,
    filters_open: bool,
    task_menu_open: Option<usize>,
    task_menu_position: Option<Point<Pixels>>,
    theme_menu_open: Option<uuid::Uuid>,
    theme_menu_position: Option<Point<Pixels>>,
    action_menu_closing: bool,
    action_menu_revision: u64,
    editor_error: Option<String>,
    date_picker_open: bool,
    date_picker_month: NaiveDate,
    calendar_cursor: NaiveDate,
    active_field: Field,
    focus: FocusHandle,
    widget_position: WidgetPosition,
    widget_always_on_top: bool,
    widget_hwnd: usize,
    preferences_writable: bool,
    preferences_error: Option<String>,
    widget_hovered: Option<WidgetHoverId>,
    startup_enabled: bool,
    startup_error: Option<String>,
    persistence_writable: bool,
    persistence_error: Option<String>,
    hovered_task: Option<usize>,
    completing_tasks: HashMap<usize, CompletionAnimation>,
    next_completion_id: u64,
    #[cfg(windows)]
    _tray: Option<tray_widget::WindowsTray>,
}

impl Planner {
    fn scroll_agenda(&mut self, delta: Pixels, cx: &mut Context<Self>) {
        let max = self.agenda_scroll.max_offset().y;
        let current = self.agenda_scroll.offset().y;
        let target = (self.agenda_scroll_target.unwrap_or(current) + delta)
            .max(-max)
            .min(px(0.));
        self.agenda_scroll_target = Some(target);
        if self.agenda_scroll_animating {
            return;
        }
        self.agenda_scroll_animating = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(StdDuration::from_millis(16))
                    .await;
                let mut finished = false;
                if this
                    .update(cx, |planner, cx| {
                        let Some(target) = planner.agenda_scroll_target else {
                            planner.agenda_scroll_animating = false;
                            finished = true;
                            return;
                        };
                        let current = planner.agenda_scroll.offset();
                        let remaining = target - current.y;
                        let next = if remaining.abs() < px(0.5) {
                            target
                        } else {
                            current.y + remaining * 0.22
                        };
                        planner.agenda_scroll.set_offset(point(current.x, next));
                        if next == target {
                            planner.agenda_scroll_target = None;
                            planner.agenda_scroll_animating = false;
                            finished = true;
                        }
                        cx.notify();
                    })
                    .is_err()
                    || finished
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn apply_system_appearance(&mut self, system_dark: bool, cx: &mut Context<Self>) {
        if self.theme_mode == preferences::ThemeMode::System {
            let dark = self.theme_mode.resolve_dark(system_dark);
            if self.dark != dark {
                self.dark = dark;
                cx.notify();
            }
        }
    }

    fn set_widget_hovered(&mut self, hovered: Option<WidgetHoverId>, cx: &mut Context<Self>) {
        if self.widget_hovered != hovered {
            self.widget_hovered = hovered;
            cx.notify();
        }
    }

    fn set_task_hovered(&mut self, index: usize, hovered: bool, cx: &mut Context<Self>) {
        let next = if hovered {
            Some(index)
        } else if self.hovered_task == Some(index) {
            None
        } else {
            self.hovered_task
        };
        if self.hovered_task != next {
            self.hovered_task = next;
            cx.notify();
        }
    }

    fn window_control(&mut self, action: WindowControlAction, window: &mut Window, cx: &mut App) {
        match action {
            WindowControlAction::Minimize => {
                #[cfg(windows)]
                if let Some(tray) = &self._tray {
                    tray.hide_main();
                    return;
                }
                window.minimize_window();
            }
            WindowControlAction::Maximize => window.zoom_window(),
            WindowControlAction::Close => {
                #[cfg(windows)]
                if let Some(tray) = &self._tray {
                    tray.hide_main();
                    return;
                }
                window.remove_window();
                cx.quit();
            }
        }
    }

    fn persist_preferences(&mut self) {
        if !self.preferences_writable {
            return;
        }
        let preferences = preferences::Preferences {
            profile_name: self.profile_name.clone(),
            profile_email: self.profile_email.clone(),
            profile_uid: self.profile_uid,
            profile_photo: self.profile_photo.clone(),
            compact_mode: self.compact_mode,
            purple_theme_migrated: self.purple_theme_migrated,
            theme_mode: self.theme_mode,
            dark: self.dark,
            widget_corner: preference_from_widget_position(self.widget_position).into(),
            widget_always_on_top: self.widget_always_on_top,
            custom_themes: self.custom_themes.clone(),
            active_custom_theme: self.active_custom_theme,
            active_theme_snapshot: self.active_theme_snapshot.clone(),
        };
        match preferences::save(&preferences) {
            Ok(()) => self.preferences_error = None,
            Err(error) => {
                self.preferences_error = Some(format!("Falha ao salvar preferências: {error}"));
            }
        }
    }

    fn save_account(&mut self, cx: &mut Context<Self>) {
        let name = self.account_name_input.read(cx).as_str().trim().to_string();
        let email = self
            .account_email_input
            .read(cx)
            .as_str()
            .trim()
            .to_string();
        if name.is_empty() {
            self.account_error = Some("Informe seu nome.".into());
        } else if !email.is_empty()
            && (email.chars().any(char::is_whitespace)
                || email.matches('@').count() != 1
                || email
                    .split_once('@')
                    .is_none_or(|(local, domain)| local.is_empty() || domain.is_empty()))
        {
            self.account_error = Some("Informe um e-mail válido.".into());
        } else if !self.preferences_writable {
            self.account_error = Some("Não foi possível gravar as preferências locais.".into());
        } else {
            let previous_name = self.profile_name.clone();
            let previous_email = self.profile_email.clone();
            self.profile_name = name;
            self.profile_email = email;
            self.persist_preferences();
            if let Some(error) = self.preferences_error.clone() {
                self.profile_name = previous_name;
                self.profile_email = previous_email;
                self.account_error = Some(error);
            } else {
                self.account_error = None;
                self.account_saved = true;
            }
        }
        cx.notify();
    }

    fn choose_profile_photo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.account_photo_loading {
            return;
        }
        if !self.preferences_writable {
            self.account_error = Some("Não foi possível gravar as preferências locais.".into());
            cx.notify();
            return;
        }
        #[cfg(windows)]
        let owner = native_window_handle(window)
            .map(|handle| handle as usize)
            .unwrap_or(0);
        #[cfg(not(windows))]
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Escolha uma foto de perfil".into()),
        });
        self.account_photo_loading = true;
        self.account_error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            #[cfg(windows)]
            let selection = cx
                .background_executor()
                .spawn(async move {
                    profile_photo_picker::choose_photo(owner).map_err(|error| error.to_string())
                })
                .await;
            #[cfg(not(windows))]
            let selection = match selection.await {
                Ok(Ok(paths)) => Ok(paths.and_then(|paths| paths.into_iter().next())),
                Ok(Err(error)) => Err(error.to_string()),
                Err(_) => Err("seletor de arquivos indisponível".to_string()),
            };
            let selected = match selection {
                Ok(path) => path,
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.account_photo_loading = false;
                        this.account_error =
                            Some(format!("Não foi possível abrir o seletor: {error}"));
                        cx.notify();
                    });
                    return;
                }
            };
            let Some(path) = selected else {
                let _ = this.update(cx, |this, cx| {
                    this.account_photo_loading = false;
                    cx.notify();
                });
                return;
            };
            let result = cx
                .background_executor()
                .spawn(async move {
                    preferences::store_profile_photo(&path).map_err(|error| error.to_string())
                })
                .await;
            let cleanup_name = result.as_ref().ok().cloned();
            if this
                .update(cx, |this, cx| {
                    this.account_photo_loading = false;
                    match result {
                        Ok(name) => {
                            let previous = this.profile_photo.replace(name.clone());
                            this.persist_preferences();
                            if let Some(error) = this.preferences_error.clone() {
                                this.profile_photo = previous;
                                preferences::remove_profile_photo(&name);
                                this.account_error = Some(error);
                            } else {
                                if let Some(old) = previous {
                                    preferences::remove_profile_photo(&old);
                                }
                                this.account_error = None;
                            }
                        }
                        Err(error) => {
                            this.account_error =
                                Some(format!("Não foi possível carregar a imagem: {error}"))
                        }
                    }
                    cx.notify();
                })
                .is_err()
            {
                if let Some(name) = cleanup_name {
                    preferences::remove_profile_photo(&name);
                }
            }
        })
        .detach();
    }

    fn remove_profile_photo(&mut self, cx: &mut Context<Self>) {
        if !self.preferences_writable {
            self.account_error = Some("Não foi possível gravar as preferências locais.".into());
            cx.notify();
            return;
        }
        if let Some(name) = self.profile_photo.take() {
            self.persist_preferences();
            if let Some(error) = self.preferences_error.clone() {
                self.profile_photo = Some(name);
                self.account_error = Some(error);
            } else {
                preferences::remove_profile_photo(&name);
                self.account_error = None;
            }
        }
        cx.notify();
    }

    fn validate_field(&mut self, field: Field) -> bool {
        let today = Local::now().date_naive();
        let result = match field {
            Field::Date if self.draft_date.trim().is_empty() => Ok(()),
            Field::Date => match task_input::parse_date(&self.draft_date, today) {
                Ok(date) => {
                    self.draft_date = date.format("%d/%m/%Y").to_string();
                    self.date_picker_month = first_of_month(date);
                    Ok(())
                }
                Err(error) => Err(error),
            },
            Field::Time => match task_input::normalize_time(&self.draft_time) {
                Ok(time) => {
                    self.draft_time = time;
                    Ok(())
                }
                Err(error) => Err(error),
            },
            Field::Duration => match task_input::parse_duration(&self.draft_duration) {
                Ok(minutes) => {
                    self.draft_duration = minutes.to_string();
                    Ok(())
                }
                Err(error) => Err(error),
            },
            Field::RoutineEnd => task_input::normalize_time(&self.draft_routine_end).map(|time| {
                self.draft_routine_end = time;
            }),
            Field::RoutineInterval => task_input::parse_duration(&self.draft_routine_interval)
                .and_then(task_cli::validate_duration)
                .map(|minutes| {
                    self.draft_routine_interval = minutes.to_string();
                }),
            Field::Idle | Field::Title | Field::Description => Ok(()),
        };
        match result {
            Ok(()) => {
                self.draft_cursor = self.active_draft().chars().count();
                self.editor_error = None;
                true
            }
            Err(error) => {
                self.editor_error = Some(error);
                false
            }
        }
    }

    fn new(cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(StdDuration::from_millis(2800))
                .await;
            let _ = this.update(cx, |planner, cx| {
                planner.startup_animation = false;
                cx.notify();
            });
        })
        .detach();
        #[cfg(windows)]
        let (command_tx, command_rx) = async_channel::unbounded();
        #[cfg(not(windows))]
        let (_command_tx, command_rx) = async_channel::unbounded();
        #[cfg(windows)]
        task_ipc::start_server(command_tx);
        cx.spawn(async move |this, cx| {
            while let Ok(pending) = command_rx.recv().await {
                let _ = this.update(cx, |planner, cx| {
                    #[cfg(windows)]
                    if matches!(&pending.command, task_cli::Command::ShowMain) {
                        let response = if let Some(tray) = &planner._tray {
                            tray.show_main();
                            task_cli::Response { ok: true, result: None, error: None }
                        } else {
                            task_cli::Response { ok: false, result: None, error: Some("Bandeja indisponível".into()) }
                        };
                        let _ = pending.reply.send(response);
                        return;
                    }
                    let is_read_only = matches!(&pending.command, task_cli::Command::List | task_cli::Command::ListRoutines);
                    let before = planner.tasks.clone();
                    let mut response = if !is_read_only && planner.editor_open {
                        task_cli::Response {
                            ok: false, result: None,
                            error: Some("Feche o editor de tarefa antes de alterá-las pela CLI".into()),
                        }
                    } else if !is_read_only && !planner.persistence_writable {
                        task_cli::Response {
                            ok: false, result: None,
                            error: Some("Arquivo de tarefas não foi carregado; alterações bloqueadas para preservar os dados".into()),
                        }
                    } else {
                        task_cli::handle(&mut planner.tasks, pending.command)
                    };
                    if response.ok && !is_read_only {
                        match persistence::save_tasks(&planner.tasks) {
                            Ok(()) => {
                                planner.persistence_error = None;
                                planner.completing_tasks.clear();
                                planner.task_menu_open = None;
                                planner.task_menu_position = None;
                                planner.hovered_task = None;
                                cx.notify();
                            }
                            Err(error) => {
                                planner.tasks = before;
                                planner.persistence_error =
                                    Some(format!("Falha ao salvar tarefas: {error}"));
                                response.ok = false;
                                response.result = None;
                                response.error = Some(format!("Falha ao salvar tarefas: {error}"));
                            }
                        }
                    }
                    let _ = pending.reply.send(response);
                });
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(StdDuration::from_secs(15))
                    .await;
                if this
                    .update(cx, |planner, cx| {
                        if planner.editor_open || !planner.persistence_writable {
                            return;
                        }
                        let before = planner.tasks.clone();
                        if task_cli::generate_routines(
                            &mut planner.tasks,
                            Local::now().date_naive(),
                            None,
                        ) {
                            match persistence::save_tasks(&planner.tasks) {
                                Ok(()) => {
                                    planner.completing_tasks.clear();
                                    planner.hovered_task = None;
                                    planner.task_menu_open = None;
                                    planner.persistence_error = None;
                                    cx.notify();
                                }
                                Err(error) => {
                                    planner.tasks = before;
                                    planner.persistence_error =
                                        Some(format!("Falha ao gerar tarefas da rotina: {error}"));
                                    cx.notify();
                                }
                            }
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let today = Local::now().date_naive();
        let (mut preferences, preferences_writable, mut preferences_error) = match preferences::load(
        ) {
            preferences::LoadResult::Loaded(preferences) => (preferences, true, None),
            preferences::LoadResult::Missing => (preferences::Preferences::default(), true, None),
            preferences::LoadResult::Failed(error) => (
                preferences::Preferences::default(),
                false,
                Some(format!(
                    "Preferências não carregadas; arquivo preservado. Alterações não serão gravadas. ({error})"
                )),
            ),
        };
        preferences::migrate_appearance(&mut preferences);
        if preferences_writable {
            if let Err(error) = preferences::save(&preferences) {
                preferences_error =
                    Some(format!("Falha ao salvar identificador da conta: {error}"));
            }
        }
        #[cfg(windows)]
        let (startup_enabled, startup_error) = match startup::is_registered() {
            Ok(enabled) => (enabled, None),
            Err(error) => (false, Some(error.to_string())),
        };
        #[cfg(not(windows))]
        let (startup_enabled, startup_error) = (false, None);

        let (mut tasks, persistence_writable, mut persistence_error) = match persistence::load_tasks(
        ) {
            persistence::LoadResult::Loaded(tasks) => (tasks, true, None),
            persistence::LoadResult::Missing => (Vec::new(), true, None),
            persistence::LoadResult::Failed(error) => (
                Vec::new(),
                false,
                Some(format!(
                    "Não foi possível carregar tarefas; arquivo preservado. Alterações desta sessão não serão gravadas. ({error})"
                )),
            ),
        };
        if persistence_writable {
            let before = tasks.clone();
            if task_cli::generate_routines(&mut tasks, today, None) {
                if let Err(error) = persistence::save_tasks(&tasks) {
                    tasks = before;
                    persistence_error = Some(format!("Falha ao gerar tarefas da rotina: {error}"));
                }
            }
        }
        let effective_dark = preferences.effective_dark(false);
        let title_input = cx.new(|cx| EditableTextState::new(StringStorage::default(), cx));
        let description_input = cx.new(|cx| EditableTextState::new(StringStorage::default(), cx));
        let theme_name_input = cx.new(|cx| EditableTextState::new(StringStorage::default(), cx));
        let theme_color_input = cx.new(|cx| EditableTextState::new(StringStorage::default(), cx));
        let account_name_input = cx.new(|cx| EditableTextState::new(StringStorage::default(), cx));
        let account_email_input = cx.new(|cx| EditableTextState::new(StringStorage::default(), cx));
        let subscriptions = vec![
            cx.subscribe(&title_input, |_, _, _: &TextChanged, cx| cx.notify()),
            cx.subscribe(&description_input, |_, _, _: &TextChanged, cx| cx.notify()),
            cx.subscribe(&theme_name_input, |_, _, _: &TextChanged, cx| cx.notify()),
            cx.subscribe(&account_name_input, |this, _, _: &TextChanged, cx| {
                this.account_error = None;
                this.account_saved = false;
                cx.notify();
            }),
            cx.subscribe(&account_email_input, |this, _, _: &TextChanged, cx| {
                this.account_error = None;
                this.account_saved = false;
                cx.notify();
            }),
            cx.subscribe(&theme_color_input, |this, input, _: &TextChanged, cx| {
                if this.theme_color_programmatic > 0 {
                    this.theme_color_programmatic -= 1;
                    cx.notify();
                    return;
                }
                let value = input
                    .read(cx)
                    .as_str()
                    .trim()
                    .trim_start_matches('#')
                    .to_string();
                if value.len() == 6 {
                    if let Ok(color) = u32::from_str_radix(&value, 16) {
                        this.theme_hsv = themes::rgb_to_hsv(color, this.theme_hsv);
                        if let Some(draft) = &mut this.theme_draft {
                            if let Some(role) = themes::ROLES
                                .iter()
                                .find(|role| role.key == this.theme_color_selected)
                            {
                                role.set(draft, color);
                            }
                        }
                    }
                }
                cx.notify();
            }),
        ];
        Self {
            startup_animation: true,
            add_button_hovered: None,
            add_button_pressed: None,
            current_page: titlebar::NavigationPage::Tasks,
            navigation_indicator_from: 0.,
            navigation_indicator_position: Rc::new(Cell::new(0.)),
            navigation_animation_version: 0,
            navigation_hovered: None,
            profile_name: preferences.profile_name.clone(),
            profile_email: preferences.profile_email,
            profile_uid: preferences.profile_uid,
            profile_photo: preferences.profile_photo,
            account_photo_loading: false,
            account_name_input,
            account_email_input,
            account_error: None,
            account_saved: false,
            dark: effective_dark,
            compact_mode: preferences.compact_mode,
            purple_theme_migrated: preferences.purple_theme_migrated,
            theme_mode: preferences.theme_mode,
            custom_themes: preferences.custom_themes,
            active_custom_theme: preferences.active_custom_theme,
            active_theme_snapshot: preferences.active_theme_snapshot,
            theme_draft: None,
            theme_error: None,
            theme_color_selected: themes::ROLES[0].key,
            theme_name_input,
            theme_color_input,
            theme_color_programmatic: 0,
            theme_hsv: (0., 0., 1.),
            theme_wheel_bounds: Rc::new(Cell::new(Bounds::new(
                point(px(0.), px(0.)),
                size(px(168.), px(168.)),
            ))),
            theme_brightness_bounds: Rc::new(Cell::new(Bounds::new(
                point(px(0.), px(0.)),
                size(px(20.), px(168.)),
            ))),
            theme_drag_wheel: None,
            tasks,
            agenda_scroll: ScrollHandle::new(),
            task_page: 0,
            routine_page: 0,
            routine_scroll: ScrollHandle::new(),
            agenda_drag: None,
            agenda_dragged: false,
            agenda_drag_sample: None,
            agenda_drag_velocity: px(0.),
            agenda_scrollbar_drag: None,
            agenda_scroll_target: None,
            agenda_scroll_animating: false,
            settings_open: false,
            settings_overlay: None,
            system_appearance_subscription: None,
            editor_open: false,
            editor: None,
            editor_tab_stop: None,
            draft_title: String::new(),
            draft_description: String::new(),
            title_input,
            description_input,
            description_scroll: ScrollHandle::new(),
            description_scroll_drag: None,
            _text_input_subscriptions: subscriptions,
            draft_date: today.format("%Y-%m-%d").to_string(),
            draft_time: "09:00".into(),
            draft_duration: "60".into(),
            draft_routine: false,
            draft_routine_once: false,
            draft_routine_end: "18:00".into(),
            draft_routine_interval: "10".into(),
            draft_routine_days: [true; 7],
            draft_space: Space::Work,
            draft_cursor: 0,
            draft_select_all: false,
            task_status_filter: TaskStatusFilter::Open,
            task_space_filter: TaskSpaceFilter::All,
            agenda_selected_date: today,
            agenda_calendar_month: first_of_month(today),
            agenda_calendar_open: false,
            agenda_month_motion: 0,
            agenda_month_revision: 0,
            agenda_previous_month: None,
            filters_open: false,
            task_menu_open: None,
            task_menu_position: None,
            theme_menu_open: None,
            theme_menu_position: None,
            action_menu_closing: false,
            action_menu_revision: 0,
            editor_error: None,
            date_picker_open: false,
            date_picker_month: first_of_month(today),
            calendar_cursor: today,
            active_field: Field::Title,
            focus: cx.focus_handle(),
            widget_position: widget_position_from_preference(&preferences.widget_corner),
            widget_always_on_top: preferences.widget_always_on_top,
            widget_hwnd: 0,
            preferences_writable,
            preferences_error,
            widget_hovered: None,
            startup_enabled,
            startup_error,
            persistence_writable,
            persistence_error,
            hovered_task: None,
            completing_tasks: HashMap::new(),
            next_completion_id: 0,
            #[cfg(windows)]
            _tray: None,
        }
    }

    fn open_editor(&mut self, index: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.editor_open = true;
        self.editor_tab_stop = None;
        self.description_scroll.set_offset(point(px(0.), px(0.)));
        self.description_scroll_drag = None;
        self.date_picker_open = false;
        self.editor = index;
        self.draft_routine = false;
        self.draft_routine_once = false;
        self.draft_routine_end = "18:00".into();
        self.draft_routine_interval = "10".into();
        self.draft_routine_days = [true; 7];
        if let Some(i) = index {
            let task = &self.tasks[i];
            self.draft_title = task.title.clone();
            self.draft_description = task.description.clone();
            self.draft_date = task
                .date
                .map(|date| date.format("%d/%m/%Y").to_string())
                .unwrap_or_default();
            self.draft_time = task.time.clone();
            self.draft_duration = task.duration.to_string();
            self.draft_space = task.space;
            if let Some(routine) = &task.routine {
                self.draft_routine = true;
                self.draft_routine_once = routine.end == task.time;
                self.draft_routine_end = routine.end.clone();
                self.draft_routine_interval = routine.interval.to_string();
                self.draft_routine_days =
                    std::array::from_fn(|day| routine.weekdays.contains(&(day as u32)));
            }
        } else {
            let now = Local::now();
            self.draft_title.clear();
            self.draft_description.clear();
            self.draft_date = now.format("%d/%m/%Y").to_string();
            self.draft_time = now.format("%H:%M").to_string();
            self.draft_duration = "60".into();
            self.draft_space = Space::Work;
        }
        self.date_picker_month =
            task_input::parse_date(&self.draft_date, Local::now().date_naive())
                .map(first_of_month)
                .unwrap_or_else(|_| first_of_month(Local::now().date_naive()));
        self.active_field = Field::Title;
        let title = self.draft_title.clone();
        let description = self.draft_description.clone();
        self.title_input
            .update(cx, |state, cx| state.emplace(&title, cx));
        self.description_input
            .update(cx, |state, cx| state.emplace(&description, cx));
        window.focus(&self.title_input.focus_handle(cx), cx);
        self.draft_cursor = self.draft_title.chars().count();
        self.draft_select_all = false;
        self.editor_error = None;
    }

    fn save_task(&mut self, cx: &mut Context<Self>) {
        let title = match task_cli::validate_title(self.title_input.read(cx).as_str().to_string()) {
            Ok(title) => title,
            Err(error) => {
                self.active_field = Field::Title;
                self.select_active_draft();
                self.editor_error = Some(error);
                return;
            }
        };
        let description = match task_cli::validate_description(
            self.description_input.read(cx).as_str().to_string(),
        ) {
            Ok(description) => description,
            Err(error) => {
                self.active_field = Field::Description;
                self.select_active_draft();
                self.editor_error = Some(error);
                return;
            }
        };
        let date = if self.draft_routine || self.draft_date.trim().is_empty() {
            None
        } else {
            match task_input::parse_date(&self.draft_date, Local::now().date_naive()) {
                Ok(date) => Some(date),
                Err(error) => {
                    self.active_field = Field::Date;
                    self.editor_error = Some(error);
                    return;
                }
            }
        };
        let time = match task_input::normalize_time(&self.draft_time) {
            Ok(time) => time,
            Err(error) => {
                self.active_field = Field::Time;
                self.editor_error = Some(error);
                return;
            }
        };
        let duration = match task_input::parse_duration(if self.draft_routine {
            "60"
        } else {
            &self.draft_duration
        })
        .and_then(task_cli::validate_duration)
        {
            Ok(duration) => duration,
            Err(error) => {
                self.active_field = Field::Duration;
                self.editor_error = Some(error);
                return;
            }
        };
        if self.draft_routine {
            let interval = if self.draft_routine_once {
                1
            } else {
                match task_input::parse_duration(&self.draft_routine_interval)
                    .and_then(task_cli::validate_duration)
                {
                    Ok(value) => value,
                    Err(error) => {
                        self.active_field = Field::RoutineInterval;
                        self.editor_error = Some(error);
                        return;
                    }
                }
            };
            let editing_id = self
                .editor
                .and_then(|index| self.tasks.get(index))
                .filter(|task| task.routine.is_some())
                .map(|task| task.id);
            let routine_date = editing_id
                .and_then(|id| self.tasks.iter().find(|task| task.id == id))
                .and_then(|task| task.date)
                .or(date)
                .map(|d| d.to_string());
            let mut replacement = Vec::new();
            let target = if editing_id.is_some() {
                &mut replacement
            } else {
                &mut self.tasks
            };
            let response = task_cli::handle(
                target,
                task_cli::Command::CreateRoutine {
                    title,
                    description,
                    date: routine_date,
                    end: if self.draft_routine_once {
                        time.clone()
                    } else {
                        self.draft_routine_end.clone()
                    },
                    start: time,
                    interval,
                    weekdays: self
                        .draft_routine_days
                        .iter()
                        .enumerate()
                        .filter_map(|(i, enabled)| enabled.then_some(i as u32))
                        .collect(),
                    duration,
                    space: self.draft_space,
                },
            );
            if !response.ok {
                self.editor_error = response.error;
                return;
            }
            if let Some(id) = editing_id {
                let original = self.tasks.iter().find(|task| task.id == id).cloned();
                if let Some(original) = original {
                    let now = Local::now().naive_local();
                    self.tasks.retain(|task| {
                        task.id != id
                            && (task.routine_id != Some(id)
                                || task.done
                                || task.date.is_some_and(|date| {
                                    date < now.date()
                                        || (date == now.date()
                                            && task.time < now.format("%H:%M").to_string())
                                }))
                    });
                    for mut task in replacement {
                        if task.routine.is_some() {
                            task.id = id;
                            task.date = original.date;
                        } else {
                            task.routine_id = Some(id);
                            if self.tasks.iter().any(|existing| {
                                existing.routine_id == Some(id)
                                    && existing.date == task.date
                                    && existing.time == task.time
                            }) {
                                continue;
                            }
                        }
                        self.tasks.push(task);
                    }
                    self.tasks
                        .sort_by(|a, b| a.date.cmp(&b.date).then(a.time.cmp(&b.time)));
                }
            }
            self.completing_tasks.clear();
            self.hovered_task = None;
            self.task_menu_open = None;
            self.persist_tasks();
            self.editor_open = false;
            self.editor = None;
            self.date_picker_open = false;
            self.editor_error = None;
            return;
        }
        let task = Task {
            id: self
                .editor
                .and_then(|index| self.tasks.get(index).map(|task| task.id))
                .unwrap_or_else(uuid::Uuid::new_v4),
            title,
            description,
            date,
            time,
            duration,
            space: self.draft_space,
            done: false,
            routine: None,
            routine_id: self
                .editor
                .and_then(|index| self.tasks.get(index).and_then(|task| task.routine_id)),
        };
        if let Some(index) = self.editor {
            let done = self.tasks[index].done;
            self.tasks[index] = Task { done, ..task };
        } else {
            self.tasks.push(task);
        }
        self.tasks
            .sort_by(|a, b| a.date.cmp(&b.date).then(a.time.cmp(&b.time)));
        self.persist_tasks();
        self.editor_open = false;
        self.date_picker_open = false;
        self.editor = None;
        self.editor_error = None;
    }

    fn persist_tasks(&mut self) {
        if !self.persistence_writable {
            return;
        }
        match persistence::save_tasks(&self.tasks) {
            Ok(()) => self.persistence_error = None,
            Err(error) => {
                self.persistence_error = Some(format!("Falha ao salvar tarefas: {error}"));
            }
        }
    }

    fn move_editor_focus(&mut self, backwards: bool, window: &mut Window, cx: &mut Context<Self>) {
        let mut stops = vec![
            EditorStop::Field(Field::Title),
            EditorStop::Field(Field::Description),
        ];
        if self.draft_routine {
            stops.extend((0..7).map(EditorStop::Day));
            stops.push(EditorStop::Frequency);
            stops.push(EditorStop::Field(Field::Time));
            if !self.draft_routine_once {
                stops.push(EditorStop::Field(Field::RoutineEnd));
                stops.push(EditorStop::Field(Field::RoutineInterval));
            }
        } else {
            stops.extend([
                EditorStop::Field(Field::Date),
                EditorStop::Field(Field::Time),
                EditorStop::Field(Field::Duration),
            ]);
        }
        if self.editor.is_none() {
            stops.push(EditorStop::Routine);
        }
        stops.extend([EditorStop::Space, EditorStop::Cancel, EditorStop::Save]);
        let current = if self.title_input.focus_handle(cx).is_focused(window) {
            Some(EditorStop::Field(Field::Title))
        } else if self.description_input.focus_handle(cx).is_focused(window) {
            Some(EditorStop::Field(Field::Description))
        } else {
            self.editor_tab_stop
                .or(Some(EditorStop::Field(self.active_field)))
        };
        let next =
            match current.and_then(|stop| stops.iter().position(|candidate| *candidate == stop)) {
                Some(index) if backwards => (index + stops.len() - 1) % stops.len(),
                Some(index) => (index + 1) % stops.len(),
                None if backwards => stops.len() - 1,
                None => 0,
            };
        if matches!(
            self.active_field,
            Field::Date
                | Field::Time
                | Field::Duration
                | Field::RoutineEnd
                | Field::RoutineInterval
        ) {
            self.validate_field(self.active_field);
        }
        let stop = stops[next];
        self.editor_tab_stop = Some(stop);
        self.date_picker_open = false;
        if let EditorStop::Field(field) = stop {
            self.active_field = field;
            self.select_active_draft();
            match field {
                Field::Title => window.focus(&self.title_input.focus_handle(cx), cx),
                Field::Description => window.focus(&self.description_input.focus_handle(cx), cx),
                _ => self.focus.focus(window, cx),
            }
        } else {
            self.active_field = Field::Idle;
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    fn activate_editor_control(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if event.is_held || !matches!(event.keystroke.key.as_str(), "enter" | "space" | " ") {
            return false;
        }
        match self.editor_tab_stop {
            Some(EditorStop::Day(day)) => {
                self.draft_routine_days[day] = !self.draft_routine_days[day]
            }
            Some(EditorStop::Frequency) => self.draft_routine_once = !self.draft_routine_once,
            Some(EditorStop::Routine) => self.draft_routine = !self.draft_routine,
            Some(EditorStop::Space) => {
                self.draft_space = if self.draft_space == Space::Work {
                    Space::Personal
                } else {
                    Space::Work
                }
            }
            Some(EditorStop::Save) => {
                self.save_task(cx);
                if self.editor_error.is_some() {
                    self.editor_tab_stop = None;
                    match self.active_field {
                        Field::Title => window.focus(&self.title_input.focus_handle(cx), cx),
                        Field::Description => {
                            window.focus(&self.description_input.focus_handle(cx), cx)
                        }
                        _ => self.focus.focus(window, cx),
                    }
                }
            }
            Some(EditorStop::Cancel) => {
                self.editor_open = false;
                self.editor = None;
                self.editor_error = None;
                self.editor_tab_stop = None;
                self.date_picker_open = false;
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    fn edit_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        if self.filters_open && key == "escape" {
            self.filters_open = false;
            return;
        }
        if (self.task_menu_open.is_some() || self.theme_menu_open.is_some()) && key == "escape" {
            self.close_action_menu(cx);
            return;
        }
        if self.settings_open {
            if key == "escape" {
                self.settings_open = false;
            }
            return;
        }
        if !self.editor_open {
            return;
        }
        if key == "escape" {
            if self.date_picker_open {
                self.date_picker_open = false;
                return;
            }
            self.editor_open = false;
            self.editor = None;
            self.editor_error = None;
            return;
        }
        if self.active_field == Field::Title {
            if key == "enter" {
                self.save_task(cx);
            }
            return;
        }
        if self.active_field == Field::Description {
            if key == "enter" && (modifiers.control || modifiers.platform) {
                self.save_task(cx);
            }
            return;
        }
        if key == "enter" {
            if self.active_field == Field::Description && modifiers.shift {
                let mut chars: Vec<char> = self.draft_description.chars().collect();
                if self.draft_select_all {
                    chars.clear();
                    self.draft_cursor = 0;
                }
                if chars.len() < MAX_TASK_DESCRIPTION_CHARS {
                    let cursor = self.draft_cursor.min(chars.len());
                    chars.insert(cursor, '\n');
                    self.draft_cursor = cursor + 1;
                    self.draft_description = chars.into_iter().collect();
                    self.editor_error = None;
                }
                self.draft_select_all = false;
                return;
            }
            if matches!(
                self.active_field,
                Field::Date
                    | Field::Time
                    | Field::Duration
                    | Field::RoutineEnd
                    | Field::RoutineInterval
            ) {
                if self.validate_field(self.active_field) {
                    self.date_picker_open = false;
                }
            } else {
                self.save_task(cx);
            }
            return;
        }
        if (modifiers.control || modifiers.platform) && key.eq_ignore_ascii_case("a") {
            self.draft_select_all = true;
            self.draft_cursor = self.active_draft().chars().count();
            return;
        }
        if modifiers.control || modifiers.platform {
            if key.eq_ignore_ascii_case("c") {
                if self.draft_select_all {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        self.active_draft().to_string(),
                    ));
                }
                return;
            }
            if key.eq_ignore_ascii_case("v") {
                let Some(pasted) = cx.read_from_clipboard().and_then(|item| item.text()) else {
                    return;
                };
                let field = self.active_field;
                let mut chars: Vec<char> = self.active_draft().chars().collect();
                if self.draft_select_all {
                    chars.clear();
                    self.draft_cursor = 0;
                }
                self.draft_cursor = self.draft_cursor.min(chars.len());
                let inserted: Vec<char> = pasted
                    .chars()
                    .filter(|character| *character != '\r' && *character != '\n')
                    .collect();
                let max_chars = match field {
                    Field::Title => MAX_TASK_TITLE_CHARS,
                    Field::Description => MAX_TASK_DESCRIPTION_CHARS,
                    _ => usize::MAX,
                };
                if chars.len() + inserted.len() > max_chars {
                    return;
                }
                for (offset, character) in inserted.iter().copied().enumerate() {
                    chars.insert(self.draft_cursor + offset, character);
                }
                self.draft_cursor += inserted.len();
                self.draft_select_all = false;
                let value: String = chars.into_iter().collect();
                match field {
                    Field::Date => self.draft_date = value,
                    Field::Time => self.draft_time = value,
                    Field::Duration => self.draft_duration = value,
                    Field::RoutineEnd => self.draft_routine_end = value,
                    Field::RoutineInterval => self.draft_routine_interval = value,
                    _ => return,
                }
                match field {
                    Field::Date => {
                        (self.draft_date, self.draft_cursor) = task_input::format_date_draft(
                            &self.draft_date,
                            self.draft_cursor,
                            Local::now().date_naive(),
                        );
                    }
                    Field::Time => {
                        (self.draft_time, self.draft_cursor) =
                            task_input::format_time_draft(&self.draft_time, self.draft_cursor);
                    }
                    Field::Duration => {
                        (self.draft_duration, self.draft_cursor) =
                            task_input::format_duration_draft(
                                &self.draft_duration,
                                self.draft_cursor,
                            );
                    }
                    _ => {}
                }
                self.editor_error = None;
                return;
            }
        }
        let field = self.active_field;
        let target = match field {
            Field::Title => &mut self.draft_title,
            Field::Description => &mut self.draft_description,
            Field::Date => &mut self.draft_date,
            Field::Time => &mut self.draft_time,
            Field::Duration => &mut self.draft_duration,
            Field::RoutineEnd => &mut self.draft_routine_end,
            Field::RoutineInterval => &mut self.draft_routine_interval,
            Field::Idle => return,
        };
        let mut chars: Vec<char> = target.chars().collect();
        let len = chars.len();
        self.draft_cursor = self.draft_cursor.min(len);
        if key == "left" {
            if self.draft_select_all {
                self.draft_cursor = 0;
            } else {
                self.draft_cursor = self.draft_cursor.saturating_sub(1);
            }
            self.draft_select_all = false;
        } else if key == "right" {
            if self.draft_select_all {
                self.draft_cursor = len;
            } else {
                self.draft_cursor = (self.draft_cursor + 1).min(len);
            }
            self.draft_select_all = false;
        } else if key == "home" {
            self.draft_cursor = 0;
            self.draft_select_all = false;
        } else if key == "end" {
            self.draft_cursor = len;
            self.draft_select_all = false;
        } else if key == "backspace" || key == "delete" {
            if self.draft_select_all {
                chars.clear();
                self.draft_cursor = 0;
            } else if key == "backspace" && self.draft_cursor > 0 {
                let previous = self.draft_cursor - 1;
                if field == Field::Date && chars.get(previous) == Some(&'/') && previous > 0 {
                    self.draft_cursor = previous - 1;
                    chars.remove(self.draft_cursor);
                } else {
                    self.draft_cursor = previous;
                    chars.remove(self.draft_cursor);
                }
            } else if key == "delete" && self.draft_cursor < len {
                if field == Field::Date
                    && chars.get(self.draft_cursor) == Some(&'/')
                    && self.draft_cursor + 1 < len
                {
                    chars.remove(self.draft_cursor + 1);
                } else {
                    chars.remove(self.draft_cursor);
                }
            }
            self.draft_select_all = false;
            *target = chars.into_iter().collect();
        } else if let Some(character) = &event.keystroke.key_char {
            if modifiers.control || modifiers.platform || modifiers.alt {
                return;
            }
            let replacing_selection = self.draft_select_all;
            let inserted: Vec<char> = character.chars().collect();
            let max_chars = match field {
                Field::Title => MAX_TASK_TITLE_CHARS,
                Field::Description => MAX_TASK_DESCRIPTION_CHARS,
                _ => usize::MAX,
            };
            let existing_date_separator = !replacing_selection
                && field == Field::Date
                && inserted.as_slice() == ['/']
                && (chars.get(self.draft_cursor) == Some(&'/')
                    || self.draft_cursor > 0 && chars.get(self.draft_cursor - 1) == Some(&'/'));
            let resulting_len = if replacing_selection { 0 } else { chars.len() };
            if existing_date_separator {
                if chars.get(self.draft_cursor) == Some(&'/') {
                    self.draft_cursor += 1;
                }
            } else if resulting_len + inserted.len() <= max_chars {
                if replacing_selection {
                    chars.clear();
                    self.draft_cursor = 0;
                }
                for (offset, value) in inserted.iter().copied().enumerate() {
                    chars.insert(self.draft_cursor + offset, value);
                }
                self.draft_cursor += inserted.len();
                self.draft_select_all = false;
                *target = chars.into_iter().collect();
            } else {
                return;
            }
        }
        match field {
            Field::Date => {
                (self.draft_date, self.draft_cursor) = task_input::format_date_draft(
                    &self.draft_date,
                    self.draft_cursor,
                    Local::now().date_naive(),
                );
            }
            Field::Time => {
                (self.draft_time, self.draft_cursor) =
                    task_input::format_time_draft(&self.draft_time, self.draft_cursor);
            }
            Field::Duration => {
                (self.draft_duration, self.draft_cursor) =
                    task_input::format_duration_draft(&self.draft_duration, self.draft_cursor);
            }
            _ => {}
        }
        if field == Field::Date && self.date_picker_open {
            if let Ok(date) = task_input::parse_date(&self.draft_date, Local::now().date_naive()) {
                self.date_picker_month = first_of_month(date);
            }
        }
        self.editor_error = None;
    }

    fn active_draft(&self) -> &str {
        match self.active_field {
            Field::Title => &self.draft_title,
            Field::Description => &self.draft_description,
            Field::Date => &self.draft_date,
            Field::Time => &self.draft_time,
            Field::Duration => &self.draft_duration,
            Field::RoutineEnd => &self.draft_routine_end,
            Field::RoutineInterval => &self.draft_routine_interval,
            Field::Idle => "",
        }
    }

    fn select_active_draft(&mut self) {
        self.draft_cursor = self.active_draft().chars().count();
        self.draft_select_all = false;
    }

    fn set_theme_mode(&mut self, mode: preferences::ThemeMode, system_dark: bool) {
        self.theme_draft = None;
        let mut prefs = preferences::Preferences {
            profile_name: self.profile_name.clone(),
            profile_email: self.profile_email.clone(),
            profile_uid: self.profile_uid,
            profile_photo: self.profile_photo.clone(),
            compact_mode: self.compact_mode,
            purple_theme_migrated: self.purple_theme_migrated,
            theme_mode: self.theme_mode,
            dark: self.dark,
            widget_corner: preference_from_widget_position(self.widget_position).into(),
            widget_always_on_top: self.widget_always_on_top,
            custom_themes: self.custom_themes.clone(),
            active_custom_theme: self.active_custom_theme,
            active_theme_snapshot: self.active_theme_snapshot.clone(),
        };
        prefs.set_theme_mode(mode, system_dark);
        if self.theme_mode != mode || self.dark != prefs.dark || self.active_custom_theme.is_some()
        {
            self.theme_mode = mode;
            self.dark = prefs.dark;
            self.active_custom_theme = None;
            self.active_theme_snapshot = None;
            self.persist_preferences();
        }
    }

    fn open_theme_editor(&mut self, theme: Option<themes::CustomTheme>, cx: &mut Context<Self>) {
        let draft = theme.unwrap_or_else(|| themes::CustomTheme {
            id: uuid::Uuid::new_v4(),
            name: "Novo tema".into(),
            base: self.theme_mode,
            colors: Default::default(),
        });
        self.theme_color_selected = themes::ROLES[0].key;
        let color = themes::ROLES[0].value(&draft, self.dark);
        self.theme_hsv = themes::rgb_to_hsv(color, self.theme_hsv);
        self.theme_name_input
            .update(cx, |input, cx| input.emplace(&draft.name, cx));
        self.theme_color_programmatic += 1;
        self.theme_color_input
            .update(cx, |input, cx| input.emplace(&format!("#{color:06X}"), cx));
        self.theme_draft = Some(draft);
        self.theme_error = None;
        cx.notify();
    }

    fn pick_theme_color(&mut self, position: Point<Pixels>, wheel: bool, cx: &mut Context<Self>) {
        let bounds = if wheel {
            self.theme_wheel_bounds.get()
        } else {
            self.theme_brightness_bounds.get()
        };
        if wheel {
            let x = ((position.x - bounds.origin.x) / bounds.size.width) * 2. - 1.;
            let y = ((position.y - bounds.origin.y) / bounds.size.height) * 2. - 1.;
            self.theme_hsv.0 = y.atan2(x).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU;
            self.theme_hsv.1 = (x * x + y * y).sqrt().min(1.);
        } else {
            self.theme_hsv.2 =
                (1. - (position.y - bounds.origin.y) / bounds.size.height).clamp(0., 1.);
        }
        let color = themes::hsv_to_rgb(self.theme_hsv.0, self.theme_hsv.1, self.theme_hsv.2);
        if let Some(draft) = &mut self.theme_draft {
            if let Some(role) = themes::ROLES
                .iter()
                .find(|role| role.key == self.theme_color_selected)
            {
                role.set(draft, color);
            }
        }
        self.theme_color_programmatic += 1;
        self.theme_color_input
            .update(cx, |input, cx| input.emplace(&format!("#{color:06X}"), cx));
        self.theme_error = None;
        cx.notify();
    }

    fn theme_color_picker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let wheel_bounds = self.theme_wheel_bounds.clone();
        let brightness_bounds = self.theme_brightness_bounds.clone();
        let (hue, saturation, value) = self.theme_hsv;
        let wheel = canvas(
            move |bounds, _, _| wheel_bounds.set(bounds),
            move |bounds, _, window, _| {
                let step = 4.;
                let cells = 42;
                for row in 0..cells {
                    for column in 0..cells {
                        let x = (column as f32 + 0.5) * step / 84. - 1.;
                        let y = (row as f32 + 0.5) * step / 84. - 1.;
                        let radius = (x * x + y * y).sqrt();
                        if radius > 1. {
                            continue;
                        }
                        let h =
                            y.atan2(x).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU;
                        let color = themes::hsv_to_rgb(h, radius, 1.);
                        window.paint_quad(
                            PaintQuad::new(Bounds::new(
                                bounds.origin
                                    + point(px(column as f32 * step), px(row as f32 * step)),
                                size(px(step + 0.2), px(step + 0.2)),
                            ))
                            .background(gpui::rgb(color)),
                        );
                    }
                }
                let angle = hue * std::f32::consts::TAU;
                let center = bounds.origin
                    + point(
                        px(84. + angle.cos() * saturation * 84.),
                        px(84. + angle.sin() * saturation * 84.),
                    );
                window.paint_quad(
                    PaintQuad::new(Bounds::centered_at(center, size(px(12.), px(12.))))
                        .background(gpui::rgb(themes::hsv_to_rgb(hue, saturation, value)))
                        .corner_radii(px(6.))
                        .border_widths(px(2.))
                        .border_color(gpui::rgb(0xFFFFFF)),
                );
            },
        )
        .size_full();
        let brightness = canvas(
            move |bounds, _, _| brightness_bounds.set(bounds),
            move |bounds, _, window, _| {
                for row in 0..42 {
                    let level = 1. - row as f32 / 41.;
                    window.paint_quad(
                        PaintQuad::new(Bounds::new(
                            bounds.origin + point(px(0.), px(row as f32 * 4.)),
                            size(bounds.size.width, px(4.2)),
                        ))
                        .background(gpui::rgb(themes::hsv_to_rgb(hue, saturation, level))),
                    );
                }
                window.paint_quad(
                    PaintQuad::new(Bounds::new(
                        bounds.origin + point(px(0.), px((1. - value) * 164.)),
                        size(bounds.size.width, px(4.)),
                    ))
                    .background(gpui::rgb(0xFFFFFF)),
                );
            },
        )
        .size_full();
        let wheel_release = cx.entity().downgrade();
        let brightness_release = wheel_release.clone();
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .h(px(174.))
            .child(
                div()
                    .id("theme-wheel")
                    .size(px(168.))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, _, cx| {
                            this.theme_drag_wheel = Some(true);
                            this.pick_theme_color(event.position, true, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                        if event.dragging() && this.theme_drag_wheel == Some(true) {
                            this.pick_theme_color(event.position, true, cx);
                        }
                    }))
                    .on_mouse_up_all(move |event: &MouseUpEvent, phase, _, _, cx| {
                        if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                            let _ =
                                wheel_release.update(cx, |this, _| this.theme_drag_wheel = None);
                        }
                    })
                    .child(wheel),
            )
            .child(
                div()
                    .id("theme-brightness")
                    .w(px(20.))
                    .h(px(168.))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, _, cx| {
                            this.theme_drag_wheel = Some(false);
                            this.pick_theme_color(event.position, false, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                        if event.dragging() && this.theme_drag_wheel == Some(false) {
                            this.pick_theme_color(event.position, false, cx);
                        }
                    }))
                    .on_mouse_up_all(move |event: &MouseUpEvent, phase, _, _, cx| {
                        if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                            let _ = brightness_release
                                .update(cx, |this, _| this.theme_drag_wheel = None);
                        }
                    })
                    .child(brightness),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(0xA5ABB4))
                    .child("Brilho"),
            )
    }

    fn save_custom_theme(&mut self, apply: bool, cx: &mut Context<Self>) {
        if !self.preferences_writable {
            self.theme_error =
                Some("Não foi possível salvar as preferências neste dispositivo.".into());
            cx.notify();
            return;
        }
        let name = self.theme_name_input.read(cx).as_str().trim().to_string();
        let value = self
            .theme_color_input
            .read(cx)
            .as_str()
            .trim()
            .trim_start_matches('#');
        if name.is_empty() {
            self.theme_error = Some("Informe um nome para o tema.".into());
            cx.notify();
            return;
        }
        if value.len() != 6 || u32::from_str_radix(value, 16).is_err() {
            self.theme_error = Some("Informe uma cor hexadecimal válida, como #AABBCC.".into());
            cx.notify();
            return;
        }
        if let Some(mut theme) = self.theme_draft.take() {
            let previous_themes = self.custom_themes.clone();
            let previous_active = self.active_custom_theme;
            let previous_snapshot = self.active_theme_snapshot.clone();
            let previous_mode = self.theme_mode;
            theme.name = name;
            let draft = theme.clone();
            if apply {
                self.theme_mode = theme.base;
                self.active_custom_theme = Some(theme.id);
                self.active_theme_snapshot = None;
            } else if self.active_custom_theme == Some(theme.id) {
                self.active_theme_snapshot = self.active_theme_snapshot.clone().or_else(|| {
                    self.custom_themes
                        .iter()
                        .find(|item| item.id == theme.id)
                        .cloned()
                });
            }
            if let Some(existing) = self
                .custom_themes
                .iter_mut()
                .find(|item| item.id == theme.id)
            {
                *existing = theme;
            } else {
                self.custom_themes.push(theme);
            }
            self.theme_error = None;
            self.persist_preferences();
            if let Some(error) = self.preferences_error.clone() {
                self.custom_themes = previous_themes;
                self.active_custom_theme = previous_active;
                self.active_theme_snapshot = previous_snapshot;
                self.theme_mode = previous_mode;
                self.theme_draft = Some(draft);
                self.theme_error = Some(error);
            }
        }
        cx.notify();
    }
    fn add(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.task_menu_open = None;
        self.task_menu_position = None;
        self.open_editor(None, window, cx);
        cx.notify();
    }
    fn save(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.save_task(cx);
        if self.editor_error.is_some() {
            match self.active_field {
                Field::Title => window.focus(&self.title_input.focus_handle(cx), cx),
                Field::Description => window.focus(&self.description_input.focus_handle(cx), cx),
                _ => self.focus.focus(window, cx),
            }
        }
        cx.notify();
    }
    fn cancel(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.editor_open = false;
        self.date_picker_open = false;
        self.editor = None;
        self.editor_error = None;
        cx.notify();
    }
    fn toggle_settings(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_settings_state(window, cx);
    }

    fn toggle_settings_state(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            self.close_settings(window, cx);
        } else {
            self.open_settings(window, cx);
        }
    }

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            return;
        }
        self.task_menu_open = None;
        self.task_menu_position = None;
        let planner = cx.entity();
        let overlay = cx.new(|cx| SettingsOverlay::new(planner, cx));
        let overlay_focus = overlay.read(cx).focus.clone();
        overlay_focus.focus(window, cx);
        self.settings_overlay = Some(overlay);
        self.settings_open = true;
        cx.notify();
    }

    fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_open = false;
        self.settings_overlay = None;
        self.focus.focus(window, cx);
        cx.notify();
    }
    fn toggle_filters(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.filters_open = !self.filters_open;
        cx.notify();
    }
    fn set_status_filter(
        &mut self,
        filter: TaskStatusFilter,
        _: &ClickEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_status_filter(filter);
        cx.notify();
    }

    fn apply_status_filter(&mut self, filter: TaskStatusFilter) {
        self.task_status_filter = filter;
        self.reset_task_page();
        self.filters_open = false;
        self.task_menu_open = None;
        self.task_menu_position = None;
        self.hovered_task = None;
    }
    fn set_space_filter(
        &mut self,
        filter: TaskSpaceFilter,
        _: &ClickEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_space_filter(filter);
        cx.notify();
    }

    fn apply_space_filter(&mut self, filter: TaskSpaceFilter) {
        self.task_space_filter = filter;
        self.reset_task_page();
        self.filters_open = false;
        self.task_menu_open = None;
        self.task_menu_position = None;
        self.hovered_task = None;
    }
    fn reset_task_page(&mut self) {
        self.task_page = 0;
        self.agenda_scroll_target = None;
        self.agenda_scroll.set_offset(point(px(0.), px(0.)));
    }

    fn select_agenda_date(&mut self, date: NaiveDate, cx: &mut Context<Self>) {
        self.agenda_selected_date = date;
        self.agenda_calendar_month = first_of_month(date);
        self.agenda_calendar_open = false;
        self.agenda_previous_month = None;
        self.filters_open = false;
        self.task_menu_open = None;
        self.task_menu_position = None;
        self.hovered_task = None;
        self.reset_task_page();
        cx.notify();
    }

    fn change_agenda_month(&mut self, offset: i32, cx: &mut Context<Self>) {
        self.agenda_previous_month = Some(self.agenda_calendar_month);
        self.agenda_calendar_month = shift_month(self.agenda_calendar_month, offset);
        self.agenda_month_motion = offset.signum();
        self.agenda_month_revision = self.agenda_month_revision.wrapping_add(1);
        let revision = self.agenda_month_revision;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(StdDuration::from_millis(660))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.agenda_month_revision == revision {
                    this.agenda_previous_month = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn agenda_calendar_grid(
        &self,
        month: NaiveDate,
        today: NaiveDate,
        compact: bool,
        window_height: Pixels,
        panel: Rgba,
        raised: Rgba,
        hover: Rgba,
        border: Rgba,
        strong: Rgba,
        fg: Rgba,
        muted: Rgba,
        accent: Rgba,
        accent_text: Rgba,
        interactive: bool,
        omit_first_week: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let first = month - Duration::days(month.weekday().num_days_from_monday() as i64);
        let (week_count, day_height) = agenda_calendar_metrics(month, compact, window_height);
        let mut counts = HashMap::<NaiveDate, usize>::new();
        for task in &self.tasks {
            if !task.done && task.routine.is_none() && task.routine_id.is_none() {
                if let Some(date) = task.date {
                    *counts.entry(date).or_default() += 1;
                }
            }
        }
        let selected = self.agenda_selected_date;
        let cells = (0..week_count * 7)
            .map(|index| {
                let date = first + Duration::days(index as i64);
                let count = counts.get(&date).copied().unwrap_or(0);
                let in_month = date.month() == month.month() && date.year() == month.year();
                let is_selected = date == selected;
                let foreground = if is_selected {
                    accent_text
                } else if in_month {
                    fg
                } else {
                    muted
                };
                div().flex_1().min_w(px(0.)).p(px(3.)).child(
                    div()
                        .id(SharedString::from(format!("agenda-calendar-day-{date}")))
                        .w_full()
                        .h(px(day_height))
                        .p(px(if day_height < 36. {
                            2.
                        } else if compact || day_height < 50. {
                            6.
                        } else {
                            10.
                        }))
                        .rounded(px(9.))
                        .border_1()
                        .border_color(if date == today { strong } else { border })
                        .bg(if is_selected {
                            accent
                        } else if in_month {
                            raised
                        } else {
                            panel
                        })
                        .opacity(if in_month || is_selected { 1. } else { 0.55 })
                        .text_color(foreground)
                        .when(interactive, |element| {
                            element
                                .tab_index(0)
                                .cursor_pointer()
                                .hover(move |style| {
                                    style.bg(if is_selected { accent } else { hover })
                                })
                                .focus(move |style| style.border_color(strong))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.select_agenda_date(date, cx)
                                }))
                                .on_key_down(cx.listener(
                                    move |this, event: &KeyDownEvent, _, cx| {
                                        if !event.is_held
                                            && matches!(
                                                event.keystroke.key.as_str(),
                                                "enter" | "space" | " "
                                            )
                                        {
                                            this.select_agenda_date(date, cx);
                                            cx.stop_propagation();
                                        }
                                    },
                                ))
                        })
                        .flex()
                        .flex_col()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(if day_height < 36. { 11. } else { 14. }))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(if in_month {
                                            date.day().to_string()
                                        } else {
                                            format!("{:02}/{:02}", date.day(), date.month())
                                        }),
                                )
                                .children((count > 0).then(|| {
                                    let diameter = px((count.to_string().len() as f32 * 7. + 10.)
                                        .max(if day_height < 36. { 16. } else { 20. }));
                                    div()
                                        .size(diameter)
                                        .rounded_full()
                                        .bg(gpui::rgb(0xD84A4A))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_color(gpui::rgb(0xFFFFFF))
                                        .text_size(px(11.))
                                        .font_weight(FontWeight::BOLD)
                                        .child(count.to_string())
                                })),
                        )
                        .children(
                            (date == today && day_height >= 42.)
                                .then(|| div().text_size(px(10.)).child("HOJE")),
                        ),
                )
            })
            .collect::<Vec<_>>();
        let mut cells = cells.into_iter();
        let weeks = (0..week_count)
            .map(|index| {
                let days = cells.by_ref().take(7).collect::<Vec<_>>();
                if omit_first_week && index == 0 {
                    div().w_full().h(px(day_height + 6.))
                } else {
                    div().w_full().flex().children(days)
                }
            })
            .collect::<Vec<_>>();
        let grid = div().relative().w_full().flex().flex_col().children(weeks);
        grid.into_any_element()
    }

    fn agenda_calendar_page(
        &self,
        today: NaiveDate,
        compact: bool,
        window_height: Pixels,
        panel: Rgba,
        raised: Rgba,
        hover: Rgba,
        border: Rgba,
        strong: Rgba,
        fg: Rgba,
        muted: Rgba,
        accent: Rgba,
        accent_text: Rgba,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + 'static {
        let month = self.agenda_calendar_month;
        let direction = self.agenda_month_motion as f32;
        let shared_week = self.agenda_previous_month.is_some_and(|previous| {
            let previous_first =
                previous - Duration::days(previous.weekday().num_days_from_monday() as i64);
            let current_first =
                month - Duration::days(month.weekday().num_days_from_monday() as i64);
            let (previous_weeks, _) = agenda_calendar_metrics(previous, compact, window_height);
            let (current_weeks, _) = agenda_calendar_metrics(month, compact, window_height);
            if direction > 0. {
                previous_first + Duration::weeks((previous_weeks - 1) as i64) == current_first
            } else {
                current_first + Duration::weeks((current_weeks - 1) as i64) == previous_first
            }
        });
        let current_grid = self.agenda_calendar_grid(
            month,
            today,
            compact,
            window_height,
            panel,
            raised,
            hover,
            border,
            strong,
            fg,
            muted,
            accent,
            accent_text,
            true,
            shared_week && direction > 0.,
            cx,
        );
        let previous_grid = self.agenda_previous_month.map(|previous| {
            self.agenda_calendar_grid(
                previous,
                today,
                compact,
                window_height,
                panel,
                raised,
                hover,
                border,
                strong,
                fg,
                muted,
                accent,
                accent_text,
                false,
                shared_week && direction < 0.,
                cx,
            )
        });
        let revision = self.agenda_month_revision;
        let grid = if let Some(previous_grid) = previous_grid {
            let previous_month = self.agenda_previous_month.unwrap_or(month);
            let (previous_weeks, previous_day_height) =
                agenda_calendar_metrics(previous_month, compact, window_height);
            let (current_weeks, current_day_height) =
                agenda_calendar_metrics(month, compact, window_height);
            let previous_height = previous_weeks as f32 * (previous_day_height + 6.);
            let current_height = current_weeks as f32 * (current_day_height + 6.);
            let travel = if direction > 0. {
                (previous_weeks - usize::from(shared_week)) as f32 * (previous_day_height + 6.)
            } else {
                (current_weeks - usize::from(shared_week)) as f32 * (current_day_height + 6.)
            };
            let outgoing = div()
                .id("agenda-previous-month")
                .absolute()
                .top(px(0.))
                .left(px(0.))
                .w_full()
                .child(previous_grid)
                .with_animation(
                    SharedString::from(format!("agenda-month-out-{revision}")),
                    Animation::new(StdDuration::from_millis(620)).with_easing(ease_in_out),
                    move |element, progress| element.top(px(-direction * travel * progress)),
                );
            let incoming = div()
                .id("agenda-current-month")
                .relative()
                .w_full()
                .child(current_grid)
                .with_animation(
                    SharedString::from(format!("agenda-month-in-{revision}")),
                    Animation::new(StdDuration::from_millis(620)).with_easing(ease_in_out),
                    move |element, progress| element.top(px(direction * travel * (1. - progress))),
                );
            div()
                .relative()
                .w_full()
                .overflow_hidden()
                .child(outgoing)
                .child(incoming)
                .with_animation(
                    SharedString::from(format!("agenda-month-height-{revision}")),
                    Animation::new(StdDuration::from_millis(620)).with_easing(ease_in_out),
                    move |element, progress| {
                        element.h(px(
                            previous_height + (current_height - previous_height) * progress
                        ))
                    },
                )
                .into_any_element()
        } else {
            current_grid
        };
        let month_text = |date: NaiveDate| {
            div()
                .w_full()
                .h(px(36.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(16.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(format!("{} {}", month_pt(date), date.year()))
        };
        let month_heading = if let Some(previous) = self.agenda_previous_month {
            let old = div()
                .absolute()
                .top(px(0.))
                .left(px(0.))
                .w_full()
                .child(month_text(previous))
                .with_animation(
                    SharedString::from(format!("agenda-heading-out-{revision}")),
                    Animation::new(StdDuration::from_millis(620)).with_easing(ease_in_out),
                    move |element, progress| element.top(px(-direction * 36. * progress)),
                );
            let new = div()
                .relative()
                .w_full()
                .child(month_text(month))
                .with_animation(
                    SharedString::from(format!("agenda-heading-in-{revision}")),
                    Animation::new(StdDuration::from_millis(620)).with_easing(ease_in_out),
                    move |element, progress| element.top(px(direction * 36. * (1. - progress))),
                );
            div()
                .relative()
                .w(px(160.))
                .h(px(36.))
                .overflow_hidden()
                .child(old)
                .child(new)
                .into_any_element()
        } else {
            div()
                .w(px(160.))
                .child(month_text(month))
                .into_any_element()
        };
        let month_button =
            |id: &'static str, icon: icons::Icon, offset: i32, cx: &mut Context<Self>| {
                div()
                    .id(id)
                    .tab_index(0)
                    .cursor_pointer()
                    .size(px(36.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border)
                    .bg(raised)
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(move |style| style.bg(hover))
                    .focus(move |style| style.border_color(strong))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.change_agenda_month(offset, cx);
                    }))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                        if !event.is_held
                            && matches!(event.keystroke.key.as_str(), "enter" | "space" | " ")
                        {
                            this.change_agenda_month(offset, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .child(icons::icon(icon, px(16.)).text_color(fg))
            };
        div()
            .flex_1()
            .min_h(px(0.))
            .px(px(if compact { 16. } else { 32. }))
            .pt(px(if compact { 10. } else { 22. }))
            .pb(px(if compact { 12. } else { 24. }))
            .flex()
            .flex_col()
            .gap(px(if compact { 9. } else { 16. }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(26.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Calendário"),
                    )
                    .child(
                        div()
                            .id("agenda-calendar-back")
                            .cursor_pointer()
                            .px(px(14.))
                            .py(px(9.))
                            .rounded(px(8.))
                            .bg(raised)
                            .hover(move |style| style.bg(hover))
                            .text_size(px(13.))
                            .text_color(fg)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.agenda_calendar_open = false;
                                cx.notify();
                            }))
                            .child("Voltar às tarefas"),
                    ),
            )
            .child(
                div()
                    .id("agenda-calendar-scroll")
                    .w_full()
                    .flex_1()
                    .min_h(px(0.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(1050.))
                            .p(px(if compact { 12. } else { 20. }))
                            .rounded(px(12.))
                            .border_1()
                            .border_color(border)
                            .bg(panel)
                            .flex()
                            .flex_col()
                            .gap(px(12.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(month_button(
                                        "agenda-month-previous",
                                        icons::Icon::ChevronLeft,
                                        -1,
                                        cx,
                                    ))
                                    .child(month_heading)
                                    .child(month_button(
                                        "agenda-month-next",
                                        icons::Icon::ChevronRight,
                                        1,
                                        cx,
                                    ))
                                    .child(div().flex_1())
                                    .child(
                                        div()
                                            .id("agenda-calendar-today")
                                            .cursor_pointer()
                                            .px(px(12.))
                                            .py(px(8.))
                                            .rounded(px(8.))
                                            .bg(raised)
                                            .text_size(px(12.))
                                            .text_color(fg)
                                            .hover(move |style| style.bg(hover))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.select_agenda_date(today, cx)
                                            }))
                                            .child("Hoje"),
                                    ),
                            )
                            .child(div().flex().children(
                                ["Seg", "Ter", "Qua", "Qui", "Sex", "Sáb", "Dom"].map(|day| {
                                    div()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .text_align(TextAlign::Center)
                                        .text_size(px(11.))
                                        .text_color(muted)
                                        .child(day)
                                }),
                            ))
                            .child(grid),
                    ),
            )
    }
    fn toggle_space(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.draft_space = if self.draft_space == Space::Work {
            Space::Personal
        } else {
            Space::Work
        };
        cx.notify();
    }
    fn set_widget_position(&mut self, position: WidgetPosition, cx: &mut Context<Self>) {
        if self.widget_position != position {
            self.widget_position = position;
            self.persist_preferences();
            cx.notify();
        }
    }
    fn set_startup(&mut self, enabled: bool, cx: &mut Context<Self>) {
        #[cfg(windows)]
        {
            let result = if enabled {
                startup::register()
            } else {
                startup::unregister()
            };
            match result {
                Ok(()) => match startup::is_registered() {
                    Ok(enabled) => {
                        self.startup_enabled = enabled;
                        self.startup_error = None;
                    }
                    Err(error) => self.startup_error = Some(error.to_string()),
                },
                Err(error) => self.startup_error = Some(error.to_string()),
            }
        }
        cx.notify();
    }
    fn set_widget_always_on_top(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.widget_always_on_top = enabled;
        #[cfg(windows)]
        if self.widget_hwnd != 0 {
            set_native_window_topmost(
                self.widget_hwnd as *mut std::ffi::c_void,
                self.widget_always_on_top,
            );
        }
        self.persist_preferences();
        cx.notify();
    }
    fn field(&mut self, field: Field, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.validate_field(self.active_field) {
            return;
        }
        self.editor_tab_stop = None;
        self.active_field = field;
        self.date_picker_open = false;
        if field == Field::Description {
            self.draft_cursor = self.draft_description.chars().count();
            self.draft_select_all = false;
        } else {
            self.select_active_draft();
        }
        if !matches!(field, Field::Title | Field::Description) {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    fn open_date_picker(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_field != Field::Date && !self.validate_field(self.active_field) {
            return;
        }
        self.editor_tab_stop = None;
        self.active_field = Field::Date;
        let today = Local::now().date_naive();
        self.date_picker_month = task_input::parse_date(&self.draft_date, today)
            .map(first_of_month)
            .unwrap_or_else(|_| first_of_month(today));
        self.calendar_cursor = task_input::parse_date(&self.draft_date, today).unwrap_or(today);
        self.date_picker_open = true;
        self.select_active_draft();
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn select_calendar_date(
        &mut self,
        date: NaiveDate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.draft_date = date.format("%d/%m/%Y").to_string();
        self.date_picker_month = first_of_month(date);
        self.date_picker_open = false;
        self.active_field = Field::Date;
        self.draft_cursor = self.draft_date.chars().count();
        self.draft_select_all = false;
        self.editor_error = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn move_calendar_cursor(&mut self, days: i64, cx: &mut Context<Self>) {
        self.calendar_cursor += Duration::days(days);
        self.date_picker_month = first_of_month(self.calendar_cursor);
        cx.notify();
    }

    fn toggle_done(
        &mut self,
        index: usize,
        _: &ClickEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.agenda_dragged {
            return;
        }
        self.task_menu_open = None;
        self.task_menu_position = None;
        self.toggle_task_done(index, self.task_status_filter == TaskStatusFilter::Open, cx);
    }

    fn toggle_task_done(&mut self, index: usize, animate_exit: bool, cx: &mut Context<Self>) {
        if self.completing_tasks.remove(&index).is_some() {
            if let Some(task) = self.tasks.get_mut(index) {
                task.done = false;
                self.persist_tasks();
            }
            cx.notify();
            return;
        }

        let Some(task) = self.tasks.get_mut(index) else {
            return;
        };
        if task.done {
            task.done = false;
            self.persist_tasks();
            cx.notify();
            return;
        }

        task.done = true;
        self.persist_tasks();
        let completion_id = self.next_completion_id;
        self.next_completion_id = self.next_completion_id.wrapping_add(1);
        self.completing_tasks.insert(
            index,
            CompletionAnimation {
                id: completion_id,
                phase: CompletionPhase::Checking,
                remove_after: animate_exit,
            },
        );
        self.schedule_completion_animation(index, completion_id, cx);
        cx.notify();
    }

    fn schedule_completion_animation(
        &self,
        index: usize,
        completion_id: u64,
        cx: &mut Context<Self>,
    ) {
        let check_delay = if self
            .completing_tasks
            .get(&index)
            .is_some_and(|animation| animation.remove_after)
        {
            700
        } else {
            550
        };
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(StdDuration::from_millis(check_delay))
                .await;
            let mut start_exit = false;
            let _ = this.update(cx, |planner, cx| {
                let Some(animation) = planner.completing_tasks.get_mut(&index) else {
                    return;
                };
                if animation.id != completion_id || animation.phase != CompletionPhase::Checking {
                    return;
                }
                if animation.remove_after {
                    animation.phase = CompletionPhase::Exiting;
                    start_exit = true;
                } else {
                    planner.completing_tasks.remove(&index);
                }
                cx.notify();
            });

            if start_exit {
                cx.background_executor()
                    .timer(StdDuration::from_millis(220))
                    .await;
                let _ = this.update(cx, |planner, cx| {
                    if planner
                        .completing_tasks
                        .get(&index)
                        .is_some_and(|animation| {
                            animation.id == completion_id
                                && animation.phase == CompletionPhase::Exiting
                        })
                    {
                        planner.completing_tasks.remove(&index);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }
    fn remove_task(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.editor {
            self.remove_task_at(index);
        }
        self.editor_open = false;
        self.editor = None;
        self.editor_error = None;
        self.task_menu_open = None;
        self.task_menu_position = None;
        cx.notify();
    }
    fn edit_task(
        &mut self,
        index: usize,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.task_menu_open = None;
        self.task_menu_position = None;
        self.open_editor(Some(index), window, cx);
        cx.notify();
    }

    fn toggle_task_menu(
        &mut self,
        index: usize,
        button_origin: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.agenda_dragged {
            return;
        }
        if self.task_menu_open == Some(index) {
            self.close_action_menu(cx);
        } else {
            self.filters_open = false;
            self.task_menu_open = Some(index);
            self.task_menu_position = Some(button_origin);
            self.theme_menu_open = None;
            self.action_menu_closing = false;
            self.action_menu_revision = self.action_menu_revision.wrapping_add(1);
        }
        cx.notify();
    }

    fn close_action_menu(&mut self, cx: &mut Context<Self>) {
        if self.action_menu_closing {
            return;
        }
        self.action_menu_closing = true;
        self.action_menu_revision = self.action_menu_revision.wrapping_add(1);
        let revision = self.action_menu_revision;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(StdDuration::from_millis(220))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.action_menu_closing && this.action_menu_revision == revision {
                    this.task_menu_open = None;
                    this.task_menu_position = None;
                    this.theme_menu_open = None;
                    this.theme_menu_position = None;
                    this.action_menu_closing = false;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn delete_task_from_menu(
        &mut self,
        index: usize,
        _: &ClickEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(task) = self.tasks.get(index).filter(|task| task.routine.is_some()) {
            let id = task.id;
            let response =
                task_cli::handle(&mut self.tasks, task_cli::Command::DeleteRoutine { id });
            if response.ok {
                self.completing_tasks.clear();
                self.hovered_task = None;
                self.persist_tasks();
            } else {
                self.persistence_error = response.error;
            }
        } else {
            self.remove_task_at(index);
        }
        self.task_menu_open = None;
        self.task_menu_position = None;
        cx.notify();
    }

    fn remove_task_at(&mut self, index: usize) {
        if index >= self.tasks.len() {
            return;
        }
        self.tasks.remove(index);
        self.completing_tasks = self
            .completing_tasks
            .drain()
            .filter_map(|(task_index, animation)| match task_index.cmp(&index) {
                std::cmp::Ordering::Less => Some((task_index, animation)),
                std::cmp::Ordering::Equal => None,
                std::cmp::Ordering::Greater => Some((task_index - 1, animation)),
            })
            .collect();
        self.persist_tasks();
    }
}

impl Focusable for Planner {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Planner {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active_theme = self
            .theme_draft
            .as_ref()
            .or(self.active_theme_snapshot.as_ref())
            .or_else(|| {
                self.active_custom_theme
                    .and_then(|id| self.custom_themes.iter().find(|theme| theme.id == id))
            });
        themes::activate(active_theme);
        let system_dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let effective_mode = self
            .theme_draft
            .as_ref()
            .map(|theme| theme.base)
            .unwrap_or(self.theme_mode);
        self.dark = effective_mode.resolve_dark(system_dark);
        let dark = self.dark;
        let compact = self.compact_mode;
        let purple = effective_mode == preferences::ThemeMode::MidnightPurple;
        let width = window.bounds().size.width.to_f64() as f32;
        let drawer = width < 760.;
        let today = Local::now().date_naive();
        let now = Local::now().format("%H:%M").to_string();
        let bg = if purple {
            rgb(0x100D1A)
        } else if dark {
            rgb(0x101214)
        } else {
            rgb(0xF5F6F7)
        };
        let panel = if purple {
            rgb(0x1C172B)
        } else if dark {
            rgb(0x1B1E22)
        } else {
            rgb(0xFFFFFF)
        };
        let raised = if purple {
            rgb(0x29213D)
        } else if dark {
            rgb(0x24282D)
        } else {
            rgb(0xF0F1F3)
        };
        let hover = if purple {
            rgb(0x382D51)
        } else if dark {
            rgb(0x2E3339)
        } else {
            rgb(0xE7E9EC)
        };
        let border = if purple {
            rgb(0x473A60)
        } else if dark {
            rgb(0x383D44)
        } else {
            rgb(0xD9DDE2)
        };
        let strong = if purple {
            rgb(0x786298)
        } else if dark {
            rgb(0x545B65)
        } else {
            rgb(0xC8CDD4)
        };
        let fg = if purple {
            rgb(0xF0EBFA)
        } else if dark {
            rgb(0xECEEF1)
        } else {
            rgb(0x22252A)
        };
        let muted = if purple {
            rgb(0xB5AAC8)
        } else if dark {
            rgb(0xA5ABB4)
        } else {
            rgb(0x666D77)
        };
        let disabled = if purple {
            rgb(0x887C9B)
        } else if dark {
            rgb(0x747B84)
        } else {
            rgb(0x858B94)
        };
        let cta = if purple {
            rgb(0xD5C3F4)
        } else if dark {
            rgb(0xE3E6EA)
        } else {
            rgb(0xE2E5E9)
        };
        let cta_text = if dark { rgb(0x17191C) } else { rgb(0x23262B) };
        let cta_hover = if purple {
            rgb(0xE6D8FF)
        } else if dark {
            rgb(0xF2F3F5)
        } else {
            rgb(0xD6DBE1)
        };
        let cta_pressed = if purple {
            rgb(0xBEA7E5)
        } else if dark {
            rgb(0xD6DBE1)
        } else {
            rgb(0xC8CDD4)
        };
        let accent = cta;
        let space_color = |_space: Space| strong;
        let page_title = "Tarefas";
        let current_minutes = now
            .get(0..2)
            .and_then(|h| h.parse::<u32>().ok())
            .unwrap_or(0)
            * 60
            + now
                .get(3..5)
                .and_then(|m| m.parse::<u32>().ok())
                .unwrap_or(0);
        let mut upcoming: Vec<(usize, Task)> = self
            .tasks
            .iter()
            .enumerate()
            .filter(|(index, task)| {
                if task.routine.is_some() {
                    return false;
                }
                let status_matches = match self.task_status_filter {
                    TaskStatusFilter::All => true,
                    TaskStatusFilter::Open => {
                        !task.done || self.completing_tasks.contains_key(index)
                    }
                    TaskStatusFilter::Done => task.done,
                };
                let space_matches = match self.task_space_filter {
                    TaskSpaceFilter::All => true,
                    TaskSpaceFilter::Work => task.space == Space::Work,
                    TaskSpaceFilter::Personal => task.space == Space::Personal,
                };
                let date_matches = task.date == Some(self.agenda_selected_date);
                status_matches && space_matches && date_matches
            })
            .map(|(i, task)| (i, task.clone()))
            .collect();
        upcoming.sort_by(|a, b| {
            task_group_rank(&a.1, today, self.completing_tasks.contains_key(&a.0))
                .cmp(&task_group_rank(
                    &b.1,
                    today,
                    self.completing_tasks.contains_key(&b.0),
                ))
                .then(a.1.date.cmp(&b.1.date))
                .then(a.1.time.cmp(&b.1.time))
        });
        let task_pages = upcoming.len().div_ceil(PAGE_SIZE).max(1);
        if self.task_page >= task_pages {
            self.task_page = task_pages - 1;
            self.agenda_scroll_target = None;
            self.agenda_scroll.set_offset(point(px(0.), px(0.)));
        }
        let task_page = self.task_page;
        let task_page_start = task_page * PAGE_SIZE;
        let next_index = upcoming.iter().position(|(_, task)| {
            !task.done
                && task.date.is_some_and(|date| {
                    date > today || (date == today && time_minutes(&task.time) >= current_minutes)
                })
        });
        let rows = upcoming
            .iter()
            .enumerate()
            .skip(task_page_start)
            .take(PAGE_SIZE)
            .flat_map(|(position, (index, task))| {
                let idx = *index;
                let completion = self.completing_tasks.get(&idx).copied();
                let checking = completion
                    .is_some_and(|animation| animation.phase == CompletionPhase::Checking);
                let exiting =
                    completion.is_some_and(|animation| animation.phase == CompletionPhase::Exiting);
                let is_next = next_index == Some(position);
                let starts = time_minutes(&task.time);
                let is_now = !task.done
                    && task.date == Some(today)
                    && starts <= current_minutes
                    && current_minutes < starts + u32::from(task.duration);
                let title_color = if task.done { disabled } else { fg };
                let task_hovered = self.hovered_task == Some(idx);
                let card_background = if is_next {
                    if purple {
                        rgb(0x302344)
                    } else if dark {
                        rgb(0x26302A)
                    } else {
                        rgb(0xEDF4EF)
                    }
                } else {
                    panel
                };
                let card_hover_background = hover;
                let next_border = if purple {
                    rgb(0x786098)
                } else if dark {
                    rgb(0x50695A)
                } else {
                    rgb(0xB9CCBF)
                };
                let next_accent = if purple {
                    rgb(0xD2B8F2)
                } else if dark {
                    rgb(0x9DD1AF)
                } else {
                    rgb(0x39734C)
                };
                let category = if task.space == Space::Personal {
                    "PESSOAL"
                } else {
                    "TRABALHO"
                };
                let status = if task.done {
                    ""
                } else if is_now {
                    "AGORA"
                } else if is_next {
                    "A SEGUIR"
                } else {
                    ""
                };
                let group_name = task_group_name(task, today, completion.is_some());
                let new_group = position == task_page_start
                    || task_group_name(
                        &upcoming[position - 1].1,
                        today,
                        self.completing_tasks
                            .contains_key(&upcoming[position - 1].0),
                    ) != group_name;
                let hover_planner = cx.entity();
                let menu_button_origin = Rc::new(Cell::new(point(px(0.), px(0.))));
                let menu_button_layout = menu_button_origin.clone();
                let row_height = if compact {
                    (f32::from(task.duration.min(240)) * 0.65).max(60.)
                        + if task.description.is_empty() { 0. } else { 20. }
                } else {
                    (f32::from(task.duration.min(240)) * 1.25).max(60.)
                        + if task.description.is_empty() { 0. } else { 34. }
                };
                let stop_hover_updates = exiting;
                let row = div()
                    .id(SharedString::from(format!("task-row-{idx}")))
                    .h(px(row_height))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, event, window, cx| {
                        this.toggle_done(idx, event, window, cx);
                    }))
                    .on_hover(move |hovered, _, cx| {
                        if !stop_hover_updates {
                            let _ = hover_planner.update(cx, |planner, cx| {
                                planner.set_task_hovered(idx, *hovered, cx);
                            });
                        }
                    })
                    .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
                    .flex()
                    .items_center()
                    .when(exiting, |row| row.overflow_hidden())
                    .child(
                        div()
                            .w(px(64.))
                            .text_align(TextAlign::Right)
                            .pr(px(16.))
                            .text_color(muted)
                            .text_size(px(12.))
                            .child(match task.date {
                                Some(date) => format!("{}\n{}", date_label_for(date), task.time),
                                None => format!("Sem data\n{}", task.time),
                            }),
                    )
                    .child(div().w(px(1.)).h_full().bg(border).relative().child(
                        if is_next || is_now {
                            div()
                                .absolute()
                                .top(px(34.))
                                .left(px(-4.))
                                .size(px(9.))
                                .rounded_full()
                                .bg(if is_next { next_accent } else { cta })
                        } else {
                            div()
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .id(SharedString::from(format!("task-card-{idx}")))
                            .cursor_pointer()
                            .ml(px(if compact { 8. } else { 14. }))
                            .mr(px(3.))
                            .px(px(if compact { 10. } else { 15. }))
                            .py(px(if compact { 7. } else { 12. }))
                            .rounded(px(10.))
                            .bg(if task_hovered {
                                card_hover_background
                            } else {
                                card_background
                            })
                            .border_1()
                            .border_color(if task_hovered {
                                strong
                            } else if is_next {
                                next_border
                            } else {
                                panel
                            })
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .items_center()
                                    .gap(px(12.))
                                    .child(
                                        div()
                                            .w(px(3.))
                                            .h(px(38.))
                                            .rounded_full()
                                            .bg(space_color(task.space)),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_1()
                                            .min_w(px(0.))
                                            .flex_col()
                                            .gap(px(if compact { 2. } else { 5. }))
                                            .child(
                                                div().w_full().child(
                                                    text(task.title.clone())
                                                        .text_color(title_color)
                                                        .text_size(px(14.))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .truncate(),
                                                ),
                                            )
                                            .children((!task.description.is_empty()).then(|| {
                                                text(task.description.clone())
                                                    .w_full()
                                                    .text_color(disabled)
                                                    .text_size(px(12.))
                                                    .line_clamp(2)
                                            }))
                                            .child(
                                                text(category)
                                                    .text_color(disabled)
                                                    .text_size(px(11.))
                                                    .font_weight(FontWeight::BOLD),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap(px(12.))
                                    .children((!drawer).then(|| {
                                        text(status)
                                            .text_color(if is_next { next_accent } else { accent })
                                            .text_size(px(10.))
                                            .font_weight(FontWeight::BOLD)
                                    }))
                                    .child(task_checkbox(
                                        SharedString::from(format!("check-{idx}")),
                                        task.done,
                                        checking,
                                        px(22.),
                                        panel,
                                        hover,
                                        border,
                                        strong,
                                        cta,
                                        cta_text,
                                        fg,
                                        task_hovered,
                                    ))
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("edit-{idx}")))
                                            .cursor_pointer()
                                            .text_color(muted)
                                            .text_size(px(16.))
                                            .on_prepaint(move |layout, _, _| {
                                                menu_button_layout.set(layout.bounds.origin)
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_task_menu(
                                                    idx,
                                                    menu_button_origin.get(),
                                                    cx,
                                                );
                                                cx.stop_propagation();
                                            }))
                                            .child(action_menu_dots(
                                                format!("task-{idx}"),
                                                self.task_menu_open == Some(idx),
                                                self.action_menu_closing,
                                                self.action_menu_revision,
                                                muted,
                                            )),
                                    ),
                            ),
                    )
                    .with_animation(
                        SharedString::from(format!("task-zoom-out-{idx}-{exiting}")),
                        Animation::new(StdDuration::from_millis(220)).with_easing(ease_in_out),
                        move |element, progress| {
                            if exiting {
                                element
                                    .opacity(1. - progress)
                                    .w(relative(1. - progress * 0.08))
                                    .h(px(row_height * (1. - progress)))
                            } else {
                                element
                            }
                        },
                    );
                let item = if new_group && !compact {
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            text(group_name)
                                .text_color(muted)
                                .text_size(px(11.))
                                .font_weight(FontWeight::BOLD),
                        )
                        .child(row)
                        .into_any_element()
                } else {
                    row.into_any_element()
                };
                if compact {
                    let mut items = Vec::with_capacity(2);
                    if new_group {
                        items.push(
                            div()
                                .w_full()
                                .px(px(4.))
                                .pt(px(4.))
                                .pb(px(6.))
                                .child(
                                    text(group_name)
                                        .text_color(muted)
                                        .text_size(px(11.))
                                        .font_weight(FontWeight::BOLD),
                                )
                                .into_any_element(),
                        );
                    }
                    items.push(
                        div()
                            .w(relative(0.5))
                            .flex_shrink_0()
                            .px(px(4.))
                            .pb(px(8.))
                            .child(item)
                            .into_any_element(),
                    );
                    items
                } else {
                    vec![item]
                }
            });

        let date_picker = if self.date_picker_open {
            let month = first_of_month(self.date_picker_month);
            let selected_date = task_input::parse_date(&self.draft_date, today).ok();
            let offset = month.weekday().num_days_from_monday() as i64;
            let calendar_days =
                (0..42).map(|index| month - Duration::days(offset) + Duration::days(index));
            let cells = calendar_days.map(|date| {
                let in_month = date.month() == month.month();
                let selected = selected_date == Some(date);
                let cursor = self.calendar_cursor == date;
                div()
                    .id(SharedString::from(format!(
                        "calendar-day-{}",
                        date.format("%Y%m%d")
                    )))
                    .tab_index(0)
                    .size(px(34.))
                    .rounded(px(7.))
                    .border_1()
                    .border_color(if selected || cursor {
                        strong
                    } else {
                        rgb(0x00000000)
                    })
                    .bg(if selected { raised } else { rgb(0x00000000) })
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(if in_month { fg } else { disabled })
                    .text_size(px(12.))
                    .font_weight(if date == today || selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .hover(move |style| style.bg(hover))
                    .focus(move |style| style.border_1().border_color(strong))
                    .on_click(
                        cx.listener(move |this, _, w, cx| this.select_calendar_date(date, w, cx)),
                    )
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        if event.is_held {
                            return;
                        }
                        match event.keystroke.key.as_str() {
                            "enter" | "space" | " " => {
                                this.select_calendar_date(this.calendar_cursor, window, cx);
                            }
                            "left" | "arrowleft" => this.move_calendar_cursor(-1, cx),
                            "right" | "arrowright" => this.move_calendar_cursor(1, cx),
                            "up" | "arrowup" => this.move_calendar_cursor(-7, cx),
                            "down" | "arrowdown" => this.move_calendar_cursor(7, cx),
                            _ => return,
                        }
                        cx.stop_propagation();
                    }))
                    .child(date.day().to_string())
            });
            Some(
                div()
                    .id("task-date-calendar")
                    .w(px(286.))
                    .absolute()
                    .top(px(294.))
                    .left(px(24.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(border)
                    .bg(panel)
                    .p(px(10.))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap(px(7.))
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        this.date_picker_open = false;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .child(
                                        div()
                                            .id("calendar-previous-month")
                                            .tab_index(0)
                                            .size(px(28.))
                                            .rounded(px(6.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_color(fg)
                                            .hover(move |style| style.bg(hover))
                                            .focus(move |style| {
                                                style.border_1().border_color(strong)
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.date_picker_month =
                                                    shift_month(this.date_picker_month, -1);
                                                cx.notify();
                                            }))
                                            .on_key_down(cx.listener(
                                                |this, event: &KeyDownEvent, _, cx| {
                                                    if !event.is_held
                                                        && matches!(
                                                            event.keystroke.key.as_str(),
                                                            "enter" | "space" | " "
                                                        )
                                                    {
                                                        this.date_picker_month =
                                                            shift_month(this.date_picker_month, -1);
                                                        cx.notify();
                                                    }
                                                },
                                            ))
                                            .child(
                                                icons::icon(icons::Icon::ChevronLeft, px(15.))
                                                    .text_color(fg),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("calendar-next-month")
                                            .tab_index(0)
                                            .size(px(28.))
                                            .rounded(px(6.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_color(fg)
                                            .hover(move |style| style.bg(hover))
                                            .focus(move |style| {
                                                style.border_1().border_color(strong)
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.date_picker_month =
                                                    shift_month(this.date_picker_month, 1);
                                                cx.notify();
                                            }))
                                            .on_key_down(cx.listener(
                                                |this, event: &KeyDownEvent, _, cx| {
                                                    if !event.is_held
                                                        && matches!(
                                                            event.keystroke.key.as_str(),
                                                            "enter" | "space" | " "
                                                        )
                                                    {
                                                        this.date_picker_month =
                                                            shift_month(this.date_picker_month, 1);
                                                        cx.notify();
                                                    }
                                                },
                                            ))
                                            .child(
                                                icons::icon(icons::Icon::ChevronRight, px(15.))
                                                    .text_color(fg),
                                            ),
                                    )
                                    .child(
                                        text(format!("{} {}", month_pt(month), month.year()))
                                            .ml(px(5.))
                                            .text_color(fg)
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::SEMIBOLD),
                                    ),
                            )
                            .child(
                                div()
                                    .id("calendar-today")
                                    .tab_index(0)
                                    .cursor_pointer()
                                    .rounded(px(6.))
                                    .px(px(8.))
                                    .py(px(5.))
                                    .text_color(fg)
                                    .text_size(px(11.))
                                    .hover(move |style| style.bg(hover))
                                    .focus(move |style| style.border_1().border_color(strong))
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        this.select_calendar_date(today, w, cx)
                                    }))
                                    .on_key_down(cx.listener(
                                        move |this, event: &KeyDownEvent, w, cx| {
                                            if !event.is_held
                                                && matches!(
                                                    event.keystroke.key.as_str(),
                                                    "enter" | "space" | " "
                                                )
                                            {
                                                this.select_calendar_date(today, w, cx);
                                            }
                                        },
                                    ))
                                    .child("Hoje"),
                            ),
                    )
                    .child(div().flex().gap(px(2.)).children(
                        ["SEG", "TER", "QUA", "QUI", "SEX", "SÁB", "DOM"].map(|day| {
                            div()
                                .size(px(34.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(muted)
                                .text_size(px(10.))
                                .font_weight(FontWeight::MEDIUM)
                                .child(day)
                        }),
                    ))
                    .child(div().flex().flex_wrap().gap(px(2.)).children(cells)),
            )
        } else {
            None
        };
        let date_picker = date_picker
            .map(|picker| picker.into_any_element())
            .unwrap_or_else(|| div().into_any_element());

        let scroll_height = self.agenda_scroll.bounds().size.height;
        let scroll_max = self.agenda_scroll.max_offset().y;
        let scrollbar = if scroll_max > px(0.) && scroll_height > px(0.) {
            let track_height = (scroll_height - px(8.)).max(px(0.));
            let thumb_height = (track_height * (scroll_height / (scroll_height + scroll_max)))
                .max(px(24.))
                .min(track_height);
            let travel = track_height - thumb_height;
            let thumb_top =
                px(4.) + travel * ((-self.agenda_scroll.offset().y / scroll_max).clamp(0., 1.));
            Some(
                div()
                    .id("agenda-scrollbar")
                    .absolute()
                    .right(px(4.))
                    .top(thumb_top)
                    .w(px(8.))
                    .h(thumb_height)
                    .rounded_full()
                    .bg(strong)
                    .cursor_pointer()
                    .hover(move |style| style.bg(fg))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            this.agenda_scrollbar_drag =
                                Some((event.position.y, this.agenda_scroll.offset().y, travel));
                            this.agenda_drag = None;
                            this.agenda_dragged = true;
                            this.agenda_scroll_target = None;
                            cx.stop_propagation();
                        }),
                    ),
            )
        } else {
            None
        };

        let content = div()
            .id("tasks-content")
            .flex_1()
            .min_w(px(0.))
            .min_h(px(0.))
            .flex()
            .flex_col()
            .px(px(if compact {
                16.
            } else if drawer {
                18.
            } else {
                32.
            }))
            .pt(px(if compact { 10. } else { 22. }))
            .pb(px(if compact { 12. } else { 30. }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mb(px(8.))
                    .child(
                        text(page_title)
                            .text_color(fg)
                            .text_size(px(28.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .window_control_area(WindowControlArea::Drag),
                    )
                    .child(
                        div()
                            .id("agenda-calendar-open")
                            .tab_index(0)
                            .ml(px(12.))
                            .size(px(40.))
                            .rounded(px(10.))
                            .border_1()
                            .border_color(border)
                            .bg(panel)
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(move |style| style.bg(hover))
                            .focus(move |style| style.border_color(strong))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.agenda_calendar_month =
                                    first_of_month(this.agenda_selected_date);
                                this.agenda_month_revision = 0;
                                this.agenda_previous_month = None;
                                this.agenda_calendar_open = true;
                                this.filters_open = false;
                                this.task_menu_open = None;
                                cx.notify();
                            }))
                            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                                if !event.is_held
                                    && matches!(
                                        event.keystroke.key.as_str(),
                                        "enter" | "space" | " "
                                    )
                                {
                                    this.agenda_calendar_month =
                                        first_of_month(this.agenda_selected_date);
                                    this.agenda_month_revision = 0;
                                    this.agenda_previous_month = None;
                                    this.agenda_calendar_open = true;
                                    this.filters_open = false;
                                    this.task_menu_open = None;
                                    cx.stop_propagation();
                                    cx.notify();
                                }
                            }))
                            .child(icons::icon(icons::Icon::CalendarDays, px(18.)).text_color(fg)),
                    )
                    .child(
                        div()
                            .ml(px(12.))
                            .text_size(px(13.))
                            .text_color(muted)
                            .child(if self.agenda_selected_date == today {
                                format!("Hoje · {}", self.agenda_selected_date.format("%d/%m/%Y"))
                            } else {
                                self.agenda_selected_date.format("%d/%m/%Y").to_string()
                            }),
                    )
                    .child(
                        div()
                            .id("tasks-header-drag-region")
                            .flex_1()
                            .min_w(px(12.))
                            .h(px(40.))
                            .window_control_area(WindowControlArea::Drag),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(9.))
                            .child(
                                div().id("task-filter-anchor").relative().child(
                                    div()
                                        .id("task-filter-toggle")
                                        .tab_index(0)
                                        .cursor_pointer()
                                        .size(px(40.))
                                        .rounded(px(10.))
                                        .border_1()
                                        .border_color(border)
                                        .bg(panel)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_color(fg)
                                        .hover(move |style| style.bg(hover))
                                        .focus(move |style| style.border_1().border_color(strong))
                                        .on_click(cx.listener(|this, e, w, cx| {
                                            this.toggle_filters(e, w, cx)
                                        }))
                                        .on_key_down(cx.listener(
                                            |this, event: &KeyDownEvent, _, cx| {
                                                if !event.is_held
                                                    && matches!(
                                                        event.keystroke.key.as_str(),
                                                        "enter" | "space" | " "
                                                    )
                                                {
                                                    this.filters_open = !this.filters_open;
                                                    cx.notify();
                                                }
                                            },
                                        ))
                                        .child(
                                            icons::icon(icons::Icon::ListFilter, px(17.))
                                                .text_color(fg),
                                        ),
                                ),
                            )
                            .child(animated_add_button(
                                "add-top",
                                AddButtonKind::Task,
                                self.add_button_hovered == Some(AddButtonKind::Task),
                                self.add_button_pressed == Some(AddButtonKind::Task),
                                cta,
                                cta_hover,
                                cta_pressed,
                                cta_text,
                                strong,
                                cx,
                            )),
                    ),
            )
            .children(self.persistence_error.as_ref().map(|error| {
                div()
                    .id("task-storage-warning")
                    .rounded(px(8.))
                    .bg(if dark { rgb(0x39291B) } else { rgb(0xFFF0D6) })
                    .px(px(12.))
                    .py(px(9.))
                    .child(
                        text(error.clone())
                            .text_color(if dark { rgb(0xF0B56F) } else { rgb(0x80521E) })
                            .text_size(px(12.)),
                    )
            }))
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .relative()
                    .rounded(px(13.))
                    .border_1()
                    .border_color(border)
                    .bg(panel)
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(if upcoming.is_empty() {
                        div()
                            .id("agenda-empty-state")
                            .flex_1()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap(px(10.))
                            .child(
                                text("Nenhuma tarefa encontrada")
                                    .text_color(fg)
                                    .text_size(px(20.))
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(
                                text("Ajuste os filtros ou crie uma tarefa.")
                                    .text_color(muted)
                                    .text_size(px(13.)),
                            )
                            .child(
                                div()
                                    .id("empty-add")
                                    .cursor_pointer()
                                    .px(px(14.))
                                    .py(px(9.))
                                    .rounded(px(8.))
                                    .bg(cta)
                                    .text_color(cta_text)
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::BOLD)
                                    .hover(move |style| style.bg(cta_hover))
                                    .active(move |style| style.bg(cta_pressed))
                                    .on_click(cx.listener(|this, e, w, cx| this.add(e, w, cx)))
                                    .child("Adicionar tarefa"),
                            )
                    } else {
                        let drag_planner = cx.entity().downgrade();
                        let release_planner = cx.entity().downgrade();
                        div()
                            .id("agenda-list")
                            .flex_1()
                            .min_h(px(0.))
                            .overflow_y_scroll()
                            .track_scroll(&self.agenda_scroll)
                            .on_scroll_wheel(cx.listener(
                                |this, event: &ScrollWheelEvent, window, cx| {
                                    this.scroll_agenda(
                                        event.delta.pixel_delta(window.line_height()).y,
                                        cx,
                                    );
                                    cx.stop_propagation();
                                },
                            ))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, event: &MouseDownEvent, _, _| {
                                    this.agenda_drag =
                                        Some((event.position.y, this.agenda_scroll.offset().y));
                                    this.agenda_dragged = false;
                                    this.agenda_scroll_target = None;
                                    this.agenda_drag_sample = Some((
                                        this.agenda_scroll.offset().y,
                                        std::time::Instant::now(),
                                    ));
                                    this.agenda_drag_velocity = px(0.);
                                }),
                            )
                            .on_mouse_move_all(move |event: &MouseMoveEvent, phase, _, _, cx| {
                                if phase != DispatchPhase::Bubble || !event.dragging() {
                                    return;
                                }
                                let _ = drag_planner.update(cx, |this, cx| {
                                    if let Some((origin, offset, travel)) =
                                        this.agenda_scrollbar_drag
                                    {
                                        if travel > px(0.) {
                                            let movement = (event.position.y - origin) / travel;
                                            let max = this.agenda_scroll.max_offset().y;
                                            let y = (offset - max * movement).max(-max).min(px(0.));
                                            this.agenda_scroll.set_offset(point(
                                                this.agenda_scroll.offset().x,
                                                y,
                                            ));
                                            cx.notify();
                                        }
                                    } else if let Some((origin, offset)) = this.agenda_drag {
                                        let movement = event.position.y - origin;
                                        if movement.abs() > px(4.) {
                                            this.agenda_dragged = true;
                                        }
                                        if this.agenda_dragged {
                                            let current = this.agenda_scroll.offset();
                                            let y = (offset + movement)
                                                .max(-this.agenda_scroll.max_offset().y)
                                                .min(px(0.));
                                            let now = std::time::Instant::now();
                                            if let Some((previous, at)) = this.agenda_drag_sample {
                                                let millis =
                                                    now.duration_since(at).as_secs_f32() * 1000.;
                                                if millis >= 1. {
                                                    let velocity = ((y - previous)
                                                        * (16. / millis))
                                                        .max(px(-35.))
                                                        .min(px(35.));
                                                    this.agenda_drag_velocity =
                                                        this.agenda_drag_velocity * 0.35
                                                            + velocity * 0.65;
                                                    this.agenda_drag_sample = Some((y, now));
                                                }
                                            }
                                            this.agenda_scroll.set_offset(point(current.x, y));
                                            cx.notify();
                                        }
                                    }
                                });
                            })
                            .on_mouse_up_all(move |event: &MouseUpEvent, phase, _, _, cx| {
                                if phase == DispatchPhase::Capture
                                    && event.button == MouseButton::Left
                                {
                                    let dragged = release_planner
                                        .update(cx, |this, cx| {
                                            let dragged =
                                                this.agenda_drag.is_some() && this.agenda_dragged;
                                            this.agenda_drag = None;
                                            this.agenda_scrollbar_drag = None;
                                            if dragged
                                                && this.agenda_drag_sample.is_some_and(|(_, at)| {
                                                    at.elapsed() < StdDuration::from_millis(100)
                                                })
                                            {
                                                this.scroll_agenda(
                                                    this.agenda_drag_velocity * 3.,
                                                    cx,
                                                );
                                            }
                                            this.agenda_drag_sample = None;
                                            this.agenda_drag_velocity = px(0.);
                                            dragged
                                        })
                                        .unwrap_or(false);
                                    if dragged {
                                        cx.stop_propagation();
                                    }
                                }
                            })
                            .child(
                                div()
                                    .flex()
                                    .when(compact, |element| {
                                        element.flex_row().flex_wrap().items_start().content_start()
                                    })
                                    .when(!compact, |element| element.flex_col())
                                    .px(px(if compact { 8. } else { 15. }))
                                    .py(px(if compact { 4. } else { 8. }))
                                    .children(rows),
                            )
                    })
                    .children(scrollbar),
            )
            .children((task_pages > 1).then(|| {
                pagination_controls(
                    "tasks-pagination",
                    task_page,
                    task_pages,
                    fg,
                    muted,
                    raised,
                    hover,
                    cx.listener(|this, _, _, cx| {
                        this.task_page = this.task_page.saturating_sub(1);
                        this.agenda_scroll_target = None;
                        this.agenda_scroll.set_offset(point(px(0.), px(0.)));
                        this.task_menu_open = None;
                        cx.notify();
                    }),
                    cx.listener(move |this, _, _, cx| {
                        this.task_page = (this.task_page + 1).min(task_pages - 1);
                        this.agenda_scroll_target = None;
                        this.agenda_scroll.set_offset(point(px(0.), px(0.)));
                        this.task_menu_open = None;
                        cx.notify();
                    }),
                )
            }));

        let filter_popover = if self.filters_open {
            Some(
                div()
                    .id("task-filter-popover")
                    .absolute()
                    .top(titlebar::TITLEBAR_HEIGHT + titlebar::NAVIGATION_HEIGHT + px(68.))
                    .right(px(if drawer { 67. } else { 81. }))
                    .w(px(256.))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(border)
                    .bg(panel)
                    .shadow_lg()
                    .p(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        filter_section("Status", raised, fg)
                            .child(filter_option(
                                "status-all",
                                "Todas",
                                self.task_status_filter == TaskStatusFilter::All,
                                raised,
                                hover,
                                border,
                                fg,
                                cx.listener(|this, e, w, cx| {
                                    this.set_status_filter(TaskStatusFilter::All, e, w, cx)
                                }),
                                cx.listener(|this, event: &KeyDownEvent, _, cx| {
                                    if !event.is_held
                                        && matches!(
                                            event.keystroke.key.as_str(),
                                            "enter" | "space" | " "
                                        )
                                    {
                                        this.apply_status_filter(TaskStatusFilter::All);
                                        cx.notify();
                                    }
                                }),
                            ))
                            .child(filter_option(
                                "status-open",
                                "A fazer",
                                self.task_status_filter == TaskStatusFilter::Open,
                                raised,
                                hover,
                                border,
                                fg,
                                cx.listener(|this, e, w, cx| {
                                    this.set_status_filter(TaskStatusFilter::Open, e, w, cx)
                                }),
                                cx.listener(|this, event: &KeyDownEvent, _, cx| {
                                    if !event.is_held
                                        && matches!(
                                            event.keystroke.key.as_str(),
                                            "enter" | "space" | " "
                                        )
                                    {
                                        this.apply_status_filter(TaskStatusFilter::Open);
                                        cx.notify();
                                    }
                                }),
                            ))
                            .child(filter_option(
                                "status-done",
                                "Concluídas",
                                self.task_status_filter == TaskStatusFilter::Done,
                                raised,
                                hover,
                                border,
                                fg,
                                cx.listener(|this, e, w, cx| {
                                    this.set_status_filter(TaskStatusFilter::Done, e, w, cx)
                                }),
                                cx.listener(|this, event: &KeyDownEvent, _, cx| {
                                    if !event.is_held
                                        && matches!(
                                            event.keystroke.key.as_str(),
                                            "enter" | "space" | " "
                                        )
                                    {
                                        this.apply_status_filter(TaskStatusFilter::Done);
                                        cx.notify();
                                    }
                                }),
                            )),
                    )
                    .child(
                        filter_section("Espaço", raised, fg)
                            .child(filter_option(
                                "space-all",
                                "Todos os espaços",
                                self.task_space_filter == TaskSpaceFilter::All,
                                raised,
                                hover,
                                border,
                                fg,
                                cx.listener(|this, e, w, cx| {
                                    this.set_space_filter(TaskSpaceFilter::All, e, w, cx)
                                }),
                                cx.listener(|this, event: &KeyDownEvent, _, cx| {
                                    if !event.is_held
                                        && matches!(
                                            event.keystroke.key.as_str(),
                                            "enter" | "space" | " "
                                        )
                                    {
                                        this.apply_space_filter(TaskSpaceFilter::All);
                                        cx.notify();
                                    }
                                }),
                            ))
                            .child(filter_option(
                                "space-work",
                                "Trabalho",
                                self.task_space_filter == TaskSpaceFilter::Work,
                                raised,
                                hover,
                                border,
                                fg,
                                cx.listener(|this, e, w, cx| {
                                    this.set_space_filter(TaskSpaceFilter::Work, e, w, cx)
                                }),
                                cx.listener(|this, event: &KeyDownEvent, _, cx| {
                                    if !event.is_held
                                        && matches!(
                                            event.keystroke.key.as_str(),
                                            "enter" | "space" | " "
                                        )
                                    {
                                        this.apply_space_filter(TaskSpaceFilter::Work);
                                        cx.notify();
                                    }
                                }),
                            ))
                            .child(filter_option(
                                "space-personal",
                                "Pessoal",
                                self.task_space_filter == TaskSpaceFilter::Personal,
                                raised,
                                hover,
                                border,
                                fg,
                                cx.listener(|this, e, w, cx| {
                                    this.set_space_filter(TaskSpaceFilter::Personal, e, w, cx)
                                }),
                                cx.listener(|this, event: &KeyDownEvent, _, cx| {
                                    if !event.is_held
                                        && matches!(
                                            event.keystroke.key.as_str(),
                                            "enter" | "space" | " "
                                        )
                                    {
                                        this.apply_space_filter(TaskSpaceFilter::Personal);
                                        cx.notify();
                                    }
                                }),
                            )),
                    ),
            )
        } else {
            None
        };

        let maximized = window.is_maximized();
        let settings_click =
            cx.listener(|this, event, window, cx| this.toggle_settings(event, window, cx));
        let minimize_click = cx.listener(|this, _, window, cx| {
            this.window_control(WindowControlAction::Minimize, window, cx)
        });
        let maximize_click = cx.listener(|this, _, window, cx| {
            this.window_control(WindowControlAction::Maximize, window, cx)
        });
        let close_click = cx.listener(|this, _, window, cx| {
            this.window_control(WindowControlAction::Close, window, cx)
        });
        let planner = cx.entity();
        let keyboard_action = move |action, window: &mut Window, cx: &mut App| {
            let _ = planner.update(cx, |this, cx| match action {
                titlebar::TitlebarKeyboardAction::Settings => {
                    this.toggle_settings_state(window, cx)
                }
                titlebar::TitlebarKeyboardAction::Minimize => {
                    this.window_control(WindowControlAction::Minimize, window, cx)
                }
                titlebar::TitlebarKeyboardAction::ToggleMaximize => {
                    this.window_control(WindowControlAction::Maximize, window, cx)
                }
                titlebar::TitlebarKeyboardAction::Close => {
                    this.window_control(WindowControlAction::Close, window, cx)
                }
            });
        };
        let navigation = titlebar::navigation_bar(
            dark,
            purple,
            window.bounds().size.width,
            self.current_page,
            self.navigation_indicator_from,
            self.navigation_indicator_position.clone(),
            self.navigation_animation_version,
            self.navigation_hovered,
            cx.listener(|this, page: &titlebar::NavigationPage, _, cx| {
                if this.current_page != *page {
                    if *page == titlebar::NavigationPage::Account {
                        let name = this.profile_name.clone();
                        let email = this.profile_email.clone();
                        this.account_name_input
                            .update(cx, |input, cx| input.emplace(&name, cx));
                        this.account_email_input
                            .update(cx, |input, cx| input.emplace(&email, cx));
                        this.account_error = None;
                        this.account_saved = false;
                        this.active_field = Field::Idle;
                    }
                    this.navigation_indicator_from = this.navigation_indicator_position.get();
                    this.navigation_animation_version =
                        this.navigation_animation_version.wrapping_add(1);
                    this.current_page = *page;
                }
                this.filters_open = false;
                this.task_menu_open = None;
                this.theme_menu_open = None;
                cx.notify();
            }),
            cx.listener(|this, change: &(titlebar::NavigationPage, bool), _, cx| {
                let next = if change.1 {
                    Some(change.0)
                } else if this.navigation_hovered == Some(change.0) {
                    None
                } else {
                    this.navigation_hovered
                };
                if this.navigation_hovered != next {
                    this.navigation_hovered = next;
                    cx.notify();
                }
            }),
        );
        let titlebar = titlebar::titlebar(
            maximized,
            dark,
            purple,
            self.settings_open,
            settings_click,
            minimize_click,
            maximize_click,
            close_click,
            keyboard_action,
        );
        let mut root = div()
            .size_full()
            .bg(bg)
            .text_color(fg)
            .font_family("Inter")
            .flex()
            .flex_col()
            .relative()
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &FocusNext, window, cx| {
                if this.editor_open && !this.settings_open {
                    this.move_editor_focus(false, window, cx);
                } else {
                    window.focus_next(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FocusPrevious, window, cx| {
                if this.editor_open && !this.settings_open {
                    this.move_editor_focus(true, window, cx);
                } else {
                    window.focus_prev(cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.editor_open && this.editor_tab_stop.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .on_key_down(cx.listener(|this, event, window, cx| {
                if !this.settings_open {
                    if this.editor_open && this.activate_editor_control(event, window, cx) {
                        cx.stop_propagation();
                        return;
                    }
                    if this.editor_open {
                        if this.title_input.focus_handle(cx).is_focused(window) {
                            this.active_field = Field::Title;
                        } else if this.description_input.focus_handle(cx).is_focused(window) {
                            this.active_field = Field::Description;
                        }
                    }
                    this.edit_key(event, cx);
                    cx.notify();
                }
            }));
        root = root.child(titlebar);
        root = root.child(navigation);
        root = root.child(match self.current_page {
            titlebar::NavigationPage::Tasks => {
                if self.agenda_calendar_open {
                    self.agenda_calendar_page(today, compact, window.bounds().size.height - titlebar::NAVIGATION_HEIGHT, panel, raised, hover, border, strong, fg, muted, cta, cta_text, cx).into_any_element()
                } else {
                    content.into_any_element()
                }
            },
            titlebar::NavigationPage::Routines => {
                let routines: Vec<_> = self
                    .tasks
                    .iter()
                    .enumerate()
                    .filter_map(|(index, task)| {
                        task.routine.as_ref().map(|routine| (index, task, routine))
                    })
                    .collect();
                let empty = routines.is_empty();
                let routine_pages = routines.len().div_ceil(PAGE_SIZE).max(1);
                if self.routine_page >= routine_pages {
                    self.routine_page = routine_pages - 1;
                    self.routine_scroll.set_offset(point(px(0.), px(0.)));
                }
                let routine_page = self.routine_page;
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .px(px(if compact { 16. } else { 32. }))
                    .pt(px(if compact { 12. } else { 28. }))
                    .pb(px(if compact { 12. } else { 24. }))
                    .flex()
                    .flex_col()
                    .gap(px(if compact { 9. } else { 18. }))
                    .child(
                        div()
                            .text_size(px(24.))
                            .font_weight(FontWeight::BOLD)
                            .child("Rotinas"),
                    )
                    .child(
                        div().text_size(px(13.)).text_color(muted).child(
                            "Gerencie as tarefas criadas automaticamente pelas suas rotinas.",
                        ),
                    )
                    .child(
                        div()
                            .id("routines-list")
                            .flex_1()
                            .min_h(px(0.))
                            .overflow_y_scroll()
                            .track_scroll(&self.routine_scroll)
                            .flex()
                            .when(compact, |element| element.flex_row().flex_wrap().items_start().content_start())
                            .when(!compact, |element| element.flex_col())
                            .gap(px(if compact { 0. } else { 10. }))
                            .when(empty, |element| {
                                element.child(
                                    div()
                                        .p(px(24.))
                                        .rounded(px(10.))
                                        .border_1()
                                        .border_color(border)
                                        .bg(panel)
                                        .text_color(muted)
                                        .text_size(px(13.))
                                        .child("Nenhuma rotina cadastrada."),
                                )
                            })
                            .children(routines.into_iter().skip(routine_page * PAGE_SIZE).take(PAGE_SIZE).map(|(index, task, routine)| {
                                let menu_button_origin = Rc::new(Cell::new(point(px(0.), px(0.))));
                                let menu_button_layout = menu_button_origin.clone();
                                let days = ["Seg", "Ter", "Qua", "Qui", "Sex", "Sáb", "Dom"]
                                    .iter()
                                    .enumerate()
                                    .filter_map(|(day, label)| {
                                        routine.weekdays.contains(&(day as u32)).then_some(*label)
                                    })
                                    .collect::<Vec<_>>()
                                    .join(", ");
                                let schedule = if routine.end == task.time {
                                    format!(
                                        "Todos os dias selecionados às {} · {}",
                                        task.time, days
                                    )
                                } else {
                                    format!(
                                        "{} às {} · a cada {} min · {}",
                                        task.time, routine.end, routine.interval, days
                                    )
                                };
                                let card = div()
                                    .w_full()
                                    .p(px(if compact { 9. } else { 16. }))
                                    .rounded(px(10.))
                                    .border_1()
                                    .border_color(border)
                                    .bg(panel)
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(12.))
                                    .child(
                                        div()
                                            .min_w(px(0.))
                                            .flex_1()
                                            .flex()
                                            .flex_col()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .text_size(px(15.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(task.title.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .text_color(muted)
                                                    .child(format!("ID: {}", task.id)),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .text_color(muted)
                                                    .child(schedule),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "routine-menu-button-{}",
                                                task.id
                                            )))
                                            .size(px(34.))
                                            .rounded(px(7.))
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(16.))
                                            .text_color(muted)
                                            .hover(move |style| style.bg(hover))
                                            .on_prepaint(move |layout, _, _| menu_button_layout.set(layout.bounds.origin))
                                            .on_click(cx.listener(
                                                move |this, _: &ClickEvent, _, cx| {
                                                    if this.task_menu_open == Some(index) {
                                                        this.close_action_menu(cx);
                                                    } else {
                                                        this.task_menu_open = Some(index);
                                                        this.task_menu_position = Some(menu_button_origin.get());
                                                        this.theme_menu_open = None;
                                                        this.action_menu_closing = false;
                                                        this.action_menu_revision = this.action_menu_revision.wrapping_add(1);
                                                    }
                                                    cx.stop_propagation();
                                                    cx.notify();
                                                },
                                            ))
                                            .child(action_menu_dots(
                                                format!("routine-{}", task.id),
                                                self.task_menu_open == Some(index),
                                                self.action_menu_closing,
                                                self.action_menu_revision,
                                                muted,
                                            )),
                                    );
                                div()
                                    .w(relative(if compact { 0.5 } else { 1. }))
                                    .flex_shrink_0()
                                    .when(compact, |element| element.px(px(4.)).pb(px(8.)))
                                    .child(card)
                            })),
                    )
                    .children((routine_pages > 1).then(|| {
                        pagination_controls(
                            "routines-pagination", routine_page, routine_pages, fg, muted, raised, hover,
                            cx.listener(|this, _, _, cx| {
                                this.routine_page = this.routine_page.saturating_sub(1);
                                this.routine_scroll.set_offset(point(px(0.), px(0.)));
                                this.task_menu_open = None;
                                cx.notify();
                            }),
                            cx.listener(move |this, _, _, cx| {
                                this.routine_page = (this.routine_page + 1).min(routine_pages - 1);
                                this.routine_scroll.set_offset(point(px(0.), px(0.)));
                                this.task_menu_open = None;
                                cx.notify();
                            }),
                        )
                    }))
                    .into_any_element()
            }
            titlebar::NavigationPage::Editor => {
                let button = |id: &'static str, label: &'static str| {
                    div().id(id).cursor_pointer().px(px(14.)).py(px(9.))
                        .rounded(px(7.)).bg(raised).hover(move |style| style.bg(hover))
                        .text_color(fg).text_size(px(13.)).child(label)
                };
                let mut page = div().flex_1().min_h(px(0.)).px(px(if compact { 16. } else { 32. })).pt(px(if compact { 12. } else { 28. }))
                    .pb(px(if compact { 12. } else { 24. })).flex().flex_col().gap(px(if compact { 8. } else { 16. }))
                    .child(div().w_full().flex().items_center().justify_between()
                        .child(div().text_size(px(24.)).font_weight(FontWeight::BOLD).child("Editor de temas"))
                        .children(self.theme_draft.is_none().then(|| {
                            animated_add_button("theme-new", AddButtonKind::Theme,
                                self.add_button_hovered == Some(AddButtonKind::Theme),
                                self.add_button_pressed == Some(AddButtonKind::Theme),
                                cta, cta_hover, cta_pressed, cta_text, strong, cx)
                        })));
                if let Some(draft) = self.theme_draft.clone() {
                    let selected = self.theme_color_selected;
                    let selected_name = themes::ROLES.iter().find(|role| role.key == selected)
                        .map(|role| role.label).unwrap_or("Cor");
                    page = page
                        .child(div().text_color(muted).text_size(px(13.))
                            .child("Selecione uma cor na roda ou digite o valor hexadecimal. A prévia aparece enquanto você edita."))
                        .child(div().flex().gap(px(14.)).items_center()
                            .child(div().w(px(240.)).h(px(38.)).px(px(10.)).rounded(px(7.)).border_1().border_color(border).bg(panel).overflow_hidden()
                                .flex().items_center().child(text_input("theme-name").state(self.theme_name_input.downgrade()).track_focus(&self.theme_name_input.focus_handle(cx)).tab_index(0)
                                    .placeholder("Nome do tema").placeholder_color(muted).caret_color(rgb_to_hsla(fg))
                                    .w_full().h(px(22.)).min_h_auto().whitespace_nowrap().text_size(px(13.)).text_color(fg)))
                            .child(div().text_size(px(13.)).text_color(muted).child(selected_name))
                            .child(div().w(px(115.)).h(px(38.)).px(px(10.)).rounded(px(7.)).border_1().border_color(border).bg(panel).overflow_hidden()
                                .flex().items_center().child(text_input("theme-color").state(self.theme_color_input.downgrade()).track_focus(&self.theme_color_input.focus_handle(cx)).tab_index(0)
                                    .placeholder("#RRGGBB").placeholder_color(muted).caret_color(rgb_to_hsla(fg))
                                    .w_full().h(px(22.)).min_h_auto().whitespace_nowrap().text_size(px(13.)).text_color(fg)))
                            .child(button("theme-reset-color", "Restaurar cor").on_click(cx.listener(|this, _, _, cx| {
                                if let Some(role) = themes::ROLES.iter().find(|role| role.key == this.theme_color_selected) {
                                    if let Some(draft) = &mut this.theme_draft {
                                        let value = role.default_value(draft, this.dark);
                                        role.reset(draft);
                                        this.theme_hsv = themes::rgb_to_hsv(value, this.theme_hsv);
                                        this.theme_color_programmatic += 1;
                                        this.theme_color_input.update(cx, |input, cx| input.emplace(&format!("#{value:06X}"), cx));
                                        this.theme_error = None;
                                        cx.notify();
                                    }
                                }
                            }))))
                        .children(self.theme_error.clone().map(|error| div().text_size(px(12.)).text_color(rgb(0xA43D2B)).child(error)))
                        .child(self.theme_color_picker(cx))
                        .child(div().id("theme-colors").flex_1().min_h(px(0.)).overflow_y_scroll()
                            .flex().flex_wrap().gap(px(if compact { 5. } else { 9. }))
                            .children(themes::ROLES.iter().map(|role| {
                                let value = role.value(&draft, dark);
                                let key = role.key;
                                div().id(SharedString::from(format!("theme-color-{key}")))
                                    .w(px(150.)).h(px(if compact { 64. } else { 76. })).p(px(6.)).rounded(px(7.)).border_1()
                                    .border_color(if key == selected { strong } else { border })
                                    .bg(panel).cursor_pointer().flex().flex_col().gap(px(4.))
                                    .child(div().h(px(if compact { 24. } else { 34. })).w_full().rounded(px(4.)).bg(gpui::rgb(value)))
                                    .child(div().text_size(px(11.)).text_color(muted).child(role.label))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.theme_color_selected = key;
                                        let value = this.theme_draft.as_ref().map(|theme| role.value(theme, this.dark)).unwrap_or(role.defaults[0]);
                                        this.theme_hsv = themes::rgb_to_hsv(value, this.theme_hsv);
                                        this.theme_color_programmatic += 1;
                                        this.theme_color_input.update(cx, |input, cx| input.emplace(&format!("#{value:06X}"), cx));
                                        this.theme_error = None;
                                        cx.notify();
                                    }))
                            })))
                        .child(div().flex().justify_end().gap(px(10.))
                            .child(button("theme-cancel", "Cancelar").on_click(cx.listener(|this, _, _, cx| {
                                this.theme_draft = None;
                                this.theme_error = None;
                                cx.notify();
                            })))
                            .child(button("theme-save-only", "Salvar").on_click(cx.listener(|this, _, _, cx| this.save_custom_theme(false, cx))))
                            .child(button("theme-save", "Salvar e aplicar").on_click(cx.listener(|this, _, _, cx| this.save_custom_theme(true, cx)))))
                } else {
                    page = page.child(div().text_size(px(13.)).text_color(muted)
                            .child("Crie e personalize seus próprios temas."))
                        .child(div().id("custom-themes-list").flex_1().min_h(px(0.)).overflow_y_scroll().flex().flex_col().gap(px(10.))
                            .when(self.custom_themes.is_empty(), |element| element.child(div().p(px(20.)).text_color(muted).child("Nenhum tema criado ainda.")))
                            .children(self.custom_themes.iter().cloned().map(|theme| {
                                let id = theme.id;
                                let menu_button_origin = Rc::new(Cell::new(point(px(0.), px(0.))));
                                let menu_button_layout = menu_button_origin.clone();
                                div().w_full().p(px(if compact { 8. } else { 14. })).rounded(px(9.)).border_1().border_color(border).bg(panel)
                                    .flex().items_center().justify_between().gap(px(12.))
                                    .child(div().flex_1().text_size(px(14.)).child(theme.name))
                                    .child(div().id(SharedString::from(format!("theme-menu-button-{id}")))
                                        .size(px(34.)).rounded(px(7.)).cursor_pointer().flex().items_center().justify_center()
                                        .text_size(px(16.)).text_color(muted).hover(move |style| style.bg(hover))
                                        .on_prepaint(move |layout, _, _| menu_button_layout.set(layout.bounds.origin))
                                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                            if this.theme_menu_open == Some(id) {
                                                this.close_action_menu(cx);
                                            } else {
                                                this.theme_menu_open = Some(id);
                                                this.theme_menu_position = Some(menu_button_origin.get());
                                                this.task_menu_open = None;
                                                this.action_menu_closing = false;
                                                this.action_menu_revision = this.action_menu_revision.wrapping_add(1);
                                                cx.notify();
                                            }
                                            cx.stop_propagation();
                                        })).child(action_menu_dots(format!("theme-{id}"), self.theme_menu_open == Some(id), self.action_menu_closing, self.action_menu_revision, muted)))
                                    .children((self.active_custom_theme == Some(id) && self.active_theme_snapshot.is_some()).then(|| {
                                        div().id(SharedString::from(format!("theme-update-{id}"))).cursor_pointer().px(px(12.)).py(px(8.))
                                            .rounded(px(6.)).bg(raised).text_size(px(12.)).child("Aplicar edição")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.active_theme_snapshot = None;
                                                if let Some(theme) = this.custom_themes.iter().find(|theme| theme.id == id) {
                                                    this.theme_mode = theme.base;
                                                }
                                                this.persist_preferences();
                                                cx.notify();
                                            }))
                                    }))
                                    .child(settings_switch(SharedString::from(format!("theme-toggle-{id}")), "Aplicar tema", self.active_custom_theme == Some(id), dark,
                                        cx.listener(move |this, checked: &bool, _, cx| {
                                            if *checked {
                                                this.active_custom_theme = Some(id);
                                                this.active_theme_snapshot = None;
                                                if let Some(theme) = this.custom_themes.iter().find(|theme| theme.id == id) {
                                                    this.theme_mode = theme.base;
                                                }
                                                this.persist_preferences();
                                            } else if this.active_custom_theme == Some(id) {
                                                this.set_theme_mode(preferences::ThemeMode::Dark, false);
                                            }
                                            cx.notify();
                                        })))
                            })));
                }
                page.into_any_element()
            },
            titlebar::NavigationPage::AnimationTest => {
                div().relative().flex().flex_col().flex_1().min_h(px(0.))
                    .child(content)
                    .child(startup_screen(dark, today, true, window.bounds().size))
                    .into_any_element()
            },
            titlebar::NavigationPage::Account => {
                let field = |label: &'static str, id: &'static str, placeholder: &'static str,
                             state: WeakEntity<EditableTextState>, focus: FocusHandle, focused: bool| {
                    div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(8.))
                        .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(fg).child(label))
                        .child(div().w_full().h(px(46.)).px(px(14.)).rounded(px(9.)).border_1()
                            .border_color(if focused { strong } else { border })
                            .bg(raised).overflow_hidden().flex().items_center()
                            .child(text_input(id).state(state).track_focus(&focus).tab_index(0).placeholder(placeholder).placeholder_color(muted)
                                .caret_color(rgb_to_hsla(fg)).selection_color(rgb_to_hsla(accent))
                                .w_full().h(px(22.)).min_h_auto().whitespace_nowrap().text_size(px(14.)).text_color(fg)))
                };
                let warning = self.account_error.clone().or_else(|| self.preferences_error.clone());
                let name = self.account_name_input.read(cx).as_str().trim().to_string();
                let email = self.account_email_input.read(cx).as_str().trim().to_string();
                let initials: String = name.split_whitespace().take(2)
                    .filter_map(|part| part.chars().next())
                    .flat_map(char::to_uppercase).collect();
                let avatar_label = if initials.is_empty() { "?".to_string() } else { initials };
                let photo_path = self.profile_photo.as_deref().and_then(preferences::profile_photo_path);
                let avatar = if let Some(path) = photo_path {
                    let fallback = avatar_label.clone();
                    img(path).id(SharedString::from(format!("account-profile-photo-{}", self.profile_photo.as_deref().unwrap_or_default())))
                        .size_full().object_fit(ObjectFit::Cover)
                        .with_fallback(move || div().size_full().flex().items_center().justify_center()
                            .child(fallback.clone()).into_any_element()).into_any_element()
                } else {
                    div().size_full().flex().items_center().justify_center().child(avatar_label).into_any_element()
                };
                let name_focused = self.account_name_input.focus_handle(cx).is_focused(window);
                let email_focused = self.account_email_input.focus_handle(cx).is_focused(window);
                let stacked_fields = width < 800.;
                div().flex_1().min_h(px(0.)).px(px(if compact { 16. } else { 32. })).pt(px(if compact { 12. } else { 28. })).pb(px(if compact { 12. } else { 24. }))
                    .flex().flex_col().items_center().gap(px(8.))
                    .child(div().text_size(px(28.)).font_weight(FontWeight::SEMIBOLD).child("Conta"))
                    .child(div().text_size(px(13.)).text_color(muted).child("Suas informações de perfil, em um só lugar."))
                    .child(div().id("account-content").w_full().flex_1().min_h(px(0.)).mt(px(if compact { 8. } else { 16. }))
                        .overflow_y_scroll().flex().flex_col().items_center()
                        .child(div().w_full().max_w(px(760.)).flex().flex_col().gap(px(14.))
                            .child(div().w_full().rounded(px(14.)).border_1().border_color(border).bg(panel)
                                .flex().flex_col()
                                .child(div().p(px(if compact { 14. } else { 24. })).flex().items_center().gap(px(16.))
                                    .child(div().size(px(62.)).flex_shrink_0().rounded(px(18.))
                                        .bg(raised).border_1().border_color(border).text_color(fg)
                                        .overflow_hidden().flex().items_center().justify_center().text_size(px(19.))
                                        .font_weight(FontWeight::BOLD).child(avatar))
                                    .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(4.))
                                        .child(div().w_full().truncate().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD)
                                            .child(if name.is_empty() { "Seu perfil".to_string() } else { name }))
                                        .child(div().w_full().truncate().text_size(px(13.)).text_color(muted)
                                            .child(if email.is_empty() { "Adicione seu e-mail".to_string() } else { email }))
                                        .child(div().flex().items_center().gap(px(12.)).mt(px(4.))
                                            .child(div().id("account-choose-photo").cursor_pointer().text_size(px(12.))
                                                .text_color(fg).hover(move |style| style.text_color(muted))
                                                .on_click(cx.listener(|this, _, window, cx| this.choose_profile_photo(window, cx)))
                                                .child(if self.account_photo_loading { "Carregando..." } else if self.profile_photo.is_some() { "Alterar foto" } else { "Adicionar foto" }))
                                            .children((self.profile_photo.is_some() && !self.account_photo_loading).then(||
                                                div().id("account-remove-photo").cursor_pointer().text_size(px(12.))
                                                    .text_color(if dark { rgb(0xF1A194) } else { rgb(0xB33D32) })
                                                    .hover(move |style| style.text_color(if dark { rgb(0xFFC1B8) } else { rgb(0x87291F) }))
                                                    .on_click(cx.listener(|this, _, _, cx| this.remove_profile_photo(cx)))
                                                    .child("Remover foto"))))))
                                .child(div().w_full().h(px(1.)).bg(border))
                                .child(div().p(px(if compact { 14. } else { 24. })).flex().flex_col().gap(px(if compact { 10. } else { 18. }))
                                    .child(div().flex().flex_col().gap(px(4.))
                                        .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child("Informações pessoais"))
                                        .child(div().text_size(px(12.)).text_color(muted).child("Edite como seus dados aparecem no aplicativo.")))
                                    .child(div().flex().gap(px(16.)).when(stacked_fields, |row| row.flex_col())
                                        .child(field("Nome", "account-name", "Seu nome", self.account_name_input.downgrade(), self.account_name_input.focus_handle(cx), name_focused))
                                        .child(field("E-mail", "account-email", "Seu e-mail", self.account_email_input.downgrade(), self.account_email_input.focus_handle(cx), email_focused)))
                                    .children(warning.map(|message| div().px(px(12.)).py(px(10.)).rounded(px(8.))
                                        .bg(if dark { rgb(0x39231F) } else { rgb(0xFCEAE6) })
                                        .text_size(px(12.)).text_color(if dark { rgb(0xF1A194) } else { rgb(0xA43D2B) }).child(message)))
                                    .child(div().flex().items_center().justify_between().gap(px(12.))
                                        .child(div().text_size(px(12.)).text_color(muted)
                                            .child(if self.account_saved { "Alterações salvas." } else { "" }))
                                        .child(div().id("account-save").cursor_pointer().px(px(18.)).py(px(11.))
                                            .rounded(px(8.)).bg(cta).text_color(cta_text).text_size(px(13.)).font_weight(FontWeight::BOLD)
                                            .hover(move |style| style.bg(cta_hover)).active(move |style| style.bg(cta_pressed))
                                            .on_click(cx.listener(|this, _, _, cx| this.save_account(cx))).child("Salvar alterações")))))
                            .child(div().w_full().p(px(if compact { 12. } else { 20. })).rounded(px(12.)).border_1().border_color(border).bg(panel)
                                .flex().items_center().gap(px(14.))
                                .child(div().size(px(40.)).rounded(px(10.)).bg(raised).flex().items_center().justify_center()
                                    .child(icons::icon(icons::Icon::User, px(20.)).text_color(muted)))
                                .child(div().min_w(px(0.)).flex_1().flex().flex_col().gap(px(4.))
                                    .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child("Identificador da conta"))
                                    .child(div().text_size(px(12.)).text_color(muted).child("UID"))
                                    .child(div().w_full().truncate().text_size(px(12.)).text_color(fg).child(self.profile_uid.to_string()))))))
                    .into_any_element()
            },
        });
        if let Some(filter_popover) = filter_popover {
            root = root.child(filter_popover);
        }
        if self.editor_open {
            let description_max = self.description_scroll.max_offset().y;
            let description_height = px(68.);
            let description_scrollbar = if description_max > px(0.) {
                let thumb_height = (description_height
                    * (description_height / (description_height + description_max)))
                    .max(px(16.))
                    .min(description_height);
                let travel = description_height - thumb_height;
                let top = px(9.)
                    + travel
                        * ((-self.description_scroll.offset().y / description_max).clamp(0., 1.));
                let drag_planner = cx.entity().downgrade();
                let release_planner = cx.entity().downgrade();
                Some(
                    div()
                        .id("description-scrollbar")
                        .absolute()
                        .right(px(5.))
                        .top(top)
                        .w(px(7.))
                        .h(thumb_height)
                        .rounded_full()
                        .bg(strong)
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                this.description_scroll_drag = Some((
                                    event.position.y,
                                    this.description_scroll.offset().y,
                                    travel,
                                ));
                                cx.stop_propagation();
                            }),
                        )
                        .on_mouse_move_all(move |event: &MouseMoveEvent, phase, _, _, cx| {
                            if phase != DispatchPhase::Bubble || !event.dragging() {
                                return;
                            }
                            let _ = drag_planner.update(cx, |this, cx| {
                                if let Some((origin, offset, travel)) = this.description_scroll_drag
                                {
                                    if travel > px(0.) {
                                        let max = this.description_scroll.max_offset().y;
                                        let y = (offset
                                            - max * ((event.position.y - origin) / travel))
                                            .max(-max)
                                            .min(px(0.));
                                        this.description_scroll.set_offset(point(px(0.), y));
                                        cx.notify();
                                    }
                                }
                            });
                        })
                        .on_mouse_up_all(move |event: &MouseUpEvent, phase, _, _, cx| {
                            if phase == DispatchPhase::Capture && event.button == MouseButton::Left
                            {
                                let _ = release_planner.update(cx, |this, _| {
                                    this.description_scroll_drag = None;
                                });
                            }
                        })
                        .into_any_element(),
                )
            } else {
                None
            };
            let day_controls = div().flex().flex_wrap().gap(px(5.)).children(
                ["Seg", "Ter", "Qua", "Qui", "Sex", "Sáb", "Dom"]
                    .into_iter()
                    .enumerate()
                    .map(|(index, label)| {
                        let selected = self.draft_routine_days[index];
                        let keyboard_focused = self.editor_tab_stop == Some(EditorStop::Day(index));
                        div()
                            .id(SharedString::from(format!("routine-day-{index}")))
                            .cursor_pointer()
                            .px(px(8.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(if keyboard_focused {
                                fg
                            } else if selected {
                                strong
                            } else {
                                border
                            })
                            .bg(if selected { accent } else { raised })
                            .text_color(if selected { rgb(0x23262B) } else { fg })
                            .text_size(px(11.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.draft_routine_days[index] = !this.draft_routine_days[index];
                                this.editor_error = None;
                                cx.notify();
                            }))
                            .child(label)
                    })
                    .collect::<Vec<_>>(),
            );
            root = root.child(editor_panel(
                date_picker,
                self.date_picker_open,
                (window.bounds().size.height - titlebar::TITLEBAR_HEIGHT - px(32.)).max(px(200.)),
                (window.bounds().size.width - px(48.))
                    .min(px(460.))
                    .max(px(200.)),
                dark,
                compact,
                panel,
                raised,
                border,
                strong,
                fg,
                muted,
                accent,
                self.description_input.read(cx).as_str(),
                self.title_input.downgrade(),
                self.description_input.downgrade(),
                self.description_scroll.clone(),
                description_scrollbar,
                &self.draft_date,
                &self.draft_time,
                &self.draft_duration,
                self.draft_routine,
                self.draft_routine_once,
                &self.draft_routine_end,
                &self.draft_routine_interval,
                day_controls,
                self.editor_error.as_deref(),
                self.draft_space,
                self.active_field,
                self.draft_cursor,
                self.draft_select_all,
                self.editor.is_some(),
                self.editor_tab_stop,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.active_field = Field::Title;
                    this.date_picker_open = false;
                    this.editor_error = None;
                    cx.notify();
                }),
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.active_field = Field::Description;
                    this.date_picker_open = false;
                    this.editor_error = None;
                    cx.notify();
                }),
                cx.listener(|this, e, w, cx| this.field(Field::Title, e, w, cx)),
                cx.listener(|this, e, w, cx| this.field(Field::Description, e, w, cx)),
                cx.listener(|this, e, w, cx| this.open_date_picker(e, w, cx)),
                cx.listener(|this, _, _, cx| {
                    this.validate_field(Field::Date);
                    cx.notify();
                }),
                cx.listener(|this, e, w, cx| this.field(Field::Time, e, w, cx)),
                cx.listener(|this, _, _, cx| {
                    this.validate_field(Field::Time);
                    cx.notify();
                }),
                cx.listener(|this, e, w, cx| this.field(Field::Duration, e, w, cx)),
                cx.listener(|this, _, _, cx| {
                    this.validate_field(Field::Duration);
                    cx.notify();
                }),
                cx.listener(|this, _, _, cx| {
                    this.draft_routine = !this.draft_routine;
                    this.active_field = Field::Idle;
                    this.date_picker_open = false;
                    this.editor_error = None;
                    cx.notify();
                }),
                cx.listener(|this, _, _, cx| {
                    this.draft_routine_once = !this.draft_routine_once;
                    this.active_field = Field::Idle;
                    this.editor_error = None;
                    cx.notify();
                }),
                cx.listener(|this, e, w, cx| this.field(Field::Time, e, w, cx)),
                cx.listener(|this, e, w, cx| this.field(Field::RoutineEnd, e, w, cx)),
                cx.listener(|this, e, w, cx| this.field(Field::RoutineInterval, e, w, cx)),
                cx.listener(|this, e, w, cx| this.toggle_space(e, w, cx)),
                cx.listener(|this, e, w, cx| this.save(e, w, cx)),
                cx.listener(|this, e, w, cx| this.cancel(e, w, cx)),
                cx.listener(|this, e, w, cx| this.remove_task(e, w, cx)),
            ));
        }
        if let Some(settings_overlay) = self.settings_overlay.clone() {
            root = root.child(settings_overlay);
        }
        let task_action_menu = self
            .task_menu_open
            .filter(|index| *index < self.tasks.len() && !self.editor_open && !self.settings_open)
            .zip(self.task_menu_position)
            .map(|(index, position)| {
                let edit = cx.listener(move |this, event, window, cx| {
                    this.edit_task(index, event, window, cx);
                    cx.stop_propagation();
                });
                let delete = cx.listener(move |this, event, window, cx| {
                    this.delete_task_from_menu(index, event, window, cx);
                    cx.stop_propagation();
                });
                let close_menu = cx.listener(|this, _, _, cx| {
                    this.close_action_menu(cx);
                });
                let menu_width = px(132.);
                let left = position.x - menu_width - px(4.);
                let top = position.y;
                let danger = if dark { rgb(0xF1A194) } else { rgb(0xA43D2B) };
                let danger_hover = if dark { rgb(0x39231F) } else { rgb(0xFCEAE6) };
                let closing = self.action_menu_closing;
                let revision = self.action_menu_revision;
                div()
                    .id(SharedString::from(format!("task-menu-{index}")))
                    .absolute()
                    .left(left)
                    .top(top)
                    .w(menu_width)
                    .rounded(px(9.))
                    .border_1()
                    .border_color(border)
                    .bg(raised)
                    .shadow_lg()
                    .p(px(5.))
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .on_mouse_down_out(close_menu)
                    .child(task_menu_option("Editar", fg, hover, edit))
                    .child(task_menu_option("Excluir", danger, danger_hover, delete))
                    .with_animation(
                        SharedString::from(format!("action-menu-{revision}")),
                        Animation::new(StdDuration::from_millis(220)).with_easing(ease_in_out),
                        move |element, progress| {
                            let visible = if closing { 1. - progress } else { progress };
                            element.opacity(visible).top(top - px(6. * (1. - visible)))
                        },
                    )
            });
        if let Some(task_action_menu) = task_action_menu {
            root = root.child(task_action_menu);
        }
        if let Some((id, position)) = self
            .theme_menu_open
            .filter(|id| {
                self.custom_themes.iter().any(|theme| theme.id == *id)
                    && !self.editor_open
                    && !self.settings_open
            })
            .zip(self.theme_menu_position)
        {
            let edit = cx.listener(move |this, _, _, cx| {
                let theme = this
                    .custom_themes
                    .iter()
                    .find(|theme| theme.id == id)
                    .cloned();
                this.theme_menu_open = None;
                this.theme_menu_position = None;
                if let Some(theme) = theme {
                    this.open_theme_editor(Some(theme), cx);
                }
                cx.stop_propagation();
            });
            let delete = cx.listener(move |this, _, _, cx| {
                this.theme_menu_open = None;
                this.theme_menu_position = None;
                this.custom_themes.retain(|theme| theme.id != id);
                if this.active_custom_theme == Some(id) {
                    this.set_theme_mode(preferences::ThemeMode::Dark, false);
                } else {
                    this.persist_preferences();
                }
                cx.stop_propagation();
                cx.notify();
            });
            let close = cx.listener(|this, _, _, cx| this.close_action_menu(cx));
            let menu_width = px(132.);
            let left = position.x - menu_width - px(4.);
            let top = position.y;
            let danger = if dark { rgb(0xF1A194) } else { rgb(0xA43D2B) };
            let danger_hover = if dark { rgb(0x39231F) } else { rgb(0xFCEAE6) };
            let closing = self.action_menu_closing;
            let revision = self.action_menu_revision;
            root = root.child(
                div()
                    .id(SharedString::from(format!("theme-menu-{id}")))
                    .absolute()
                    .left(left)
                    .top(top)
                    .w(menu_width)
                    .rounded(px(9.))
                    .border_1()
                    .border_color(border)
                    .bg(raised)
                    .shadow_lg()
                    .p(px(5.))
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .on_mouse_down_out(close)
                    .child(task_menu_option("Editar", fg, hover, edit))
                    .child(task_menu_option("Excluir", danger, danger_hover, delete))
                    .with_animation(
                        SharedString::from(format!("theme-action-menu-{revision}")),
                        Animation::new(StdDuration::from_millis(220)).with_easing(ease_in_out),
                        move |element, progress| {
                            let visible = if closing { 1. - progress } else { progress };
                            element.opacity(visible).top(top - px(6. * (1. - visible)))
                        },
                    ),
            );
        }
        if self.startup_animation {
            root = root.child(startup_screen(dark, today, false, window.bounds().size));
        }
        root
    }
}

fn startup_screen(
    dark: bool,
    today: NaiveDate,
    repeat: bool,
    window_size: Size<Pixels>,
) -> impl IntoElement {
    let background = if dark { rgb(0x101214) } else { rgb(0xF5F6F7) };
    let panel = if dark { rgb(0x24282D) } else { rgb(0xFFFFFF) };
    let line = if dark { rgb(0x424A53) } else { rgb(0xDCE1E6) };
    let foreground = if dark { rgb(0xECEEF1) } else { rgb(0x22252A) };
    let muted = if dark { rgb(0xA5ABB4) } else { rgb(0x77808A) };
    let accent = rgb(0xE2675B);
    div()
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .child(div().w(px(340.)).h(px(330.)).relative().with_animation(
            if repeat {
                "startup-dart-preview"
            } else {
                "startup-dart"
            },
            if repeat {
                Animation::new(StdDuration::from_millis(2800)).repeat()
            } else {
                Animation::new(StdDuration::from_millis(2800))
            },
            move |element, progress| {
                let entrance = (progress / 0.22).clamp(0., 1.);
                let entrance = 1. - (1. - entrance).powi(3);
                let flight = ((progress - 0.24) / 0.12).clamp(0., 1.);
                let flight = flight * flight;
                let impact = ((progress - 0.36) / 0.16).clamp(0., 1.);
                let fade = ((0.78 - progress) / 0.12).clamp(0., 1.);
                let days = (0..21).map(|index| {
                    let selected = index == 16;
                    let number = (today + Duration::days(index as i64 - 16)).day();
                    div()
                        .absolute()
                        .left(px(18. + (index % 7) as f32 * 30.))
                        .top(px(64.
                            + (index / 7) as f32 * 31.
                            + ((index % 7) as f32 - 3.) * 1.5))
                        .size(px(28.))
                        .rounded(px(7.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(if selected {
                            lerp_rgba(panel, accent, impact)
                        } else {
                            panel
                        })
                        .text_color(if selected && impact > 0.5 {
                            rgb(0xFFFFFF)
                        } else {
                            muted
                        })
                        .text_size(px(11.))
                        .child(number.to_string())
                });
                let days = days.collect::<Vec<_>>();
                let calendar = div()
                    .absolute()
                    .left(px(48.))
                    .top(px(34. + (1. - entrance) * 15.))
                    .w(px(244.))
                    .h(px(196.))
                    .opacity(entrance)
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, _| {
                                let p = |x, y| bounds.origin + point(px(x), px(y));
                                let mut edge = PathBuilder::fill();
                                edge.move_to(p(20., 3.));
                                edge.line_to(p(224., 17.));
                                edge.cubic_bezier_to(p(235., 29.), p(231., 18.), p(235., 22.));
                                edge.line_to(p(235., 167.));
                                edge.cubic_bezier_to(p(224., 179.), p(235., 174.), p(231., 178.));
                                edge.line_to(p(20., 193.));
                                edge.cubic_bezier_to(p(3., 178.), p(10., 194.), p(3., 189.));
                                edge.line_to(p(3., 18.));
                                edge.cubic_bezier_to(p(20., 3.), p(3., 7.), p(10., 2.));
                                edge.close();
                                if let Ok(path) = edge.build() {
                                    window.paint_path(path, line);
                                }
                                let mut face = PathBuilder::fill();
                                face.move_to(p(23., 6.));
                                face.line_to(p(223., 20.));
                                face.cubic_bezier_to(p(232., 30.), p(229., 20.), p(232., 24.));
                                face.line_to(p(232., 166.));
                                face.cubic_bezier_to(p(223., 176.), p(232., 172.), p(229., 176.));
                                face.line_to(p(23., 190.));
                                face.cubic_bezier_to(p(10., 177.), p(15., 191.), p(10., 186.));
                                face.line_to(p(10., 19.));
                                face.cubic_bezier_to(p(23., 6.), p(10., 10.), p(15., 5.));
                                face.close();
                                if let Ok(path) = face.build() {
                                    window.paint_path(path, panel);
                                }
                                let mut divider = PathBuilder::stroke(px(1.));
                                divider.move_to(p(11., 51.));
                                divider.line_to(p(231., 60.));
                                if let Ok(path) = divider.build() {
                                    window.paint_path(path, line);
                                }
                            },
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(px(24.))
                            .top(px(23.))
                            .text_color(foreground)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(13.))
                            .child(month_pt(today)),
                    )
                    .child(
                        div().absolute().left(px(196.)).top(px(31.)).child(
                            icons::icon(icons::Icon::CalendarDays, px(17.)).text_color(muted),
                        ),
                    )
                    .children(days);
                let dart = svg()
                    .path("icons/dart.svg")
                    .size(px(48.))
                    .text_color(accent);
                element
                    .opacity(fade)
                    .child(calendar)
                    .child(
                        div()
                            .absolute()
                            .left(px(132. + (1. - flight) * 180.))
                            .top(px(149.))
                            .opacity(if progress < 0.24 { 0. } else { 1. })
                            .child(dart),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px(267.))
                            .w_full()
                            .text_center()
                            .text_color(foreground)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(20.))
                            .child("Daymark"),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px(296.))
                            .w_full()
                            .text_center()
                            .text_color(muted)
                            .text_size(px(12.))
                            .child("Organize o seu dia."),
                    )
            },
        ))
        .with_animation(
            if repeat {
                "startup-reveal-preview"
            } else {
                "startup-reveal"
            },
            if repeat {
                Animation::new(StdDuration::from_millis(2800)).repeat()
            } else {
                Animation::new(StdDuration::from_millis(2800))
            },
            move |element, progress| {
                let t = ((progress - 0.64) / 0.36).clamp(0., 1.);
                let expansion = t * t * (3. - 2. * t);
                let backdrop = (1. - (expansion * 1.35)).clamp(0., 1.);
                let width = window_size.width;
                let height = if repeat {
                    (window_size.height - titlebar::TITLEBAR_HEIGHT - titlebar::NAVIGATION_HEIGHT)
                        .max(px(0.))
                } else {
                    window_size.height
                };
                let start_x = (width - px(340.)) / 2. + px(48.);
                let start_y = (height - px(330.)) / 2. + px(34.);
                element
                    .bg(Rgba::new(
                        background.color.red,
                        background.color.green,
                        background.color.blue,
                        backdrop,
                    ))
                    .children((t > 0.).then(|| {
                        div()
                            .absolute()
                            .left(start_x * (1. - expansion))
                            .top(start_y * (1. - expansion))
                            .w(px(244.) + (width - px(244.)) * expansion)
                            .h(px(196.) + (height - px(196.)) * expansion)
                            .rounded(px(16. * (1. - expansion)))
                            .bg(panel)
                            .border_1()
                            .border_color(line)
                            .shadow_lg()
                            .opacity((1. - expansion).powf(1.7))
                    }))
            },
        )
}

struct SettingsOverlay {
    planner: Entity<Planner>,
    focus: FocusHandle,
    section: SettingsSection,
    _subscription: Subscription,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsSection {
    Appearance,
    Widget,
    System,
}

impl SettingsOverlay {
    fn new(planner: Entity<Planner>, cx: &mut Context<Self>) -> Self {
        let _subscription = cx.observe(&planner, |_, _, cx| cx.notify());
        Self {
            planner,
            focus: cx.focus_handle(),
            section: SettingsSection::Appearance,
            _subscription,
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.planner.update(cx, |planner, cx| {
            planner.close_settings(window, cx);
        });
    }
}

impl Focusable for SettingsOverlay {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SettingsOverlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let planner = self.planner.read(cx);
        themes::activate(
            planner
                .theme_draft
                .as_ref()
                .or(planner.active_theme_snapshot.as_ref())
                .or_else(|| {
                    planner
                        .active_custom_theme
                        .and_then(|id| planner.custom_themes.iter().find(|theme| theme.id == id))
                }),
        );
        let dark = planner.dark;
        let purple = planner
            .theme_draft
            .as_ref()
            .map(|theme| theme.base)
            .unwrap_or(planner.theme_mode)
            == preferences::ThemeMode::MidnightPurple;
        let startup_enabled = planner.startup_enabled;
        let startup_error = planner.startup_error.clone();
        let preferences_error = planner.preferences_error.clone();
        let compact_mode = planner.compact_mode;
        let corner = planner.widget_position;
        let widget_always_on_top = planner.widget_always_on_top;
        let panel = if purple {
            rgb(0x1C172B)
        } else if dark {
            rgb(0x1B1E22)
        } else {
            rgb(0xFFFFFF)
        };
        let raised = if purple {
            rgb(0x29213D)
        } else if dark {
            rgb(0x24282D)
        } else {
            rgb(0xF0F1F3)
        };
        let hover = if purple {
            rgb(0x382D51)
        } else if dark {
            rgb(0x2E3339)
        } else {
            rgb(0xE7E9EC)
        };
        let border = if purple {
            rgb(0x473A60)
        } else if dark {
            rgb(0x383D44)
        } else {
            rgb(0xD9DDE2)
        };
        let strong = if purple { rgb(0xA58AC9) } else { rgb(0xC8CDD4) };
        let fg = if purple {
            rgb(0xF0EBFA)
        } else if dark {
            rgb(0xECEEF1)
        } else {
            rgb(0x22252A)
        };
        let muted = if purple {
            rgb(0xB5AAC8)
        } else if dark {
            rgb(0xA5ABB4)
        } else {
            rgb(0x666D77)
        };
        let narrow_settings = window.bounds().size.width < px(560.);
        let header_left = if narrow_settings { px(20.) } else { px(70.) };
        let body_gutter = if narrow_settings { px(12.) } else { px(35.) };
        let content_inset = if narrow_settings { px(0.) } else { px(11.) };

        let theme_entity = self.planner.clone();
        let compact_entity = self.planner.clone();
        let widget_position_planner = self.planner.clone();
        let startup_entity = self.planner.clone();
        let always_on_top_entity = self.planner.clone();
        let close_entity = self.planner.clone();

        let settings_content = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(settings_section_page(
                self.section == SettingsSection::Appearance,
                settings_card(
                    "Aparência",
                    "Escolha o tema e a densidade da interface.",
                    panel,
                    border,
                    fg,
                    muted,
                    compact_mode,
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(12.))
                                .rounded(px(8.))
                                .bg(raised)
                                .px(px(12.))
                                .py(px(10.))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(3.))
                                        .child(
                                            text("Tema escuro").text_color(fg).text_size(px(13.)),
                                        )
                                        .child(
                                            text(if dark { "Escuro" } else { "Claro" })
                                                .text_color(muted)
                                                .text_size(px(11.)),
                                        ),
                                )
                                .child(settings_switch(
                                    "appearance-dark",
                                    "Tema escuro",
                                    dark,
                                    dark,
                                    move |enabled, window, cx| {
                                        let system_dark = matches!(
                                            window.appearance(),
                                            WindowAppearance::Dark | WindowAppearance::VibrantDark
                                        );
                                        let _ = theme_entity.update(cx, |planner, cx| {
                                            planner.set_theme_mode(
                                                if *enabled {
                                                    preferences::ThemeMode::Dark
                                                } else {
                                                    preferences::ThemeMode::Light
                                                },
                                                system_dark,
                                            );
                                            cx.notify();
                                        });
                                    },
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(12.))
                                .rounded(px(8.))
                                .bg(raised)
                                .px(px(12.))
                                .py(px(10.))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(3.))
                                        .child(
                                            text("Modo compacto").text_color(fg).text_size(px(13.)),
                                        )
                                        .child(
                                            text("Reduz os espaços da interface")
                                                .text_color(muted)
                                                .text_size(px(11.)),
                                        ),
                                )
                                .child(settings_switch(
                                    "appearance-compact",
                                    "Modo compacto",
                                    compact_mode,
                                    dark,
                                    move |enabled, _, cx| {
                                        let _ = compact_entity.update(cx, |planner, cx| {
                                            planner.compact_mode = *enabled;
                                            planner.persist_preferences();
                                            cx.notify();
                                        });
                                    },
                                )),
                        ),
                ),
            ))
            .child(settings_section_page(
                self.section == SettingsSection::Widget,
                settings_card(
                    "Widget",
                    "Escolha onde aparece o resumo.",
                    panel,
                    border,
                    fg,
                    muted,
                    compact_mode,
                    widget_position_selector(
                        corner,
                        widget_position_planner,
                        dark,
                        raised,
                        hover,
                        border,
                        strong,
                        fg,
                        muted,
                    ),
                ),
            ))
            .child(settings_section_page(
                self.section == SettingsSection::System,
                settings_card(
                    "Sistema",
                    "Comportamento do widget e inicialização.",
                    panel,
                    border,
                    fg,
                    muted,
                    compact_mode,
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .children(cfg!(windows).then(|| {
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .rounded(px(8.))
                                .bg(raised)
                                .px(px(12.))
                                .py(px(11.))
                                .child(
                                    text("Widget sempre no topo")
                                        .text_color(fg)
                                        .text_size(px(13.)),
                                )
                                .child(settings_switch(
                                    "widget-always-on-top-settings",
                                    "Widget sempre no topo",
                                    widget_always_on_top,
                                    dark,
                                    move |enabled, _, cx| {
                                        let _ = always_on_top_entity.update(cx, |planner, cx| {
                                            planner.set_widget_always_on_top(*enabled, cx)
                                        });
                                    },
                                ))
                        }))
                        .children(cfg!(windows).then(|| {
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .rounded(px(8.))
                                .bg(raised)
                                .px(px(12.))
                                .py(px(11.))
                                .child(
                                    text("Iniciar com Windows")
                                        .text_color(fg)
                                        .text_size(px(13.)),
                                )
                                .child(settings_switch(
                                    "windows-startup-settings",
                                    "Iniciar com Windows",
                                    startup_enabled,
                                    dark,
                                    move |enabled, _, cx| {
                                        let _ = startup_entity.update(cx, |planner, cx| {
                                            planner.set_startup(*enabled, cx)
                                        });
                                    },
                                ))
                        })),
                ),
            ))
            .children(startup_error.map(|error| {
                settings_section_page(
                    self.section == SettingsSection::System,
                    text(format!("Erro de inicialização: {error}"))
                        .text_color(rgb(0xB94A42))
                        .text_size(px(12.)),
                )
            }))
            .children(
                preferences_error
                    .map(|error| text(error).text_color(rgb(0xB94A42)).text_size(px(12.))),
            );

        let settings_nav = div()
            .w(px(40.))
            .ml(px(14.))
            .flex()
            .flex_col()
            .gap(px(if compact_mode { 5. } else { 11. }))
            .child(settings_nav_item(
                "settings-nav-appearance",
                "Aparência",
                icons::Icon::Themes,
                self.section == SettingsSection::Appearance,
                raised,
                hover,
                border,
                strong,
                fg,
                dark,
                cx.listener(|this, _, _, cx| {
                    this.section = SettingsSection::Appearance;
                    cx.notify();
                }),
            ))
            .child(settings_nav_item(
                "settings-nav-widget",
                "Widget",
                icons::Icon::Widget,
                self.section == SettingsSection::Widget,
                raised,
                hover,
                border,
                strong,
                fg,
                dark,
                cx.listener(|this, _, _, cx| {
                    this.section = SettingsSection::Widget;
                    cx.notify();
                }),
            ))
            .when(cfg!(windows), |nav| {
                nav.child(settings_nav_item(
                    "settings-nav-system",
                    "Sistema",
                    icons::Icon::System,
                    self.section == SettingsSection::System,
                    raised,
                    hover,
                    border,
                    strong,
                    fg,
                    dark,
                    cx.listener(|this, _, _, cx| {
                        this.section = SettingsSection::System;
                        cx.notify();
                    }),
                ))
            });

        let close_entity = close_entity.clone();
        let settings_card = settings_popup::settings_popup(
            div()
                .id("settings-popup-event-scope")
                .size_full()
                .flex()
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id("settings-icon-rail")
                        .w(px(69.))
                        .h_full()
                        .flex_col()
                        .items_start()
                        .pt(px(if compact_mode { 16. } else { 29. }))
                        .border_r_1()
                        .border_color(border)
                        .child(settings_nav),
                )
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .flex_col()
                        .child(
                            div()
                                .h(px(if compact_mode { 58. } else { 90. }))
                                .w_full()
                                .pl(header_left)
                                .pr(px(44.))
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    text("Configurações")
                                        .text_color(fg)
                                        .text_size(px(16.))
                                        .font_weight(FontWeight::SEMIBOLD),
                                ),
                        )
                        .child(
                            div()
                                .id("settings-content-scroll")
                                .flex_1()
                                .overflow_y_scroll()
                                .pl(body_gutter)
                                .pr(body_gutter)
                                .pt(px(if compact_mode { 10. } else { 20. }))
                                .pb(px(if compact_mode { 10. } else { 20. }))
                                .child(
                                    div()
                                        .pl(content_inset)
                                        .pr(content_inset)
                                        .pt(if narrow_settings || compact_mode {
                                            px(0.)
                                        } else {
                                            px(11.)
                                        })
                                        .child(settings_content),
                                ),
                        ),
                ),
            dark,
            compact_mode,
        );

        let settings_float_close = close_entity.clone();
        let settings_card = div()
            .relative()
            .w_full()
            .max_w(px(780.))
            .h_full()
            .max_h(px(if compact_mode { 500. } else { 640. }))
            .child(settings_card)
            .child(
                div()
                    .id("settings-close-floating")
                    .tab_index(0)
                    .absolute()
                    .top(px(3.))
                    .right(px(-42.))
                    .size(px(32.))
                    .rounded_full()
                    .border_1()
                    .border_color(border)
                    .bg(panel)
                    .shadow_lg()
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(muted)
                    .hover(move |style| style.bg(hover))
                    .on_click(move |_, window, cx| {
                        let _ = settings_float_close.update(cx, |planner, cx| {
                            planner.close_settings(window, cx);
                        });
                        cx.stop_propagation();
                    })
                    .child(icons::icon(icons::Icon::X, px(15.)).text_color(muted)),
            );

        div()
            .id("settings-blur-backdrop")
            .absolute()
            .top(titlebar::TITLEBAR_HEIGHT)
            .left(px(0.))
            .right(px(0.))
            .bottom(px(0.))
            .backdrop_blur(px(12.))
            .bg(rgba(0x00000030))
            .flex()
            .items_center()
            .justify_center()
            .track_focus(&self.focus)
            .occlude()
            .on_click(cx.listener(|this, _, window, cx| {
                this.close(window, cx);
                cx.stop_propagation();
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key.as_str() == "escape" {
                    this.close(window, cx);
                }
            }))
            .child(settings_card)
    }
}

struct WidgetWindow {
    planner: Entity<Planner>,
    display_bounds: Bounds<Pixels>,
    last_position: Option<(WidgetPosition, bool)>,
    #[cfg(windows)]
    drag_origin: Option<(usize, f32, i32, i32, i32, i32)>,
    #[cfg(windows)]
    snap_animation: Option<WidgetSnap>,
    _subscription: Subscription,
}

#[cfg(windows)]
struct WidgetSnap {
    hwnd: usize,
    start: (i32, i32),
    target: (i32, i32),
    started: std::time::Instant,
}

impl WidgetWindow {
    fn new(
        planner: Entity<Planner>,
        display_bounds: Bounds<Pixels>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.observe(&planner, |_, _, cx| cx.notify());
        cx.spawn(async move |this, cx| {
            let mut tick = 0u8;
            loop {
                cx.background_executor()
                    .timer(StdDuration::from_millis(25))
                    .await;
                if this
                    .update(cx, |this, cx| {
                        #[cfg(windows)]
                        this.update_drag(cx);
                        #[cfg(windows)]
                        this.update_snap();
                        tick = (tick + 1) % 40;
                        if tick == 0 {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Self {
            planner,
            display_bounds,
            last_position: None,
            #[cfg(windows)]
            drag_origin: None,
            #[cfg(windows)]
            snap_animation: None,
            _subscription: subscription,
        }
    }
}

#[cfg(windows)]
impl WidgetWindow {
    fn start_drag(&mut self, window: &mut Window) {
        use windows_sys::Win32::{
            Foundation::{POINT, RECT},
            UI::{
                Input::KeyboardAndMouse::SetCapture,
                WindowsAndMessaging::{GetCursorPos, GetWindowRect},
            },
        };
        let Some(hwnd) = native_window_handle(window) else {
            return;
        };
        let mut cursor = POINT { x: 0, y: 0 };
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if unsafe { GetCursorPos(&mut cursor) } == 0
            || unsafe { GetWindowRect(hwnd, &mut rect) } == 0
        {
            return;
        }
        self.snap_animation = None;
        self.drag_origin = Some((
            hwnd as usize,
            window.scale_factor(),
            cursor.x,
            cursor.y,
            rect.left,
            rect.top,
        ));
        unsafe {
            SetCapture(hwnd);
        }
    }

    fn update_drag(&mut self, cx: &mut Context<Self>) {
        use windows_sys::Win32::{
            Foundation::{POINT, RECT},
            UI::{
                Input::KeyboardAndMouse::{GetAsyncKeyState, ReleaseCapture, VK_LBUTTON},
                WindowsAndMessaging::{GetCursorPos, GetWindowRect},
            },
        };
        let Some((hwnd, scale_factor, cursor_x, cursor_y, left, top)) = self.drag_origin else {
            return;
        };
        let hwnd = hwnd as *mut std::ffi::c_void;
        let mut cursor = POINT { x: 0, y: 0 };
        if unsafe { GetCursorPos(&mut cursor) } != 0 {
            unsafe {
                SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    left + cursor.x - cursor_x,
                    top + cursor.y - cursor_y,
                    0,
                    0,
                    0x0001 | 0x0004 | 0x0010,
                );
            }
        }
        if unsafe { GetAsyncKeyState(VK_LBUTTON as i32) } < 0 {
            return;
        }
        self.drag_origin = None;
        unsafe {
            ReleaseCapture();
        }
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
            return;
        }
        let scale = f64::from(scale_factor);
        let center_x = (f64::from(rect.left) + f64::from(rect.right)) / (2. * scale);
        let center_y = (f64::from(rect.top) + f64::from(rect.bottom)) / (2. * scale);
        let compact = self.planner.read(cx).compact_mode;
        let position = [
            WidgetPosition::TopLeft,
            WidgetPosition::TopCenter,
            WidgetPosition::TopRight,
            WidgetPosition::MiddleLeft,
            WidgetPosition::MiddleRight,
            WidgetPosition::BottomLeft,
            WidgetPosition::BottomCenter,
            WidgetPosition::BottomRight,
        ]
        .into_iter()
        .min_by(|a, b| {
            let distance = |position| {
                let center = self.display_bounds.origin
                    + widget_bounds(self.display_bounds.size, position, compact).center();
                (center.x.to_f64() - center_x).powi(2) + (center.y.to_f64() - center_y).powi(2)
            };
            distance(*a).total_cmp(&distance(*b))
        })
        .unwrap_or(WidgetPosition::BottomRight);
        let local = widget_bounds(self.display_bounds.size, position, compact);
        let target = self.display_bounds.origin + local.origin;
        self.snap_animation = Some(WidgetSnap {
            hwnd: hwnd as usize,
            start: (rect.left, rect.top),
            target: (
                (target.x.to_f64() * scale).round() as i32,
                (target.y.to_f64() * scale).round() as i32,
            ),
            started: std::time::Instant::now(),
        });
        self.last_position = Some((position, compact));
        let _ = self.planner.update(cx, |planner, cx| {
            if planner.widget_position != position {
                planner.widget_position = position;
                planner.persist_preferences();
                cx.notify();
            }
        });
    }

    fn update_snap(&mut self) {
        let Some(snap) = &self.snap_animation else {
            return;
        };
        let progress = (snap.started.elapsed().as_secs_f32() / 0.28).clamp(0., 1.);
        let eased = 1. - (1. - progress).powi(3);
        let x = snap.start.0 as f32 + (snap.target.0 - snap.start.0) as f32 * eased;
        let y = snap.start.1 as f32 + (snap.target.1 - snap.start.1) as f32 * eased;
        unsafe {
            SetWindowPos(
                snap.hwnd as *mut std::ffi::c_void,
                std::ptr::null_mut(),
                x.round() as i32,
                y.round() as i32,
                0,
                0,
                0x0001 | 0x0004 | 0x0010,
            );
        }
        if progress >= 1. {
            self.snap_animation = None;
        }
    }
}

impl Render for WidgetWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Local::now().naive_local();
        let planner = self.planner.read(cx);
        themes::activate(
            planner
                .theme_draft
                .as_ref()
                .or(planner.active_theme_snapshot.as_ref())
                .or_else(|| {
                    planner
                        .active_custom_theme
                        .and_then(|id| planner.custom_themes.iter().find(|theme| theme.id == id))
                }),
        );
        let position = planner.widget_position;
        let mut eligible: Vec<(usize, &Task)> = planner
            .tasks
            .iter()
            .enumerate()
            .filter(|(index, task)| {
                task.routine.is_none()
                    && (!task.done || planner.completing_tasks.contains_key(index))
                    && task.date.is_some()
            })
            .collect();
        eligible.sort_by(|(_, a), (_, b)| a.date.cmp(&b.date).then(a.time.cmp(&b.time)));
        let tasks: Vec<WidgetTask> = eligible
            .into_iter()
            .map(|(source_index, task)| WidgetTask {
                source_index,
                time: format!(
                    "{} · {}",
                    task.time,
                    weekday_short_pt(task.date.expect("widget task date filtered"))
                ),
                title: task.title.clone(),
                done: task.done,
                checking: planner
                    .completing_tasks
                    .get(&source_index)
                    .is_some_and(|animation| animation.phase == CompletionPhase::Checking),
                exiting: planner
                    .completing_tasks
                    .get(&source_index)
                    .is_some_and(|animation| animation.phase == CompletionPhase::Exiting),
                imminent: task
                    .date
                    .and_then(|date| {
                        let minutes = time_minutes(&task.time);
                        date.and_hms_opt(minutes / 60, minutes % 60, 0)
                    })
                    .is_some_and(|scheduled| {
                        let remaining = scheduled - now;
                        remaining <= Duration::minutes(1)
                    }),
            })
            .collect();
        let dark = planner.dark;
        let purple = planner
            .theme_draft
            .as_ref()
            .map(|theme| theme.base)
            .unwrap_or(planner.theme_mode)
            == preferences::ThemeMode::MidnightPurple;
        let hovered_control = planner.widget_hovered;
        if self.last_position != Some((position, planner.compact_mode)) {
            let local = widget_bounds(self.display_bounds.size, position, planner.compact_mode);
            let screen_bounds = Bounds::new(self.display_bounds.origin + local.origin, local.size);
            #[cfg(windows)]
            set_native_window_bounds(window, screen_bounds);
            self.last_position = Some((position, planner.compact_mode));
        }

        let hover_planner = self.planner.clone();
        let async_app = cx.to_async();
        let action_planner = self.planner.clone();
        let widget = compact_widget(
            tasks,
            dark,
            purple,
            planner.compact_mode,
            hovered_control,
            cx.listener(|this, event: &MouseDownEvent, window, cx| {
                if event.button != MouseButton::Left {
                    return;
                }
                #[cfg(windows)]
                this.start_drag(window);
                cx.stop_propagation();
            }),
            move |hovered| {
                let planner = hover_planner.clone();
                async_app
                    .spawn(async move |cx| {
                        let _ = planner.update(cx, |this, cx| {
                            this.set_widget_hovered(hovered, cx);
                        });
                    })
                    .detach();
            },
            move |action, window, cx| {
                let _ = action_planner.update(cx, |this, cx| {
                    match action {
                        WidgetAction::ToggleDone(index) => {
                            this.toggle_task_done(*index, true, cx);
                        }
                        WidgetAction::AddTask => {
                            #[cfg(windows)]
                            if let Some(tray) = &this._tray {
                                tray.show_main();
                            }
                            this.open_editor(None, window, cx);
                        }
                    }
                    cx.notify();
                });
            },
        );
        widget
    }
}

#[cfg(windows)]
type WidgetSubclassProc = Option<
    unsafe extern "system" fn(*mut std::ffi::c_void, u32, usize, isize, usize, usize) -> isize,
>;

#[cfg(windows)]
const WM_CLOSE: u32 = 0x0010;
#[cfg(windows)]
const WM_NCDESTROY: u32 = 0x0082;
#[cfg(windows)]
const WIDGET_SUBCLASS_ID: usize = 0x4441_4457;

#[cfg(windows)]
#[link(name = "comctl32")]
unsafe extern "system" {
    fn SetWindowSubclass(
        hwnd: *mut std::ffi::c_void,
        proc: WidgetSubclassProc,
        subclass_id: usize,
        ref_data: usize,
    ) -> i32;
    fn RemoveWindowSubclass(
        hwnd: *mut std::ffi::c_void,
        proc: WidgetSubclassProc,
        subclass_id: usize,
    ) -> i32;
    fn DefSubclassProc(
        hwnd: *mut std::ffi::c_void,
        message: u32,
        wparam: usize,
        lparam: isize,
    ) -> isize;
}

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn ShowWindow(hwnd: *mut std::ffi::c_void, command: i32) -> i32;
    fn IsWindow(hwnd: *mut std::ffi::c_void) -> i32;
    fn IsWindowVisible(hwnd: *mut std::ffi::c_void) -> i32;
    fn SetForegroundWindow(hwnd: *mut std::ffi::c_void) -> i32;
    fn SetWindowPos(
        hwnd: *mut std::ffi::c_void,
        insert_after: *mut std::ffi::c_void,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        flags: u32,
    ) -> i32;
}

#[cfg(windows)]
#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: *mut std::ffi::c_void,
        attribute: u32,
        value: *const std::ffi::c_void,
        value_size: u32,
    ) -> i32;
}

#[cfg(windows)]
fn hide_widget_from_taskbar(hwnd: *mut std::ffi::c_void) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, SetWindowLongPtrW, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
    };
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_FRAMECHANGED: u32 = 0x0020;
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let style = (style & !(WS_EX_APPWINDOW as isize)) | WS_EX_TOOLWINDOW as isize;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style);
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOSIZE | SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

#[cfg(windows)]
fn hide_native_window_border(hwnd: *mut std::ffi::c_void) {
    const DWMWA_BORDER_COLOR: u32 = 34;
    const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;
    let color = DWMWA_COLOR_NONE;
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&color as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
    }
}

#[cfg(windows)]
fn set_native_window_topmost(hwnd: *mut std::ffi::c_void, topmost: bool) {
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOACTIVATE: u32 = 0x0010;
    let insert_after = if topmost {
        (-1isize) as *mut std::ffi::c_void
    } else {
        (-2isize) as *mut std::ffi::c_void
    };
    unsafe {
        SetWindowPos(
            hwnd,
            insert_after,
            0,
            0,
            0,
            0,
            SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE,
        );
    }
}

#[cfg(windows)]
fn protect_widget_window(hwnd: *mut std::ffi::c_void, main_hwnd: *mut std::ffi::c_void) -> bool {
    unsafe {
        SetWindowSubclass(
            hwnd,
            Some(widget_window_proc),
            WIDGET_SUBCLASS_ID,
            main_hwnd as usize,
        ) != 0
    }
}

#[cfg(windows)]
unsafe extern "system" fn widget_window_proc(
    hwnd: *mut std::ffi::c_void,
    message: u32,
    wparam: usize,
    lparam: isize,
    _subclass_id: usize,
    ref_data: usize,
) -> isize {
    if message == WM_CLOSE {
        unsafe {
            ShowWindow(hwnd, 0);
            let main_hwnd = ref_data as *mut std::ffi::c_void;
            if !main_hwnd.is_null() && IsWindow(main_hwnd) != 0 && IsWindowVisible(main_hwnd) == 0 {
                ShowWindow(main_hwnd, 9);
                SetForegroundWindow(main_hwnd);
            }
        }
        return 0;
    }
    if message == WM_NCDESTROY {
        unsafe { RemoveWindowSubclass(hwnd, Some(widget_window_proc), WIDGET_SUBCLASS_ID) };
    }
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

#[cfg(windows)]
fn native_window_handle(window: &Window) -> Option<*mut std::ffi::c_void> {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return None;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return None;
    };
    Some(handle.hwnd.get() as *mut std::ffi::c_void)
}

#[cfg(windows)]
fn show_native_window(window: &Window) {
    let Some(hwnd) = native_window_handle(window) else {
        return;
    };
    show_native_handle(hwnd);
}

#[cfg(windows)]
fn show_native_handle(hwnd: *mut std::ffi::c_void) {
    unsafe {
        ShowWindow(hwnd, 5);
    }
}

#[cfg(windows)]
fn set_native_handle_bounds(
    hwnd: *mut std::ffi::c_void,
    bounds: Bounds<Pixels>,
    scale_factor: f32,
    flags: u32,
) {
    let scale = f64::from(scale_factor);
    let origin = bounds.origin;
    let width = bounds.size.width;
    let height = bounds.size.height;
    unsafe {
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            (origin.x.to_f64() * scale).round() as i32,
            (origin.y.to_f64() * scale).round() as i32,
            (width.to_f64() * scale).round() as i32,
            (height.to_f64() * scale).round() as i32,
            flags,
        );
    }
}

#[cfg(windows)]
fn set_native_window_bounds(window: &Window, bounds: Bounds<Pixels>) {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    set_native_handle_bounds(
        handle.hwnd.get() as *mut std::ffi::c_void,
        bounds,
        window.scale_factor(),
        0x0014,
    );
}

fn time_minutes(value: &str) -> u32 {
    let mut parts = value.split(':');
    let h = parts
        .next()
        .and_then(|x| x.parse::<u32>().ok())
        .unwrap_or(0);
    let m = parts
        .next()
        .and_then(|x| x.parse::<u32>().ok())
        .unwrap_or(0);
    h * 60 + m
}

fn task_group_rank(task: &Task, today: NaiveDate, completing: bool) -> u8 {
    if task.done && !completing {
        4
    } else {
        match task.date {
            Some(date) if date < today => 0,
            Some(date) if date == today => 1,
            Some(_) => 2,
            None => 3,
        }
    }
}

fn task_group_name(task: &Task, today: NaiveDate, completing: bool) -> &'static str {
    match task_group_rank(task, today, completing) {
        0 => "Anteriores",
        1 => "Hoje",
        2 => "Próximas",
        3 => "Sem data",
        _ => "Concluídas",
    }
}

fn date_label_for(date: NaiveDate) -> String {
    format!("{} {}", date.day(), month_pt(date))
}

fn settings_section_page(visible: bool, content: impl IntoElement + 'static) -> impl IntoElement {
    div()
        .w_full()
        .when(visible, |page| page.child(content))
        .when(!visible, |page| page.hidden())
}

fn settings_nav_item(
    id: &'static str,
    label: &'static str,
    icon: icons::Icon,
    selected: bool,
    raised: Rgba,
    hover: Rgba,
    border: Rgba,
    strong: Rgba,
    fg: Rgba,
    dark: bool,
    click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement + 'static {
    div()
        .id(id)
        .tab_index(0)
        .cursor_pointer()
        .aria_label(label)
        .size(px(40.))
        .rounded(px(10.))
        .border_1()
        .border_color(if selected { strong } else { border })
        .bg(if selected { raised } else { rgba(0x00000000) })
        .flex()
        .items_center()
        .justify_center()
        .text_color(fg)
        .tooltip(move |_, cx| cx.new(|_| SettingsTooltip { label, dark }).into())
        .hover(move |style| {
            style
                .bg(if selected { raised } else { hover })
                .border_color(strong)
        })
        .focus(move |style| style.bg(raised).border_color(strong))
        .on_click(click)
        .child(icons::icon(icon, px(19.)).text_color(fg))
}

struct SettingsTooltip {
    label: &'static str,
    dark: bool,
}

impl Render for SettingsTooltip {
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

fn settings_switch(
    id: impl Into<SharedString>,
    label: &'static str,
    checked: bool,
    dark: bool,
    on_change: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> BaseSwitch {
    let id = id.into();
    BaseSwitch::new(id.clone())
        .aria_label(label)
        .checked(checked)
        .on_change(on_change)
        .relative()
        .w(px(62.))
        .h(px(32.))
        .flex_shrink_0()
        .rounded_full()
        .cursor_pointer()
        .border_1()
        .border_color(if dark { rgb(0x15171A) } else { rgb(0xB9BCC1) })
        .focus(|style| style.border_color(rgb(0x8DC9A1)))
        .with_state(move |base, on, _| {
            let track_off = if dark { rgb(0x30343A) } else { rgb(0xD0D2D5) };
            let track_on = if dark { rgb(0x3F7052) } else { rgb(0x83BD94) };
            let knob_color = if dark { rgb(0xE2E0DC) } else { rgb(0xF8F8F7) };
            let inactive_dot = if dark { rgb(0x85817D) } else { rgb(0xB4B3B0) };
            let active_dot = rgb(0x4F9D68);
            let front_id = SharedString::from(format!("{id}-fluid-front"));
            let back_id = SharedString::from(format!("{id}-fluid-back"));
            let target = if on { 1.0_f32 } else { 0.0_f32 };
            let knob = div()
                .absolute()
                .top(px(0.))
                .left(px(0.))
                .w(px(60.))
                .h(px(30.))
                .with_spring(
                    front_id,
                    SpringAnimation::new(spring(340., 27., 1.)).to(target),
                    move |element, front: f32| {
                        element.child(div().size_full().with_spring(
                            back_id,
                            SpringAnimation::new(spring(185., 22., 1.)).to(target),
                            move |element, back: f32| {
                                let front = 15. + 30. * front.clamp(-0.025, 1.025);
                                let back = 15. + 30. * back.clamp(-0.025, 1.025);
                                let mix = ((front + back) / 60. - 0.5).clamp(0., 1.);
                                let track = lerp_rgba(track_off, track_on, mix);
                                let dot_color = lerp_rgba(inactive_dot, active_dot, mix);
                                element.child(
                                    canvas(
                                        |_, _, _| (),
                                        move |bounds, _, window, _| {
                                            let left = front.min(back);
                                            let right = front.max(back);
                                            let distance = right - left;
                                            let center = (front + back) / 2.;
                                            let p = |x, y| bounds.origin + point(px(x), px(y));
                                            window.paint_quad(
                                                PaintQuad::new(bounds)
                                                    .background(track)
                                                    .corner_radii(px(15.)),
                                            );
                                            let mut shape = PathBuilder::fill();
                                            shape.move_to(p(left, 3.));
                                            shape.cubic_bezier_to(
                                                p(right, 3.),
                                                p(left + distance * 0.33, 3.),
                                                p(right - distance * 0.33, 3.),
                                            );
                                            shape.cubic_bezier_to(
                                                p(right, 27.),
                                                p(right + 16., 3.),
                                                p(right + 16., 27.),
                                            );
                                            shape.cubic_bezier_to(
                                                p(left, 27.),
                                                p(right - distance * 0.33, 27.),
                                                p(left + distance * 0.33, 27.),
                                            );
                                            shape.cubic_bezier_to(
                                                p(left, 3.),
                                                p(left - 16., 27.),
                                                p(left - 16., 3.),
                                            );
                                            shape.close();
                                            if let Ok(path) = shape.build() {
                                                window.paint_path(path, knob_color);
                                            }
                                            window.paint_quad(
                                                PaintQuad::new(Bounds::centered_at(
                                                    p(center - 1., 7.),
                                                    size(px(8.), px(2.)),
                                                ))
                                                .background(Rgba::new(1., 1., 1., 0.32))
                                                .corner_radii(px(1.)),
                                            );
                                            window.paint_quad(
                                                PaintQuad::new(Bounds::centered_at(
                                                    p(center, 15.),
                                                    size(px(6.), px(6.)),
                                                ))
                                                .background(dot_color)
                                                .corner_radii(px(3.)),
                                            );
                                        },
                                    )
                                    .size_full(),
                                )
                            },
                        ))
                    },
                );
            base.bg(track_off)
                .shadow(vec![
                    BoxShadow::new(px(0.), px(1.), rgba(0x00000050))
                        .blur_radius(px(3.))
                        .inset(),
                ])
                .child(knob)
        })
}

fn settings_card(
    title: &'static str,
    description: &'static str,
    panel: Rgba,
    border: Rgba,
    fg: Rgba,
    muted: Rgba,
    compact: bool,
    content: impl IntoElement + 'static,
) -> impl IntoElement {
    div()
        .w_full()
        .rounded(px(12.))
        .border_1()
        .border_color(border)
        .bg(panel)
        .p(px(if compact { 11. } else { 18. }))
        .flex()
        .flex_col()
        .gap(px(if compact { 5. } else { 8. }))
        .child(
            text(title)
                .text_color(fg)
                .text_size(px(16.))
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(text(description).text_color(muted).text_size(px(12.)))
        .child(content)
}

fn widget_position_selector(
    selected: WidgetPosition,
    planner: Entity<Planner>,
    dark: bool,
    raised: Rgba,
    hover: Rgba,
    border: Rgba,
    strong: Rgba,
    fg: Rgba,
    muted: Rgba,
) -> impl IntoElement {
    let positions = [
        [
            (
                "widget-top-left",
                "Superior esquerdo",
                Some(WidgetPosition::TopLeft),
            ),
            (
                "widget-top-center",
                "Centro superior",
                Some(WidgetPosition::TopCenter),
            ),
            (
                "widget-top-right",
                "Superior direito",
                Some(WidgetPosition::TopRight),
            ),
        ],
        [
            (
                "widget-middle-left",
                "Meio esquerdo",
                Some(WidgetPosition::MiddleLeft),
            ),
            ("widget-middle-empty", "", None),
            (
                "widget-middle-right",
                "Meio direito",
                Some(WidgetPosition::MiddleRight),
            ),
        ],
        [
            (
                "widget-bottom-left",
                "Inferior esquerdo",
                Some(WidgetPosition::BottomLeft),
            ),
            (
                "widget-bottom-center",
                "Centro inferior",
                Some(WidgetPosition::BottomCenter),
            ),
            (
                "widget-bottom-right",
                "Inferior direito",
                Some(WidgetPosition::BottomRight),
            ),
        ],
    ];
    let label = positions
        .iter()
        .flatten()
        .find_map(|(_, label, position)| (*position == Some(selected)).then_some(*label))
        .unwrap_or("");
    let rows = positions.into_iter().map(|row| {
        let planner = planner.clone();
        div()
            .flex()
            .gap(px(8.))
            .children(row.into_iter().map(move |(id, label, position)| {
                let Some(position) = position else {
                    return div().flex_1().h(px(34.)).into_any_element();
                };
                let active = selected == position;
                let mouse_planner = planner.clone();
                let keyboard_planner = planner.clone();
                div()
                    .id(id)
                    .tab_index(0)
                    .aria_label(label)
                    .cursor_pointer()
                    .flex_1()
                    .h(px(34.))
                    .relative()
                    .rounded(px(7.))
                    .border_1()
                    .border_color(border)
                    .bg(raised)
                    .hover(move |style| style.bg(hover).border_color(strong))
                    .focus(move |style| style.border_color(fg))
                    .tooltip(move |_, cx| cx.new(|_| SettingsTooltip { label, dark }).into())
                    .on_click(move |_, _, cx| {
                        let _ = mouse_planner
                            .update(cx, |planner, cx| planner.set_widget_position(position, cx));
                    })
                    .on_key_down(move |event: &KeyDownEvent, _, cx| {
                        if !event.is_held
                            && matches!(event.keystroke.key.as_str(), "enter" | "space" | " ")
                        {
                            let _ = keyboard_planner.update(cx, |planner, cx| {
                                planner.set_widget_position(position, cx)
                            });
                            cx.stop_propagation();
                        }
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().absolute().inset_0().rounded(px(6.)).with_spring(
                        SharedString::from(format!("{id}-selection")),
                        SpringAnimation::new(spring(230., 23., 1.)).to(if active {
                            1.0_f32
                        } else {
                            0.0_f32
                        }),
                        move |element, amount: f32| {
                            element.bg(strong).opacity(amount.clamp(0., 1.))
                        },
                    ))
                    .child(div().with_spring(
                        SharedString::from(format!("{id}-widget")),
                        SpringAnimation::new(spring(230., 23., 1.)).to(if active {
                            1.0_f32
                        } else {
                            0.0_f32
                        }),
                        move |element, amount: f32| {
                            let amount = amount.clamp(0., 1.);
                            let selected_color = if dark { rgb(0x24282D) } else { rgb(0xFFFFFF) };
                            element
                                .w(px(22. + 4. * amount))
                                .h(px(10. + 2. * amount))
                                .rounded(px(3.))
                                .bg(lerp_rgba(border, selected_color, amount))
                        },
                    ))
                    .into_any_element()
            }))
    });
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(10.))
        .child(
            div()
                .w_full()
                .max_w(px(340.))
                .p(px(12.))
                .rounded(px(12.))
                .border_1()
                .border_color(border)
                .bg(raised)
                .flex()
                .flex_col()
                .gap(px(8.))
                .children(rows),
        )
        .child(
            div()
                .text_size(px(12.))
                .text_color(muted)
                .child(format!("Posição selecionada: {label}")),
        )
}

fn first_of_month(date: NaiveDate) -> NaiveDate {
    date.with_day(1).unwrap_or(date)
}

fn agenda_calendar_metrics(month: NaiveDate, compact: bool, height: Pixels) -> (usize, f32) {
    let first = month - Duration::days(month.weekday().num_days_from_monday() as i64);
    let last = shift_month(month, 1) - Duration::days(1);
    let weeks = ((last - first).num_days() as usize / 7) + 1;
    let reserved = if compact { 250. } else { 300. };
    // A shared row keeps the same height in adjacent months, including during
    // transitions between months with different numbers of weeks.
    let day_height =
        ((height.to_f64() as f32 - reserved) / 6. - 6.).clamp(20., if compact { 58. } else { 82. });
    (weeks, day_height)
}

fn shift_month(date: NaiveDate, amount: i32) -> NaiveDate {
    let month_index = date.year() * 12 + date.month0() as i32 + amount;
    let year = month_index.div_euclid(12);
    let month = month_index.rem_euclid(12) as u32 + 1;
    NaiveDate::from_ymd_opt(year, month, 1).unwrap_or(first_of_month(date))
}

fn widget_position_from_preference(value: &str) -> WidgetPosition {
    match value {
        "TopLeft" => WidgetPosition::TopLeft,
        "TopCenter" => WidgetPosition::TopCenter,
        "TopRight" => WidgetPosition::TopRight,
        "MiddleLeft" => WidgetPosition::MiddleLeft,
        "MiddleRight" => WidgetPosition::MiddleRight,
        "BottomLeft" => WidgetPosition::BottomLeft,
        "BottomCenter" => WidgetPosition::BottomCenter,
        "BottomRight" => WidgetPosition::BottomRight,
        _ => WidgetPosition::BottomRight,
    }
}

fn preference_from_widget_position(position: WidgetPosition) -> &'static str {
    match position {
        WidgetPosition::TopLeft => "TopLeft",
        WidgetPosition::TopCenter => "TopCenter",
        WidgetPosition::TopRight => "TopRight",
        WidgetPosition::MiddleLeft => "MiddleLeft",
        WidgetPosition::MiddleRight => "MiddleRight",
        WidgetPosition::BottomLeft => "BottomLeft",
        WidgetPosition::BottomCenter => "BottomCenter",
        WidgetPosition::BottomRight => "BottomRight",
    }
}

fn weekday_short_pt(date: NaiveDate) -> &'static str {
    match date.weekday().num_days_from_monday() {
        0 => "Seg",
        1 => "Ter",
        2 => "Qua",
        3 => "Qui",
        4 => "Sex",
        5 => "Sáb",
        _ => "Dom",
    }
}

fn month_pt(date: NaiveDate) -> &'static str {
    match date.month() {
        1 => "janeiro",
        2 => "fevereiro",
        3 => "março",
        4 => "abril",
        5 => "maio",
        6 => "junho",
        7 => "julho",
        8 => "agosto",
        9 => "setembro",
        10 => "outubro",
        11 => "novembro",
        _ => "dezembro",
    }
}

fn lerp_rgba(from: Rgba, to: Rgba, amount: f32) -> Rgba {
    let amount = amount.clamp(0.0, 1.0);
    Rgba::new(
        from.color.red + (to.color.red - from.color.red) * amount,
        from.color.green + (to.color.green - from.color.green) * amount,
        from.color.blue + (to.color.blue - from.color.blue) * amount,
        from.alpha + (to.alpha - from.alpha) * amount,
    )
}

fn filter_section(label: &'static str, _raised: Rgba, fg: Rgba) -> Div {
    div().flex().flex_col().gap(px(4.)).child(
        text(label)
            .text_color(fg)
            .text_size(px(11.))
            .font_weight(FontWeight::BOLD),
    )
}

fn animated_add_button(
    id: &'static str,
    kind: AddButtonKind,
    hovered: bool,
    pressed: bool,
    base: Rgba,
    hover: Rgba,
    pressed_color: Rgba,
    foreground: Rgba,
    focus_border: Rgba,
    cx: &Context<Planner>,
) -> impl IntoElement + 'static {
    let release_planner = cx.entity().downgrade();
    let visual = div().size_full().with_spring(
        SharedString::from(format!("{id}-hover-motion")),
        SpringAnimation::new(spring(280., 24., 1.)).to(if hovered { 1.0_f32 } else { 0.0_f32 }),
        move |element, hover_progress: f32| {
            element.child(div().size_full().with_spring(
                SharedString::from(format!("{id}-press-motion")),
                SpringAnimation::new(spring(420., 25., 1.)).to(if pressed {
                    1.0_f32
                } else {
                    0.0_f32
                }),
                move |element, press_progress: f32| {
                    let h = hover_progress.clamp(0., 1.);
                    let p = press_progress.clamp(0., 1.);
                    let side = 40. + h * 1.5 - p * 4.5;
                    let inset = (40. - side) / 2.;
                    let color = lerp_rgba(lerp_rgba(base, hover, h), pressed_color, p);
                    element.relative().child(
                        div()
                            .absolute()
                            .left(px(inset))
                            .top(px(inset - h * 1.5 + p))
                            .size(px(side))
                            .rounded(px(10. - p))
                            .bg(color)
                            .shadow(vec![
                                BoxShadow::new(
                                    px(0.),
                                    px(1. + h * 3.),
                                    Rgba::new(0., 0., 0., 0.10 + h * 0.14),
                                )
                                .blur_radius(px(3. + h * 7.)),
                            ])
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(foreground)
                            .font_weight(FontWeight::BOLD)
                            .text_size(px(20. + h - p))
                            .child("+"),
                    )
                },
            ))
        },
    );
    div()
        .id(id)
        .tab_index(0)
        .cursor_pointer()
        .size(px(40.))
        .relative()
        .rounded(px(10.))
        .focus(move |style| style.border_1().border_color(focus_border))
        .on_hover(cx.listener(move |this, over: &bool, _, cx| {
            let next = if *over {
                Some(kind)
            } else if this.add_button_hovered == Some(kind) {
                None
            } else {
                this.add_button_hovered
            };
            if this.add_button_hovered != next {
                this.add_button_hovered = next;
                cx.notify();
            }
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                this.add_button_pressed = Some(kind);
                cx.notify();
            }),
        )
        .on_mouse_up_all(move |event: &MouseUpEvent, phase, _, _, cx| {
            if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                let _ = release_planner.update(cx, |this, cx| {
                    if this.add_button_pressed == Some(kind) {
                        this.add_button_pressed = None;
                        cx.notify();
                    }
                });
            }
        })
        .on_click(cx.listener(move |this, event, window, cx| match kind {
            AddButtonKind::Task => this.add(event, window, cx),
            AddButtonKind::Theme => this.open_theme_editor(None, cx),
        }))
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space" | " ") {
                match kind {
                    AddButtonKind::Task => {
                        this.task_menu_open = None;
                        this.task_menu_position = None;
                        this.open_editor(None, window, cx);
                    }
                    AddButtonKind::Theme => this.open_theme_editor(None, cx),
                }
                cx.stop_propagation();
                cx.notify();
            }
        }))
        .child(visual)
}

fn pagination_controls(
    id: &'static str,
    page: usize,
    pages: usize,
    fg: Rgba,
    muted: Rgba,
    raised: Rgba,
    hover: Rgba,
    previous: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    next: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .mt(px(10.))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(12.))
        .child(
            div()
                .id(SharedString::from(format!("{id}-previous")))
                .px(px(12.))
                .py(px(7.))
                .rounded(px(7.))
                .bg(raised)
                .text_size(px(12.))
                .text_color(if page > 0 { fg } else { muted })
                .when(page > 0, |element| {
                    element
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover))
                        .on_click(previous)
                })
                .child("Anterior"),
        )
        .child(div().text_size(px(12.)).text_color(muted).child(format!(
            "Página {} de {}",
            page + 1,
            pages
        )))
        .child(
            div()
                .id(SharedString::from(format!("{id}-next")))
                .px(px(12.))
                .py(px(7.))
                .rounded(px(7.))
                .bg(raised)
                .text_size(px(12.))
                .text_color(if page + 1 < pages { fg } else { muted })
                .when(page + 1 < pages, |element| {
                    element
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover))
                        .on_click(next)
                })
                .child("Próxima"),
        )
}

fn action_menu_dots(
    id: String,
    active: bool,
    closing: bool,
    revision: u64,
    color: Rgba,
) -> AnyElement {
    fn dots(progress: f32, color: Rgba) -> Div {
        let halo = Rgba::new(
            color.color.red,
            color.color.green,
            color.color.blue,
            progress * 0.12,
        );
        div()
            .relative()
            .size(px(18.))
            .rounded_full()
            .bg(halo)
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let center = bounds.origin + point(px(9.), px(9.));
                        let dot_color = Rgba::new(
                            color.color.red,
                            color.color.green,
                            color.color.blue,
                            color.alpha * (1. - progress),
                        );
                        for index in -1..=1 {
                            let point =
                                center + point(px(index as f32 * 5. * (1. - progress)), px(0.));
                            window.paint_quad(
                                PaintQuad::new(Bounds::centered_at(point, size(px(3.), px(3.))))
                                    .background(dot_color)
                                    .corner_radii(px(1.5)),
                            );
                        }
                        if progress > 0. {
                            let cross_color = Rgba::new(
                                color.color.red,
                                color.color.green,
                                color.color.blue,
                                color.alpha * progress,
                            );
                            let extent = px(4. * progress);
                            for direction in [-1., 1.] {
                                let start = center + point(-extent, extent * direction);
                                let end = center + point(extent, -extent * direction);
                                let mut stroke = PathBuilder::stroke(px(2.));
                                stroke.move_to(start);
                                stroke.line_to(end);
                                if let Ok(path) = stroke.build() {
                                    window.paint_path(path, cross_color);
                                }
                                for point in [start, end] {
                                    window.paint_quad(
                                        PaintQuad::new(Bounds::centered_at(
                                            point,
                                            size(px(2.), px(2.)),
                                        ))
                                        .background(cross_color)
                                        .corner_radii(px(1.)),
                                    );
                                }
                            }
                        }
                    },
                )
                .size_full(),
            )
    }
    if active {
        div()
            .size(px(18.))
            .with_animation(
                SharedString::from(format!("menu-dots-{id}-{revision}")),
                Animation::new(StdDuration::from_millis(220)).with_easing(ease_in_out),
                move |element, progress| {
                    element.child(dots(if closing { 1. - progress } else { progress }, color))
                },
            )
            .into_any_element()
    } else {
        dots(0., color).into_any_element()
    }
}

fn task_menu_option(
    label: &'static str,
    foreground: Rgba,
    hover: Rgba,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement + 'static {
    div()
        .id(SharedString::from(format!("task-menu-option-{label}")))
        .cursor_pointer()
        .w_full()
        .px(px(9.))
        .py(px(7.))
        .rounded(px(6.))
        .text_color(foreground)
        .text_size(px(12.))
        .hover(move |style| style.bg(hover))
        .on_click(move |event, window, cx| {
            cx.stop_propagation();
            on_click(event, window, cx);
        })
        .child(label)
}

fn filter_option(
    id: &'static str,
    label: &'static str,
    selected: bool,
    raised: Rgba,
    hover: Rgba,
    border: Rgba,
    fg: Rgba,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_keyboard_activate: impl Fn(&KeyDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement + 'static {
    div()
        .id(id)
        .tab_index(0)
        .cursor_pointer()
        .w_full()
        .px(px(9.))
        .py(px(7.))
        .rounded(px(7.))
        .border_1()
        .border_color(if selected { fg } else { border })
        .bg(raised)
        .text_color(fg)
        .text_size(px(12.))
        .hover(move |style| style.bg(hover))
        .focus(move |style| style.border_1().border_color(border))
        .on_click(move |event, window, cx| {
            cx.stop_propagation();
            on_click(event, window, cx);
        })
        .on_key_down(on_keyboard_activate)
        .child(if selected {
            format!("✓  {label}")
        } else {
            label.to_string()
        })
}
fn validation_message(active: Field, field: Field, error: Option<&str>) -> Option<Div> {
    if active == field {
        error.map(|message| {
            text(message.to_owned())
                .text_color(rgb(0xD26A51))
                .text_size(px(11.))
        })
    } else {
        None
    }
}

fn editable_text(
    id: &'static str,
    value: &str,
    placeholder: &str,
    active: bool,
    cursor: usize,
    foreground: Rgba,
    muted: Rgba,
) -> Div {
    let display = if value.is_empty() { placeholder } else { value };
    let color = if value.is_empty() { muted } else { foreground };
    let chars: Vec<char> = display.chars().collect();
    let cursor = cursor.min(chars.len());
    let before: String = chars.iter().take(cursor).collect();
    let after: String = chars.iter().skip(cursor).collect();
    let mut text = div().flex().items_center().text_color(color).child(before);
    if active {
        text = text.child(
            div().w(px(1.)).h(px(16.)).bg(color).with_animation(
                format!("task-editor-caret-{id}"),
                Animation::new(Motion::new(StdDuration::from_millis(650)).alternate())
                    .repeat_synced()
                    .with_max_fps(8.),
                |element, progress| element.opacity(if progress < 0.5 { 1. } else { 0. }),
            ),
        );
    }
    text.child(after)
}

#[inline(never)]
fn option_toggle(
    id: &'static str,
    right_selected: bool,
    left_label: &'static str,
    right_label: &'static str,
    width: Pixels,
    background: Rgba,
    selected_bg: Rgba,
    fg: Rgba,
    muted: Rgba,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let half = width / 2.;
    let travel = half - px(3.);
    let on_click = Rc::new(on_click);
    let select_left = on_click.clone();
    let select_right = on_click;
    let indicator = div()
        .absolute()
        .top(px(3.))
        .left(if right_selected { half } else { px(3.) })
        .w(travel)
        .h(px(34.))
        .rounded(px(7.))
        .bg(selected_bg)
        .with_animation(
            SharedString::from(format!("{id}-selection-{right_selected}")),
            Animation::new(StdDuration::from_millis(180)).with_easing(ease_in_out),
            move |element, progress| {
                let x = if right_selected {
                    px(3.) + travel * progress
                } else {
                    half - travel * progress
                };
                element.left(x)
            },
        );
    div()
        .id(id)
        .relative()
        .w(width)
        .h(px(40.))
        .min_h(px(40.))
        .flex_shrink_0()
        .rounded(px(10.))
        .bg(background)
        .flex()
        .items_center()
        .child(indicator)
        .child(
            div()
                .id(SharedString::from(format!("{id}-left")))
                .relative()
                .w(half)
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_align(TextAlign::Center)
                .text_size(px(12.))
                .font_weight(if right_selected {
                    FontWeight::NORMAL
                } else {
                    FontWeight::SEMIBOLD
                })
                .text_color(if right_selected { muted } else { rgb(0x23262B) })
                .on_click(move |event, window, cx| {
                    if right_selected {
                        select_left(event, window, cx);
                    }
                    cx.stop_propagation();
                })
                .child(left_label),
        )
        .child(
            div()
                .id(SharedString::from(format!("{id}-right")))
                .relative()
                .w(half)
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_align(TextAlign::Center)
                .text_size(px(12.))
                .font_weight(if right_selected {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if right_selected { rgb(0x23262B) } else { muted })
                .on_click(move |event, window, cx| {
                    if !right_selected {
                        select_right(event, window, cx);
                    }
                    cx.stop_propagation();
                })
                .child(right_label),
        )
        .text_color(fg)
}

#[inline(never)]
fn routine_fields(
    start: &str,
    end: &str,
    interval: &str,
    once: bool,
    toggle_width: Pixels,
    active: Field,
    cursor: usize,
    fg: Rgba,
    muted: Rgba,
    border: Rgba,
    raised: Rgba,
    accent: Rgba,
    error: Option<&str>,
    day_controls: impl IntoElement,
    frequency_focused: bool,
    frequency_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    start_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    end_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    interval_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let start_column = div()
        .flex_1()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            text(if once {
                "HORÁRIO (HH:MM)"
            } else {
                "INÍCIO (HH:MM)"
            })
            .text_color(muted)
            .text_size(px(11.)),
        )
        .child(
            div()
                .id("routine-start")
                .h(px(38.))
                .px(px(10.))
                .border_1()
                .border_color(border)
                .rounded(px(8.))
                .flex()
                .items_center()
                .cursor_text()
                .on_click(start_click)
                .child(editable_text(
                    "routine-start-text",
                    start,
                    "08:00",
                    active == Field::Time,
                    cursor,
                    fg,
                    muted,
                )),
        );
    let end_field = div()
        .id("routine-end")
        .h(px(38.))
        .px(px(10.))
        .border_1()
        .border_color(border)
        .rounded(px(8.))
        .flex()
        .items_center()
        .cursor_text()
        .on_click(end_click)
        .child(editable_text(
            "routine-end-text",
            end,
            "18:00",
            active == Field::RoutineEnd,
            cursor,
            fg,
            muted,
        ));
    let interval_field = div()
        .id("routine-interval")
        .h(px(38.))
        .px(px(10.))
        .border_1()
        .border_color(border)
        .rounded(px(8.))
        .flex()
        .items_center()
        .cursor_text()
        .on_click(interval_click)
        .child(editable_text(
            "routine-interval-text",
            interval,
            "10",
            active == Field::RoutineInterval,
            cursor,
            fg,
            muted,
        ));
    let end_column = div()
        .flex_1()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(text("FIM (HH:MM)").text_color(muted).text_size(px(11.)))
        .child(end_field);
    let interval_column = div()
        .flex_1()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(text("INTERVALO (MIN)").text_color(muted).text_size(px(11.)))
        .child(interval_field);
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(text("DIAS DA SEMANA").text_color(muted).text_size(px(11.)))
        .child(day_controls)
        .child(text("FREQUÊNCIA").text_color(muted).text_size(px(11.)))
        .child(
            div()
                .rounded(px(8.))
                .when(frequency_focused, |el| el.border_1().border_color(fg))
                .child(option_toggle(
                    "routine-frequency",
                    once,
                    "Várias vezes ao dia",
                    "Uma vez ao dia",
                    toggle_width,
                    raised,
                    accent,
                    fg,
                    muted,
                    frequency_click,
                )),
        )
        .child(
            div()
                .flex()
                .gap(px(10.))
                .child(start_column)
                .children((!once).then_some(end_column))
                .children((!once).then_some(interval_column)),
        )
        .children(error.map(|message| {
            text(message.to_string())
                .text_color(rgb(0xB94A42))
                .text_size(px(12.))
        }))
}

fn editor_panel(
    date_picker: impl IntoElement + 'static,
    calendar_open: bool,
    available_height: Pixels,
    available_width: Pixels,
    dark: bool,
    compact: bool,
    panel: Rgba,
    raised: Rgba,
    border: Rgba,
    strong: Rgba,
    fg: Rgba,
    muted: Rgba,
    accent: Rgba,
    description: &str,
    title_input: WeakEntity<EditableTextState>,
    description_input: WeakEntity<EditableTextState>,
    description_scroll: ScrollHandle,
    description_scrollbar: Option<AnyElement>,
    date: &str,
    time: &str,
    duration: &str,
    routine: bool,
    routine_once: bool,
    routine_end: &str,
    routine_interval: &str,
    day_controls: impl IntoElement,
    error: Option<&str>,
    space: Space,
    active: Field,
    cursor: usize,
    select_all: bool,
    editing: bool,
    keyboard_stop: Option<EditorStop>,
    title_mouse_down: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    description_mouse_down: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    title_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    description_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    date_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    date_blur: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    time_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    time_blur: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    duration_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    duration_blur: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    routine_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    routine_frequency_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    routine_start_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    routine_end_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    routine_interval_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    space_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    save_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cancel_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    remove_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let cancel_click = Rc::new(cancel_click);
    let cancel_header = cancel_click.clone();
    let cancel_footer = cancel_click.clone();
    let cancel_backdrop = cancel_click.clone();
    let remove_click = Rc::new(remove_click);
    let field_bg = |chosen: bool| if chosen { raised } else { panel };
    let date_value = if date.is_empty() {
        "Sem data (opcional)"
    } else {
        date
    };
    let description_height = px(90.);
    let active_border = strong;
    div()
        .id("task-editor-backdrop")
        .absolute()
        .top(titlebar::TITLEBAR_HEIGHT)
        .left(px(0.))
        .right(px(0.))
        .bottom(px(0.))
        .bg(rgba(0x00000050))
        .backdrop_blur(px(12.))
        .flex()
        .items_center()
        .justify_center()
        .occlude()
        .on_click(move |event, window, cx| {
            cancel_backdrop(event, window, cx);
            cx.stop_propagation();
        })
        .child(
            div()
                .relative()
                .w(available_width)
                .child(
                    div()
                        .id("task-editor-panel")
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .w_full()
                        .min_h(if calendar_open { available_height.min(px(720.)) } else { px(0.) })
                        .max_h(available_height)
                        .overflow_y_scroll()
                        .rounded(px(14.))
                        .border_1()
                        .border_color(border)
                        .bg(panel)
                        .p(px(if compact { 14. } else { 24. }))
                        .flex()
                        .flex_col()
                        .gap(px(if compact { 8. } else { 15. }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    text("Tarefa")
                                        .text_color(fg)
                                        .text_size(px(20.))
                                        .font_weight(FontWeight::SEMIBOLD),
                                ),
                        )
                .child(
                    text("Título e descrição: clique para posicionar o cursor; Ctrl+A seleciona; Ctrl+C/V copiam e colam. Enter salva o título; Enter quebra linha na descrição; Ctrl+Enter salva; Esc fecha.")
                        .text_color(muted)
                        .text_size(px(12.)),
                )
                .child(
                    text(format!("TÍTULO (MÁX. {MAX_TASK_TITLE_CHARS})"))
                        .text_color(muted)
                        .text_size(px(11.))
                        .font_weight(FontWeight::BOLD),
                )
                .child(
                    div()
                        .id("field-title")
                        .cursor_text()
                        .h(px(44.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(if matches!(active, Field::Title) {
                            active_border
                        } else {
                            border
                        })
                        .bg(if active == Field::Title && select_all {
                            raised
                        } else {
                            field_bg(matches!(active, Field::Title))
                        })
                        .px(px(12.))
                        .flex()
                        .items_center()
                        .text_color(fg)
                        .text_size(px(13.))
                        .capture_any_mouse_down(title_mouse_down)
                        .on_click(title_click)
                        .child(
                            text_input("title")
                                .state(title_input)
                                .placeholder("Nome da tarefa")
                                .placeholder_color(muted)
                                .caret_color(rgb_to_hsla(fg))
                                .selection_color(rgb_to_hsla(accent))
                                .caret_blink_interval(StdDuration::from_millis(650))
                                .w_full()
                                .h(px(22.))
                                .min_h_auto()
                                .whitespace_nowrap()
                                .text_size(px(13.))
                                .text_color(fg),
                        ),
                )
                .children(validation_message(active, Field::Title, error))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            text("DESCRIÇÃO (OPCIONAL)")
                                .text_color(muted)
                                .text_size(px(11.))
                                .font_weight(FontWeight::BOLD),
                        )
                        .child(
                            text(format!(
                                "{}/{}",
                                description.chars().count(),
                                MAX_TASK_DESCRIPTION_CHARS
                            ))
                            .text_color(muted)
                            .text_size(px(10.)),
                        ),
                )
                .child(
                    div()
                        .id("field-description")
                        .relative()
                        .cursor_text()
                        .w_full()
                        .h(description_height)
                        .overflow_hidden()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(if matches!(active, Field::Description) {
                            active_border
                        } else {
                            border
                        })
                        .bg(if active == Field::Description && select_all {
                            raised
                        } else {
                            field_bg(matches!(active, Field::Description))
                        })
                        .px(px(12.))
                        .py(px(9.))
                        .text_color(fg)
                        .capture_any_mouse_down(description_mouse_down)
                        .on_click(description_click)
                        .child(
                            text_area("description")
                                .state(description_input)
                                .placeholder("Descreva os detalhes da tarefa")
                                .placeholder_color(muted)
                                .caret_color(rgb_to_hsla(fg))
                                .selection_color(rgb_to_hsla(accent))
                                .caret_blink_interval(StdDuration::from_millis(650))
                                .w((available_width - px(88.)).max(px(100.)))
                                .explicit_wrap_width((available_width - px(88.)).max(px(100.)))
                                .h(px(68.))
                                .flex()
                                .flex_col()
                                .whitespace_normal()
                                .overflow_y_scroll()
                                .track_scroll(&description_scroll)
                                .text_size(px(13.))
                                .text_color(fg),
                        )
                        .children(description_scrollbar),
                )
                .children(validation_message(active, Field::Description, error))
                .children((!routine).then(||
                    div()
                        .flex()
                        .gap(px(12.))
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(px(7.))
                                .child(
                                    text("DATA  DD/MM/AAAA OU HOJE")
                                        .text_color(muted)
                                        .text_size(px(11.))
                                        .font_weight(FontWeight::BOLD),
                                )
                                .child(
                                    div()
                                        .id("field-date")
                                        .cursor_text()
                                        .h(px(42.))
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(if matches!(active, Field::Date) {
                                            active_border
                                        } else {
                                            border
                                        })
                                        .bg(if active == Field::Date && select_all {
                                            raised
                                        } else {
                                            field_bg(matches!(active, Field::Date))
                                        })
                                        .px(px(12.))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .text_color(fg)
                                        .text_size(px(13.))
                                        .on_click(date_click)
                                        .on_mouse_down_out(date_blur)
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w(px(0.))
                                                .flex()
                                                .items_center()
                                                .overflow_hidden()
                                                .child(editable_text(
                                                    "date",
                                                    date,
                                                    date_value,
                                                    active == Field::Date,
                                                    cursor,
                                                    fg,
                                                    muted,
                                                )),
                                        )
                                        .child(
                                            icons::icon(icons::Icon::CalendarDays, px(15.))
                                                .text_color(fg),
                                        ),
                                )
                                .children(validation_message(active, Field::Date, error)),
                        )
                        .child(
                            div()
                                .w(px(120.))
                                .flex()
                                .flex_col()
                                .gap(px(7.))
                                .child(
                                    text(if routine { "INÍCIO" } else { "HORA" })
                                        .text_color(muted)
                                        .text_size(px(11.))
                                        .font_weight(FontWeight::BOLD),
                                )
                                .child(
                                    div()
                                        .id("field-time")
                                        .cursor_text()
                                        .h(px(42.))
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(if matches!(active, Field::Time) {
                                            active_border
                                        } else {
                                            border
                                        })
                                        .bg(if active == Field::Time && select_all {
                                            raised
                                        } else {
                                            field_bg(matches!(active, Field::Time))
                                        })
                                        .px(px(12.))
                                        .flex()
                                        .items_center()
                                        .text_color(fg)
                                        .text_size(px(13.))
                                        .on_click(time_click)
                                        .on_mouse_down_out(time_blur)
                                        .child(editable_text(
                                            "time",
                                            time,
                                            "",
                                            active == Field::Time,
                                            cursor,
                                            fg,
                                            muted,
                                        )),
                                )
                                .children(validation_message(active, Field::Time, error))
                                .child(
                                    div()
                                        .w(px(92.))
                                        .flex()
                                        .flex_col()
                                        .gap(px(7.))
                                        .child(
                                            text("DURAÇÃO")
                                                .text_color(muted)
                                                .text_size(px(11.))
                                                .font_weight(FontWeight::BOLD),
                                        )
                                        .child(
                                            div()
                                                .id("field-duration")
                                                .cursor_text()
                                                .h(px(42.))
                                                .rounded(px(8.))
                                                .border_1()
                                                .border_color(
                                                    if matches!(active, Field::Duration) {
                                                        active_border
                                                    } else {
                                                        border
                                                    },
                                                )
                                                .bg(if active == Field::Duration && select_all {
                                                    raised
                                                } else {
                                                    field_bg(matches!(active, Field::Duration))
                                                })
                                                .px(px(12.))
                                                .flex()
                                                .items_center()
                                                .text_color(fg)
                                                .text_size(px(13.))
                                                .on_click(duration_click)
                                                .on_mouse_down_out(duration_blur)
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .child(editable_text(
                                                            "duration",
                                                            duration,
                                                            "",
                                                            active == Field::Duration,
                                                            cursor,
                                                            fg,
                                                            muted,
                                                        ))
                                                        .child(
                                                            text(" min")
                                                                .text_color(muted)
                                                                .text_size(px(13.)),
                                                        ),
                                                ),
                                        )
                                        .children(validation_message(
                                            active,
                                            Field::Duration,
                                            error,
                                        )),
                                ),
                        )
                ))
                .children(routine.then(|| routine_fields(
                    time, routine_end, routine_interval, routine_once, (available_width - px(48.)).min(px(300.)), active, cursor, fg, muted, border, raised, accent, error, day_controls, keyboard_stop == Some(EditorStop::Frequency),
                    routine_frequency_click, routine_start_click, routine_end_click, routine_interval_click,
                )))
                .children((!editing).then(|| {
                    div().id("routine-toggle").cursor_pointer().flex().items_center().gap(px(8.)).text_color(fg).text_size(px(13.))
                        .when(keyboard_stop == Some(EditorStop::Routine), |el| el.rounded(px(6.)).border_1().border_color(fg))
                        .on_click(routine_toggle)
                        .child(task_checkbox("routine-checkbox".into(), routine, false, px(22.), panel, raised, border, strong, accent, rgb(0x23262B), fg, false))
                        .child("Criar rotina")
                }))
                .child(
                    text("ESPAÇO")
                        .text_color(muted)
                        .text_size(px(11.))
                        .font_weight(FontWeight::BOLD),
                )
                .child(
                    div().rounded(px(8.)).when(keyboard_stop == Some(EditorStop::Space), |el| el.border_1().border_color(fg))
                        .child(option_toggle("field-space", space == Space::Personal, "Trabalho", "Pessoal", (available_width - px(48.)).min(px(300.)), raised, accent, fg, muted, space_click)),
                )
                .child(
                    div()
                        .mt(px(8.))
                        .flex()
                        .justify_end()
                        .gap(px(9.))
                        .children(if editing && !routine {
                            let remove = remove_click.clone();
                            Some(
                                div()
                                    .id("remove-editor-task")
                                    .cursor_pointer()
                                    .px(px(14.))
                                    .py(px(10.))
                                    .rounded(px(8.))
                                    .bg(if dark { rgb(0x39231F) } else { rgb(0xFCEAE6) })
                                    .text_color(if dark { rgb(0xF1A194) } else { rgb(0xA43D2B) })
                                    .text_size(px(12.))
                                    .on_click(move |event, window, cx| remove(event, window, cx))
                                    .child("Excluir tarefa"),
                            )
                        } else {
                            None
                        })
                        .child(
                            div()
                                .id("cancel-editor")
                                .when(keyboard_stop == Some(EditorStop::Cancel), |el| el.border_1().border_color(fg))
                                .cursor_pointer()
                                .px(px(14.))
                                .py(px(10.))
                                .rounded(px(8.))
                                .bg(raised)
                                .hover(move |style| {
                                    style.bg(if dark {
                                        rgb(0x30363D)
                                    } else {
                                        rgb(0xE1E4E8)
                                    })
                                })
                                .text_color(fg)
                                .text_size(px(12.))
                                .on_click(move |event, window, cx| cancel_footer(event, window, cx))
                                .child("Cancelar"),
                        )
                        .child(
                            div()
                                .id("save-editor")
                                .when(keyboard_stop == Some(EditorStop::Save), |el| el.border_1().border_color(fg))
                                .cursor_pointer()
                                .px(px(15.))
                                .py(px(10.))
                                .rounded(px(8.))
                                .bg(accent)
                                .hover(move |style| {
                                    style.bg(if dark {
                                        rgb(0xF2F3F5)
                                    } else {
                                        rgb(0xD6DBE1)
                                    })
                                })
                                .text_color(rgb(0x23262B))
                                .text_size(px(12.))
                                .font_weight(FontWeight::BOLD)
                                .on_click(save_click)
                                .child(if routine { "Salvar rotina" } else { "Salvar tarefa" }),
                        ),
                )
                .child(date_picker),
        )
        .child(
            div()
                .id("close-editor-floating")
                .tab_index(0)
                .absolute()
                .top(px(3.))
                .right(px(8.))
                .size(px(32.))
                .rounded_full()
                .border_1()
                .border_color(border)
                .bg(panel)
                .shadow_lg()
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .text_color(muted)
                .hover(move |style| style.bg(raised).border_color(strong))
                .on_click(move |event, window, cx| {
                    cancel_header(event, window, cx);
                    cx.stop_propagation();
                })
                .child(icons::icon(icons::Icon::X, px(15.)).text_color(muted)),
        ),
    )
}
