//! Centralised Xiaomi HyperOS-inspired visual theme — a 1:1 port of the
//! Flet theme in `gitnest/theme.py`. Colours, radii and component factories
//! all live here so every page keeps the exact same look.

use egui::{Color32, FontId, Frame, Margin, RichText, Rounding, Stroke, Ui, Vec2};

// --- Brand palette ---------------------------------------------------------
pub const ORANGE: Color32 = Color32::from_rgb(0xFF, 0x69, 0x00);
pub const ORANGE_DARK: Color32 = Color32::from_rgb(0xE8, 0x5D, 0x00);
pub const ORANGE_SOFT: Color32 = Color32::from_rgb(0xFF, 0xF1, 0xE6);
pub const ORANGE_WASH: Color32 = Color32::from_rgb(0xFF, 0xF8, 0xF2);

// --- Neutral surfaces ------------------------------------------------------
pub const BASE: Color32 = Color32::from_rgb(0xF4, 0xF5, 0xF7);
pub const SURFACE: Color32 = Color32::from_rgb(0xFF, 0xFF, 0xFF);
pub const SURFACE_SOFT: Color32 = Color32::from_rgb(0xF7, 0xF8, 0xFA);
pub const SURFACE_ALT: Color32 = Color32::from_rgb(0xFB, 0xFC, 0xFD);
pub const BORDER: Color32 = Color32::from_rgb(0xE8, 0xEA, 0xEF);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(0xD9, 0xDD, 0xE5);
pub const DIVIDER: Color32 = Color32::from_rgb(0xED, 0xEF, 0xF3);

/// Stronger outline for unfocused text fields / dropdowns so they stay
/// clearly visible on white cards (matches Flet's outlined border).
pub const BORDER_CONTROL: Color32 = Color32::from_rgb(0xC5, 0xCB, 0xD5);

// --- Text ------------------------------------------------------------------
pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(0x1A, 0x1D, 0x24);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(0x5C, 0x64, 0x72);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x93, 0x9B, 0xA9);
pub const TEXT_ON_ORANGE: Color32 = Color32::WHITE;

// --- Semantic states -------------------------------------------------------
pub const SUCCESS: Color32 = Color32::from_rgb(0x2B, 0xA5, 0x5D);
pub const WARNING: Color32 = Color32::from_rgb(0xC2, 0x87, 0x1B);
pub const FAILED: Color32 = Color32::from_rgb(0xE5, 0x48, 0x4D);
pub const QUEUED: Color32 = Color32::from_rgb(0x8A, 0x93, 0xA3);

// --- Shape -----------------------------------------------------------------
pub const RADIUS_CARD: f32 = 22.0;
pub const RADIUS_CONTROL: f32 = 12.0;
pub const RADIUS_PILL: f32 = 999.0;
pub const SPACE: f32 = 14.0;
/// Shared height for text fields, read-only fields and dropdowns so every
/// control on a row has the exact same size and vertical alignment.
pub const CONTROL_HEIGHT: f32 = 38.0;
/// Total height of a labeled field (label 11px + gap 4px + control 38px + bottom margin 2px).
pub const FIELD_TOTAL_HEIGHT: f32 = 55.0;

/// Exact 1:1 mapping of `gitnest/theme.py::Icon` to Material Symbols Rounded
/// Filled (provided by `egui_material_icons`), the same icon family Flet uses.
pub struct Icon;
impl Icon {
    pub const PHOTO: &'static str = egui_material_icons::icons::ICON_PHOTO_LIBRARY;
    pub const GRID: &'static str = egui_material_icons::icons::ICON_GRID_VIEW;
    pub const GRID_SELECTED: &'static str = egui_material_icons::icons::ICON_GRID_VIEW;
    pub const SETTINGS: &'static str = egui_material_icons::icons::ICON_SETTINGS;
    pub const HISTORY: &'static str = egui_material_icons::icons::ICON_HISTORY;
    pub const CLOUD_UPLOAD: &'static str = egui_material_icons::icons::ICON_CLOUD_UPLOAD;
    pub const CLOUD_DOWNLOAD: &'static str = egui_material_icons::icons::ICON_CLOUD_DOWNLOAD;
    pub const CLOUD: &'static str = egui_material_icons::icons::ICON_CLOUD;
    pub const ADD_IMAGE: &'static str = egui_material_icons::icons::ICON_ADD_PHOTO_ALTERNATE;
    pub const FOLDER: &'static str = egui_material_icons::icons::ICON_FOLDER;
    pub const REFRESH: &'static str = egui_material_icons::icons::ICON_REFRESH;
    pub const SEARCH: &'static str = egui_material_icons::icons::ICON_SEARCH;
    pub const SAVE: &'static str = egui_material_icons::icons::ICON_SAVE;
    pub const LINK: &'static str = egui_material_icons::icons::ICON_LINK;
    pub const OPEN_IN_NEW: &'static str = egui_material_icons::icons::ICON_OPEN_IN_NEW;
    pub const CONTENT_COPY: &'static str = egui_material_icons::icons::ICON_CONTENT_COPY;
    pub const DELETE: &'static str = egui_material_icons::icons::ICON_DELETE;
    pub const CLOSE: &'static str = egui_material_icons::icons::ICON_CLOSE;
    pub const CHECK: &'static str = egui_material_icons::icons::ICON_CHECK_CIRCLE;
    pub const INFO: &'static str = egui_material_icons::icons::ICON_INFO;
    pub const DOWNLOAD: &'static str = egui_material_icons::icons::ICON_DOWNLOAD;
    pub const COMPARE: &'static str = egui_material_icons::icons::ICON_COMPARE_ARROWS;
    pub const TASK: &'static str = egui_material_icons::icons::ICON_TASK_ALT;
    pub const EXPAND_LESS: &'static str = egui_material_icons::icons::ICON_EXPAND_LESS;
    pub const EXPAND_MORE: &'static str = egui_material_icons::icons::ICON_EXPAND_MORE;
    pub const PAUSE: &'static str = egui_material_icons::icons::ICON_PAUSE;
    pub const PLAY: &'static str = egui_material_icons::icons::ICON_PLAY_ARROW;
    pub const CANCEL: &'static str = egui_material_icons::icons::ICON_CANCEL;
    pub const PREVIEW: &'static str = egui_material_icons::icons::ICON_VISIBILITY;
    pub const VISIBILITY_OFF: &'static str = egui_material_icons::icons::ICON_VISIBILITY_OFF;
    pub const BROKEN_IMAGE: &'static str = egui_material_icons::icons::ICON_BROKEN_IMAGE;
    pub const IMAGE: &'static str = egui_material_icons::icons::ICON_IMAGE;
}

/// Register Microsoft YaHei (same font Flet uses on Windows) alongside the
/// Material Symbols Rounded font so both Chinese labels and icons render 1:1.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let mut cjk = egui::FontData::from_static(include_bytes!("../assets/MicrosoftYaHei.ttf"));
    cjk.tweak.y_offset_factor = 0.0;
    fonts.font_data.insert("yahei".to_string(), cjk);

    let mut material = egui::FontData::from_static(egui_material_icons::FONT_DATA);
    material.tweak.y_offset_factor = 0.05;
    fonts
        .font_data
        .insert("material-icons".to_string(), material);

    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        let list = fonts.families.entry(family).or_default();
        list.insert(0, "yahei".to_string());
        list.push("material-icons".to_string());
    }
    ctx.set_fonts(fonts);
}

/// Material 3 light theme anchored on Xiaomi orange, with comfortable density.
pub fn configure(ctx: &egui::Context) {
    ctx.set_visuals(egui::Visuals::light());
    ctx.style_mut(|style| {
        style.visuals.panel_fill = BASE;
        style.visuals.window_fill = BASE;
        style.visuals.extreme_bg_color = SURFACE;
        style.visuals.faint_bg_color = ORANGE_WASH;
        style.visuals.code_bg_color = SURFACE_SOFT;

        style.visuals.widgets.noninteractive.bg_fill = SURFACE;
        style.visuals.widgets.noninteractive.weak_bg_fill = SURFACE;
        style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_CONTROL);
        style.visuals.widgets.noninteractive.fg_stroke.color = TEXT_PRIMARY;
        style.visuals.widgets.noninteractive.rounding = Rounding::same(RADIUS_CONTROL);

        style.visuals.widgets.inactive.bg_fill = SURFACE;
        style.visuals.widgets.inactive.weak_bg_fill = SURFACE;
        style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_CONTROL);
        style.visuals.widgets.inactive.fg_stroke.color = TEXT_PRIMARY;
        style.visuals.widgets.inactive.rounding = Rounding::same(RADIUS_CONTROL);

        style.visuals.widgets.hovered.bg_fill = ORANGE_WASH;
        style.visuals.widgets.hovered.weak_bg_fill = ORANGE_WASH;
        style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ORANGE);
        style.visuals.widgets.hovered.fg_stroke.color = TEXT_PRIMARY;
        style.visuals.widgets.hovered.rounding = Rounding::same(RADIUS_CONTROL);

        style.visuals.widgets.active.bg_fill = ORANGE_SOFT;
        style.visuals.widgets.active.weak_bg_fill = ORANGE_SOFT;
        style.visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ORANGE);
        style.visuals.widgets.active.fg_stroke.color = ORANGE_DARK;
        style.visuals.widgets.active.rounding = Rounding::same(RADIUS_CONTROL);

        style.visuals.widgets.open.bg_fill = SURFACE;
        style.visuals.widgets.open.weak_bg_fill = SURFACE;
        style.visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, ORANGE);
        style.visuals.widgets.open.rounding = Rounding::same(RADIUS_CONTROL);

        style.visuals.selection.bg_fill = ORANGE_SOFT;
        style.visuals.selection.stroke = Stroke::new(1.0_f32, ORANGE);
        style.visuals.window_rounding = Rounding::same(RADIUS_CARD);

        style.spacing.item_spacing = Vec2::new(10.0, 8.0);
        style.spacing.button_padding = Vec2::new(12.0, 6.0);

        style.text_styles.insert(
            egui::TextStyle::Body,
            FontId::new(14.0, egui::FontFamily::Proportional),
        );
        style.text_styles.insert(
            egui::TextStyle::Small,
            FontId::new(12.0, egui::FontFamily::Proportional),
        );
        style.text_styles.insert(
            egui::TextStyle::Button,
            FontId::new(14.0, egui::FontFamily::Proportional),
        );
    });
}

pub fn state_color(state: &str) -> Color32 {
    match state {
        "uploading" | "running" | "downloading" => ORANGE,
        "uploaded" | "completed" | "downloaded" | "success" => SUCCESS,
        "skipped" => WARNING,
        "failed" | "cancelled" => FAILED,
        _ => QUEUED,
    }
}

pub fn state_label(state: &str) -> String {
    match state {
        "queued" => "排队中".to_string(),
        "uploading" => "正在上传".to_string(),
        "uploaded" => "成功".to_string(),
        "skipped" => "已跳过".to_string(),
        "failed" => "失败".to_string(),
        "paused" => "已暂停".to_string(),
        "downloading" => "下载中……".to_string(),
        "downloaded" => "已下载".to_string(),
        "running" => "正在执行".to_string(),
        "completed" => "已完成".to_string(),
        "cancelled" => "已取消".to_string(),
        other => other.to_string(),
    }
}

// --- Reusable component builders -------------------------------------------

/// Solid orange pill button — `ft.Button` with RADIUS_PILL and padding 20/12.
pub fn primary_button(ui: &mut Ui, text: &str) -> bool {
    ui.scope(|ui| {
        ui.style_mut().spacing.button_padding = Vec2::new(20.0, 12.0);
        ui.add(
            egui::Button::new(RichText::new(text).size(14.0).color(TEXT_ON_ORANGE))
                .fill(ORANGE)
                .stroke(Stroke::new(0.0_f32, ORANGE))
                .rounding(Rounding::same(RADIUS_PILL)),
        )
    })
    .inner
    .clicked()
}

/// Pill primary button with an enabled state.
pub fn primary_button_enabled(ui: &mut Ui, text: &str, enabled: bool) -> bool {
    ui.scope(|ui| {
        ui.style_mut().spacing.button_padding = Vec2::new(20.0, 12.0);
        ui.add_enabled(
            enabled,
            egui::Button::new(RichText::new(text).size(14.0).color(TEXT_ON_ORANGE))
                .fill(ORANGE)
                .stroke(Stroke::new(0.0_f32, ORANGE))
                .rounding(Rounding::same(RADIUS_PILL)),
        )
    })
    .inner
    .clicked()
}

/// Neutral outlined pill button — `ft.OutlinedButton`, padding 18/12.
pub fn secondary_button(ui: &mut Ui, text: &str) -> bool {
    ui.scope(|ui| {
        ui.style_mut().spacing.button_padding = Vec2::new(18.0, 12.0);
        ui.add(
            egui::Button::new(RichText::new(text).size(14.0).color(TEXT_PRIMARY))
                .fill(SURFACE)
                .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
                .rounding(Rounding::same(RADIUS_PILL)),
        )
    })
    .inner
    .clicked()
}

/// Pill secondary button with an enabled state.
pub fn secondary_button_enabled(ui: &mut Ui, text: &str, enabled: bool) -> bool {
    ui.scope(|ui| {
        ui.style_mut().spacing.button_padding = Vec2::new(18.0, 12.0);
        ui.add_enabled(
            enabled,
            egui::Button::new(RichText::new(text).size(14.0).color(TEXT_PRIMARY))
                .fill(SURFACE)
                .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
                .rounding(Rounding::same(RADIUS_PILL)),
        )
    })
    .inner
    .clicked()
}

/// Flat text pill button — `ft.TextButton`.
pub fn text_button(ui: &mut Ui, text: &str) -> bool {
    ui.scope(|ui| {
        ui.style_mut().spacing.button_padding = Vec2::new(10.0, 8.0);
        ui.add(
            egui::Button::new(RichText::new(text).size(13.0).color(TEXT_SECONDARY))
                .frame(false)
                .rounding(Rounding::same(RADIUS_PILL)),
        )
    })
    .inner
    .clicked()
}

/// Circular icon button — `ft.IconButton` with CircleBorder.
pub fn icon_button(ui: &mut Ui, icon: &str, tooltip: &str) -> bool {
    ui.scope(|ui| {
        ui.style_mut().spacing.button_padding = Vec2::new(6.0, 6.0);
        ui.add(
            egui::Button::new(RichText::new(icon).size(18.0).color(TEXT_SECONDARY))
                .frame(false)
                .rounding(Rounding::same(RADIUS_PILL))
                .min_size(Vec2::new(32.0, 32.0)),
        )
    })
    .inner
    .on_hover_text(tooltip)
    .clicked()
}

/// Standard elevated surface, padding 14 / radius 22 / 1px BORDER.
pub fn card<R>(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    card_styled(ui, SPACE, RADIUS_CARD, SURFACE, BORDER, add_contents)
}

/// Card with explicit padding / radius (image preview cards use 10 / 12).
pub fn card_styled<R>(
    ui: &mut Ui,
    padding: f32,
    radius: f32,
    fill: Color32,
    border: Color32,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    Frame {
        inner_margin: Margin::same(padding),
        rounding: Rounding::same(radius),
        fill,
        stroke: Stroke::new(1.0_f32, border),
        ..Default::default()
    }
    .show(ui, add_contents)
}

/// Inner panel used for lists, padding 10 / radius 12.
pub fn soft_panel<R>(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    Frame {
        inner_margin: Margin::same(10.0),
        rounding: Rounding::same(RADIUS_CONTROL),
        fill: SURFACE_SOFT,
        stroke: Stroke::new(1.0_f32, BORDER),
        ..Default::default()
    }
    .show(ui, add_contents)
}

/// Flet-style text field with a small label above the input box.
/// Allocates a fixed `width × FIELD_TOTAL_HEIGHT` rectangle so it works
/// correctly inside `horizontal_wrapped` (unlike `ui.vertical()` which
/// collapses to zero width in a horizontal parent).
pub fn field(
    ui: &mut Ui,
    label: &str,
    value: &mut String,
    width: f32,
    password: bool,
    hint: &str,
) -> egui::Response {
    ui.allocate_ui(egui::vec2(width, FIELD_TOTAL_HEIGHT), |ui| {
        ui.vertical(|ui| {
            ui.add(Label(RichText::new(label).size(11.0).color(TEXT_SECONDARY)));
            ui.add_sized(
                Vec2::new(width, CONTROL_HEIGHT),
                egui::TextEdit::singleline(value)
                    .password(password)
                    .hint_text(hint)
                    .margin(Margin::symmetric(10.0, 8.0))
                    .desired_width(width)
                    .min_size(Vec2::new(width, CONTROL_HEIGHT)),
            )
        })
        .inner
    })
    .inner
}

/// Flet-style password field with a reveal toggle (`can_reveal_password=True`).
/// Clicking the eye icon switches between masked and plain text.
pub fn field_password(
    ui: &mut Ui,
    label: &str,
    value: &mut String,
    width: f32,
    hint: &str,
    revealed: &mut bool,
) -> egui::Response {
    let response = ui.allocate_ui(egui::vec2(width, FIELD_TOTAL_HEIGHT), |ui| {
        ui.vertical(|ui| {
            ui.add(Label(RichText::new(label).size(11.0).color(TEXT_SECONDARY)));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let inner_width = (width - 40.0).max(1.0);
                let response = ui.add_sized(
                    Vec2::new(inner_width, CONTROL_HEIGHT),
                    egui::TextEdit::singleline(value)
                        .password(!*revealed)
                        .hint_text(hint)
                        .margin(Margin::symmetric(10.0, 8.0))
                        .desired_width(inner_width)
                        .min_size(Vec2::new(inner_width, CONTROL_HEIGHT)),
                );
                let (icon, tooltip) = if *revealed {
                    (Icon::VISIBILITY_OFF, "隐藏令牌")
                } else {
                    (Icon::PREVIEW, "显示明文")
                };
                if icon_button(ui, icon, tooltip) {
                    *revealed = !*revealed;
                }
                response
            })
            .inner
        })
        .inner
    });
    response.inner
}

/// Read-only Flet-style text field (used for the download directory).
pub fn field_readonly(
    ui: &mut Ui,
    label: &str,
    value: &mut String,
    width: f32,
    hint: &str,
) -> egui::Response {
    ui.allocate_ui(egui::vec2(width, FIELD_TOTAL_HEIGHT), |ui| {
        ui.vertical(|ui| {
            ui.add(Label(RichText::new(label).size(11.0).color(TEXT_SECONDARY)));
            ui.add_sized(
                Vec2::new(width, CONTROL_HEIGHT),
                egui::TextEdit::singleline(value)
                    .hint_text(hint)
                    .margin(Margin::symmetric(10.0, 8.0))
                    .desired_width(width)
                    .min_size(Vec2::new(width, CONTROL_HEIGHT))
                    .interactive(false),
            )
        })
        .inner
    })
    .inner
}

/// Flet-style dropdown with label above and selectable string values.
/// Same fixed-size allocation as `field()` for perfect row alignment.
pub fn dropdown(
    ui: &mut Ui,
    label: &str,
    value: &mut String,
    options: &[(&str, &str)],
    width: f32,
) -> egui::Response {
    let selected = options
        .iter()
        .find(|(key, _)| *key == value.as_str())
        .map(|(_, text)| *text)
        .unwrap_or("");
    ui.allocate_ui(egui::vec2(width, FIELD_TOTAL_HEIGHT), |ui| {
        ui.vertical(|ui| {
            ui.add(Label(RichText::new(label).size(11.0).color(TEXT_SECONDARY)));
            ui.scope(|ui| {
                ui.style_mut().spacing.button_padding = Vec2::new(10.0, 8.0);
                ui.style_mut().spacing.interact_size.y = CONTROL_HEIGHT;
                egui::ComboBox::from_id_salt(label)
                    .selected_text(selected)
                    .width(width)
                    .show_ui(ui, |ui| {
                        for (key, text) in options {
                            ui.selectable_value(value, (*key).to_string(), *text);
                        }
                    })
                    .response
            })
            .inner
        })
        .inner
    })
    .inner
}

pub fn heading(ui: &mut Ui, text: &str, size: f32) {
    ui.add(Label(RichText::new(text).size(size).strong().color(TEXT_PRIMARY)));
}

pub fn subtitle(ui: &mut Ui, text: &str) {
    ui.add(Label(RichText::new(text).size(12.0).color(TEXT_SECONDARY)));
}

pub fn section_title(ui: &mut Ui, text: &str, size: f32) {
    ui.add(Label(RichText::new(text).size(size).strong().color(TEXT_PRIMARY)));
}

pub fn muted(ui: &mut Ui, text: &str) {
    ui.add(Label(RichText::new(text).size(11.0).color(TEXT_MUTED)));
}

/// Small wrapper so labels do not add extra vertical spacing.
struct Label(RichText);

impl egui::Widget for Label {
    fn ui(self, ui: &mut Ui) -> egui::Response {
        ui.add(egui::Label::new(self.0))
    }
}

/// Draw a texture inside `rect` like Flet's `ft.BoxFit.CONTAIN`: scale to fit,
/// keep the aspect ratio and center. Painted straight onto the canvas instead
/// of going through the layout system, so parent-side space pressure can never
/// resize or shift it.
pub fn paint_contain(
    painter: &egui::Painter,
    rect: egui::Rect,
    texture: &egui::TextureHandle,
) {
    let [tw, th] = texture.size();
    let (tw, th) = (tw.max(1) as f32, th.max(1) as f32);
    let scale = (rect.width() / tw).min(rect.height() / th);
    let size = egui::vec2(tw * scale, th * scale);
    let centered = egui::Rect::from_center_size(rect.center(), size);
    painter.image(
        texture.id(),
        centered,
        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        egui::Color32::WHITE,
    );
}

/// Draw a texture covering `rect` like Flet's `ft.BoxFit.COVER`: scale to fill,
/// keep the aspect ratio and center-crop the overflow.
pub fn paint_cover(
    painter: &egui::Painter,
    rect: egui::Rect,
    texture: &egui::TextureHandle,
) {
    let [tw, th] = texture.size();
    let (tw, th) = (tw.max(1) as f32, th.max(1) as f32);
    let scale = (rect.width() / tw).max(rect.height() / th);
    let size = egui::vec2(tw * scale, th * scale);
    let centered = egui::Rect::from_center_size(rect.center(), size);
    let uv = egui::Rect::from_min_max(
        egui::pos2(
            ((rect.min.x - centered.min.x) / size.x).max(0.0),
            ((rect.min.y - centered.min.y) / size.y).max(0.0),
        ),
        egui::pos2(
            (1.0 - (centered.max.x - rect.max.x) / size.x).min(1.0),
            (1.0 - (centered.max.y - rect.max.y) / size.y).min(1.0),
        ),
    );
    painter.image(
        texture.id(),
        rect,
        uv,
        egui::Color32::WHITE,
    );
}

pub fn format_bytes(size: Option<u64>) -> String {
    match size {
        Some(size) => {
            let digits = size.to_string();
            let mut grouped = String::new();
            for (index, character) in digits.chars().enumerate() {
                if index > 0 && (digits.len() - index) % 3 == 0 {
                    grouped.push(',');
                }
                grouped.push(character);
            }
            format!("{} bytes", grouped)
        }
        None => "-- bytes".to_string(),
    }
}
