use crate::art::{
    paint_empty_thumb_surface, paint_fluent_background_reveal, paint_game_badge_initial,
    paint_icon, paint_rounded_image, UiIcon,
};
use crate::state::{
    ActivePopup, FilterPill, NavTab, RebindTarget, RewindUiState, SettingsCategory, SortOrder,
    UpdateStatus, ViewMode,
};
use egui::{
    Align, Color32, CursorIcon, FontId, Id, Key, Layout, Margin, Order, Pos2, Rect, Response,
    RichText, Rounding, Sense, Shadow, Shape, Stroke, TextEdit, TextureOptions, Ui, Vec2,
    ViewportCommand,
};
use rewind::config::{
    AccentColor, AppConfig, ClipLength, ContainerFormat, EncoderPreference, FrameRate, RateControl,
    Resolution, VideoCodec,
};
use rewind::game_detector::normalize_game_entry;
use rewind::game_icons::STEAMGRIDDB_API_KEY_URL;
use rewind::ipc::IpcRequest;
use rewind::library::ClipRecord;
use rewind::updater::{open_url, CURRENT_VERSION, RELEASES_PAGE_URL};
use rewind::win_ffi::{
    copy_file_to_clipboard, pick_exe_file_dialog, pick_image_file_dialog,
    set_active_window_borderless_fullscreen,
};
use std::f32::consts::{FRAC_PI_2, TAU};

#[derive(Debug, Clone, Copy)]
struct ThemeAccent(Color32);

impl ThemeAccent {
    fn from_config(cfg: &AppConfig) -> Self {
        Self(cfg.effective_accent_color())
    }

    fn color(self) -> Color32 {
        self.0
    }

    fn soft_bg(self) -> Color32 {
        Color32::from_rgba_unmultiplied(self.0.r(), self.0.g(), self.0.b(), 38)
    }
}

thread_local! {
    static THEME_SWEEP: std::cell::Cell<Option<(Pos2, f32, Color32, Color32)>> =
        const { std::cell::Cell::new(None) };
}

fn sweep_color(pos: Pos2, c: Color32) -> Color32 {
    THEME_SWEEP.with(|cell| {
        let Some((origin, radius, old_ac, new_ac)) = cell.get() else {
            return c;
        };
        if c != new_ac {
            return c;
        }
        let dist = pos.distance(origin);
        let blend = ((radius - dist) * 0.5).clamp(0.0, 1.0);
        lerp_color(old_ac, new_ac, blend)
    })
}

fn sweep_soft_bg(pos: Pos2, ac: Color32) -> Color32 {
    let c = sweep_color(pos, ac);
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 36)
}

#[derive(Debug, Clone, Copy)]
struct UiPalette {
    bar_bg: Color32,
    sidebar_bg: Color32,
    card_bg: Color32,
    card_hover: Color32,
    pill_bg: Color32,
    popover_bg: Color32,
    border: Color32,
    border_bright: Color32,
    icon_box_bg: Color32,
    divider_col: Color32,
    track_bg: Color32,
    nav_hover_bg: Color32,
}

impl UiPalette {
    const fn default_dark() -> Self {
        Self {
            bar_bg: Color32::from_rgb(14, 14, 17),
            sidebar_bg: Color32::from_rgb(13, 13, 16),
            card_bg: Color32::from_rgb(20, 20, 24),
            card_hover: Color32::from_rgb(28, 28, 33),
            pill_bg: Color32::from_rgb(24, 24, 28),
            popover_bg: Color32::from_rgb(20, 20, 24),
            border: Color32::from_rgba_premultiplied(24, 24, 26, 24),
            border_bright: Color32::from_rgba_premultiplied(40, 40, 44, 40),
            icon_box_bg: Color32::from_rgb(36, 36, 40),
            divider_col: Color32::from_rgb(34, 34, 38),
            track_bg: Color32::from_rgb(42, 42, 46),
            nav_hover_bg: Color32::from_rgb(32, 32, 36),
        }
    }

    fn from_ambient(ambient: Color32) -> Self {
        let ar = ambient.r();
        let ag = ambient.g();
        let ab = ambient.b();
        Self {
            bar_bg: Color32::from_rgba_unmultiplied(ar / 2 + 6, ag / 2 + 6, ab / 2 + 7, 175),
            sidebar_bg: Color32::from_rgba_unmultiplied(ar / 2 + 5, ag / 2 + 5, ab / 2 + 6, 175),
            card_bg: Color32::from_rgba_unmultiplied(
                ar.saturating_add(8),
                ag.saturating_add(8),
                ab.saturating_add(9),
                148,
            ),
            card_hover: Color32::from_rgba_unmultiplied(
                ar.saturating_add(18),
                ag.saturating_add(18),
                ab.saturating_add(20),
                178,
            ),
            pill_bg: Color32::from_rgba_unmultiplied(
                ar.saturating_add(14),
                ag.saturating_add(14),
                ab.saturating_add(16),
                165,
            ),
            popover_bg: Color32::from_rgba_unmultiplied(
                ar.saturating_add(12),
                ag.saturating_add(12),
                ab.saturating_add(14),
                238,
            ),
            border: Color32::from_rgba_unmultiplied(
                ar.saturating_add(16),
                ag.saturating_add(16),
                ab.saturating_add(18),
                42,
            ),
            border_bright: Color32::from_rgba_unmultiplied(
                ar.saturating_add(34),
                ag.saturating_add(34),
                ab.saturating_add(38),
                72,
            ),
            icon_box_bg: Color32::from_rgba_unmultiplied(255, 255, 255, 16),
            divider_col: Color32::from_rgba_unmultiplied(255, 255, 255, 18),
            track_bg: Color32::from_rgba_unmultiplied(255, 255, 255, 34),
            nav_hover_bg: Color32::from_rgba_unmultiplied(255, 255, 255, 22),
        }
    }
}

thread_local! {
    static UI_PAL: std::cell::Cell<UiPalette> = const { std::cell::Cell::new(UiPalette::default_dark()) };
    static UI_PAL_NEW: std::cell::Cell<UiPalette> = const { std::cell::Cell::new(UiPalette::default_dark()) };
}

fn ui_pal() -> UiPalette {
    UI_PAL.with(|p| p.get())
}

fn ui_pal_new() -> UiPalette {
    UI_PAL_NEW.with(|p| p.get())
}

fn clip_poly_to_rect(poly: &[Pos2], rect: Rect, corner_r: f32) -> Vec<Pos2> {
    fn clip_edge(pts: Vec<Pos2>, inside: impl Fn(Pos2) -> bool, intersect: impl Fn(Pos2, Pos2) -> Pos2) -> Vec<Pos2> {
        let mut out = Vec::with_capacity(pts.len() + 2);
        if pts.is_empty() {
            return out;
        }
        let Some(&last_pt) = pts.last() else {
            return out;
        };
        let mut prev = last_pt;
        let mut prev_in = inside(prev);
        for &cur in &pts {
            let cur_in = inside(cur);
            if cur_in {
                if !prev_in {
                    out.push(intersect(prev, cur));
                }
                out.push(cur);
            } else if prev_in {
                out.push(intersect(prev, cur));
            }
            prev = cur;
            prev_in = cur_in;
        }
        out
    }
    fn clip_halfplane(pts: Vec<Pos2>, nx: f32, ny: f32, c: f32) -> Vec<Pos2> {
        clip_edge(
            pts,
            |p| nx * p.x + ny * p.y >= c,
            |a, b| {
                let da = nx * a.x + ny * a.y - c;
                let db = nx * b.x + ny * b.y - c;
                let t = da / (da - db);
                Pos2::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
            },
        )
    }
    let mut pts = poly.to_vec();
    pts = clip_halfplane(pts, 1.0, 0.0, rect.left());
    pts = clip_halfplane(pts, -1.0, 0.0, -rect.right());
    pts = clip_halfplane(pts, 0.0, 1.0, rect.top());
    pts = clip_halfplane(pts, 0.0, -1.0, -rect.bottom());
    if corner_r > 0.5 {
        let cr = corner_r
            .min(rect.width() * 0.5)
            .min(rect.height() * 0.5);
        let tl = (rect.left() + cr, rect.top() + cr);
        let tr = (rect.right() - cr, rect.top() + cr);
        let bl = (rect.left() + cr, rect.bottom() - cr);
        let br = (rect.right() - cr, rect.bottom() - cr);
        for k in 1..=12 {
            let theta = (k as f32 / 13.0) * std::f32::consts::FRAC_PI_2;
            let (ct, st) = (theta.cos(), theta.sin());
            pts = clip_halfplane(pts, ct, st, tl.0 * ct + tl.1 * st - cr);
            pts = clip_halfplane(pts, -ct, st, -tr.0 * ct + tr.1 * st - cr);
            pts = clip_halfplane(pts, ct, -st, bl.0 * ct - bl.1 * st - cr);
            pts = clip_halfplane(pts, -ct, -st, -br.0 * ct - br.1 * st - cr);
        }
    }
    pts
}

fn build_swept_panel_shapes(
    rect: Rect,
    old_fill: Color32,
    new_fill: Color32,
    corner_r: f32,
) -> Vec<Shape> {
    let Some((origin, radius, _, _)) = THEME_SWEEP.with(|c| c.get()) else {
        return vec![Shape::rect_filled(rect, Rounding::same(corner_r), old_fill)];
    };
    if old_fill == new_fill {
        return vec![Shape::rect_filled(rect, Rounding::same(corner_r), old_fill)];
    }
    let r = radius.max(1.0);
    let outer = [rect.left_top(), rect.right_top(), rect.left_bottom(), rect.right_bottom()]
        .into_iter()
        .map(|c| origin.distance(c))
        .fold(r + 10.0, f32::max)
        + 10.0;
    let segs = 64usize;
    let mut out = Vec::new();

    let circle_pts: Vec<Pos2> = (0..segs)
        .map(|i| {
            let ang = (i as f32 / segs as f32) * std::f32::consts::TAU;
            Pos2::new(origin.x + ang.cos() * r, origin.y + ang.sin() * r)
        })
        .collect();
    let clipped_in = clip_poly_to_rect(&circle_pts, rect, corner_r);
    if clipped_in.len() >= 3 {
        let mut mesh_in = egui::Mesh::default();
        for &pt in &clipped_in {
            mesh_in.colored_vertex(pt, new_fill);
        }
        for i in 1..clipped_in.len() - 1 {
            mesh_in.add_triangle(0, i as u32, (i + 1) as u32);
        }
        out.push(Shape::mesh(mesh_in));
    }

    if outer > r {
        let mut mesh_out = egui::Mesh::default();
        for i in 0..segs {
            let a0 = (i as f32 / segs as f32) * std::f32::consts::TAU;
            let a1 = ((i + 1) as f32 / segs as f32) * std::f32::consts::TAU;
            let quad = [
                Pos2::new(origin.x + a0.cos() * r, origin.y + a0.sin() * r),
                Pos2::new(origin.x + a0.cos() * outer, origin.y + a0.sin() * outer),
                Pos2::new(origin.x + a1.cos() * outer, origin.y + a1.sin() * outer),
                Pos2::new(origin.x + a1.cos() * r, origin.y + a1.sin() * r),
            ];
            let clipped = clip_poly_to_rect(&quad, rect, corner_r);
            if clipped.len() >= 3 {
                let base = mesh_out.vertices.len() as u32;
                for &pt in &clipped {
                    mesh_out.colored_vertex(pt, old_fill);
                }
                for k in 1..clipped.len() - 1 {
                    mesh_out.add_triangle(base, base + k as u32, base + (k + 1) as u32);
                }
            }
        }
        if !mesh_out.indices.is_empty() {
            out.push(Shape::mesh(mesh_out));
        }
    }
    out
}

fn paint_swept_panel(painter: &egui::Painter, rect: Rect, old_fill: Color32, new_fill: Color32) {
    let p = painter.with_clip_rect(rect);
    for s in build_swept_panel_shapes(rect, old_fill, new_fill, 0.0) {
        p.add(s);
    }
}

fn paint_swept_rounded_rect(
    painter: &egui::Painter,
    rect: Rect,
    corner_r: f32,
    old_fill: Color32,
    new_fill: Color32,
    stroke: Stroke,
) {
    let p = painter.with_clip_rect(rect);
    for s in build_swept_panel_shapes(rect, old_fill, new_fill, corner_r) {
        p.add(s);
    }
    if stroke.width > 0.0 && stroke.color.a() > 0 {
        painter.rect_stroke(rect, Rounding::same(corner_r), stroke);
    }
}

fn paint_swept_pill_box(
    painter: &egui::Painter,
    rect: Rect,
    corner_r: f32,
    hovered: bool,
    active_border: bool,
) {
    let old_fill = if hovered { card_hover() } else { pill_bg() };
    let new_pal = ui_pal_new();
    let new_fill = if hovered { new_pal.card_hover } else { new_pal.pill_bg };
    let old_border = if active_border { border_bright() } else { border_col() };
    let new_border = if active_border { new_pal.border_bright } else { new_pal.border };
    let border = if let Some((origin, radius, _, _)) = THEME_SWEEP.with(|c| c.get()) {
        let dist = rect.center().distance(origin);
        let blend = ((radius - dist) * 0.5).clamp(0.0, 1.0);
        lerp_color(old_border, new_border, blend)
    } else {
        old_border
    };
    paint_swept_rounded_rect(painter, rect, corner_r, old_fill, new_fill, Stroke::new(1.0_f32, border));
}
fn bar_bg() -> Color32 { ui_pal().bar_bg }
fn sidebar_bg() -> Color32 { ui_pal().sidebar_bg }
fn card_bg() -> Color32 { ui_pal().card_bg }
fn card_hover() -> Color32 { ui_pal().card_hover }
fn pill_bg() -> Color32 { ui_pal().pill_bg }
fn popover_bg() -> Color32 { ui_pal().popover_bg }
fn border_col() -> Color32 { ui_pal().border }
fn border_bright() -> Color32 { ui_pal().border_bright }
fn icon_box_bg() -> Color32 { ui_pal().icon_box_bg }
fn divider_col() -> Color32 { ui_pal().divider_col }
fn track_bg() -> Color32 { ui_pal().track_bg }
fn nav_hover_bg() -> Color32 { ui_pal().nav_hover_bg }

fn contrasting_fg(bg: Color32) -> Color32 {
    let lum = (bg.r() as u32 * 299 + bg.g() as u32 * 587 + bg.b() as u32 * 114) / 1000;
    if lum > 175 {
        Color32::from_rgb(16, 18, 22)
    } else {
        Color32::WHITE
    }
}

const TEXT_PRIMARY: Color32 = Color32::from_rgb(238, 242, 248);
const TEXT_MUTED: Color32 = Color32::from_rgb(134, 145, 165);
const TEXT_DIM: Color32 = Color32::from_rgb(122, 134, 154);
const STAR_GOLD: Color32 = Color32::from_rgb(250, 204, 21);
const REPLAY_GREEN: Color32 = Color32::from_rgb(52, 211, 153);

struct PopoverLayout {
    anchor: Option<Rect>,
    toggled_this_frame: bool,
}

thread_local! {
    static UI_LANG: std::cell::Cell<rewind::config::AppLanguage> =
        const { std::cell::Cell::new(rewind::config::AppLanguage::English) };
}

fn set_ui_lang(lang: rewind::config::AppLanguage) {
    UI_LANG.with(|cell| cell.set(lang));
}

fn ui_lang() -> rewind::config::AppLanguage {
    UI_LANG.with(|cell| cell.get())
}

fn friendly_clip_title(raw: &str, game: &str) -> String {
    let raw_prefix = format!("{game} Clip ");
    if raw.starts_with(&raw_prefix)
        && raw[raw_prefix.len()..]
            .chars()
            .all(|c| c.is_ascii_digit() || c == '_')
    {
        format!("{game} Clip")
    } else {
        raw.to_owned()
    }
}

fn tr_ui(s: &str) -> &str {
    rewind::i18n::tr_dyn(ui_lang(), s)
}

/// Non-blocking warning shown when a size-capped export is long enough to
/// lose resolution/fps. The export still runs; this just tells the user what
/// to expect.
fn export_long_clip_warning(
    clip: &ClipRecord,
    duration_secs: f32,
    preset: rewind::transcoder::ExportPreset,
) -> Option<String> {
    let limit = preset.target_bytes?;
    if duration_secs <= 60.5 {
        return None;
    }
    let plan = rewind::transcoder::preview_export_plan(
        preset,
        clip.width,
        clip.height,
        clip.fps,
        duration_secs,
        true,
    );
    let reduced = (clip.height > 0 && plan.height < clip.height)
        || (clip.fps > 0 && plan.fps < clip.fps);
    if !reduced {
        return None;
    }
    Some(format!(
        "{} {}p{} — {} ({} MB).",
        tr_ui("Longer clips export at reduced quality:"),
        plan.height,
        plan.fps,
        tr_ui("the encoder automatically fits the clip under the size cap"),
        limit / 1_000_000,
    ))
}

/// One-line predicted output for a preset, used in the export popover.
fn export_preview_text(
    preset: rewind::transcoder::ExportPreset,
    clip: &ClipRecord,
    duration_secs: f32,
) -> String {
    if !preset.requires_encode() {
        return format!(
            "{}×{} · {} fps · {}",
            clip.width,
            clip.height,
            clip.fps,
            tr_ui("Lossless remux, no re-encode")
        );
    }
    let plan = rewind::transcoder::preview_export_plan(
        preset,
        clip.width,
        clip.height,
        clip.fps,
        duration_secs.max(0.5),
        true,
    );
    let codec = if plan.prefer_hevc { "HEVC" } else { "H.264" };
    let mbps = plan.video_bps as f64 / 1_000_000.0;
    let est_mb = ((plan.video_bps as f64 / 8.0 + plan.audio_bytes_per_sec as f64)
        * duration_secs.max(0.5) as f64)
        / 1_000_000.0;
    format!(
        "{}×{} · {} fps · {codec} · {mbps:.1} Mbps · ≈{est_mb:.1} MB",
        plan.width, plan.height, plan.fps
    )
}

fn reveal_clip_with_toast(state: &mut RewindUiState, file_path: &str, _now_secs: f64) {
    let path = file_path.to_owned();
    let tx = state.reveal_tx.clone();
    std::thread::spawn(move || {
        let ok = rewind::win_ffi::reveal_in_explorer(&path);
        let _ = tx.send(ok);
    });
}

pub fn render_app(ctx: &egui::Context, state: &mut RewindUiState) {
    set_ui_lang(state.snapshot.config.language);
    let now_secs = ctx.input(|i| i.time);
    state.poll_background_ipc(ctx, now_secs);
    let was_rebinding = state.rebind_target != RebindTarget::None;
    handle_ui_key_rebind(ctx, state, now_secs);
    if !ctx.wants_keyboard_input() && !was_rebinding {
        if ctx.input(|i| i.key_pressed(Key::F11)) {
            state.app_fullscreen = !state.app_fullscreen;
            set_active_window_borderless_fullscreen(state.app_fullscreen);
            state.viewport_fullscreen_applied = state.app_fullscreen;
        } else if ctx.input(|i| i.key_pressed(Key::Escape))
            && state.app_fullscreen
            && state.selected_clip_id.is_none()
            && !state.modal_editor_open
            && !state.show_import_modal
            && state.rename_modal_clip.is_none()
            && !state.show_close_recording_notice
            && state.clip_context_menu.is_none()
            && state.active_popup == ActivePopup::None
            && state.tour_step.is_none()
            && !state.force_onboarding_preview
            && state.snapshot.config.onboarding_completed
        {
            state.app_fullscreen = false;
            set_active_window_borderless_fullscreen(false);
            state.viewport_fullscreen_applied = false;
        }
    }
    if state.restarting_from_pid.is_some() {
        ctx.request_repaint();
    }

    if state.should_auto_close_now {
        state.allow_close_now = true;
        ctx.send_viewport_cmd(ViewportCommand::Close);
        return;
    }
    if ctx.input(|i| i.viewport().close_requested())
        && !state.allow_close_now
        && state.daemon_connected
        && (state.snapshot.replay_on || state.snapshot.recording_active)
        && !state.snapshot.config.suppress_recording_close_prompt
    {
        ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        state.show_close_recording_notice = true;
    }
    if state.selected_clip_id.is_none() && !state.app_fullscreen && state.viewport_fullscreen_applied {
        set_active_window_borderless_fullscreen(false);
        state.viewport_fullscreen_applied = false;
    }

    let bg_pause = !ctx.input(|i| i.focused)
        || ctx.input(|i| i.viewport().minimized.unwrap_or(false))
        || state.selected_clip_id.is_some()
        || state.modal_editor_open
        || state.show_import_modal
        || state.rename_modal_clip.is_some()
        || state.force_onboarding_preview
        || (state.is_eco_active() && state.snapshot.recording_active);
    state.set_bg_video_paused(bg_pause);

    if let Some(new_rgb) = state.ensure_background_loaded(ctx) {
        if state.snapshot.config.auto_adjust_palette
            && state.snapshot.config.custom_accent_rgb != Some(new_rgb)
        {
            state.snapshot.config.custom_accent_rgb = Some(new_rgb);
            state.push_config_update(now_secs);
        }
    }

    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let active_reveal = state.active_theme_reveal(ctx, now_secs);
    let pal_accent = active_reveal
        .as_ref()
        .map(|(_, _, old_ac, _, _)| *old_ac)
        .unwrap_or_else(|| accent.color());
    let build_pal = |ac: Color32| {
        if state.bg_texture.is_some() {
            let ambient = if state.snapshot.config.auto_adjust_palette {
                state
                    .bg_ambient_tint
                    .unwrap_or(Color32::from_rgb(16, 16, 18))
            } else {
                Color32::from_rgb(
                    (ac.r() / 8).max(10),
                    (ac.g() / 8).max(10),
                    (ac.b() / 8).max(10),
                )
            };
            UiPalette::from_ambient(ambient)
        } else {
            UiPalette::default_dark()
        }
    };
    UI_PAL.with(|p| p.set(build_pal(pal_accent)));
    UI_PAL_NEW.with(|p| p.set(build_pal(accent.color())));

    let flash_alpha = compute_clip_flash_alpha(ctx, state, now_secs);
    apply_apple_rounding(ctx);
    THEME_SWEEP.with(|cell| {
        cell.set(
            active_reveal
                .as_ref()
                .map(|(origin, r, old_ac, _, _)| (*origin, *r, *old_ac, accent.color())),
        );
    });
    state.ensure_app_icon_synced(ctx, accent.color());
    state.ensure_profile_avatar_loaded(ctx);
    let modal_opaque = state.selected_clip_id.is_some()
        && (state.modal_fullscreen
            || (state.modal_blur_tex.is_some()
                && (now_secs - state.modal_opened_at) >= 0.22));
    if !modal_opaque {
        paint_fluent_background_reveal(
            ctx,
            accent.color(),
            state.bg_texture.as_ref(),
            state.bg_ambient_tint,
            state.snapshot.config.background_brightness,
            active_reveal
                .as_ref()
                .map(|(o, r, oa, ot, ob)| (*o, *r, *oa, ot.as_ref(), *ob)),
        );
    }

    let mut pop = PopoverLayout {
        anchor: None,
        toggled_this_frame: false,
    };

    let modal_blocking = state.selected_clip_id.is_some()
        || state.rename_modal_clip.is_some()
        || state.show_close_recording_notice
        || state.show_import_modal
        || !state.snapshot.config.onboarding_completed
        || state.force_onboarding_preview
        || state.tour_step.is_some();

    let popover_rect = if !modal_opaque {
        render_top_bar(ctx, state, &mut pop, now_secs, flash_alpha, modal_blocking);
        render_sidebar(ctx, state);

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(Color32::TRANSPARENT)
                    .inner_margin(Margin::symmetric(24.0, 18.0)),
            )
            .show(ctx, |ui| {
                if modal_blocking {
                    ui.disable();
                }
                let prev_tab_id = Id::new("main_tab_prev");
                let prev_tab = ctx.data(|d| d.get_temp::<NavTab>(prev_tab_id));
                if prev_tab != Some(state.active_tab) {
                    ctx.data_mut(|d| {
                        d.insert_temp(prev_tab_id, state.active_tab);
                        for src in ["home_scroll", "library_scroll", "folders_scroll", "settings_scroll"] {
                            let sid = Id::new(("smooth_bounce_scroll", src));
                            d.remove::<BounceScrollState>(sid);
                        }
                    });
                }
                let tab_t = anim_open_progress(
                    ctx,
                    Id::new("main_tab_anim"),
                    state.active_tab as u64,
                    now_secs,
                    0.16,
                );
                let avail_r = ui.available_rect_before_wrap();
                let anim_r = avail_r.translate(Vec2::new(0.0, (1.0 - tab_t) * 8.0));
                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(anim_r), |ui| {
                    ui.set_opacity(tab_t);
                    match state.active_tab {
                        NavTab::Home => render_home(ui, state, &mut pop, now_secs),
                        NavTab::AllClips | NavTab::Favorites => render_library(ui, state, &mut pop, now_secs),
                        NavTab::Folders => render_folders(ui, state),
                        NavTab::Settings => render_settings(ui, state, &mut pop, now_secs),
                    }
                });
            });

        render_active_popover(ctx, state, pop.anchor, now_secs)
    } else {
        None
    };

    if state.selected_clip_id.is_some() {
        render_clip_modal(ctx, state, now_secs);
    } else if crate::gl_interop::has_active_ring() {
        let r = Rect::from_min_size(ctx.screen_rect().left_top(), Vec2::splat(2.0));
        ctx.layer_painter(egui::LayerId::new(
            Order::Background,
            Id::new("gl_ring_release"),
        ))
        .add(egui::PaintCallback {
            rect: r,
            callback: std::sync::Arc::new(eframe::egui_glow::CallbackFn::new(
                move |_info, painter| {
                    crate::gl_interop::release_ring_keep_device(painter.gl());
                },
            )),
        });
    }

    render_clip_context_menu(ctx, state, now_secs);
    render_bulk_action_bar(ctx, state, now_secs, modal_blocking);
    render_rename_clip_modal(ctx, state, now_secs);
    render_close_notice_modal(ctx, state);
    render_undo_or_status_toast(ctx, state, now_secs, modal_blocking);
    render_encoder_capacity_alert(ctx, state);
    render_daemon_connecting_overlay(ctx, state, now_secs);
    render_mandatory_update_modal(ctx, state);
    render_import_modal(ctx, state, now_secs);
    render_onboarding_and_tour(ctx, state, now_secs);

    if !pop.toggled_this_frame && state.active_popup != ActivePopup::None {
        if pop.anchor.is_none() {
            state.active_popup = ActivePopup::None;
        } else {
            let esc_pressed = ctx.input(|i| i.key_pressed(Key::Escape));
            let clicked_outside = ctx.input(|i| {
                if !i.pointer.any_pressed() {
                    return false;
                }
                if let (Some(pos), Some(r)) = (i.pointer.interact_pos(), popover_rect) {
                    !r.contains(pos)
                } else {
                    true
                }
            });
            if esc_pressed || clicked_outside {
                state.active_popup = ActivePopup::None;
            }
        }
    }
}

fn apply_apple_rounding(ctx: &egui::Context) {
    if ctx.style().visuals.window_rounding == Rounding::same(16.0) {
        return;
    }
    ctx.style_mut(|s| {
        s.visuals.window_rounding = Rounding::same(16.0);
        s.visuals.menu_rounding = Rounding::same(14.0);
        s.visuals.widgets.noninteractive.rounding = Rounding::same(12.0);
        s.visuals.widgets.inactive.rounding = Rounding::same(10.0);
        s.visuals.widgets.hovered.rounding = Rounding::same(10.0);
        s.visuals.widgets.active.rounding = Rounding::same(10.0);
        s.visuals.widgets.open.rounding = Rounding::same(10.0);
    });
}

fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

fn anim_open_progress(ctx: &egui::Context, id: Id, key: u64, now_secs: f64, duration: f32) -> f32 {
    let (prev_key, started_at) = ctx.data_mut(|d| {
        let entry = d.get_temp_mut_or_insert_with(id, || (key, now_secs));
        if entry.0 != key {
            *entry = (key, now_secs);
        }
        *entry
    });
    let _ = prev_key;
    let raw = ((now_secs - started_at) as f32 / duration).clamp(0.0, 1.0);
    if raw < 1.0 {
        ctx.request_repaint();
    }
    ease_out_cubic(raw)
}

#[derive(Clone, Copy)]
struct BounceScrollState {
    target_y: f32,
    current_y: f32,
    overscroll: f32,
    last_max_y: f32,
    last_time: f64,
}

fn smooth_bounce_scroll(ui: &mut Ui, id_source: &str, add_contents: impl FnOnce(&mut Ui)) {
    let id = Id::new(("smooth_bounce_scroll", id_source));
    let now = ui.input(|i| i.time);
    let avail = ui.available_rect_before_wrap();
    let top_layer_is_base = ui
        .input(|i| i.pointer.hover_pos())
        .and_then(|p| ui.ctx().layer_id_at(p))
        .map(|l| matches!(l.order, Order::Background | Order::Middle))
        .unwrap_or(true);
    let hovered = ui.is_enabled() && top_layer_is_base && ui.rect_contains_pointer(avail);

    let mut s = ui.ctx().data_mut(|d| {
        d.get_temp::<BounceScrollState>(id).unwrap_or(BounceScrollState {
            target_y: 0.0,
            current_y: 0.0,
            overscroll: 0.0,
            last_max_y: 0.0,
            last_time: now,
        })
    });

    let dt = ((now - s.last_time) as f32).clamp(0.001, 0.05);
    s.last_time = now;

    let not_dragging_widget = ui.ctx().dragged_id().is_none();
    let on_scrollbar = ui.input(|i| {
        i.pointer
            .hover_pos()
            .or_else(|| i.pointer.interact_pos())
            .is_some_and(|p| p.x >= avail.right() - 22.0)
    });
    let (wheel_y, drag_y, pointer_down) = if hovered {
        ui.input(|i| {
            let down = i.pointer.primary_down() && not_dragging_widget && !on_scrollbar;
            let dy = if down { i.pointer.delta().y } else { 0.0 };
            let wy = if i.raw_scroll_delta.y.abs() > 0.01 {
                i.raw_scroll_delta.y
            } else {
                i.smooth_scroll_delta.y
            };
            (wy, dy, down)
        })
    } else {
        (0.0, 0.0, false)
    };
    let scroll_delta = wheel_y * 1.35 + drag_y;
    if scroll_delta.abs() > 0.01 {
        if wheel_y.abs() > 0.01 {
            ui.ctx().input_mut(|i| {
                i.raw_scroll_delta.y = 0.0;
                i.smooth_scroll_delta.y = 0.0;
            });
        }
        s.target_y -= scroll_delta;
        if s.target_y < 0.0 {
            let excess = -s.target_y;
            s.target_y = 0.0;
            s.overscroll = (s.overscroll + excess * 0.35).min(48.0);
        } else if s.target_y > s.last_max_y {
            let excess = s.target_y - s.last_max_y;
            s.target_y = s.last_max_y;
            s.overscroll = (s.overscroll - excess * 0.35).max(-48.0);
        }
    }

    let k = 1.0 - (-22.0 * dt).exp();
    s.current_y += (s.target_y - s.current_y) * k;
    if !pointer_down {
        s.overscroll *= (-14.0 * dt).exp();
    }
    if s.overscroll.abs() < 0.05 {
        s.overscroll = 0.0;
    }

    let scroll_offset = s.current_y.clamp(0.0, s.last_max_y) + (-s.overscroll).max(0.0);
    let prev_scroll_style = ui.style().spacing.scroll;
    ui.style_mut().spacing.scroll.floating_width = 5.0;
    ui.style_mut().spacing.scroll.bar_width = 10.0;
    ui.style_mut().spacing.scroll.handle_min_length = 32.0;
    let out = egui::ScrollArea::vertical()
        .id_salt(id_source)
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
        .auto_shrink([false, false])
        .vertical_scroll_offset(scroll_offset)
        .show(ui, |ui| {
            ui.vertical(|ui| {
                if s.overscroll > 0.2 {
                    ui.add_space(s.overscroll);
                }
                add_contents(ui);
                if s.overscroll < -0.2 {
                    ui.add_space(-s.overscroll);
                }
            });
        });
    ui.style_mut().spacing.scroll = prev_scroll_style;

    let max_y = (out.content_size.y - s.overscroll.abs() - out.inner_rect.height()).max(0.0);
    let egui_y = out.state.offset.y;
    if (egui_y - scroll_offset).abs() > 0.5 && wheel_y.abs() <= 0.01 {
        let synced = egui_y.clamp(0.0, max_y);
        s.target_y = synced;
        s.current_y = synced;
        s.overscroll = 0.0;
    }
    s.last_max_y = max_y;
    s.target_y = s.target_y.clamp(0.0, max_y);
    s.current_y = s.current_y.clamp(0.0, max_y);

    if (s.target_y - s.current_y).abs() > 0.2 || s.overscroll.abs() > 0.2 {
        ui.ctx().request_repaint();
    }

    ui.ctx().data_mut(|d| d.insert_temp(id, s));
}

fn handle_ui_key_rebind(ctx: &egui::Context, state: &mut RewindUiState, now_secs: f64) {
    if state.rebind_target == RebindTarget::None {
        return;
    }
    ctx.request_repaint_after(std::time::Duration::from_millis(16));
    if let Some(combo) = rewind::win_ffi::poll_pressed_hotkey_combo() {
        state.apply_rebind(combo, now_secs);
        return;
    }
    let mut captured: Option<String> = None;
    let mut disable_hotkey = false;
    ctx.input(|i| {
        if i.key_pressed(Key::Escape) {
            disable_hotkey = true;
            return;
        }
        for ev in &i.events {
            if let egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = ev
            {
                if let Some(kname) = key_display_name(*key) {
                    let mut parts = Vec::new();
                    if modifiers.ctrl {
                        parts.push("Ctrl");
                    }
                    if modifiers.alt {
                        parts.push("Alt");
                    }
                    if modifiers.shift {
                        parts.push("Shift");
                    }
                    parts.push(kname);
                    captured = Some(parts.join("+"));
                    break;
                }
            }
        }
    });
    if disable_hotkey {
        state.apply_rebind("None".to_owned(), now_secs);
    } else if let Some(combo) = captured {
        state.apply_rebind(combo, now_secs);
    }
}

fn key_display_name(key: Key) -> Option<&'static str> {
    Some(match key {
        Key::F1 => "F1",
        Key::F2 => "F2",
        Key::F3 => "F3",
        Key::F4 => "F4",
        Key::F5 => "F5",
        Key::F6 => "F6",
        Key::F7 => "F7",
        Key::F8 => "F8",
        Key::F9 => "F9",
        Key::F10 => "F10",
        Key::F11 => "F11",
        Key::F12 => "F12",
        Key::F13 => "F13",
        Key::F14 => "F14",
        Key::F15 => "F15",
        Key::F16 => "F16",
        Key::F17 => "F17",
        Key::F18 => "F18",
        Key::F19 => "F19",
        Key::F20 => "F20",
        Key::F21 => "F21",
        Key::F22 => "F22",
        Key::F23 => "F23",
        Key::F24 => "F24",
        Key::A => "A",
        Key::B => "B",
        Key::C => "C",
        Key::D => "D",
        Key::E => "E",
        Key::F => "F",
        Key::G => "G",
        Key::H => "H",
        Key::I => "I",
        Key::J => "J",
        Key::K => "K",
        Key::L => "L",
        Key::M => "M",
        Key::N => "N",
        Key::O => "O",
        Key::P => "P",
        Key::Q => "Q",
        Key::R => "R",
        Key::S => "S",
        Key::T => "T",
        Key::U => "U",
        Key::V => "V",
        Key::W => "W",
        Key::X => "X",
        Key::Y => "Y",
        Key::Z => "Z",
        Key::Num0 => "0",
        Key::Num1 => "1",
        Key::Num2 => "2",
        Key::Num3 => "3",
        Key::Num4 => "4",
        Key::Num5 => "5",
        Key::Num6 => "6",
        Key::Num7 => "7",
        Key::Num8 => "8",
        Key::Num9 => "9",
        Key::Space => "Space",
        Key::Tab => "Tab",
        Key::Enter => "Enter",
        Key::Backspace => "Backspace",
        Key::Insert => "Insert",
        Key::Delete => "Delete",
        Key::Home => "Home",
        Key::End => "End",
        Key::PageUp => "PageUp",
        Key::PageDown => "PageDown",
        Key::ArrowUp => "Up",
        Key::ArrowDown => "Down",
        Key::ArrowLeft => "Left",
        Key::ArrowRight => "Right",
        Key::Minus => "-",
        Key::Equals => "=",
        Key::Plus => "Plus",
        Key::OpenBracket => "[",
        Key::CloseBracket => "]",
        Key::Backslash => "\\",
        Key::Semicolon => ";",
        Key::Quote => "'",
        Key::Comma => ",",
        Key::Period => ".",
        Key::Slash => "/",
        Key::Backtick => "`",
        _ => return None,
    })
}

fn render_top_bar(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    pop: &mut PopoverLayout,
    now_secs: f64,
    flash_alpha: f32,
    modal_blocking: bool,
) {
    let is_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let bar_border = lerp_color(
        border_col(),
        accent.color(),
        flash_alpha * 0.55,
    );

    egui::TopBottomPanel::top("top_command_bar")
        .exact_height(46.0)
        .frame(
            egui::Frame::none()
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::new(1.0_f32, bar_border))
                .inner_margin(Margin::symmetric(12.0, 6.0)),
        )
        .show(ctx, |ui| {
            paint_swept_panel(ui.painter(), ui.clip_rect(), bar_bg(), ui_pal_new().bar_bg);
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;

                let (logo_rect, logo_resp) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
                if let Some(tex) = &state.app_icon_texture {
                    ui.painter().image(
                        tex.id(),
                        logo_rect,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                }
                if logo_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    state.navigate(NavTab::Home);
                }

                let back_resp = icon_button(
                    ui,
                    Vec2::splat(24.0),
                    UiIcon::ChevronLeft,
                    if state.can_go_back() { TEXT_PRIMARY } else { TEXT_DIM },
                    Color32::TRANSPARENT,
                    state.can_go_back(),
                );
                if state.can_go_back() && back_resp.clicked() {
                    state.go_back();
                }

                let fwd_resp = icon_button(
                    ui,
                    Vec2::splat(24.0),
                    UiIcon::ChevronRight,
                    if state.can_go_forward() { TEXT_PRIMARY } else { TEXT_DIM },
                    Color32::TRANSPARENT,
                    state.can_go_forward(),
                );
                if state.can_go_forward() && fwd_resp.clicked() {
                    state.go_forward();
                }

                let (source_text, dot_color) = if state.restarting_from_pid.is_some() {
                    (
                        tr_ui("Restarting Daemon...").to_owned(),
                        Color32::from_rgb(96, 107, 126),
                    )
                } else if let Some(game) = &state.snapshot.active_game {
                    let st = tr_ui(if state.snapshot.replay_on { "Ready" } else { "Paused" });
                    let col = if state.snapshot.replay_on {
                        REPLAY_GREEN
                    } else {
                        Color32::from_rgb(138, 148, 166)
                    };
                    (format!("{game}  •  {st}"), col)
                } else if let Some(manual) = &state.snapshot.manual_source {
                    let st = tr_ui(if state.snapshot.replay_on { "Ready" } else { "Paused" });
                    let manual_lbl = if manual.eq_ignore_ascii_case("Desktop") {
                        tr_ui("Desktop")
                    } else {
                        manual.as_str()
                    };
                    let col = if state.snapshot.replay_on {
                        REPLAY_GREEN
                    } else {
                        Color32::from_rgb(138, 148, 166)
                    };
                    (format!("{manual_lbl}  •  {st}"), col)
                } else {
                    (
                        tr_ui("Start Your Game To Record").to_owned(),
                        Color32::from_rgb(96, 107, 126),
                    )
                };

                let source_display = truncate_text(&source_text, 24);
                let src_resp = dropdown_pill(
                    ui,
                    &source_display,
                    Some(dot_color),
                    None,
                    state.active_popup == ActivePopup::CaptureSource,
                    148.0,
                );
                let src_rect = src_resp.rect;
                let src_raw_click = !modal_blocking
                    && ui.input(|i| {
                        i.pointer.any_click()
                            && i.pointer.interact_pos().is_some_and(|p| src_rect.contains(p))
                    });
                if src_resp.clicked() || src_raw_click {
                    rewind::log::info(
                        "ui",
                        &format!(
                            "topbar click src={} pill={:?} ptr={:?}",
                            state.active_popup == ActivePopup::CaptureSource,
                            src_rect,
                            ctx.input(|i| i.pointer.interact_pos())
                        ),
                    );
                    state.toggle_popup(ActivePopup::CaptureSource);
                    pop.toggled_this_frame = true;
                }
                if state.active_popup == ActivePopup::CaptureSource {
                    pop.anchor = Some(src_rect);
                }

                let clip_label = state.snapshot.config.clip_length.short_label();
                let hotkey_str =
                    rewind::win_ffi::hotkey_display_label(&state.snapshot.config.hotkey_save_clip);
                let (save_clicked, len_clicked, split_rect) = split_clip_pill(
                    ui,
                    clip_label,
                    &hotkey_str,
                    state.active_popup == ActivePopup::ClipLength,
                    accent.color(),
                    flash_alpha,
                );
                let len_raw_click = !modal_blocking
                    && !save_clicked
                    && ui.input(|i| {
                        i.pointer.any_click()
                            && i.pointer.interact_pos().is_some_and(|p| split_rect.contains(p))
                    });
                if save_clicked {
                    state.dispatch_ipc(IpcRequest::SaveClipNow, now_secs);
                }
                if len_clicked || len_raw_click {
                    rewind::log::info(
                        "ui",
                        &format!(
                            "topbar click len={} pill={:?} ptr={:?}",
                            state.active_popup == ActivePopup::ClipLength,
                            split_rect,
                            ctx.input(|i| i.pointer.interact_pos())
                        ),
                    );
                    state.toggle_popup(ActivePopup::ClipLength);
                    pop.toggled_this_frame = true;
                }
                if state.active_popup == ActivePopup::ClipLength {
                    pop.anchor = Some(split_rect);
                }

                let qual_label = state.snapshot.config.top_bar_quality_label();
                let qual_resp = dropdown_pill(
                    ui,
                    &qual_label,
                    None,
                    None,
                    state.active_popup == ActivePopup::VideoQuality,
                    104.0,
                );
                let qual_rect = qual_resp.rect;
                let qual_raw_click = !modal_blocking
                    && ui.input(|i| {
                        i.pointer.primary_clicked()
                            && i.pointer.interact_pos().is_some_and(|p| qual_rect.contains(p))
                    });
                if qual_resp.clicked() || qual_raw_click {
                    rewind::log::info(
                        "ui",
                        &format!(
                            "topbar click qual={} pill={:?} ptr={:?}",
                            state.active_popup == ActivePopup::VideoQuality,
                            qual_rect,
                            ctx.input(|i| i.pointer.interact_pos())
                        ),
                    );
                    state.toggle_popup(ActivePopup::VideoQuality);
                    pop.toggled_this_frame = true;
                }
                if state.active_popup == ActivePopup::VideoQuality {
                    pop.anchor = Some(qual_rect);
                }

                let pills_right = qual_rect.right();
                let pill_row_top = qual_rect.top();
                let pill_row_bottom = qual_rect.bottom();

                let rec_active =
                    state.restarting_from_pid.is_none() && state.snapshot.recording_active;
                let rec_w_est = if rec_active { 92.0 } else { 58.0 };
                let right_cluster_w = if state.search_open { 548.0 } else { 408.0 } + rec_w_est;
                let drag_w = (ui.available_width() - right_cluster_w).max(0.0);
                let drag_resp = ui.allocate_response(Vec2::new(drag_w, 32.0), Sense::click_and_drag());
                if drag_resp.drag_started_by(egui::PointerButton::Primary) {
                    let on_pill_row = ctx
                        .input(|i| i.pointer.interact_pos())
                        .is_some_and(|p| {
                            p.x <= pills_right && p.y >= pill_row_top && p.y <= pill_row_bottom
                        });
                    if !on_pill_row {
                        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                    }
                }
                if drag_resp.double_clicked() {
                    ctx.send_viewport_cmd(ViewportCommand::Maximized(!is_maximized));
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;

                    let close_resp = window_ctrl_button(ui, UiIcon::Close, true);
                    if close_resp.clicked() {
                        if state.daemon_connected
                            && (state.snapshot.replay_on || state.snapshot.recording_active)
                            && !state.snapshot.config.suppress_recording_close_prompt
                        {
                            state.show_close_recording_notice = true;
                        } else {
                            state.allow_close_now = true;
                            ctx.send_viewport_cmd(ViewportCommand::Close);
                        }
                    }
                    let max_resp = window_ctrl_button(ui, UiIcon::Maximize, false);
                    if max_resp.clicked() {
                        ctx.send_viewport_cmd(ViewportCommand::Maximized(!is_maximized));
                    }
                    let min_resp = window_ctrl_button(ui, UiIcon::Minimize, false);
                    if min_resp.clicked() {
                        ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                    }

                    ui.add_space(2.0);

                    let av_resp = avatar_button(
                        ui,
                        state.profile_avatar_texture.as_ref(),
                        state.active_popup == ActivePopup::Profile,
                        accent,
                    );
                    if av_resp.clicked() {
                        state.toggle_popup(ActivePopup::Profile);
                        pop.toggled_this_frame = true;
                    }
                    if state.active_popup == ActivePopup::Profile {
                        pop.anchor = Some(av_resp.rect);
                    }

                    let bell_active = state.active_popup == ActivePopup::Notifications;
                    let (bell_rect, bell_resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                    let bell_bg = if bell_active || bell_resp.hovered() {
                        pill_bg()
                    } else {
                        Color32::TRANSPARENT
                    };
                    ui.painter().rect_filled(bell_rect, Rounding::same(6.0), bell_bg);
                    if bell_active {
                        ui.painter().rect_stroke(
                            bell_rect,
                            Rounding::same(6.0),
                            Stroke::new(1.2_f32, Color32::from_rgb(200, 210, 228)),
                        );
                    }
                    paint_icon(
                        ui.painter(),
                        bell_rect.shrink(6.0),
                        UiIcon::Bell,
                        if bell_active { TEXT_PRIMARY } else { TEXT_MUTED },
                    );
                    if bell_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        state.toggle_popup(ActivePopup::Notifications);
                        pop.toggled_this_frame = true;
                    }
                    if bell_active {
                        pop.anchor = Some(bell_rect);
                    }

                    let lang = state.snapshot.config.language;
                    let replay_on = state.restarting_from_pid.is_none() && state.snapshot.replay_on;
                    let replay_text = rewind::i18n::tr(
                        lang,
                        if replay_on { "Replay On" } else { "Replay Off" },
                    );
                    let (r_rect, r_resp) = ui.allocate_exact_size(Vec2::new(96.0, 28.0), Sense::click());
                    let (r_bg, r_border, r_dot, r_fg) = if replay_on {
                        (
                            Color32::from_rgba_unmultiplied(16, 185, 129, 30),
                            Color32::from_rgb(30, 96, 72),
                            REPLAY_GREEN,
                            Color32::from_rgb(167, 243, 208),
                        )
                    } else {
                        (
                            if r_resp.hovered() { card_hover() } else { pill_bg() },
                            border_col(),
                            Color32::from_rgb(112, 122, 140),
                            TEXT_MUTED,
                        )
                    };
                    ui.painter().rect_filled(r_rect, Rounding::same(7.0), r_bg);
                    ui.painter()
                        .rect_stroke(r_rect, Rounding::same(7.0), Stroke::new(1.0_f32, r_border));
                    ui.painter()
                        .circle_filled(Pos2::new(r_rect.left() + 13.0, r_rect.center().y), 3.3, r_dot);
                    ui.painter().text(
                        Pos2::new(r_rect.left() + 23.0, r_rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        replay_text,
                        FontId::proportional(12.0),
                        r_fg,
                    );
                    if r_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        state.dispatch_ipc(IpcRequest::SetReplay(!replay_on), now_secs);
                    }

                    let rec_active =
                        state.restarting_from_pid.is_none() && state.snapshot.recording_active;
                    let rec_secs = state.snapshot.recording_elapsed_secs;
                    let rec_text = if rec_active {
                        format!("{} {:02}:{:02}", tr_ui("Stop"), rec_secs / 60, rec_secs % 60)
                    } else {
                        tr_ui("Rec").to_owned()
                    };
                    let rec_w = if rec_active { 92.0 } else { 58.0 };
                    let (rec_rect, rec_resp) =
                        ui.allocate_exact_size(Vec2::new(rec_w, 28.0), Sense::click());
                    let (rec_bg, rec_border, rec_dot, rec_fg) = if rec_active {
                        (
                            Color32::from_rgba_unmultiplied(239, 68, 68, 38),
                            Color32::from_rgb(153, 45, 45),
                            Color32::from_rgb(248, 113, 113),
                            Color32::from_rgb(254, 202, 202),
                        )
                    } else {
                        (
                            if rec_resp.hovered() {
                                card_hover()
                            } else {
                                pill_bg()
                            },
                            border_col(),
                            Color32::from_rgb(239, 68, 68),
                            TEXT_PRIMARY,
                        )
                    };
                    ui.painter().rect_filled(rec_rect, Rounding::same(7.0), rec_bg);
                    ui.painter().rect_stroke(
                        rec_rect,
                        Rounding::same(7.0),
                        Stroke::new(1.0_f32, rec_border),
                    );
                    ui.painter().circle_filled(
                        Pos2::new(rec_rect.left() + 12.0, rec_rect.center().y),
                        3.5,
                        rec_dot,
                    );
                    ui.painter().text(
                        Pos2::new(rec_rect.left() + 21.0, rec_rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        &rec_text,
                        FontId::proportional(12.0),
                        rec_fg,
                    );
                    if rec_resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(tr_ui(if rec_active {
                            "Stop manual recording and save to library"
                        } else {
                            "Start manual recording (game or screen)"
                        }))
                        .clicked()
                    {
                        state.dispatch_ipc(IpcRequest::ToggleRecording, now_secs);
                    }

                    let mic_on = state.snapshot.config.mic_enabled;
                    let mic_text = tr_ui(if mic_on { "Mic On" } else { "Mic Muted" });
                    let mic_text_w = ui
                        .painter()
                        .layout_no_wrap(mic_text.to_owned(), FontId::proportional(12.0), TEXT_PRIMARY)
                        .size()
                        .x;
                    let mic_w = (mic_text_w + 36.0).max(76.0);
                    let (mic_rect, mic_resp) =
                        ui.allocate_exact_size(Vec2::new(mic_w, 28.0), Sense::click());
                    mic_resp.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, mic_text)
                    });
                    let (mic_bg, mic_border, mic_ic_col, mic_fg) = if mic_on {
                        (
                            if mic_resp.hovered() {
                                card_hover()
                            } else {
                                pill_bg()
                            },
                            border_col(),
                            REPLAY_GREEN,
                            TEXT_PRIMARY,
                        )
                    } else {
                        (
                            Color32::from_rgba_unmultiplied(239, 68, 68, if mic_resp.hovered() { 44 } else { 30 }),
                            Color32::from_rgb(153, 45, 45),
                            Color32::from_rgb(248, 113, 113),
                            Color32::from_rgb(254, 202, 202),
                        )
                    };
                    ui.painter().rect_filled(mic_rect, Rounding::same(7.0), mic_bg);
                    ui.painter().rect_stroke(
                        mic_rect,
                        Rounding::same(7.0),
                        Stroke::new(1.0_f32, mic_border),
                    );
                    let mic_ic_rect = Rect::from_center_size(
                        Pos2::new(mic_rect.left() + 14.0, mic_rect.center().y),
                        Vec2::splat(13.0),
                    );
                    paint_icon(ui.painter(), mic_ic_rect, UiIcon::Mic, mic_ic_col);
                    if !mic_on {
                        ui.painter().line_segment(
                            [
                                Pos2::new(mic_ic_rect.left() + 1.5, mic_ic_rect.bottom() - 1.5),
                                Pos2::new(mic_ic_rect.right() - 1.5, mic_ic_rect.top() + 1.5),
                            ],
                            Stroke::new(1.4_f32, mic_ic_col),
                        );
                    }
                    ui.painter().text(
                        Pos2::new(mic_rect.left() + 25.0, mic_rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        mic_text,
                        FontId::proportional(12.0),
                        mic_fg,
                    );
                    let mic_tip = tr_ui(if mic_on {
                        "Microphone recording enabled globally (click to mute)"
                    } else {
                        "Microphone recording muted globally (click to unmute)"
                    });
                    if mic_resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(mic_tip)
                        .clicked()
                    {
                        state.snapshot.config.mic_enabled = !mic_on;
                        state.dispatch_ipc(IpcRequest::SetMicEnabled(!mic_on), now_secs);
                    }

                    if state.search_open {
                        let box_w = 168.0;
                        let (s_rect, _) = ui.allocate_exact_size(Vec2::new(box_w, 28.0), Sense::hover());
                        let search_hot = ui.rect_contains_pointer(s_rect)
                            || ui.memory(|m| m.has_focus(Id::new("search_box")));
                        let search_fill = if search_hot {
                            Color32::from_rgba_unmultiplied(24, 24, 27, 245)
                        } else {
                            Color32::from_rgba_unmultiplied(24, 24, 27, 230)
                        };
                        ui.painter().rect_filled(s_rect, Rounding::same(7.0), search_fill);
                        ui.painter().rect_stroke(
                            s_rect,
                            Rounding::same(7.0),
                            Stroke::new(
                                1.0_f32,
                                if search_hot { border_bright() } else { border_col() },
                            ),
                        );
                        paint_icon(
                            ui.painter(),
                            Rect::from_center_size(
                                Pos2::new(s_rect.left() + 14.0, s_rect.center().y),
                                Vec2::splat(13.0),
                            ),
                            UiIcon::Search,
                            accent.color(),
                        );
                        let edit_rect = Rect::from_min_max(
                            Pos2::new(s_rect.left() + 26.0, s_rect.top() + 3.0),
                            Pos2::new(s_rect.right() - 24.0, s_rect.bottom() - 3.0),
                        );
                        ui.put(
                            edit_rect,
                            TextEdit::singleline(&mut state.search_query)
                                .id(Id::new("search_box"))
                                .frame(false)
                                .hint_text(tr_ui("Search clips or games..."))
                                .text_color(TEXT_PRIMARY)
                                .font(FontId::proportional(12.0)),
                        );
                        let close_r = Rect::from_center_size(
                            Pos2::new(s_rect.right() - 13.0, s_rect.center().y),
                            Vec2::splat(18.0),
                        );
                        let close_resp = ui.interact(close_r, Id::new("search_clear"), Sense::click());
                        paint_icon(
                            ui.painter(),
                            close_r.shrink(4.0),
                            UiIcon::Close,
                            if close_resp.hovered() { TEXT_PRIMARY } else { TEXT_MUTED },
                        );
                        if close_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            state.search_query.clear();
                            state.search_open = false;
                        }
                    } else {
                        let (s_rect, s_resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                        s_resp.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::WidgetType::Button,
                                true,
                                tr_ui("Search clips or games..."),
                            )
                        });
                        if s_resp.hovered() {
                            ui.painter().rect_filled(s_rect, Rounding::same(6.0), pill_bg());
                        }
                        paint_icon(
                            ui.painter(),
                            s_rect.shrink(7.0),
                            UiIcon::Search,
                            if s_resp.hovered() { TEXT_PRIMARY } else { TEXT_MUTED },
                        );
                        if s_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            state.search_open = true;
                        }
                    }
                });
            });
        });
}

fn render_sidebar(ctx: &egui::Context, state: &mut RewindUiState) {
    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let total_clips = state.snapshot.clips.len();

    egui::SidePanel::left("nav_sidebar")
        .exact_width(54.0)
        .resizable(false)
        .frame(
            egui::Frame::none()
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::new(1.0_f32, border_col()))
                .inner_margin(Margin::symmetric(6.0, 12.0)),
        )
        .show(ctx, |ui| {
            paint_swept_panel(ui.painter(), ui.clip_rect(), sidebar_bg(), ui_pal_new().sidebar_bg);
            ui.vertical_centered(|ui| {
                ui.spacing_mut().item_spacing.y = 8.0;

                let lang = state.snapshot.config.language;
                let items = [
                    (NavTab::Home, UiIcon::Home, None, rewind::i18n::tr(lang, "Home")),
                    (
                        NavTab::AllClips,
                        UiIcon::Library,
                        if total_clips > 0 { Some(total_clips) } else { None },
                        rewind::i18n::tr(lang, "All Clips"),
                    ),
                    (NavTab::Favorites, UiIcon::StarOutline, None, rewind::i18n::tr(lang, "Favorites")),
                    (NavTab::Folders, UiIcon::Folder, None, rewind::i18n::tr(lang, "Folders")),
                ];

                let mut active_nav_bar: Option<(f32, f32, Color32)> = None;
                for (tab, icon, badge, tip) in items {
                    let active = state.active_tab == tab;
                    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(38.0), Sense::click());
                    resp.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tip)
                    });
                    let local_ac = sweep_color(rect.center(), accent.color());
                    let act_t = ui.ctx().animate_bool_with_time(
                        Id::new(("nav_act", tab as u64)),
                        active,
                        0.16,
                    );
                    let hov_t = ui.ctx().animate_bool_with_time(
                        Id::new(("nav_hov", tab as u64)),
                        !active && resp.hovered(),
                        0.12,
                    );
                    if hov_t > 0.01 {
                        let hb = nav_hover_bg();
                        ui.painter().rect_filled(
                            rect,
                            Rounding::same(9.0),
                            Color32::from_rgba_unmultiplied(
                                hb.r(),
                                hb.g(),
                                hb.b(),
                                ((hb.a() as f32) * hov_t) as u8,
                            ),
                        );
                    }
                    if act_t > 0.01 {
                        ui.painter().rect_filled(
                            rect,
                            Rounding::same(9.0),
                            Color32::from_rgba_unmultiplied(
                                local_ac.r(),
                                local_ac.g(),
                                local_ac.b(),
                                (38.0 * act_t) as u8,
                            ),
                        );
                        ui.painter().rect_stroke(
                            rect,
                            Rounding::same(9.0),
                            Stroke::new(
                                1.0_f32,
                                Color32::from_rgba_unmultiplied(
                                    local_ac.r(),
                                    local_ac.g(),
                                    local_ac.b(),
                                    (80.0 * act_t) as u8,
                                ),
                            ),
                        );
                    }
                    if active {
                        active_nav_bar = Some((rect.left(), rect.center().y, local_ac));
                    }

                    let icon_col = if active { local_ac } else { TEXT_MUTED };
                    paint_icon(ui.painter(), rect.shrink(10.0), icon, icon_col);

                    if let Some(count) = badge {
                        let b_pos = Pos2::new(rect.right() - 5.0, rect.top() + 6.0);
                        ui.painter().circle_filled(b_pos, 7.5, local_ac);
                        ui.painter().text(
                            b_pos,
                            egui::Align2::CENTER_CENTER,
                            count.to_string(),
                            FontId::proportional(9.5),
                            contrasting_fg(local_ac),
                        );
                    }

                    if resp
                        .on_hover_text(tip)
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        state.navigate(tab);
                    }
                }
                if let Some((left_x, target_y, bar_ac)) = active_nav_bar {
                    let bar_y = ui.ctx().animate_value_with_time(
                        Id::new("nav_bar_y"),
                        target_y,
                        0.18,
                    );
                    let bar = Rect::from_min_max(
                        Pos2::new(left_x - 6.0, bar_y - 10.0),
                        Pos2::new(left_x - 3.0, bar_y + 10.0),
                    );
                    ui.painter().rect_filled(bar, Rounding::same(1.5), bar_ac);
                }

                let used_gb = state.used_storage_gb();
                let is_unlimited = state.snapshot.config.max_storage_gb == 0;
                let ring_vis = ui.ctx().animate_bool_with_time(
                    Id::new("sidebar_storage_ring_vis"),
                    !is_unlimited,
                    0.22,
                );
                let ring_slot_h = 64.0 * ring_vis;
                let avail = ui.available_height();
                let bottom_reserve = 52.0 + ring_slot_h;
                if avail > bottom_reserve {
                    ui.add_space(avail - bottom_reserve);
                }

                let last_max_id = Id::new("sidebar_last_max_gb");
                let display_max_gb = if !is_unlimited {
                    let v = state.snapshot.config.max_storage_gb;
                    ui.ctx().data_mut(|d| d.insert_temp(last_max_id, v));
                    v
                } else {
                    ui.ctx()
                        .data(|d| d.get_temp::<u32>(last_max_id))
                        .unwrap_or(100)
                        .max(1)
                };

                if ring_vis > 0.01 {
                    let (ring_rect, ring_resp) =
                        ui.allocate_exact_size(Vec2::new(44.0, 60.0 * ring_vis), Sense::click());
                    let ring_painter = ui.painter().with_clip_rect(ring_rect);
                    let ring_center = Pos2::new(ring_rect.center().x, ring_rect.top() + 16.0);
                    let ring_r = 12.5;
                    ring_painter.circle_stroke(
                        ring_center,
                        ring_r,
                        Stroke::new(2.8_f32, track_bg().gamma_multiply(ring_vis)),
                    );

                    let max_gb = display_max_gb.max(1) as f32;
                    let ratio = (used_gb / max_gb).clamp(0.0, 1.0);
                    if ratio > 0.005 {
                        let segs = 28;
                        let max_i = ((segs as f32) * ratio).ceil() as usize;
                        let mut arc_pts = Vec::with_capacity(max_i + 1);
                        for i in 0..=max_i {
                            let frac = (i as f32 / segs as f32).min(ratio);
                            let ang = -FRAC_PI_2 + frac * TAU;
                            arc_pts.push(Pos2::new(
                                ring_center.x + ang.cos() * ring_r,
                                ring_center.y + ang.sin() * ring_r,
                            ));
                        }
                        if arc_pts.len() >= 2 {
                            let ring_ac =
                                sweep_color(ring_center, accent.color()).gamma_multiply(ring_vis);
                            ring_painter
                                .add(Shape::line(arc_pts, Stroke::new(2.8_f32, ring_ac)));
                        }
                    }

                    let used_lbl = if used_gb < 1.0 {
                        format!("{:.1} GB", used_gb)
                    } else {
                        format!("{:.0} GB", used_gb)
                    };
                    let max_lbl = format!("{} GB", display_max_gb);
                    ring_painter.text(
                        Pos2::new(ring_rect.center().x, ring_rect.top() + 38.0),
                        egui::Align2::CENTER_CENTER,
                        &used_lbl,
                        FontId::proportional(10.5),
                        TEXT_PRIMARY.gamma_multiply(ring_vis),
                    );
                    ring_painter.text(
                        Pos2::new(ring_rect.center().x, ring_rect.top() + 50.5),
                        egui::Align2::CENTER_CENTER,
                        &max_lbl,
                        FontId::proportional(9.5),
                        TEXT_MUTED.gamma_multiply(ring_vis),
                    );
                    let storage_tip =
                        format!("{used_lbl} / {max_lbl} — {}", tr_ui("Open Storage Settings"));
                    ring_resp.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &storage_tip)
                    });
                    if ring_resp
                        .on_hover_text(storage_tip)
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        state.settings_category = SettingsCategory::Storage;
                        state.navigate(NavTab::Settings);
                    }
                    ui.add_space(4.0 * ring_vis);
                }

                let is_set = state.active_tab == NavTab::Settings;
                let (set_rect, set_resp) = ui.allocate_exact_size(Vec2::splat(38.0), Sense::click());
                let gear_ac = sweep_color(set_rect.center(), accent.color());
                let set_act_t = ui.ctx().animate_bool_with_time(
                    Id::new("nav_set_act"),
                    is_set,
                    0.16,
                );
                let set_hov_t = ui.ctx().animate_bool_with_time(
                    Id::new("nav_set_hov"),
                    !is_set && set_resp.hovered(),
                    0.12,
                );
                if set_hov_t > 0.01 {
                    let hb = nav_hover_bg();
                    ui.painter().rect_filled(
                        set_rect,
                        Rounding::same(9.0),
                        Color32::from_rgba_unmultiplied(
                            hb.r(),
                            hb.g(),
                            hb.b(),
                            ((hb.a() as f32) * set_hov_t) as u8,
                        ),
                    );
                }
                if set_act_t > 0.01 {
                    let sbg = sweep_soft_bg(set_rect.center(), accent.color());
                    ui.painter().rect_filled(
                        set_rect,
                        Rounding::same(9.0),
                        Color32::from_rgba_unmultiplied(
                            sbg.r(),
                            sbg.g(),
                            sbg.b(),
                            ((sbg.a() as f32) * set_act_t) as u8,
                        ),
                    );
                    ui.painter().rect_stroke(
                        set_rect,
                        Rounding::same(9.0),
                        Stroke::new(
                            1.0_f32,
                            Color32::from_rgba_unmultiplied(
                                gear_ac.r(),
                                gear_ac.g(),
                                gear_ac.b(),
                                (255.0 * set_act_t) as u8,
                            ),
                        ),
                    );
                }
                paint_icon(
                    ui.painter(),
                    set_rect.shrink(10.0),
                    UiIcon::Gear,
                    if is_set { gear_ac } else { TEXT_MUTED },
                );
                if set_resp
                    .on_hover_text(tr_ui("Settings"))
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    state.navigate(NavTab::Settings);
                }
            });
        });
}

fn render_home(
    ui: &mut Ui,
    state: &mut RewindUiState,
    pop: &mut PopoverLayout,
    now_secs: f64,
) {
    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let games = state.dynamic_games();

    smooth_bounce_scroll(ui, "home_scroll", |ui| {
            if state.snapshot.clips.is_empty() {
                if state.snapshot_loaded {
                    render_empty_library_state(ui, state, now_secs);
                }
                return;
            }

            if !games.is_empty() {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(rewind::i18n::tr(state.snapshot.config.language, "Your Games"))
                            .size(16.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(6.0);
                    let (info_rect, info_resp) =
                        ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                    let info_col = if info_resp.hovered() {
                        TEXT_PRIMARY
                    } else {
                        TEXT_MUTED
                    };
                    ui.painter().circle_stroke(
                        info_rect.center(),
                        7.0,
                        Stroke::new(1.1_f32, info_col),
                    );
                    ui.painter().text(
                        info_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "i",
                        FontId::proportional(11.0),
                        info_col,
                    );
                    info_resp.on_hover_text(tr_ui(
                        "Click the pen icon or right-click a card to customize covers.\nRecommended: 16:9 (e.g. 640×360 or 1280×720) • PNG, JPG, WebP, BMP, GIF.\nOther sizes like 400×400 are center-cropped cleanly.",
                    ));
                });
                ui.add_space(12.0);

                let avail_w = ui.available_width();
                let gap = 14.0;
                let card_w = ((avail_w - gap * 3.0) / 4.0).max(160.0);
                let banner_h = card_w * 9.0 / 16.0;
                let card_h = banner_h + 52.0;

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for game in games.iter().take(4) {
                        ui.push_id(&game.name, |ui| {
                        let (slot_rect, resp) =
                            ui.allocate_exact_size(Vec2::new(card_w, card_h), Sense::click());
                        let cover_btn_rect = Rect::from_min_size(
                            Pos2::new(slot_rect.left() + 8.0, slot_rect.top() + 8.0),
                            Vec2::splat(22.0),
                        );
                        let cover_btn_resp = ui.interact(
                            cover_btn_rect,
                            ui.id().with(("game_cover_btn", &game.name)),
                            Sense::click(),
                        );
                        let hovered = resp.hovered() || cover_btn_resp.hovered();
                        let active_game =
                            state.filter_pill == FilterPill::Game(game.name.clone());

                        let back2 = Rect::from_min_max(
                            Pos2::new(slot_rect.left() + 14.0, slot_rect.top() - 6.0),
                            Pos2::new(slot_rect.right() - 14.0, slot_rect.top() + 8.0),
                        );
                        let back1 = Rect::from_min_max(
                            Pos2::new(slot_rect.left() + 7.0, slot_rect.top() - 3.0),
                            Pos2::new(slot_rect.right() - 7.0, slot_rect.top() + 10.0),
                        );
                        ui.painter()
                            .rect_filled(back2, Rounding::same(8.0), nav_hover_bg());
                        ui.painter()
                            .rect_filled(back1, Rounding::same(9.0), card_hover());

                        let banner_rect = Rect::from_min_max(
                            slot_rect.left_top(),
                            Pos2::new(slot_rect.right(), slot_rect.top() + banner_h),
                        );
                        let cover_hidden = state
                            .snapshot
                            .config
                            .hidden_game_covers
                            .iter()
                            .any(|g| g.eq_ignore_ascii_case(&game.name));
                        let custom_cover = state
                            .snapshot
                            .config
                            .custom_game_covers
                            .get(&game.name)
                            .filter(|p| {
                                !p.trim().is_empty() && std::path::Path::new(p.as_str()).exists()
                            })
                            .cloned();
                        let thumb_tex = if cover_hidden {
                            state.get_or_load_thumbnail(ui.ctx(), &game.latest_thumb_path)
                        } else if let Some(path) = custom_cover.as_deref() {
                            state.get_or_load_thumbnail(ui.ctx(), path)
                        } else {
                            state
                                .get_or_fetch_game_cover(ui.ctx(), &game.name)
                                .or_else(|| {
                                    state.get_or_load_thumbnail(ui.ctx(), &game.latest_thumb_path)
                                })
                        };
                        let top_round = Rounding {
                            nw: 10.0,
                            ne: 10.0,
                            sw: 0.0,
                            se: 0.0,
                        };
                        if let Some(tex) = thumb_tex {
                            let ts = tex.size_vec2();
                            let uv = if ts.x > 0.0 && ts.y > 0.0 && banner_rect.height() > 0.0 {
                                let src_aspect = ts.x / ts.y;
                                let dst_aspect = banner_rect.width() / banner_rect.height();
                                if (src_aspect - dst_aspect).abs() < 0.01 {
                                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0))
                                } else if src_aspect > dst_aspect {
                                    let w = dst_aspect / src_aspect;
                                    let pad = (1.0 - w) * 0.5;
                                    Rect::from_min_max(Pos2::new(pad, 0.0), Pos2::new(1.0 - pad, 1.0))
                                } else {
                                    let h = src_aspect / dst_aspect;
                                    let pad = (1.0 - h) * 0.5;
                                    Rect::from_min_max(Pos2::new(0.0, pad), Pos2::new(1.0, 1.0 - pad))
                                }
                            } else {
                                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0))
                            };
                            paint_rounded_image(
                                ui.painter(),
                                tex.id(),
                                banner_rect,
                                top_round,
                                uv,
                                Color32::WHITE,
                            );
                        } else {
                            paint_empty_thumb_surface(ui.painter(), banner_rect, top_round);
                        }

                        let footer_rect = Rect::from_min_max(
                            Pos2::new(slot_rect.left(), slot_rect.top() + banner_h),
                            slot_rect.right_bottom(),
                        );
                        ui.painter().rect_filled(
                            footer_rect,
                            Rounding {
                                nw: 0.0,
                                ne: 0.0,
                                sw: 10.0,
                                se: 10.0,
                            },
                            if hovered { card_hover() } else { card_bg() },
                        );

                        let border_col = if active_game {
                            accent.color()
                        } else if hovered {
                            border_bright()
                        } else {
                            border_col()
                        };
                        ui.painter().rect_stroke(
                            slot_rect,
                            Rounding::same(10.0),
                            Stroke::new(1.0_f32, border_col),
                        );

                        let badge_c = Pos2::new(slot_rect.right() - 17.0, slot_rect.top() + 16.0);
                        ui.painter().circle_filled(
                            badge_c,
                            9.5,
                            Color32::from_rgba_unmultiplied(10, 13, 18, 215),
                        );
                        ui.painter().text(
                            badge_c,
                            egui::Align2::CENTER_CENTER,
                            game.clip_count.to_string(),
                            FontId::proportional(11.0),
                            TEXT_PRIMARY,
                        );

                        let icon_rect = Rect::from_min_size(
                            Pos2::new(footer_rect.left() + 12.0, footer_rect.center().y - 11.0),
                            Vec2::splat(22.0),
                        );
                        paint_game_badge(ui, state, icon_rect, &game.name, accent.color());
                        ui.painter().text(
                            Pos2::new(icon_rect.right() + 10.0, footer_rect.top() + 16.0),
                            egui::Align2::LEFT_CENTER,
                            truncate_text(&game.name, 16),
                            FontId::proportional(13.0),
                            TEXT_PRIMARY,
                        );
                        let sub = format!(
                            "{} {}  •  {}",
                            game.clip_count,
                            tr_ui(if game.clip_count == 1 { "clip" } else { "clips" }),
                            RewindUiState::format_relative_unix(game.latest_unix)
                        );
                        let sub_fit = fit_text_width(
                            ui.painter(),
                            &sub,
                            FontId::proportional(11.0),
                            (footer_rect.right() - icon_rect.right() - 18.0).max(40.0),
                        );
                        ui.painter().text(
                            Pos2::new(icon_rect.right() + 10.0, footer_rect.top() + 33.0),
                            egui::Align2::LEFT_CENTER,
                            sub_fit,
                            FontId::proportional(11.0),
                            TEXT_MUTED,
                        );

                        let show_cover_btn = hovered;
                        if show_cover_btn {
                            let pill_bg = if cover_btn_resp.hovered() {
                                Color32::from_rgba_unmultiplied(24, 28, 38, 240)
                            } else {
                                Color32::from_rgba_unmultiplied(10, 13, 18, 210)
                            };
                            ui.painter()
                                .circle_filled(cover_btn_rect.center(), 11.0, pill_bg);
                            ui.painter().circle_stroke(
                                cover_btn_rect.center(),
                                11.0,
                                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 35)),
                            );
                            paint_icon(
                                ui.painter(),
                                cover_btn_rect.shrink(5.0),
                                UiIcon::Edit,
                                TEXT_PRIMARY,
                            );
                        }
                        let mut cover_changed = false;
                        if cover_btn_resp
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(tr_ui("Upload custom cover (16:9 recommended, e.g. 640×360)"))
                            .clicked()
                        {
                            if let Some(chosen) = pick_image_file_dialog() {
                                state.thumb_cache.remove(&chosen);
                                state
                                    .snapshot
                                    .config
                                    .custom_game_covers
                                    .insert(game.name.clone(), chosen);
                                state
                                    .snapshot
                                    .config
                                    .hidden_game_covers
                                    .retain(|g| !g.eq_ignore_ascii_case(&game.name));
                                cover_changed = true;
                            }
                        }

                        resp.context_menu(|ui| {
                            ui.set_min_width(210.0);
                            if ui.button(tr_ui("Set Custom Cover...")).clicked() {
                                if let Some(chosen) = pick_image_file_dialog() {
                                    state.thumb_cache.remove(&chosen);
                                    state
                                        .snapshot
                                        .config
                                        .custom_game_covers
                                        .insert(game.name.clone(), chosen);
                                    state
                                        .snapshot
                                        .config
                                        .hidden_game_covers
                                        .retain(|g| !g.eq_ignore_ascii_case(&game.name));
                                    cover_changed = true;
                                }
                                ui.close_menu();
                            }
                            if !state.snapshot.config.steamgriddb_api_key.trim().is_empty() {
                                if ui.button(tr_ui("Refresh SteamGridDB Cover")).clicked() {
                                    let cache_file =
                                        rewind::game_icons::cover_cache_path_for_game(&game.name);
                                    let _ = std::fs::remove_file(cache_file);
                                    state.game_cover_cache.remove(&game.name);
                                    state
                                        .snapshot
                                        .config
                                        .hidden_game_covers
                                        .retain(|g| !g.eq_ignore_ascii_case(&game.name));
                                    state
                                        .snapshot
                                        .config
                                        .custom_game_covers
                                        .remove(&game.name);
                                    cover_changed = true;
                                    ui.close_menu();
                                }
                            } else if ui.button(tr_ui("Use SteamGridDB Covers...")).clicked() {
                                state.navigate(NavTab::Settings);
                                state.settings_category = SettingsCategory::Personalization;
                                ui.close_menu();
                            }
                            if !cover_hidden {
                                if ui.button(tr_ui("Remove Cover (Use Latest Clip)")).clicked() {
                                    state
                                        .snapshot
                                        .config
                                        .custom_game_covers
                                        .remove(&game.name);
                                    state
                                        .snapshot
                                        .config
                                        .hidden_game_covers
                                        .push(game.name.clone());
                                    cover_changed = true;
                                    ui.close_menu();
                                }
                            } else if !state.snapshot.config.steamgriddb_api_key.trim().is_empty()
                                && ui.button(tr_ui("Restore SteamGridDB Cover")).clicked()
                            {
                                state
                                    .snapshot
                                    .config
                                    .hidden_game_covers
                                    .retain(|g| !g.eq_ignore_ascii_case(&game.name));
                                cover_changed = true;
                                ui.close_menu();
                            }
                            ui.separator();
                            ui.label(
                                RichText::new(tr_ui("Recommended: 16:9 (640×360 or 1280×720)"))
                                    .size(11.0)
                                    .color(TEXT_MUTED),
                            );
                            ui.label(
                                RichText::new(tr_ui("Supports PNG, JPG, WebP, BMP, GIF"))
                                    .size(11.0)
                                    .color(TEXT_MUTED),
                            );
                        });

                        if cover_changed {
                            state.dispatch_ipc(
                                IpcRequest::UpdateConfig(state.snapshot.config.clone()),
                                now_secs,
                            );
                        }

                        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
                            && !cover_changed
                        {
                            if state.filter_pill == FilterPill::Game(game.name.clone()) {
                                state.filter_pill = FilterPill::AllClips;
                            } else {
                                state.filter_pill = FilterPill::Game(game.name.clone());
                            }
                        }
                        });
                    }
                });

                ui.add_space(18.0);
            }

            render_filter_bar(ui, state, pop);
            ui.add_space(16.0);
            let home_clips: Vec<ClipRecord> = state.filtered_clips().into_iter().cloned().collect();
            render_clips_collection(ui, state, &home_clips, now_secs);
        });
}

fn render_empty_library_state(ui: &mut Ui, state: &mut RewindUiState, now_secs: f64) {
    if !state.snapshot_loaded {
        return;
    }
    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let hk = rewind::win_ffi::hotkey_display_label(&state.snapshot.config.hotkey_save_clip);

    egui::Frame::none()
        .fill(card_bg())
        .stroke(Stroke::new(1.0_f32, border_col()))
        .rounding(Rounding::same(10.0))
        .inner_margin(Margin::symmetric(14.0, 10.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let (ic_r, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                paint_icon(ui.painter(), ic_r, UiIcon::Library, accent.color());
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.set_max_width((ui.available_width() - 148.0).max(180.0));
                    let clip_len_lbl = state.snapshot.config.clip_length.short_label();
                    ui.label(
                        RichText::new(tr_ui("Ready to clip!"))
                            .size(13.5)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.label(
                        RichText::new(format!(
                            "1. {}   •   2. {} {hk} ({clip_len_lbl})   •   3. {}",
                            tr_ui("Open any game"),
                            tr_ui("Press"),
                            tr_ui("Click a clip to trim or share to Discord"),
                        ))
                        .size(11.5)
                        .color(TEXT_MUTED),
                    );
                });
                let pending_test_clip_at =
                    ui.ctx().data(|d| d.get_temp::<f64>(Id::new("test_clip_pending_at")));
                if let Some(fire_at) = pending_test_clip_at {
                    if now_secs >= fire_at {
                        ui.ctx()
                            .data_mut(|d| d.remove::<f64>(Id::new("test_clip_pending_at")));
                        state.dispatch_ipc(IpcRequest::SaveClipNow, now_secs);
                    } else {
                        ui.ctx().request_repaint();
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let is_pending = pending_test_clip_at.is_some();
                    let cta_label = tr_ui(if is_pending {
                        "Capturing Desktop..."
                    } else {
                        "Save Test Clip"
                    });
                    let cta_w = (ui
                        .painter()
                        .layout_no_wrap(cta_label.to_owned(), FontId::proportional(12.5), Color32::WHITE)
                        .size()
                        .x
                        + 28.0)
                        .max(124.0);
                    let (btn_r, btn_resp) =
                        ui.allocate_exact_size(Vec2::new(cta_w, 28.0), Sense::click());
                    btn_resp.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, cta_label)
                    });
                    ui.painter().rect_filled(
                        btn_r,
                        Rounding::same(8.0),
                        if btn_resp.hovered() {
                            accent.color()
                        } else {
                            accent.soft_bg()
                        },
                    );
                    ui.painter().rect_stroke(
                        btn_r,
                        Rounding::same(8.0),
                        Stroke::new(1.0_f32, accent.color()),
                    );
                    ui.painter().text(
                        btn_r.center(),
                        egui::Align2::CENTER_CENTER,
                        cta_label,
                        FontId::proportional(12.5),
                        if btn_resp.hovered() {
                            contrasting_fg(accent.color())
                        } else {
                            TEXT_PRIMARY
                        },
                    );
                    if !is_pending
                        && btn_resp
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(tr_ui("Saves a quick clip right now so you can test video and audio"))
                            .clicked()
                    {
                        if state.snapshot.active_game.is_none()
                            && state.snapshot.manual_source.is_none()
                        {
                            state.dispatch_ipc(
                                IpcRequest::SetCaptureSource(Some("Desktop".to_owned())),
                                now_secs,
                            );
                            ui.ctx().data_mut(|d| {
                                d.insert_temp(Id::new("test_clip_pending_at"), now_secs + 1.5);
                            });
                            state.status_banner = Some((tr_ui("Capturing Desktop...").to_owned(), now_secs));
                        } else {
                            state.dispatch_ipc(IpcRequest::SaveClipNow, now_secs);
                        }
                    }
                });
            });
        });
}

fn render_library(
    ui: &mut Ui,
    state: &mut RewindUiState,
    pop: &mut PopoverLayout,
    now_secs: f64,
) {
    smooth_bounce_scroll(ui, "library_scroll", |ui| {
            let heading = rewind::i18n::tr(
                state.snapshot.config.language,
                if state.active_tab == NavTab::Favorites {
                    "Favorites"
                } else {
                    "All Clips"
                },
            );
            let clips: Vec<ClipRecord> = state.filtered_clips().into_iter().cloned().collect();
            let visible_count = clips.len();
            ui.label(RichText::new(heading).size(18.0).strong().color(TEXT_PRIMARY));
            ui.add_space(2.0);
            if state.snapshot_loaded {
                let sub = format!(
                    "{} {}  •  {:.2} GB {}",
                    visible_count,
                    tr_ui(if visible_count == 1 { "clip" } else { "clips" }),
                    state.used_storage_gb(),
                    tr_ui("stored")
                );
                ui.label(RichText::new(sub).size(12.0).color(TEXT_MUTED));
            }
            ui.add_space(14.0);

            if state.snapshot.clips.is_empty() {
                if state.snapshot_loaded {
                    render_empty_library_state(ui, state, now_secs);
                }
                return;
            }

            render_filter_bar(ui, state, pop);
            ui.add_space(16.0);
            render_clips_collection(ui, state, &clips, now_secs);
        });
}

fn render_folders(ui: &mut Ui, state: &mut RewindUiState) {
    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let games = state.dynamic_games();
    let root_folder = state.snapshot.config.clips_folder.clone();

    smooth_bounce_scroll(ui, "folders_scroll", |ui| {
            ui.label(RichText::new(tr_ui("Game Folders")).size(18.0).strong().color(TEXT_PRIMARY));
            ui.add_space(2.0);
            ui.label(
                RichText::new(format!("{} {root_folder}", tr_ui("Storage Root:")))
                    .size(12.0)
                    .color(TEXT_MUTED),
            );
            ui.add_space(16.0);

            if games.is_empty() {
                ui.label(
                    RichText::new(tr_ui(
                        "No game folders yet — saved clips are organized automatically by game.",
                    ))
                    .size(13.0)
                    .color(TEXT_MUTED),
                );
                return;
            }

            let gap = 14.0;
            let cols = 4;
            let card_w =
                ((ui.available_width() - gap * (cols - 1) as f32) / cols as f32).max(160.0);

            for chunk in games.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for game in chunk {
                        let (rect, resp) =
                            ui.allocate_exact_size(Vec2::new(card_w, 118.0), Sense::click());
                        ui.painter().rect_filled(
                            rect,
                            Rounding::same(10.0),
                            if resp.hovered() { card_hover() } else { card_bg() },
                        );
                        ui.painter().rect_stroke(
                            rect,
                            Rounding::same(10.0),
                            Stroke::new(
                                1.0_f32,
                                if resp.hovered() { border_bright() } else { border_col() },
                            ),
                        );

                        let icon_r = Rect::from_min_size(
                            Pos2::new(rect.left() + 14.0, rect.top() + 16.0),
                            Vec2::splat(26.0),
                        );
                        paint_game_badge(ui, state, icon_r, &game.name, accent.color());

                        ui.painter().text(
                            Pos2::new(icon_r.right() + 10.0, icon_r.center().y),
                            egui::Align2::LEFT_CENTER,
                            truncate_text(&game.name, 16),
                            FontId::proportional(14.5),
                            TEXT_PRIMARY,
                        );
                        ui.painter().text(
                            Pos2::new(rect.left() + 14.0, rect.top() + 62.0),
                            egui::Align2::LEFT_CENTER,
                            truncate_text(&format!("{root_folder}\\{}", game.name), 30),
                            FontId::proportional(11.0),
                            TEXT_DIM,
                        );
                        ui.painter().text(
                            Pos2::new(rect.left() + 14.0, rect.top() + 88.0),
                            egui::Align2::LEFT_CENTER,
                            format!(
                                "{} {}  •  {:.2} GB",
                                game.clip_count,
                                tr_ui(if game.clip_count == 1 { "clip" } else { "clips" }),
                                game.total_bytes as f32 / (1024.0 * 1024.0 * 1024.0)
                            ),
                            FontId::proportional(12.0),
                            TEXT_MUTED,
                        );

                        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            state.filter_pill = FilterPill::Game(game.name.clone());
                            state.navigate(NavTab::AllClips);
                        }
                    }
                });
                ui.add_space(12.0);
            }
        });
}

fn render_filter_bar(ui: &mut Ui, state: &mut RewindUiState, pop: &mut PopoverLayout) {
    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let games = state.dynamic_games();

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 7.0;

        let mut pills: Vec<(FilterPill, String, bool, bool)> = vec![
            (FilterPill::AllClips, tr_ui("All Clips").to_owned(), false, false),
            (FilterPill::Favorites, tr_ui("Favorites").to_owned(), true, false),
        ];
        if state.active_tab != NavTab::Home || games.is_empty() {
            for g in games.iter().take(6) {
                pills.push((FilterPill::Game(g.name.clone()), g.name.clone(), false, true));
            }
        } else if let FilterPill::Game(ref active_game) = state.filter_pill {
            pills.push((
                FilterPill::Game(active_game.clone()),
                active_game.clone(),
                false,
                true,
            ));
        }

        for (pill, label, is_star, is_game) in pills {
            let active = state.filter_pill == pill;
            let disp_label = truncate_text(&label, 14);
            let text_w = ui
                .painter()
                .layout_no_wrap(disp_label, FontId::proportional(12.0), TEXT_PRIMARY)
                .size()
                .x;
            let extra = if is_game {
                23.0
            } else if is_star {
                20.0
            } else {
                0.0
            };
            let w = (text_w + extra + 24.0).min(156.0);

            let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 28.0), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &label));
            let bg = if active {
                Color32::WHITE
            } else if resp.hovered() {
                card_hover()
            } else {
                pill_bg()
            };
            ui.painter().rect_filled(rect, Rounding::same(14.0), bg);
            if !active {
                ui.painter().rect_stroke(
                    rect,
                    Rounding::same(14.0),
                    Stroke::new(1.0_f32, border_col()),
                );
            }

            let mut text_x = rect.left() + 12.0;
            if is_star {
                let s_rect = Rect::from_center_size(
                    Pos2::new(rect.left() + 16.0, rect.center().y),
                    Vec2::splat(11.0),
                );
                paint_icon(ui.painter(), s_rect, UiIcon::StarFilled, STAR_GOLD);
                text_x = rect.left() + 26.0;
            } else if is_game {
                let g_rect = Rect::from_center_size(
                    Pos2::new(rect.left() + 16.0, rect.center().y),
                    Vec2::splat(17.0),
                );
                paint_game_badge(ui, state, g_rect, &label, accent.color());
                text_x = rect.left() + 29.0;
            }

            let text_col = if active {
                Color32::from_rgb(14, 18, 26)
            } else {
                TEXT_MUTED
            };
            ui.painter().text(
                Pos2::new(text_x, rect.center().y),
                egui::Align2::LEFT_CENTER,
                truncate_text(&label, 14),
                FontId::proportional(12.0),
                text_col,
            );

            if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                state.filter_pill = pill;
            }
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;

            let (seg_rect, _) = ui.allocate_exact_size(Vec2::new(60.0, 28.0), Sense::hover());
            ui.painter().rect_filled(seg_rect, Rounding::same(7.0), pill_bg());
            ui.painter()
                .rect_stroke(seg_rect, Rounding::same(7.0), Stroke::new(1.0_f32, border_col()));

            let grid_r = Rect::from_min_max(
                seg_rect.left_top() + Vec2::splat(2.0),
                Pos2::new(seg_rect.center().x - 1.0, seg_rect.bottom() - 2.0),
            );
            let list_r = Rect::from_min_max(
                Pos2::new(seg_rect.center().x + 1.0, seg_rect.top() + 2.0),
                seg_rect.right_bottom() - Vec2::splat(2.0),
            );

            let grid_resp = ui.interact(grid_r, Id::new("view_grid_btn"), Sense::click());
            let list_resp = ui.interact(list_r, Id::new("view_list_btn"), Sense::click());

            if state.view_mode == ViewMode::Grid {
                ui.painter()
                    .rect_filled(grid_r, Rounding::same(5.0), Color32::from_rgb(38, 38, 42));
            }
            if state.view_mode == ViewMode::List {
                ui.painter()
                    .rect_filled(list_r, Rounding::same(5.0), Color32::from_rgb(38, 38, 42));
            }

            paint_icon(
                ui.painter(),
                grid_r.shrink(5.5),
                UiIcon::Grid,
                if state.view_mode == ViewMode::Grid {
                    TEXT_PRIMARY
                } else {
                    TEXT_DIM
                },
            );
            paint_icon(
                ui.painter(),
                list_r.shrink(5.5),
                UiIcon::List,
                if state.view_mode == ViewMode::List {
                    TEXT_PRIMARY
                } else {
                    TEXT_DIM
                },
            );

            if grid_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                state.view_mode = ViewMode::Grid;
            }
            if list_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                state.view_mode = ViewMode::List;
            }

            let sort_resp = dropdown_pill(
                ui,
                state.sort_order.label(),
                None,
                None,
                state.active_popup == ActivePopup::SortMenu,
                88.0,
            );
            if sort_resp.clicked() {
                state.toggle_popup(ActivePopup::SortMenu);
                pop.toggled_this_frame = true;
            }
            if state.active_popup == ActivePopup::SortMenu {
                pop.anchor = Some(sort_resp.rect);
            }
        });
    });
}

fn render_clips_collection(
    ui: &mut Ui,
    state: &mut RewindUiState,
    clips: &[ClipRecord],
    now_secs: f64,
) {
    if clips.is_empty() {
        ui.add_space(36.0);
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new(tr_ui("No clips match your current filter"))
                    .size(15.0)
                    .color(TEXT_MUTED),
            );
        });
        return;
    }

    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let now_unix = rewind::win_ffi::unix_now_secs();
    let (ctrl_held, shift_held) = ui
        .ctx()
        .input(|i| (i.modifiers.command, i.modifiers.shift));
    let mut card_clicked = false;

    if state.selected_clip_id.is_none()
        && state.rename_modal_clip.is_none()
        && !state.show_close_recording_notice
        && state.clip_context_menu.is_none()
        && !ui.ctx().wants_keyboard_input()
    {
        let (esc, ctrl_a) = ui.ctx().input(|i| {
            (
                i.key_pressed(Key::Escape),
                i.key_pressed(Key::A) && i.modifiers.command,
            )
        });
        if esc && (!state.selected_clips.is_empty() || state.bulk_delete_confirm) {
            state.clear_clip_selection();
        } else if ctrl_a {
            state.bulk_delete_confirm = false;
            state.selected_clips.clear();
            state.selected_clips.extend(clips.iter().map(|c| c.id));
            state.clip_select_anchor = Some(0);
        }
    }
    let selection_active = !state.selected_clips.is_empty();

    if state.view_mode == ViewMode::List {
        for (idx, clip) in clips.iter().enumerate() {
            let row_w = ui.available_width();
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(row_w, 56.0), Sense::click());
            if idx == 0 {
                ui.ctx()
                    .data_mut(|d| d.insert_temp(Id::new("tour_first_clip_rect"), rect));
            }
            let selected = state.clip_selected(clip.id);
            ui.painter().rect_filled(
                rect,
                Rounding::same(8.0),
                if selected {
                    Color32::from_rgb(24, 24, 27)
                } else if resp.hovered() {
                    card_hover()
                } else {
                    card_bg()
                },
            );
            ui.painter().rect_stroke(
                rect.shrink(if selected { 0.75 } else { 0.0 }),
                Rounding::same(8.0),
                Stroke::new(
                    if selected { 1.5_f32 } else { 1.0_f32 },
                    if selected {
                        Color32::from_rgb(250, 250, 250)
                    } else if resp.hovered() {
                        border_bright()
                    } else {
                        border_col()
                    },
                ),
            );

            let thumb =
                Rect::from_min_size(Pos2::new(rect.left() + 8.0, rect.top() + 8.0), Vec2::new(72.0, 40.0));
            if let Some(tex) = state.get_or_load_thumbnail(ui.ctx(), &clip.thumb_path) {
                paint_rounded_image(
                    ui.painter(),
                    tex.id(),
                    thumb,
                    Rounding::same(5.0),
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
            } else {
                paint_empty_thumb_surface(ui.painter(), thumb, Rounding::same(5.0));
            }

            ui.painter().text(
                Pos2::new(thumb.right() + 12.0, rect.top() + 19.0),
                egui::Align2::LEFT_CENTER,
                &clip.title,
                FontId::proportional(13.0),
                TEXT_PRIMARY,
            );
            let mb = clip.size_bytes as f32 / (1024.0 * 1024.0);
            ui.painter().text(
                Pos2::new(thumb.right() + 12.0, rect.top() + 37.0),
                egui::Align2::LEFT_CENTER,
                format!(
                    "{}  •  {}  •  {}  •  {:.1} MB",
                    clip.game,
                    clip.relative_time(now_unix),
                    clip.duration_str(),
                    mb
                ),
                FontId::proportional(12.0),
                TEXT_MUTED,
            );

            let cb_hit = Rect::from_min_size(
                Pos2::new(thumb.left() + 4.0, thumb.top() + 4.0),
                Vec2::splat(22.0),
            );
            let cb_resp = ui.interact(cb_hit, Id::new(("list_cb", clip.id)), Sense::click());
            let cb_hov_t = ui.ctx().animate_bool_with_time(
                Id::new(("list_cb_hov", clip.id)),
                cb_resp.hovered(),
                0.14,
            );
            if selected || selection_active || resp.hovered() || cb_resp.hovered() {
                paint_clip_checkbox_badge(
                    ui.painter(),
                    cb_hit,
                    selected,
                    cb_hov_t,
                    accent.color(),
                );
            }
            let cb_clicked = cb_resp.on_hover_cursor(CursorIcon::PointingHand).clicked();

            let star_r =
                Rect::from_center_size(Pos2::new(rect.right() - 26.0, rect.center().y), Vec2::splat(24.0));
            let star_resp = ui.interact(star_r, Id::new(("list_star", clip.id)), Sense::click());
            paint_icon(
                ui.painter(),
                star_r.shrink(5.0),
                if clip.favorite {
                    UiIcon::StarFilled
                } else {
                    UiIcon::StarOutline
                },
                if clip.favorite { STAR_GOLD } else { TEXT_DIM },
            );

            if cb_clicked {
                card_clicked = true;
                apply_clip_click(state, clips, idx, ctrl_held, shift_held);
            } else if star_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                card_clicked = true;
                state.dispatch_ipc(IpcRequest::ToggleFavorite { id: clip.id }, now_secs);
            } else if resp.secondary_clicked() {
                card_clicked = true;
                if let Some(pos) = ui.ctx().pointer_interact_pos() {
                    state.clip_context_menu = Some((clip.id, pos));
                }
            } else if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                card_clicked = true;
                if ctrl_held || shift_held {
                    apply_clip_click(state, clips, idx, ctrl_held, shift_held);
                } else {
                    state.clear_clip_selection();
                    state.clip_context_menu = None;
                    state.open_clip_modal_with_ctx(ui.ctx(), clip, now_secs);
                }
            }
            ui.add_space(8.0);
        }
        clear_selection_on_empty_space(ui, state, selection_active, card_clicked);
        return;
    }

    let cols = 4;
    let gap = 14.0;
    let card_w = ((ui.available_width() - gap * (cols - 1) as f32) / cols as f32).max(160.0);
    let thumb_h = card_w * 9.0 / 16.0;
    let footer_h = 60.0;
    let card_h = thumb_h + footer_h;
    let row_h = card_h + 14.0;
    let total_rows = clips.len().div_ceil(cols);
    let start_y = ui.cursor().top();
    let clip_r = ui.clip_rect();
    let first_vis = (((clip_r.top() - start_y) / row_h).floor().max(0.0) as usize).min(total_rows);
    let end_vis = (((clip_r.bottom() - start_y) / row_h).ceil().max(0.0) as usize).min(total_rows);
    if first_vis > 0 {
        ui.add_space(first_vis as f32 * row_h);
    }

    for (row_idx, row) in clips
        .chunks(cols)
        .enumerate()
        .skip(first_vis)
        .take(end_vis.saturating_sub(first_vis))
    {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (col_idx, clip) in row.iter().enumerate() {
                let (card_rect, card_resp) =
                    ui.allocate_exact_size(Vec2::new(card_w, card_h), Sense::click());
                if row_idx == 0 && col_idx == 0 {
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(Id::new("tour_first_clip_rect"), card_rect));
                }
                let hovered = card_resp.hovered();
                let hover_t = ui.ctx().animate_bool_with_time(
                    Id::new(("clip_card_hov", clip.id)),
                    hovered,
                    0.14,
                );
                let card_shadow = Shadow {
                    offset: Vec2::new(0.0, 4.0 + hover_t * 4.0),
                    blur: 12.0 + hover_t * 8.0,
                    spread: 0.0,
                    color: Color32::from_rgba_unmultiplied(0, 0, 0, (68.0 + hover_t * 52.0) as u8),
                };
                ui.painter()
                    .add(card_shadow.as_shape(card_rect, Rounding::same(10.0)));

                let thumb_rect = Rect::from_min_max(
                    card_rect.left_top(),
                    Pos2::new(card_rect.right(), card_rect.top() + thumb_h),
                );
                let top_round = Rounding {
                    nw: 10.0,
                    ne: 10.0,
                    sw: 0.0,
                    se: 0.0,
                };
                if let Some(tex) = state.get_or_load_thumbnail(ui.ctx(), &clip.thumb_path) {
                    let uv_pad = hover_t * 0.012;
                    paint_rounded_image(
                        ui.painter(),
                        tex.id(),
                        thumb_rect,
                        top_round,
                        Rect::from_min_max(
                            Pos2::new(uv_pad, uv_pad),
                            Pos2::new(1.0 - uv_pad, 1.0 - uv_pad),
                        ),
                        Color32::WHITE,
                    );
                } else {
                    paint_empty_thumb_surface(ui.painter(), thumb_rect, top_round);
                }

                let selected = state.clip_selected(clip.id);
                if selected {
                    ui.painter().rect_filled(
                        thumb_rect,
                        top_round,
                        Color32::from_rgba_unmultiplied(9, 9, 11, 80),
                    );
                }

                let footer_rect = Rect::from_min_max(
                    Pos2::new(card_rect.left(), card_rect.top() + thumb_h),
                    card_rect.right_bottom(),
                );
                let vig_h = (thumb_h * 0.34).min(46.0);
                let vig_rect = Rect::from_min_max(
                    Pos2::new(thumb_rect.left(), thumb_rect.bottom() - vig_h),
                    thumb_rect.right_bottom(),
                );
                let mut vig_mesh = egui::Mesh::default();
                let top_c = Color32::TRANSPARENT;
                let bot_c = Color32::from_rgba_unmultiplied(8, 10, 14, 145);
                vig_mesh.colored_vertex(vig_rect.left_top(), top_c);
                vig_mesh.colored_vertex(vig_rect.right_top(), top_c);
                vig_mesh.colored_vertex(vig_rect.right_bottom(), bot_c);
                vig_mesh.colored_vertex(vig_rect.left_bottom(), bot_c);
                vig_mesh.add_triangle(0, 1, 2);
                vig_mesh.add_triangle(0, 2, 3);
                ui.painter().with_clip_rect(thumb_rect).add(Shape::mesh(vig_mesh));

                ui.painter().rect_filled(
                    footer_rect,
                    Rounding {
                        nw: 0.0,
                        ne: 0.0,
                        sw: 10.0,
                        se: 10.0,
                    },
                    if selected {
                        Color32::from_rgb(24, 24, 27)
                    } else {
                        lerp_color(card_bg(), card_hover(), hover_t)
                    },
                );
                ui.painter().line_segment(
                    [
                        Pos2::new(thumb_rect.left() + 1.0, thumb_rect.bottom()),
                        Pos2::new(thumb_rect.right() - 1.0, thumb_rect.bottom()),
                    ],
                    Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 16)),
                );
                ui.painter().rect_stroke(
                    card_rect.shrink(if selected { 0.75 } else { 0.0 }),
                    Rounding::same(10.0),
                    Stroke::new(
                        if selected { 1.5_f32 } else { 1.0_f32 },
                        if selected {
                            Color32::from_rgb(250, 250, 250)
                        } else {
                            lerp_color(
                                Color32::from_rgba_unmultiplied(255, 255, 255, 26),
                                border_bright(),
                                hover_t,
                            )
                        },
                    ),
                );

                let cb_hit = Rect::from_min_size(
                    Pos2::new(thumb_rect.left() + 8.0, thumb_rect.top() + 8.0),
                    Vec2::splat(22.0),
                );
                let cb_resp = ui.interact(cb_hit, Id::new(("clip_cb", clip.id)), Sense::click());
                let cb_hov_t = ui.ctx().animate_bool_with_time(
                    Id::new(("clip_cb_hov", clip.id)),
                    cb_resp.hovered(),
                    0.14,
                );
                if selected || selection_active || hovered || cb_resp.hovered() {
                    paint_clip_checkbox_badge(
                        ui.painter(),
                        cb_hit,
                        selected,
                        cb_hov_t,
                        accent.color(),
                    );
                }
                let cb_clicked = cb_resp.on_hover_cursor(CursorIcon::PointingHand).clicked();

                let dur_str = clip.duration_str();
                let dur_w = (ui
                    .painter()
                    .layout_no_wrap(dur_str.clone(), FontId::proportional(10.5), TEXT_PRIMARY)
                    .size()
                    .x
                    + 12.0)
                    .max(34.0);
                let dur_r = Rect::from_min_size(
                    Pos2::new(thumb_rect.right() - dur_w - 8.0, thumb_rect.bottom() - 24.0),
                    Vec2::new(dur_w, 18.0),
                );
                ui.painter().rect_filled(
                    dur_r,
                    Rounding::same(5.0),
                    Color32::from_rgba_unmultiplied(10, 12, 16, 220),
                );
                ui.painter().rect_stroke(
                    dur_r,
                    Rounding::same(5.0),
                    Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 24)),
                );
                ui.painter().text(
                    dur_r.center(),
                    egui::Align2::CENTER_CENTER,
                    dur_str,
                    FontId::proportional(10.5),
                    TEXT_PRIMARY,
                );

                let folder_box = Rect::from_min_size(
                    Pos2::new(thumb_rect.right() - 56.0, thumb_rect.top() + 8.0),
                    Vec2::splat(22.0),
                );
                let folder_resp = ui.interact(
                    folder_box,
                    Id::new(("clip_folder", clip.id)),
                    Sense::click(),
                );
                let folder_hov_t = ui.ctx().animate_bool_with_time(
                    Id::new(("clip_folder_hov", clip.id)),
                    folder_resp.hovered(),
                    0.14,
                );
                if hovered || folder_resp.hovered() {
                    paint_corner_glass_badge(ui.painter(), folder_box, folder_hov_t);
                    paint_icon(
                        ui.painter(),
                        folder_box.shrink(5.0),
                        UiIcon::Folder,
                        lerp_color(TEXT_MUTED, TEXT_PRIMARY, folder_hov_t),
                    );
                }

                let star_box = Rect::from_min_size(
                    Pos2::new(thumb_rect.right() - 30.0, thumb_rect.top() + 8.0),
                    Vec2::splat(22.0),
                );
                let star_resp = ui.interact(star_box, Id::new(("clip_star", clip.id)), Sense::click());
                let star_hov_t = ui.ctx().animate_bool_with_time(
                    Id::new(("clip_star_hov", clip.id)),
                    star_resp.hovered(),
                    0.14,
                );
                if clip.favorite || hovered || star_resp.hovered() {
                    paint_corner_glass_badge(ui.painter(), star_box, star_hov_t);
                    paint_icon(
                        ui.painter(),
                        star_box.shrink(5.0),
                        if clip.favorite {
                            UiIcon::StarFilled
                        } else {
                            UiIcon::StarOutline
                        },
                        if clip.favorite {
                            STAR_GOLD
                        } else {
                            lerp_color(TEXT_MUTED, TEXT_PRIMARY, star_hov_t)
                        },
                    );
                }

                let display_title = friendly_clip_title(&clip.title, &clip.game);
                let title = fit_text_width(
                    ui.painter(),
                    &display_title,
                    FontId::proportional(13.0),
                    (card_w - 36.0).max(40.0),
                );
                let title_galley = ui.painter().layout_no_wrap(
                    title,
                    FontId::proportional(13.0),
                    TEXT_PRIMARY,
                );
                let title_w = (title_galley.size().x + 26.0).min(card_w - 16.0);
                let title_r = Rect::from_min_size(
                    Pos2::new(footer_rect.left() + 8.0, footer_rect.top() + 7.0),
                    Vec2::new(title_w, 22.0),
                );
                let title_resp = ui.interact(title_r, Id::new(("clip_title", clip.id)), Sense::click());
                let title_hov = title_resp.hovered();
                if title_hov {
                    ui.painter().rect_filled(
                        title_r,
                        Rounding::same(5.0),
                        Color32::from_rgba_unmultiplied(255, 255, 255, 16),
                    );
                    ui.painter().rect_stroke(
                        title_r,
                        Rounding::same(5.0),
                        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 26)),
                    );
                }
                ui.painter().galley(
                    Pos2::new(
                        title_r.left() + 4.0,
                        title_r.center().y - title_galley.size().y * 0.5,
                    ),
                    title_galley,
                    TEXT_PRIMARY,
                );
                if title_hov {
                    let pen_r = Rect::from_center_size(
                        Pos2::new(title_r.right() - 10.0, title_r.center().y),
                        Vec2::splat(11.0),
                    );
                    paint_icon(ui.painter(), pen_r, UiIcon::Edit, TEXT_PRIMARY);
                }

                let mini_r = Rect::from_min_size(
                    Pos2::new(footer_rect.left() + 12.0, footer_rect.top() + 33.0),
                    Vec2::splat(14.0),
                );
                paint_game_badge(ui, state, mini_r, &clip.game, accent.color());
                ui.painter().text(
                    Pos2::new(mini_r.right() + 7.0, mini_r.center().y),
                    egui::Align2::LEFT_CENTER,
                    format!("{}  •  {}", truncate_text(&clip.game, 12), clip.relative_time(now_unix)),
                    FontId::proportional(11.0),
                    TEXT_MUTED,
                );

                let res_badge = clip.resolution_badge();
                if hovered || res_badge != "1080p" {
                    let res_w = if res_badge.len() <= 2 { 26.0 } else { 38.0 };
                    let res_r = Rect::from_min_size(
                        Pos2::new(footer_rect.right() - res_w - 10.0, footer_rect.top() + 31.0),
                        Vec2::new(res_w, 18.0),
                    );
                    ui.painter()
                        .rect_filled(res_r, Rounding::same(4.0), Color32::from_rgb(34, 34, 38));
                    ui.painter().text(
                        res_r.center(),
                        egui::Align2::CENTER_CENTER,
                        res_badge,
                        FontId::proportional(10.0),
                        TEXT_MUTED,
                    );
                }

                let ptr_pos = ui
                    .ctx()
                    .pointer_interact_pos()
                    .unwrap_or(Pos2::new(-1.0, -1.0));
                if cb_clicked {
                    card_clicked = true;
                    apply_clip_click(
                        state,
                        clips,
                        row_idx * cols + col_idx,
                        ctrl_held,
                        shift_held,
                    );
                } else if star_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    card_clicked = true;
                    state.dispatch_ipc(IpcRequest::ToggleFavorite { id: clip.id }, now_secs);
                } else if folder_resp
                    .on_hover_text(tr_ui("Show folder location"))
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    card_clicked = true;
                    reveal_clip_with_toast(state, &clip.file_path, now_secs);
                } else if title_resp
                    .on_hover_text(tr_ui("Click to rename"))
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    state.rename_modal_clip = Some((clip.id, clip.title.clone()));
                    state.rename_modal_just_opened = true;
                } else if card_resp.secondary_clicked() {
                    card_clicked = true;
                    if let Some(pos) = ui.ctx().pointer_interact_pos() {
                        state.clip_context_menu = Some((clip.id, pos));
                        ui.ctx()
                            .data_mut(|d| d.insert_temp(Id::new("ctx_menu_opened_frame"), true));
                    }
                } else if card_resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
                    && !cb_hit.contains(ptr_pos)
                    && !star_box.contains(ptr_pos)
                    && !folder_box.contains(ptr_pos)
                    && !title_r.contains(ptr_pos)
                {
                    card_clicked = true;
                    if ctrl_held || shift_held {
                        apply_clip_click(
                            state,
                            clips,
                            row_idx * cols + col_idx,
                            ctrl_held,
                            shift_held,
                        );
                    } else {
                        state.clear_clip_selection();
                        state.clip_context_menu = None;
                        state.open_clip_modal_with_ctx(ui.ctx(), clip, now_secs);
                    }
                }
            }
        });
        ui.add_space(14.0);
    }
    if end_vis < total_rows {
        ui.add_space((total_rows - end_vis) as f32 * row_h);
    }
    clear_selection_on_empty_space(ui, state, selection_active, card_clicked);
}

fn apply_clip_click(
    state: &mut RewindUiState,
    clips: &[ClipRecord],
    idx: usize,
    ctrl: bool,
    shift: bool,
) {
    let Some(clip) = clips.get(idx) else {
        return;
    };
    if shift && !ctrl {
        let anchor = state.clip_select_anchor.unwrap_or(idx);
        state.select_clip_range(clips, anchor, idx);
    } else {
        state.toggle_clip_selection(clip.id, idx);
    }
}

fn clear_selection_on_empty_space(
    ui: &Ui,
    state: &mut RewindUiState,
    selection_active: bool,
    card_clicked: bool,
) {
    if !selection_active || card_clicked {
        return;
    }
    if !ui.ctx().input(|i| i.pointer.primary_clicked()) {
        return;
    }
    let Some(pos) = ui.ctx().pointer_interact_pos() else {
        return;
    };
    let over_bar = ui
        .ctx()
        .data(|d| d.get_temp::<Rect>(Id::new("bulk_bar_rect")))
        .map(|r| r.contains(pos))
        .unwrap_or(false);
    if !over_bar && ui.clip_rect().contains(pos) {
        state.clear_clip_selection();
    }
}

fn paint_corner_glass_badge(painter: &egui::Painter, rect: Rect, hov_t: f32) {
    let bg = lerp_color(
        Color32::from_rgba_unmultiplied(14, 18, 26, 220),
        Color32::from_rgba_unmultiplied(26, 32, 46, 238),
        hov_t,
    );
    let border_a = (34.0 + hov_t * 44.0) as u8;
    painter.rect_filled(rect, Rounding::same(6.0), bg);
    painter.rect_stroke(
        rect,
        Rounding::same(6.0),
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, border_a)),
    );
}

fn paint_clip_checkbox_badge(
    painter: &egui::Painter,
    hit: Rect,
    checked: bool,
    hov_t: f32,
    accent: Color32,
) {
    if checked {
        let fill = lerp_color(accent, Color32::WHITE, hov_t * 0.14);
        painter.rect_filled(hit, Rounding::same(6.0), fill);
        painter.rect_stroke(
            hit,
            Rounding::same(6.0),
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 90)),
        );
        paint_icon(painter, hit.shrink(5.0), UiIcon::Check, contrasting_fg(fill));
    } else {
        paint_corner_glass_badge(painter, hit, hov_t);
        let inner = Rect::from_center_size(hit.center(), Vec2::splat(12.0));
        let stroke_col = lerp_color(
            Color32::from_rgba_unmultiplied(255, 255, 255, 85),
            Color32::from_rgba_unmultiplied(255, 255, 255, 165),
            hov_t,
        );
        painter.rect_stroke(inner, Rounding::same(3.5), Stroke::new(1.2_f32, stroke_col));
    }
}

fn bulk_bar_divider(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(1.0, 16.0), Sense::hover());
    ui.painter().line_segment(
        [r.center_top(), r.center_bottom()],
        Stroke::new(1.0_f32, divider_col()),
    );
}

fn bulk_bar_button(ui: &mut Ui, label: &str, destructive: bool) -> bool {
    let label = tr_ui(label);
    let text_w = ui
        .painter()
        .layout_no_wrap(label.to_owned(), FontId::proportional(12.0), TEXT_PRIMARY)
        .size()
        .x;
    let w = (text_w + 22.0).max(52.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 26.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    let hovered = resp.hovered();
    let (fill, stroke, text_col) = if destructive {
        (
            if hovered {
                Color32::from_rgba_unmultiplied(153, 27, 27, 175)
            } else {
                Color32::from_rgba_unmultiplied(127, 29, 29, 95)
            },
            Color32::from_rgba_unmultiplied(239, 68, 68, 160),
            Color32::from_rgb(252, 165, 165),
        )
    } else {
        (
            if hovered {
                nav_hover_bg()
            } else {
                Color32::TRANSPARENT
            },
            if hovered {
                border_bright()
            } else {
                Color32::TRANSPARENT
            },
            TEXT_PRIMARY,
        )
    };
    ui.painter().rect_filled(rect, Rounding::same(6.0), fill);
    if stroke.a() > 0 {
        ui.painter()
            .rect_stroke(rect, Rounding::same(6.0), Stroke::new(1.0_f32, stroke));
    }
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        FontId::proportional(12.0),
        text_col,
    );
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn render_bulk_action_bar(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    now_secs: f64,
    blocked: bool,
) {
    let active = state.should_show_bulk_action_bar(blocked);
    let spring_id = Id::new("bulk_bar_spring");
    let count_cache_id = Id::new("bulk_bar_last_count");

    let count = if active {
        let c = state.selected_clips.len();
        ctx.data_mut(|d| d.insert_temp(count_cache_id, c));
        c
    } else {
        ctx.data(|d| d.get_temp::<usize>(count_cache_id).unwrap_or(0))
    };

    let (mut y_pos, mut y_vel) =
        ctx.data_mut(|d| d.get_temp::<(f32, f32)>(spring_id).unwrap_or((56.0, 0.0)));

    if !active && (count == 0 || y_pos >= 50.0 || blocked) {
        ctx.data_mut(|d| {
            d.insert_temp(spring_id, (56.0_f32, 0.0_f32));
            if !active {
                d.insert_temp(count_cache_id, 0_usize);
            }
        });
        ctx.data_mut(|d| d.insert_temp(Id::new("bulk_bar_rect"), Rect::NOTHING));
        return;
    }

    let y_target = if active { -22.0_f32 } else { 56.0_f32 };
    let (stiffness, damping) = if active {
        (320.0_f32, 22.0_f32)
    } else {
        (240.0_f32, 28.0_f32)
    };
    let dt = ctx.input(|i| i.stable_dt).clamp(0.001, 0.033);
    let accel = stiffness * (y_target - y_pos) - damping * y_vel;
    y_vel += accel * dt;
    y_pos += y_vel * dt;
    if !active && y_pos >= 50.0 {
        ctx.data_mut(|d| {
            d.insert_temp(spring_id, (56.0_f32, 0.0_f32));
            d.insert_temp(count_cache_id, 0_usize);
            d.insert_temp(Id::new("bulk_bar_rect"), Rect::NOTHING);
        });
        return;
    }
    ctx.data_mut(|d| d.insert_temp(spring_id, (y_pos, y_vel)));
    let settled = (y_pos - y_target).abs() < 0.15 && y_vel.abs() < 1.0;
    if !settled {
        ctx.request_repaint();
    }
    let alpha = ((56.0 - y_pos) / 78.0).clamp(0.0, 1.0);

    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let all_favorite = active
        && state.selected_clips.iter().all(|id| {
            state
                .snapshot
                .clips
                .iter()
                .find(|c| c.id == *id)
                .map(|c| c.favorite)
                .unwrap_or(false)
        });

    let mut label_buf = std::mem::take(&mut state.bulk_label_buf);
    label_buf.clear();
    {
        use std::fmt::Write as _;
        let _ = write!(label_buf, "{count} selected");
    }

    let mut bar_rect = Rect::NOTHING;
    egui::Area::new(Id::new("bulk_action_bar"))
        .order(Order::Foreground)
        .constrain(false)
        .anchor(egui::Align2::CENTER_BOTTOM, Vec2::new(0.0, y_pos))
        .show(ctx, |ui| {
            ui.set_opacity(alpha);
            if !active {
                ui.disable();
            }
            let bg_idx = ui.painter().add(Shape::Noop);
            let bar_ac = sweep_color(
                Pos2::new(
                    ctx.screen_rect().center().x,
                    ctx.screen_rect().bottom() + y_pos - 18.0,
                ),
                accent.color(),
            );
            let frame_resp = egui::Frame::none()
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::new(1.0_f32, bar_ac))
                .rounding(Rounding::same(10.0))
                .inner_margin(Margin::symmetric(12.0, 7.0))
                .shadow(Shadow {
                    offset: Vec2::new(0.0, 10.0),
                    blur: 28.0,
                    spread: 2.0,
                    color: Color32::from_rgba_unmultiplied(0, 0, 0, (145.0 * alpha) as u8),
                })
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(
                            RichText::new(&label_buf)
                                .size(13.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        bulk_bar_divider(ui);
                        if state.bulk_delete_confirm {
                            ui.label(
                                RichText::new(tr_ui("Delete permanently?"))
                                    .size(12.0)
                                    .color(Color32::from_rgb(252, 165, 165)),
                            );
                            if bulk_bar_button(ui, tr_ui("Cancel"), false) {
                                state.bulk_delete_confirm = false;
                            }
                            if bulk_bar_button(ui, "Delete", true) {
                                let ids = std::mem::take(&mut state.selected_clips);
                                for id in ids {
                                    state.dispatch_ipc(IpcRequest::DeleteClip { id }, now_secs);
                                }
                                state.clip_select_anchor = None;
                                state.bulk_delete_confirm = false;
                            }
                        } else {
                            if bulk_bar_button(ui, "Export to Folder", false) {
                                let files: Vec<String> = state
                                    .selected_clips
                                    .iter()
                                    .filter_map(|id| {
                                        state
                                            .snapshot
                                            .clips
                                            .iter()
                                            .find(|c| c.id == *id)
                                            .map(|c| c.file_path.clone())
                                    })
                                    .collect();
                                if !files.is_empty() && state.bulk_export_rx.is_none() {
                                    let (tx, rx) = std::sync::mpsc::channel();
                                    state.bulk_export_rx = Some(rx);
                                    std::thread::spawn(move || {
                                        if let Some(dest) = rewind::win_ffi::pick_export_folder_dialog() {
                                            let dest = std::path::PathBuf::from(dest);
                                            let mut ok = 0_usize;
                                            let mut fail = 0_usize;
                                            for f in files {
                                                let src = std::path::PathBuf::from(f);
                                                match src.file_name() {
                                                    Some(name) => {
                                                        if std::fs::copy(&src, dest.join(name)).is_ok() {
                                                            ok += 1;
                                                        } else {
                                                            fail += 1;
                                                        }
                                                    }
                                                    None => fail += 1,
                                                }
                                            }
                                            let _ = tx.send((ok, fail));
                                        }
                                    });
                                }
                            }
                            bulk_bar_divider(ui);
                            let fav_label = if all_favorite { "Unfavorite" } else { "Favorite" };
                            if bulk_bar_button(ui, fav_label, false) {
                                let ids = state.selected_clips.clone();
                                for id in ids {
                                    let is_fav = state
                                        .snapshot
                                        .clips
                                        .iter()
                                        .find(|c| c.id == id)
                                        .map(|c| c.favorite)
                                        .unwrap_or(false);
                                    if is_fav != all_favorite {
                                        state.dispatch_ipc(
                                            IpcRequest::ToggleFavorite { id },
                                            now_secs,
                                        );
                                    }
                                }
                            }
                            bulk_bar_divider(ui);
                            if bulk_bar_button(ui, "Delete", true) {
                                state.bulk_delete_confirm = true;
                            }
                            bulk_bar_divider(ui);
                            if bulk_bar_button(ui, "Clear", false) {
                                state.clear_clip_selection();
                            }
                        }
                    });
                });
            let f_rect = frame_resp.response.rect;
            let shapes =
                build_swept_panel_shapes(f_rect, popover_bg(), ui_pal_new().popover_bg, 10.0);
            ui.painter()
                .with_clip_rect(f_rect)
                .set(bg_idx, Shape::Vec(shapes));
            bar_rect = f_rect;
        });
    state.bulk_label_buf = label_buf;
    ctx.data_mut(|d| d.insert_temp(Id::new("bulk_bar_rect"), bar_rect));
}

fn tr_cat(lang: rewind::config::AppLanguage, cat: SettingsCategory) -> &'static str {
    rewind::i18n::tr(lang, cat.label())
}

fn tr_sys(lang: rewind::config::AppLanguage, en: &'static str) -> &'static str {
    rewind::i18n::tr(lang, en)
}

fn render_settings(
    ui: &mut Ui,
    state: &mut RewindUiState,
    pop: &mut PopoverLayout,
    now_secs: f64,
) {
    let mut cfg_changed = false;
    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let hw = state.snapshot.hardware.clone();

    let query = state.settings_search.trim().to_ascii_lowercase();
    let active_cat = state.settings_category;
    let show_cat = |cat: SettingsCategory, keywords: &str| {
        if query.is_empty() {
            active_cat == cat
        } else {
            cat.label().to_ascii_lowercase().contains(&query) || keywords.contains(&query)
        }
    };

    let full_h = ui.available_height();
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;

        ui.allocate_ui_with_layout(
            Vec2::new(224.0, full_h),
            Layout::top_down(Align::Min),
            |ui| {
                ui.set_min_height(full_h);
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.add_space(4.0);
                    let (icon_r, _) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::hover());
                    let s_ic_col = sweep_color(icon_r.center(), accent.color());
                    let prev_tex = ui
                        .ctx()
                        .data(|d| d.get_temp::<(Color32, egui::TextureHandle)>(Id::new("set_app_ic")));
                    let s_tex = match prev_tex {
                        Some((c, t)) if c == s_ic_col => t,
                        _ => {
                            let rgba = rewind::app_icon::render_icon_rgba(s_ic_col, 128);
                            let img = egui::ColorImage::from_rgba_unmultiplied([128, 128], &rgba);
                            let t = ui.ctx().load_texture(
                                "set_app_icon_tex",
                                img,
                                egui::TextureOptions::LINEAR,
                            );
                            ui.ctx()
                                .data_mut(|d| d.insert_temp(Id::new("set_app_ic"), (s_ic_col, t.clone())));
                            t
                        }
                    };
                    ui.painter().image(
                        s_tex.id(),
                        icon_r,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                    ui.add_space(8.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(RichText::new("Rewind").size(13.0).strong().color(TEXT_PRIMARY));
                        ui.label(
                            RichText::new(format!(
                                "v{CURRENT_VERSION} • {:.0} MB",
                                state.snapshot.daemon_ram_mb
                            ))
                            .size(11.0)
                            .color(TEXT_MUTED),
                        );
                    });
                });

                ui.add_space(12.0);

                let search_bg_idx = ui.painter().add(Shape::Noop);
                let search_frame = egui::Frame::none()
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::new(1.0_f32, border_col()))
                    .rounding(Rounding::same(6.0))
                    .inner_margin(Margin::symmetric(10.0, 5.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (sr, _) = ui.allocate_exact_size(Vec2::splat(13.0), Sense::hover());
                            paint_icon(ui.painter(), sr, UiIcon::Search, TEXT_MUTED);
                            ui.add_space(4.0);
                            ui.add(
                                TextEdit::singleline(&mut state.settings_search)
                                    .desired_width(184.0)
                                    .frame(false)
                                    .hint_text(rewind::i18n::tr(
                                        state.snapshot.config.language,
                                        "Find a setting",
                                    ))
                                    .font(FontId::proportional(13.0)),
                            );
                        });
                    });
                let sr_rect = search_frame.response.rect;
                let sr_shapes = build_swept_panel_shapes(sr_rect, pill_bg(), ui_pal_new().pill_bg, 6.0);
                ui.painter().with_clip_rect(sr_rect).set(search_bg_idx, Shape::Vec(sr_shapes));

                ui.add_space(10.0);

                for cat in SettingsCategory::ALL {
                    let active = query.is_empty() && state.settings_category == cat;
                    let (row_r, resp) =
                        ui.allocate_exact_size(Vec2::new(224.0, 34.0), Sense::click());
                    let cat_act_t = ui.ctx().animate_bool_with_time(
                        Id::new(("set_cat_act", cat as u64)),
                        active,
                        0.15,
                    );
                    let cat_hov_t = ui.ctx().animate_bool_with_time(
                        Id::new(("set_cat_hov", cat as u64)),
                        !active && resp.hovered(),
                        0.12,
                    );
                    let alpha = (18.0 * cat_act_t + 10.0 * cat_hov_t) as u8;
                    if alpha > 0 {
                        ui.painter().rect_filled(
                            row_r,
                            Rounding::same(6.0),
                            Color32::from_rgba_unmultiplied(255, 255, 255, alpha),
                        );
                    }
                    let cat_ac = sweep_color(row_r.center(), accent.color());
                    if active {
                        let pill_y = ui.ctx().animate_value_with_time(
                            Id::new("settings_cat_bar_y"),
                            row_r.center().y,
                            0.16,
                        );
                        let pill = Rect::from_min_size(
                            Pos2::new(row_r.left() + 2.0, pill_y - 8.0),
                            Vec2::new(3.0, 16.0),
                        );
                        ui.painter().rect_filled(pill, Rounding::same(1.5), cat_ac);
                    }
                    let cat_icon = match cat {
                        SettingsCategory::Capture => UiIcon::Monitor,
                        SettingsCategory::Clipping => UiIcon::Clock,
                        SettingsCategory::Audio => UiIcon::Speaker,
                        SettingsCategory::Hotkeys => UiIcon::Clock,
                        SettingsCategory::Games => UiIcon::Grid,
                        SettingsCategory::Storage => UiIcon::Folder,
                        SettingsCategory::Personalization => UiIcon::Palette,
                        SettingsCategory::Discord => UiIcon::Codec,
                        SettingsCategory::System => UiIcon::Gear,
                        SettingsCategory::Updates => UiIcon::Bell,
                    };
                    let ic_r = Rect::from_center_size(
                        Pos2::new(row_r.left() + 20.0, row_r.center().y),
                        Vec2::splat(15.0),
                    );
                    let ic_col = if active { cat_ac } else { TEXT_MUTED };
                    paint_icon(ui.painter(), ic_r, cat_icon, ic_col);
                    ui.painter().text(
                        Pos2::new(row_r.left() + 38.0, row_r.center().y),
                        egui::Align2::LEFT_CENTER,
                        tr_cat(state.snapshot.config.language, cat),
                        FontId::proportional(13.0),
                        if active { TEXT_PRIMARY } else { TEXT_MUTED },
                    );
                    if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        state.settings_category = cat;
                        state.settings_search.clear();
                    }
                }
            },
        );

        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), full_h),
            Layout::top_down(Align::Min),
            |ui| {
                ui.set_min_height(full_h);
                let prev_cat_id = Id::new("settings_cat_prev");
                let prev_cat = ui.ctx().data(|d| d.get_temp::<SettingsCategory>(prev_cat_id));
                if prev_cat != Some(state.settings_category) {
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(prev_cat_id, state.settings_category);
                        let sid = Id::new(("smooth_bounce_scroll", "settings_scroll"));
                        d.remove::<BounceScrollState>(sid);
                    });
                }
                let cat_t = anim_open_progress(
                    ui.ctx(),
                    Id::new("settings_cat_anim"),
                    state.settings_category as u64,
                    now_secs,
                    0.16,
                );
                ui.set_opacity(cat_t);
                smooth_bounce_scroll(ui, "settings_scroll", |ui| {
            ui.add_space((1.0 - cat_t) * 7.0);
            let max_w = 740.0_f32.min(ui.available_width());
            ui.vertical(|ui| {
                ui.set_max_width(max_w);
                ui.add_space(4.0);

                ui.horizontal(|ui| {
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.label(RichText::new(tr_ui("Settings")).size(22.0).strong().color(TEXT_MUTED));
                        ui.label(RichText::new(">").size(18.0).color(TEXT_DIM));
                        let page_title = if query.is_empty() {
                            tr_cat(state.snapshot.config.language, state.settings_category).to_owned()
                        } else {
                            format!("Search: \"{}\"", state.settings_search.trim())
                        };
                        ui.label(RichText::new(page_title).size(22.0).strong().color(TEXT_PRIMARY));
                    });
                });
                ui.add_space(2.0);
                ui.label(
                    RichText::new(format!(
                        "{} ({} • {} MB VRAM)  •  Daemon RAM: {:.1} MB",
                        hw.gpu_name, hw.encoder_backend, hw.vram_mb, state.snapshot.daemon_ram_mb
                    ))
                    .size(12.0)
                    .color(TEXT_MUTED),
                );
                ui.add_space(16.0);

                if show_cat(
                    SettingsCategory::Clipping,
                    "clip length post clip tail replay buffer duration editor edit split mute",
                ) {
                    let lang = state.snapshot.config.language;
                    let buf_mb = state.snapshot.config.ring_buffer_budget_bytes() / (1024 * 1024);
                    let buf_hint = format!("~{buf_mb} MB RAM");
                    settings_section_header(
                        ui,
                        rewind::i18n::tr(lang, "Clipping"),
                        Some(&buf_hint),
                    );
                    settings_card(ui, |ui| {
                        settings_row(
                            ui,
                            UiIcon::Clock,
                            accent.color(),
                            "Clip Length",
                            "Instant replay buffer duration synced with the top command bar",
                            |ui| {
                                let resp = dropdown_pill(
                                    ui,
                                    state.snapshot.config.clip_length.settings_label(),
                                    None,
                                    None,
                                    state.active_popup == ActivePopup::SettingsClipLength,
                                    118.0,
                                );
                                if resp.clicked() {
                                    state.toggle_popup(ActivePopup::SettingsClipLength);
                                    pop.toggled_this_frame = true;
                                }
                                if state.active_popup == ActivePopup::SettingsClipLength {
                                    pop.anchor = Some(resp.rect);
                                }
                            },
                        );

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Clock,
                            TEXT_MUTED,
                            "Post-Clip Tail",
                            "Keep recording 5–15 seconds after pressing the clip hotkey",
                            |ui| {
                                let tail_label = match state.snapshot.config.clip_post_buffer_secs {
                                    0 => "Instant",
                                    5 => "5 seconds",
                                    10 => "10 seconds",
                                    15 => "15 seconds",
                                    _ => "Instant",
                                };
                                let resp = dropdown_pill(
                                    ui,
                                    tail_label,
                                    None,
                                    None,
                                    state.active_popup == ActivePopup::SettingsPostClipTail,
                                    118.0,
                                );
                                if resp.clicked() {
                                    state.toggle_popup(ActivePopup::SettingsPostClipTail);
                                    pop.toggled_this_frame = true;
                                }
                                if state.active_popup == ActivePopup::SettingsPostClipTail {
                                    pop.anchor = Some(resp.rect);
                                }
                            },
                        );

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Monitor,
                            accent.color(),
                            "Auto-Start Screen Capture on Launch",
                            "Automatically start desktop capture when Rewind starts (otherwise waits for a game or Desktop)",
                            |ui| {
                                if toggle_switch(
                                    ui,
                                    "autostart_cap_switch",
                                    &mut state.snapshot.config.auto_start_capture,
                                    accent.color(),
                                ) {
                                    cfg_changed = true;
                                }
                            },
                        );

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Play,
                            accent.color(),
                            "Auto-Switch to Game Capture",
                            "Automatically switch from Desktop capture to game capture when a game launches",
                            |ui| {
                                if toggle_switch(
                                    ui,
                                    "autoswitch_game_switch",
                                    &mut state.snapshot.config.auto_switch_to_game,
                                    accent.color(),
                                ) {
                                    cfg_changed = true;
                                }
                            },
                        );

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Edit,
                            accent.color(),
                            "Clip Editor",
                            "Show Edit mode in the clip player (split clips, cut segments, mute audio tracks)",
                            |ui| {
                                if toggle_switch(
                                    ui,
                                    "clip_editor_enabled_switch",
                                    &mut state.snapshot.config.clip_editor_enabled,
                                    accent.color(),
                                ) {
                                    if !state.snapshot.config.clip_editor_enabled {
                                        state.modal_editor_open = false;
                                    }
                                    cfg_changed = true;
                                }
                            },
                        );

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Monitor,
                            accent.color(),
                            "Clip Aspect Ratio",
                            "Keep clips in their native aspect ratio or stretch them to 16:9 in the player",
                            |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    for (is_stretch, label) in [(false, "Keep Original"), (true, "Stretch 16:9")] {
                                        let active = state.snapshot.config.stretch_clips_16_9 == is_stretch;
                                        let bg = if active {
                                            accent.soft_bg()
                                        } else {
                                            Color32::from_rgba_unmultiplied(255, 255, 255, 10)
                                        };
                                        let stroke_col = if active {
                                            accent.color()
                                        } else {
                                            border_col()
                                        };
                                        let txt_col = if active {
                                            accent.color()
                                        } else {
                                            TEXT_MUTED
                                        };
                                        let resp = ui.add(
                                            egui::Button::new(
                                                RichText::new(label)
                                                    .size(12.0)
                                                    .color(txt_col),
                                            )
                                            .fill(bg)
                                            .stroke(Stroke::new(1.0_f32, stroke_col))
                                            .rounding(Rounding::same(6.0))
                                            .min_size(Vec2::new(88.0, 26.0)),
                                        );
                                        if resp.clicked() && !active {
                                            state.snapshot.config.stretch_clips_16_9 = is_stretch;
                                            cfg_changed = true;
                                        }
                                    }
                                });
                            },
                        );

                        settings_divider(ui);

                        let voice_status = if !state.snapshot.config.voice_clip_enabled {
                            "Off · 0% overhead".to_owned()
                        } else {
                            state
                                .snapshot
                                .voice_trigger_status
                                .clone()
                                .unwrap_or_else(|| "Listening".to_owned())
                        };
                        settings_row(
                            ui,
                            UiIcon::Mic,
                            accent.color(),
                            rewind::i18n::tr(lang, "Voice Clip Trigger (\"Rewind, clip that\")"),
                            &format!(
                                "{} · {voice_status}",
                                match lang {
                                    rewind::config::AppLanguage::Deutsch => "Sag \"Rewind, clip das\" oder \"Rewind, clip that\"",
                                    rewind::config::AppLanguage::Greek => "Πείτε \"Rewind, κόψε το\" ή \"Rewind, clip that\"",
                                    rewind::config::AppLanguage::English => "Say \"Rewind, clip that\" or \"Rewind, clip it\"",
                                }
                            ),
                            |ui| {
                                if toggle_switch(
                                    ui,
                                    "voice_clip_switch",
                                    &mut state.snapshot.config.voice_clip_enabled,
                                    accent.color(),
                                ) {
                                    cfg_changed = true;
                                }
                            },
                        );
                    });

                    ui.add_space(18.0);
                }

                if show_cat(
                    SettingsCategory::Capture,
                    "resolution fps codec hevc av1 h264 bitrate cqp gop container encoder",
                ) {
                    let lang = state.snapshot.config.language;
                    settings_section_header(ui, rewind::i18n::tr(lang, "Capture & Quality"), None);
                    settings_card(ui, |ui| {
                        settings_row(
                            ui,
                            UiIcon::Monitor,
                            TEXT_MUTED,
                            "Resolution & Frame Rate",
                            "Synced live with the top bar quality selector",
                            |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    let res_resp = dropdown_pill(
                                        ui,
                                        state.snapshot.config.resolution.label(),
                                        None,
                                        None,
                                        state.active_popup == ActivePopup::SettingsResolution,
                                        80.0,
                                    );
                                    if res_resp.clicked() {
                                        state.toggle_popup(ActivePopup::SettingsResolution);
                                        pop.toggled_this_frame = true;
                                    }
                                    if state.active_popup == ActivePopup::SettingsResolution {
                                        pop.anchor = Some(res_resp.rect);
                                    }

                                    let fps_resp = dropdown_pill(
                                        ui,
                                        state.snapshot.config.fps.label(),
                                        None,
                                        None,
                                        state.active_popup == ActivePopup::SettingsFps,
                                        82.0,
                                    );
                                    if fps_resp.clicked() {
                                        state.toggle_popup(ActivePopup::SettingsFps);
                                        pop.toggled_this_frame = true;
                                    }
                                    if state.active_popup == ActivePopup::SettingsFps {
                                        pop.anchor = Some(fps_resp.rect);
                                    }
                                    encoder_load_badge(
                                        ui,
                                        state.snapshot.hardware.encode_budget_pixels_per_sec,
                                        &state.snapshot.config,
                                    );
                                });
                            },
                        );

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Codec,
                            TEXT_MUTED,
                            "Video Codec & Container",
                            "Zero-copy D3D11 hardware MFT encoding with 1–2s IDR GOP",
                            |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    let c_resp = dropdown_pill(
                                        ui,
                                        state.snapshot.config.codec.label(),
                                        None,
                                        None,
                                        state.active_popup == ActivePopup::SettingsCodec,
                                        124.0,
                                    );
                                    if c_resp.clicked() {
                                        state.toggle_popup(ActivePopup::SettingsCodec);
                                        pop.toggled_this_frame = true;
                                    }
                                    if state.active_popup == ActivePopup::SettingsCodec {
                                        pop.anchor = Some(c_resp.rect);
                                    }

                                    let ct_resp = dropdown_pill(
                                        ui,
                                        state.snapshot.config.container.label(),
                                        None,
                                        None,
                                        state.active_popup == ActivePopup::SettingsContainer,
                                        96.0,
                                    );
                                    if ct_resp.clicked() {
                                        state.toggle_popup(ActivePopup::SettingsContainer);
                                        pop.toggled_this_frame = true;
                                    }
                                    if state.active_popup == ActivePopup::SettingsContainer {
                                        pop.anchor = Some(ct_resp.rect);
                                    }
                                });
                            },
                        );

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Bitrate,
                            TEXT_MUTED,
                            "Hardware Encoder & Rate Control",
                            "CQP (~18–20) keeps fast motion sharp and static frames small",
                            |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    let enc_label = state.snapshot.config.encoder_preference.label();
                                    let enc_resp = dropdown_pill(
                                        ui,
                                        enc_label,
                                        None,
                                        None,
                                        state.active_popup == ActivePopup::SettingsEncoder,
                                        136.0,
                                    );
                                    if enc_resp.clicked() {
                                        state.toggle_popup(ActivePopup::SettingsEncoder);
                                        pop.toggled_this_frame = true;
                                    }
                                    if state.active_popup == ActivePopup::SettingsEncoder {
                                        pop.anchor = Some(enc_resp.rect);
                                    }

                                    let rc_resp = dropdown_pill(
                                        ui,
                                        state.snapshot.config.rate_control.label(),
                                        None,
                                        None,
                                        state.active_popup == ActivePopup::SettingsRateControl,
                                        118.0,
                                    );
                                    if rc_resp.clicked() {
                                        state.toggle_popup(ActivePopup::SettingsRateControl);
                                        pop.toggled_this_frame = true;
                                    }
                                    if state.active_popup == ActivePopup::SettingsRateControl {
                                        pop.anchor = Some(rc_resp.rect);
                                    }
                                });
                            },
                        );

                        settings_divider(ui);

                        let est_mb = state.snapshot.config.estimated_clip_mb();
                        let rc = state.snapshot.config.rate_control;
                        let anim_t = ui.ctx().animate_bool_with_time(
                            Id::new("rate_ctrl_cbr_anim"),
                            rc == RateControl::Cbr,
                            0.22,
                        );
                        let show_cbr = anim_t >= 0.5;
                        let alpha = if show_cbr {
                            (anim_t - 0.5) * 2.0
                        } else {
                            (0.5 - anim_t) * 2.0
                        }
                        .clamp(0.0, 1.0);
                        let slide_y = (1.0 - alpha) * 8.0;
                        let right_lbl = if show_cbr {
                            format!("{} Mbps", state.snapshot.config.bitrate_mbps)
                        } else {
                            format!("CQP {}", state.snapshot.config.cqp_qp)
                        };

                        ui.scope(|ui| {
                            ui.multiply_opacity(alpha);
                            if slide_y > 0.1 {
                                ui.add_space(slide_y);
                            }
                            settings_row(
                                ui,
                                UiIcon::Bitrate,
                                TEXT_MUTED,
                                if show_cbr { "Video Bitrate (CBR)" } else { "CQP Quality Target" },
                                if show_cbr {
                                    "Constant target bitrate for CBR streams"
                                } else {
                                    "Lower QP means higher visual fidelity (~18–20 recommended)"
                                },
                                |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 8.0;
                                        ui.label(
                                            RichText::new(right_lbl)
                                                .size(13.0)
                                                .strong()
                                                .color(TEXT_PRIMARY),
                                        );
                                        let badge_txt = if show_cbr {
                                            format!("~{} MB / clip", est_mb)
                                        } else {
                                            format!("~{} MB (motion)", est_mb)
                                        };
                                        let (b_rect, b_resp) = ui.allocate_exact_size(
                                            Vec2::new(if show_cbr { 88.0 } else { 112.0 }, 22.0),
                                            Sense::hover(),
                                        );
                                        ui.painter().rect_filled(
                                            b_rect,
                                            Rounding::same(5.0),
                                            accent.soft_bg(),
                                        );
                                        ui.painter().rect_stroke(
                                            b_rect,
                                            Rounding::same(5.0),
                                            Stroke::new(1.0_f32, accent.color()),
                                        );
                                        ui.painter().text(
                                            b_rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            badge_txt,
                                            FontId::proportional(11.0),
                                            accent.color(),
                                        );
                                        if !show_cbr {
                                            let _ = b_resp.on_hover_text(tr_ui(
                                                "Estimated for active game motion. Static desktop scenes compress much smaller under CQP.",
                                            ));
                                        }
                                    });
                                },
                            );
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 0.0;
                                ui.add_space(44.0);
                                let w = ui.available_width();
                                ui.allocate_ui(Vec2::new(w, 20.0), |ui| {
                                    if show_cbr {
                                        let mut br = state.snapshot.config.bitrate_mbps as f32;
                                        if custom_slider(ui, "bitrate_slider", &mut br, 10.0, 80.0, accent.color()) {
                                            state.snapshot.config.bitrate_mbps = br.round() as u32;
                                            cfg_changed = true;
                                        }
                                    } else {
                                        let mut qp = state.snapshot.config.cqp_qp as f32;
                                        if custom_slider(ui, "cqp_slider", &mut qp, 14.0, 28.0, accent.color()) {
                                            state.snapshot.config.cqp_qp = qp.round() as u32;
                                            cfg_changed = true;
                                        }
                                    }
                                });
                            });
                        });
                        ui.add_space(6.0);

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Codec,
                            accent.color(),
                            "Capture Sharpening (Experimental)",
                            "Lightweight GPU CAS sharpening on recorded frames (~0.1 ms)",
                            |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    for lvl in rewind::config::SharpenLevel::ALL {
                                        let active =
                                            state.snapshot.config.capture_sharpen == lvl;
                                        let bg = if active {
                                            accent.soft_bg()
                                        } else {
                                            Color32::from_rgba_unmultiplied(255, 255, 255, 10)
                                        };
                                        let stroke_col = if active {
                                            accent.color()
                                        } else {
                                            border_col()
                                        };
                                        let txt_col = if active {
                                            accent.color()
                                        } else {
                                            TEXT_MUTED
                                        };
                                        let resp = ui.add(
                                            egui::Button::new(
                                                RichText::new(lvl.label())
                                                    .size(12.0)
                                                    .color(txt_col),
                                            )
                                            .fill(bg)
                                            .stroke(Stroke::new(1.0_f32, stroke_col))
                                            .rounding(Rounding::same(6.0))
                                            .min_size(Vec2::new(56.0, 26.0)),
                                        );
                                        if resp.clicked() && !active {
                                            state.snapshot.config.capture_sharpen = lvl;
                                            cfg_changed = true;
                                        }
                                    }
                                });
                            },
                        );

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Codec,
                            accent.color(),
                            "Low-End / Eco Mode",
                            "Auto-scales playback & pauses heavy UI effects on weak GPUs or battery",
                            |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    for mode in rewind::config::EcoMode::ALL {
                                        let active = state.snapshot.config.eco_mode == mode;
                                        let bg = if active {
                                            accent.soft_bg()
                                        } else {
                                            Color32::from_rgba_unmultiplied(255, 255, 255, 10)
                                        };
                                        let stroke_col = if active {
                                            accent.color()
                                        } else {
                                            border_col()
                                        };
                                        let txt_col = if active {
                                            accent.color()
                                        } else {
                                            TEXT_MUTED
                                        };
                                        let resp = ui.add(
                                            egui::Button::new(
                                                RichText::new(mode.label())
                                                    .size(12.0)
                                                    .color(txt_col),
                                            )
                                            .fill(bg)
                                            .stroke(Stroke::new(1.0_f32, stroke_col))
                                            .rounding(Rounding::same(6.0))
                                            .min_size(Vec2::new(56.0, 26.0)),
                                        );
                                        if resp.clicked() && !active {
                                            state.snapshot.config.eco_mode = mode;
                                            cfg_changed = true;
                                        }
                                    }
                                });
                            },
                        );
                    });

                    ui.add_space(18.0);
                }

                if show_cat(
                    SettingsCategory::System,
                    "startup windows auto capture replay close tray onboarding tour language locale",
                ) {
                    let lang = state.snapshot.config.language;
                    settings_section_header(ui, tr_sys(lang, "System & Startup"), None);
                    settings_card(ui, |ui| {
                        settings_row(
                            ui,
                            UiIcon::Gear,
                            accent.color(),
                            tr_sys(lang, "Language"),
                            tr_sys(lang, "Choose display language for Rewind"),
                            |ui| {
                                let resp = dropdown_pill(
                                    ui,
                                    lang.label(),
                                    None,
                                    None,
                                    state.active_popup == ActivePopup::SettingsLanguage,
                                    184.0,
                                );
                                if resp.clicked() {
                                    state.toggle_popup(ActivePopup::SettingsLanguage);
                                    pop.toggled_this_frame = true;
                                }
                                if state.active_popup == ActivePopup::SettingsLanguage {
                                    pop.anchor = Some(resp.rect);
                                }
                            },
                        );

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Gear,
                            accent.color(),
                            tr_sys(lang, "Start with Windows"),
                            "Launch Rewind capture daemon automatically when Windows starts",
                            |ui| {
                                if toggle_switch(
                                    ui,
                                    "start_with_windows_switch",
                                    &mut state.snapshot.config.start_with_windows,
                                    accent.color(),
                                ) {
                                    cfg_changed = true;
                                }
                            },
                        );

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Monitor,
                            TEXT_MUTED,
                            tr_sys(lang, "Close UI on Game Launch"),
                            "Automatically close the Rewind window when a game starts and reopen it after you exit the game",
                            |ui| {
                                if toggle_switch(
                                    ui,
                                    "close_ui_on_game_switch",
                                    &mut state.snapshot.config.close_ui_on_game_launch,
                                    accent.color(),
                                ) {
                                    cfg_changed = true;
                                }
                            },
                        );

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Play,
                            accent.color(),
                            tr_sys(lang, "Welcome & Quick Tour"),
                            "Replay the first-run setup questions and interactive feature tour",
                            |ui| {
                                let (br, bresp) = ui.allocate_exact_size(
                                    Vec2::new(112.0, 28.0),
                                    Sense::click(),
                                );
                                let hov = bresp.hovered();
                                ui.painter().rect_filled(
                                    br,
                                    Rounding::same(14.0),
                                    if hov { card_hover() } else { pill_bg() },
                                );
                                ui.painter().rect_stroke(
                                    br,
                                    Rounding::same(14.0),
                                    Stroke::new(1.0_f32, border_col()),
                                );
                                ui.painter().text(
                                    br.center(),
                                    egui::Align2::CENTER_CENTER,
                                    tr_sys(lang, "Replay Tour"),
                                    FontId::proportional(12.0),
                                    TEXT_PRIMARY,
                                );
                                if bresp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                    state.force_onboarding_preview = true;
                                    state.onboarding_step = 0;
                                    state.tour_step = None;
                                    state.active_tab = NavTab::Home;
                                }
                            },
                        );
                    });

                    ui.add_space(18.0);
                }

                if show_cat(
                    SettingsCategory::Discord,
                    "discord rich presence activity status profile",
                ) {
                    settings_section_header(ui, tr_ui("Discord Rich Presence"), None);
                    settings_card(ui, |ui| {
                        settings_row(
                            ui,
                            UiIcon::Codec,
                            Color32::from_rgb(88, 101, 242),
                            "Show Activity on Discord",
                            "Displays active game and Instant Replay status on your Discord profile",
                            |ui| {
                                if toggle_switch(
                                    ui,
                                    "discord_rpc_switch",
                                    &mut state.snapshot.config.discord_rich_presence,
                                    accent.color(),
                                ) {
                                    cfg_changed = true;
                                }
                            },
                        );
                    });

                    ui.add_space(18.0);
                }

                if show_cat(
                    SettingsCategory::Games,
                    "game detection custom ignored exe executable",
                ) {
                    if !query.is_empty() {
                        settings_section_header(
                            ui,
                            "Game Detection",
                            Some("Window-only matching — never inspects game processes or memory"),
                        );
                    } else {
                        ui.label(
                            RichText::new(tr_ui(
                                "Window-only matching — never inspects game processes or memory",
                            ))
                            .size(12.0)
                            .color(TEXT_MUTED),
                        );
                        ui.add_space(10.0);
                    }
                    settings_card(ui, |ui| {
                        let mut add_custom: Option<String> = None;
                        let mut remove_custom: Option<usize> = None;
                        if render_exe_list_block(
                            ui,
                            "Recognized Game Executables",
                            "Always treat windows matching these .exe or game names as capturable games",
                            "Game.exe or title...",
                            "Add",
                            &mut state.custom_game_input,
                            &state.snapshot.config.custom_games,
                            accent,
                            ActivePopup::SettingsCustomGameApp,
                            &mut state.active_popup,
                            &mut pop.anchor,
                            &mut pop.toggled_this_frame,
                            &mut state.running_window_apps,
                            &mut add_custom,
                            &mut remove_custom,
                        ) {
                            cfg_changed = true;
                        }
                        if let Some(raw) = add_custom {
                            let entry = normalize_game_entry(&raw);
                            if !entry.is_empty() {
                                state
                                    .snapshot
                                    .config
                                    .ignored_games
                                    .retain(|x| !x.eq_ignore_ascii_case(&entry));
                                if !state
                                    .snapshot
                                    .config
                                    .custom_games
                                    .iter()
                                    .any(|x| x.eq_ignore_ascii_case(&entry))
                                {
                                    state.snapshot.config.custom_games.push(entry);
                                    cfg_changed = true;
                                }
                            }
                        }
                        if let Some(idx) = remove_custom {
                            if idx < state.snapshot.config.custom_games.len() {
                                state.snapshot.config.custom_games.remove(idx);
                                cfg_changed = true;
                            }
                        }

                        settings_divider(ui);

                        let mut add_ignored: Option<String> = None;
                        let mut remove_ignored: Option<usize> = None;
                        if render_exe_list_block(
                            ui,
                            "Ignored Executables & Apps",
                            "Exclude false-positive windows (e.g. Yapfast.exe) from Auto game detection",
                            "App.exe (e.g. Yapfast.exe)...",
                            "Ignore",
                            &mut state.ignored_game_input,
                            &state.snapshot.config.ignored_games,
                            accent,
                            ActivePopup::SettingsIgnoredGameApp,
                            &mut state.active_popup,
                            &mut pop.anchor,
                            &mut pop.toggled_this_frame,
                            &mut state.running_window_apps,
                            &mut add_ignored,
                            &mut remove_ignored,
                        ) {
                            cfg_changed = true;
                        }
                        if let Some(raw) = add_ignored {
                            let entry = normalize_game_entry(&raw);
                            if !entry.is_empty() {
                                state
                                    .snapshot
                                    .config
                                    .custom_games
                                    .retain(|x| !x.eq_ignore_ascii_case(&entry));
                                if !state
                                    .snapshot
                                    .config
                                    .ignored_games
                                    .iter()
                                    .any(|x| x.eq_ignore_ascii_case(&entry))
                                {
                                    state.snapshot.config.ignored_games.push(entry);
                                    cfg_changed = true;
                                }
                            }
                        }
                        if let Some(idx) = remove_ignored {
                            if idx < state.snapshot.config.ignored_games.len() {
                                state.snapshot.config.ignored_games.remove(idx);
                                cfg_changed = true;
                            }
                        }
                    });

                    ui.add_space(18.0);
                }

                if show_cat(
                    SettingsCategory::Audio,
                    "audio speaker microphone mic volume tracks device",
                ) {
                    let lang = state.snapshot.config.language;
                    settings_section_header(ui, rewind::i18n::tr(lang, "Audio"), None);
                    settings_card(ui, |ui| {
                        let out_dev = state.snapshot.config.game_audio_device.clone();
                        settings_row(
                            ui,
                            UiIcon::Speaker,
                            accent.color(),
                            "Game Audio (System Loopback)",
                            "Captures default system audio without touching any game process",
                            |ui| {
                                let resp = dropdown_pill(
                                    ui,
                                    &truncate_text(&out_dev, 24),
                                    None,
                                    None,
                                    state.active_popup == ActivePopup::SettingsGameAudio,
                                    198.0,
                                );
                                if resp.clicked() {
                                    state.toggle_popup(ActivePopup::SettingsGameAudio);
                                    pop.toggled_this_frame = true;
                                }
                                if state.active_popup == ActivePopup::SettingsGameAudio {
                                    pop.anchor = Some(resp.rect);
                                }
                            },
                        );
                        ui.add_space(6.0);
                        if volume_row(
                            ui,
                            "game_vol_slider",
                            &mut state.snapshot.config.game_audio_volume,
                            accent.color(),
                        ) {
                            cfg_changed = true;
                        }

                        settings_divider(ui);

                        let mic_dev = state.snapshot.config.mic_device.clone();
                        settings_row(
                            ui,
                            UiIcon::Mic,
                            TEXT_MUTED,
                            "Microphone Device",
                            "Input microphone recorded on independent track",
                            |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 10.0;
                                    let resp = dropdown_pill(
                                        ui,
                                        &truncate_text(&mic_dev, 22),
                                        None,
                                        None,
                                        state.active_popup == ActivePopup::SettingsMicDevice,
                                        184.0,
                                    );
                                    if resp.clicked() {
                                        state.toggle_popup(ActivePopup::SettingsMicDevice);
                                        pop.toggled_this_frame = true;
                                    }
                                    if state.active_popup == ActivePopup::SettingsMicDevice {
                                        pop.anchor = Some(resp.rect);
                                    }

                                    if toggle_switch(
                                        ui,
                                        "mic_switch",
                                        &mut state.snapshot.config.mic_enabled,
                                        accent.color(),
                                    ) {
                                        cfg_changed = true;
                                    }
                                });
                            },
                        );
                        ui.add_space(6.0);
                        ui.add_enabled_ui(state.snapshot.config.mic_enabled, |ui| {
                            if volume_row(
                                ui,
                                "mic_vol_slider",
                                &mut state.snapshot.config.mic_volume,
                                accent.color(),
                            ) {
                                cfg_changed = true;
                            }
                        });

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::AudioTracks,
                            TEXT_MUTED,
                            tr_ui("Separate Audio Tracks"),
                            tr_ui("Rewind Mix + isolated Game, Voice, Music, and Microphone tracks"),
                            |ui| {
                                if toggle_switch(
                                    ui,
                                    "tracks_switch",
                                    &mut state.snapshot.config.separate_audio_tracks,
                                    accent.color(),
                                ) {
                                    if !state.snapshot.config.separate_audio_tracks
                                        && matches!(
                                            state.active_popup,
                                            ActivePopup::SettingsVoiceApp
                                                | ActivePopup::SettingsMusicApp
                                        )
                                    {
                                        state.active_popup = ActivePopup::None;
                                    }
                                    cfg_changed = true;
                                }
                            },
                        );

                        let multi_anim = ui.ctx().animate_bool_with_time(
                            egui::Id::new("multi_track_subrows_anim"),
                            state.snapshot.config.separate_audio_tracks,
                            0.22,
                        );
                        if multi_anim > 0.005 {
                            let ease = 1.0 - (1.0 - multi_anim).powi(3);
                            let h_id = egui::Id::new("multi_track_subrows_h");
                            let mut render_subrows = |ui: &mut egui::Ui| {
                                settings_divider(ui);

                                let voice_app = if state.snapshot.config.voice_comms_app.trim().is_empty()
                                    || state.snapshot.config.voice_comms_app.eq_ignore_ascii_case("None")
                                {
                                    "None".to_owned()
                                } else {
                                    state.snapshot.config.voice_comms_app.clone()
                                };
                                settings_row(
                                    ui,
                                    UiIcon::Speaker,
                                    TEXT_MUTED,
                                    "Voice / Comms Track",
                                    "Isolate Discord or comms app onto Track 3 (excluded from Game Audio)",
                                    |ui| {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 10.0;
                                            let resp = dropdown_pill(
                                                ui,
                                                &truncate_text(&voice_app, 22),
                                                None,
                                                None,
                                                state.active_popup == ActivePopup::SettingsVoiceApp,
                                                184.0,
                                            );
                                            if resp.clicked() {
                                                state.toggle_popup(ActivePopup::SettingsVoiceApp);
                                                pop.toggled_this_frame = true;
                                            }
                                            if state.active_popup == ActivePopup::SettingsVoiceApp {
                                                pop.anchor = Some(resp.rect);
                                            }

                                            if toggle_switch(
                                                ui,
                                                "voice_track_switch",
                                                &mut state.snapshot.config.voice_track_enabled,
                                                accent.color(),
                                            ) {
                                                cfg_changed = true;
                                            }
                                        });
                                    },
                                );
                                ui.add_space(6.0);
                                ui.add_enabled_ui(state.snapshot.config.voice_track_enabled, |ui| {
                                    if volume_row(
                                        ui,
                                        "voice_vol_slider",
                                        &mut state.snapshot.config.voice_audio_volume,
                                        accent.color(),
                                    ) {
                                        cfg_changed = true;
                                    }
                                });

                                settings_divider(ui);

                                let music_label = if state.snapshot.config.music_app.trim().is_empty()
                                    || state.snapshot.config.music_app.eq_ignore_ascii_case("None")
                                {
                                    "None".to_owned()
                                } else {
                                    state.snapshot.config.music_app.clone()
                                };
                                settings_row(
                                    ui,
                                    UiIcon::Speaker,
                                    accent.color(),
                                    "Music / Media Track",
                                    "Isolate music or browser onto Track 4 (excluded from Game Audio)",
                                    |ui| {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 10.0;
                                            let resp = dropdown_pill(
                                                ui,
                                                &truncate_text(&music_label, 22),
                                                None,
                                                None,
                                                state.active_popup == ActivePopup::SettingsMusicApp,
                                                184.0,
                                            );
                                            if resp.clicked() {
                                                state.toggle_popup(ActivePopup::SettingsMusicApp);
                                                pop.toggled_this_frame = true;
                                            }
                                            if state.active_popup == ActivePopup::SettingsMusicApp {
                                                pop.anchor = Some(resp.rect);
                                            }
                                            if toggle_switch(
                                                ui,
                                                "music_track_switch",
                                                &mut state.snapshot.config.music_track_enabled,
                                                accent.color(),
                                            ) {
                                                cfg_changed = true;
                                            }
                                        });
                                    },
                                );
                                ui.add_space(6.0);
                                ui.add_enabled_ui(state.snapshot.config.music_track_enabled, |ui| {
                                    if volume_row(
                                        ui,
                                        "music_vol_slider",
                                        &mut state.snapshot.config.music_audio_volume,
                                        accent.color(),
                                    ) {
                                        cfg_changed = true;
                                    }
                                });
                            };

                            if multi_anim >= 0.999 {
                                let ir = ui.vertical(|ui| {
                                    render_subrows(ui);
                                });
                                ui.ctx()
                                    .data_mut(|d| d.insert_temp(h_id, ir.response.rect.height()));
                            } else {
                                let full_h =
                                    ui.ctx().data(|d| d.get_temp::<f32>(h_id)).unwrap_or(204.0);
                                let cur_h = (full_h * ease).max(1.0);
                                let avail_w = ui.available_width();
                                let (anim_rect, _) =
                                    ui.allocate_exact_size(Vec2::new(avail_w, cur_h), Sense::hover());
                                ui.allocate_new_ui(
                                    egui::UiBuilder::new().max_rect(anim_rect),
                                    |ui| {
                                        ui.set_clip_rect(anim_rect);
                                        ui.set_opacity(ease);
                                        ui.vertical(|ui| {
                                            render_subrows(ui);
                                        });
                                    },
                                );
                            }
                        }
                        settings_divider(ui);
                        settings_row(
                            ui,
                            UiIcon::Folder,
                            TEXT_MUTED,
                            "Audio Diagnostics Log",
                            "Logs WASAPI endpoints, formats, and packet stats to audio_diag.log",
                            |ui| {
                                let (b_rect, b_resp) =
                                    ui.allocate_exact_size(Vec2::new(112.0, 28.0), Sense::click());
                                paint_swept_pill_box(ui.painter(), b_rect, 6.0, b_resp.hovered(), false);
                                ui.painter().text(
                                    b_rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    "Open Audio Log",
                                    FontId::proportional(12.0),
                                    TEXT_PRIMARY,
                                );
                                if b_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                    let log_p = rewind::audio::audio_diag_log_path();
                                    if !log_p.exists() {
                                        rewind::audio::log_audio_diag("audio_diag.log opened from Settings");
                                    }
                                    rewind::win_ffi::reveal_in_explorer(&log_p.to_string_lossy());
                                }
                            },
                        );
                    });

                    ui.add_space(18.0);
                }

                if show_cat(
                    SettingsCategory::Hotkeys,
                    "hotkeys keybind save clip mic toggle bookmark",
                ) {
                    settings_section_header(
                        ui,
                        "Hotkeys",
                        Some("Click a keycap to rebind  •  Esc to disable"),
                    );
                    settings_card(ui, |ui| {
                        hotkey_row(
                            ui,
                            "Save Clip",
                            "Snapshot ring buffer to lossless MP4/MKV immediately",
                            &state.snapshot.config.hotkey_save_clip,
                            state.rebind_target == RebindTarget::SaveClip,
                            accent.color(),
                            || state.rebind_target = RebindTarget::SaveClip,
                        );
                        settings_divider(ui);
                        hotkey_row(
                            ui,
                            "Toggle Microphone",
                            "Mute or unmute microphone recording globally",
                            &state.snapshot.config.hotkey_toggle_mic,
                            state.rebind_target == RebindTarget::ToggleMic,
                            accent.color(),
                            || state.rebind_target = RebindTarget::ToggleMic,
                        );
                        settings_divider(ui);
                        hotkey_row(
                            ui,
                            "Add Bookmark",
                            "Place a highlight timestamp in active buffer",
                            &state.snapshot.config.hotkey_add_bookmark,
                            state.rebind_target == RebindTarget::AddBookmark,
                            accent.color(),
                            || state.rebind_target = RebindTarget::AddBookmark,
                        );
                        settings_divider(ui);
                        hotkey_row(
                            ui,
                            "Toggle Recording",
                            "Start or stop continuous manual game/screen recording",
                            &state.snapshot.config.hotkey_toggle_recording,
                            state.rebind_target == RebindTarget::ToggleRecording,
                            accent.color(),
                            || state.rebind_target = RebindTarget::ToggleRecording,
                        );
                        settings_divider(ui);
                        hotkey_row(
                            ui,
                            "Toggle Instant Replay",
                            "Turn instant replay buffer on or off",
                            &state.snapshot.config.hotkey_toggle_replay,
                            state.rebind_target == RebindTarget::ToggleReplay,
                            accent.color(),
                            || state.rebind_target = RebindTarget::ToggleReplay,
                        );
                    });

                    ui.add_space(18.0);
                }

                if show_cat(
                    SettingsCategory::Storage,
                    "storage clips folder disk quota delete",
                ) {
                    let lang = state.snapshot.config.language;
                    settings_section_header(ui, rewind::i18n::tr(lang, "Storage"), None);
                    settings_card(ui, |ui| {
                        let clips_dir = state.snapshot.config.clips_folder.clone();
                        settings_row(
                            ui,
                            UiIcon::Folder,
                            Color32::from_rgb(234, 179, 8),
                            "Clips Folder",
                            &clips_dir,
                            |ui| {
                                let (b_rect, b_resp) =
                                    ui.allocate_exact_size(Vec2::new(72.0, 28.0), Sense::click());
                                ui.painter().rect_filled(
                                    b_rect,
                                    Rounding::same(6.0),
                                    if b_resp.hovered() { card_hover() } else { pill_bg() },
                                );
                                ui.painter().rect_stroke(
                                    b_rect,
                                    Rounding::same(6.0),
                                    Stroke::new(1.0_f32, border_col()),
                                );
                                ui.painter().text(
                                    b_rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    tr_ui("Browse"),
                                    FontId::proportional(12.0),
                                    TEXT_PRIMARY,
                                );
                                if b_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                    state.dispatch_ipc(IpcRequest::PickFolder, now_secs);
                                }
                            },
                        );

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Play,
                            accent.color(),
                            "Import from Another Clipper",
                            "Detect Medal, ShadowPlay, OBS, SteelSeries, Outplayed, or Xbox Game Bar clips",
                            |ui| {
                                let (b_rect, b_resp) =
                                    ui.allocate_exact_size(Vec2::new(104.0, 28.0), Sense::click());
                                ui.painter().rect_filled(
                                    b_rect,
                                    Rounding::same(6.0),
                                    if b_resp.hovered() { card_hover() } else { pill_bg() },
                                );
                                ui.painter().rect_stroke(
                                    b_rect,
                                    Rounding::same(6.0),
                                    Stroke::new(1.0_f32, border_col()),
                                );
                                ui.painter().text(
                                    b_rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    tr_ui("Scan & Import"),
                                    FontId::proportional(12.0),
                                    TEXT_PRIMARY,
                                );
                                if b_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                    state.show_import_modal = true;
                                    state.external_scan_done = false;
                                    state.send_async(IpcRequest::ScanExternalClips);
                                }
                            },
                        );

                        settings_divider(ui);

                        let is_unlimited = state.snapshot.config.max_storage_gb == 0;
                        let sub_storage = if is_unlimited {
                            format!("{:.2} GB • {}", state.used_storage_gb(), tr_ui("Unlimited"))
                        } else {
                            format!(
                                "{:.2} GB {} {} GB",
                                state.used_storage_gb(),
                                tr_ui("used of"),
                                state.snapshot.config.max_storage_gb
                            )
                        };
                        let limit_lbl = if is_unlimited {
                            tr_ui("Unlimited").to_owned()
                        } else {
                            format!("{} GB", state.snapshot.config.max_storage_gb)
                        };
                        settings_row(
                            ui,
                            UiIcon::Database,
                            accent.color(),
                            "Maximum Storage Limit",
                            &sub_storage,
                            |ui| {
                                ui.label(
                                    RichText::new(limit_lbl)
                                        .size(13.0)
                                        .strong()
                                        .color(accent.color()),
                                );
                            },
                        );
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            ui.add_space(44.0);
                            let w = ui.available_width();
                            ui.allocate_ui_with_layout(
                                Vec2::new(w, 0.0),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    ui.spacing_mut().item_spacing.y = 4.0;
                                    let mut limit_f = if is_unlimited {
                                        510.0
                                    } else {
                                        (state.snapshot.config.max_storage_gb as f32)
                                            .clamp(50.0, 500.0)
                                    };
                                    if custom_slider(
                                        ui,
                                        "storage_limit_slider",
                                        &mut limit_f,
                                        50.0,
                                        510.0,
                                        accent.color(),
                                    ) {
                                        let snapped = ((limit_f / 10.0).round() as u32) * 10;
                                        state.snapshot.config.max_storage_gb = if snapped >= 510 {
                                            0
                                        } else {
                                            snapped.clamp(50, 500)
                                        };
                                        cfg_changed = true;
                                    }
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new("50 GB").size(11.0).color(TEXT_DIM),
                                        );
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                let (inf_rect, inf_resp) = ui.allocate_exact_size(
                                                    Vec2::new(20.0, 12.0),
                                                    Sense::hover(),
                                                );
                                                let inf_col = if is_unlimited {
                                                    accent.color()
                                                } else {
                                                    TEXT_DIM
                                                };
                                                let cx = inf_rect.center().x;
                                                let cy = inf_rect.center().y;
                                                let rx = 4.2_f32;
                                                let ry = 3.2_f32;
                                                let mut pts = Vec::with_capacity(33);
                                                for i in 0..=32 {
                                                    let t =
                                                        (i as f32 / 32.0) * std::f32::consts::TAU;
                                                    let denom = 1.0 + t.sin().powi(2);
                                                    let x = (rx * 1.85 * t.cos()) / denom;
                                                    let y = (ry * 1.9 * t.sin() * t.cos()) / denom;
                                                    pts.push(Pos2::new(cx + x, cy + y));
                                                }
                                                ui.painter().add(Shape::line(
                                                    pts,
                                                    Stroke::new(1.5_f32, inf_col),
                                                ));
                                                let _ = inf_resp.on_hover_text(tr_ui("Unlimited"));
                                            },
                                        );
                                    });
                                },
                            );
                        });

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Trash,
                            TEXT_MUTED,
                            "Auto-Delete Oldest Clips",
                            "Automatically free space when reaching quota (Favorites are protected)",
                            |ui| {
                                if toggle_switch(
                                    ui,
                                    "autodel_switch",
                                    &mut state.snapshot.config.auto_delete_oldest,
                                    accent.color(),
                                ) {
                                    cfg_changed = true;
                                }
                            },
                        );
                    });

                    ui.add_space(18.0);
                }

                if show_cat(
                    SettingsCategory::Personalization,
                    "personalization profile name avatar pfp theme accent color background blur brightness steamgriddb",
                ) {
                    let lang = state.snapshot.config.language;
                    settings_section_header(ui, rewind::i18n::tr(lang, "Personalization"), None);
                    settings_card(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (av_r, av_click) =
                                ui.allocate_exact_size(Vec2::splat(40.0), Sense::click());
                            paint_user_avatar(
                                ui.painter(),
                                av_r,
                                state.profile_avatar_texture.as_ref(),
                                accent.color(),
                                av_click.hovered(),
                            );
                            if av_click
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text(tr_ui("Change profile picture"))
                                .clicked()
                            {
                                if let Some(chosen) = pick_image_file_dialog() {
                                    state.snapshot.config.profile_avatar_path = chosen;
                                    cfg_changed = true;
                                }
                            }
                            ui.add_space(10.0);
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(tr_ui("Profile Picture"))
                                        .size(13.0)
                                        .strong()
                                        .color(TEXT_PRIMARY),
                                );
                                let pfp_sub = if state.snapshot.config.profile_avatar_path.trim().is_empty() {
                                    tr_ui("Using default user icon").to_owned()
                                } else {
                                    truncate_text(state.snapshot.config.profile_avatar_path.trim(), 46)
                                };
                                ui.label(RichText::new(pfp_sub).size(12.0).color(TEXT_MUTED));
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                let (c_rect, c_resp) =
                                    ui.allocate_exact_size(Vec2::new(112.0, 30.0), Sense::click());
                                let c_fill = if c_resp.hovered() {
                                    Color32::from_rgb(39, 39, 42)
                                } else {
                                    Color32::from_rgb(24, 24, 27)
                                };
                                ui.painter().rect_filled(c_rect, Rounding::same(8.0), c_fill);
                                ui.painter().rect_stroke(
                                    c_rect,
                                    Rounding::same(8.0),
                                    Stroke::new(1.0_f32, Color32::from_rgb(52, 52, 58)),
                                );
                                ui.painter().text(
                                    c_rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    tr_ui("Change Picture"),
                                    FontId::proportional(12.0),
                                    TEXT_PRIMARY,
                                );
                                if c_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                    if let Some(chosen) = pick_image_file_dialog() {
                                        state.snapshot.config.profile_avatar_path = chosen;
                                        cfg_changed = true;
                                    }
                                }

                                if !state.snapshot.config.profile_avatar_path.trim().is_empty() {
                                    let (r_rect, r_resp) =
                                        ui.allocate_exact_size(Vec2::new(60.0, 30.0), Sense::click());
                                    let r_fill = if r_resp.hovered() {
                                        Color32::from_rgb(39, 39, 42)
                                    } else {
                                        Color32::from_rgb(17, 17, 19)
                                    };
                                    ui.painter().rect_filled(r_rect, Rounding::same(8.0), r_fill);
                                    ui.painter().rect_stroke(
                                        r_rect,
                                        Rounding::same(8.0),
                                        Stroke::new(1.0_f32, Color32::from_rgb(45, 45, 50)),
                                    );
                                    ui.painter().text(
                                        r_rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        tr_ui("Reset"),
                                        FontId::proportional(12.0),
                                        TEXT_MUTED,
                                    );
                                    if r_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                        state.snapshot.config.profile_avatar_path.clear();
                                        cfg_changed = true;
                                    }
                                }
                            });
                        });
                        settings_divider(ui);

                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(tr_ui("Display Name"))
                                        .size(13.0)
                                        .strong()
                                        .color(TEXT_PRIMARY),
                                );
                                ui.label(
                                    RichText::new(tr_ui("How would you like to be called?"))
                                        .size(12.0)
                                        .color(TEXT_MUTED),
                                );
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                egui::Frame::none()
                                    .fill(Color32::from_rgb(9, 9, 11))
                                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(45, 45, 52)))
                                    .rounding(Rounding::same(8.0))
                                    .inner_margin(Margin::symmetric(10.0, 7.0))
                                    .show(ui, |ui| {
                                        let resp = ui.add(
                                            egui::TextEdit::singleline(
                                                &mut state.snapshot.config.profile_name,
                                            )
                                            .desired_width(200.0)
                                            .frame(false)
                                            .hint_text(tr_ui("Enter your name..."))
                                            .font(FontId::proportional(12.0))
                                            .text_color(TEXT_PRIMARY),
                                        );
                                        if resp.changed() {
                                            cfg_changed = true;
                                        }
                                    });
                            });
                        });
                    });
                    ui.add_space(10.0);
                    settings_card(ui, |ui| {
                        let bg_path = state.snapshot.config.background_image_path.clone();
                        let bg_sub = if bg_path.is_empty() {
                            "Optional PNG/JPG/GIF or looping MP4/MOV behind Fluent UI".to_owned()
                        } else {
                            truncate_text(&bg_path, 52)
                        };
                        settings_row(
                            ui,
                            UiIcon::Monitor,
                            accent.color(),
                            "Background Image / Video",
                            &bg_sub,
                            |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    if !bg_path.is_empty() {
                                        let (r_rect, r_resp) =
                                            ui.allocate_exact_size(Vec2::new(56.0, 28.0), Sense::click());
                                        paint_swept_pill_box(ui.painter(), r_rect, 6.0, r_resp.hovered(), false);
                                        ui.painter().text(
                                            r_rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            tr_ui("Reset"),
                                            FontId::proportional(12.0),
                                            TEXT_PRIMARY,
                                        );
                                        if r_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                            state.start_theme_reveal(
                                                r_rect.center(),
                                                now_secs,
                                                accent.color(),
                                                state.snapshot.config.background_brightness,
                                            );
                                            state.snapshot.config.background_image_path.clear();
                                            state.snapshot.config.auto_adjust_palette = false;
                                            state.snapshot.config.custom_accent_rgb = None;
                                            state.bg_cache_key = None;
                                            state.bg_texture = None;
                                            state.bg_ambient_tint = None;
                                            cfg_changed = true;
                                        }
                                    }
                                    let (b_rect, b_resp) =
                                        ui.allocate_exact_size(Vec2::new(124.0, 28.0), Sense::click());
                                    paint_swept_pill_box(ui.painter(), b_rect, 6.0, b_resp.hovered(), false);
                                    ui.painter().text(
                                        b_rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        tr_ui("Choose File..."),
                                        FontId::proportional(12.0),
                                        TEXT_PRIMARY,
                                    );
                                    if b_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                        if let Some(chosen) = pick_image_file_dialog() {
                                            state.start_theme_reveal(
                                                b_rect.center(),
                                                now_secs,
                                                accent.color(),
                                                state.snapshot.config.background_brightness,
                                            );
                                            state.snapshot.config.background_image_path = chosen;
                                            state.bg_cache_key = None;
                                            if let Some(rgb) = state.ensure_background_loaded(ui.ctx()) {
                                                if state.snapshot.config.auto_adjust_palette {
                                                    state.snapshot.config.custom_accent_rgb = Some(rgb);
                                                }
                                            }
                                            cfg_changed = true;
                                        }
                                    }
                                });
                            },
                        );

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Bitrate,
                            TEXT_MUTED,
                            "Background Blur",
                            "Soften custom background image or video behind cards and navigation",
                            |ui| {
                                let blur_col = sweep_color(ui.cursor().right_top(), accent.color());
                                ui.label(
                                    RichText::new(format!("{} px", state.snapshot.config.background_blur))
                                        .size(13.0)
                                        .strong()
                                        .color(blur_col),
                                );
                            },
                        );
                        ui.add_space(4.0);
                        let mut blur_f = state.snapshot.config.background_blur as f32;
                        if custom_slider(ui, "bg_blur_slider", &mut blur_f, 0.0, 40.0, accent.color()) {
                            let next_blur = blur_f.round() as u32;
                            if next_blur != state.snapshot.config.background_blur {
                                state.snapshot.config.background_blur = next_blur;
                                cfg_changed = true;
                            }
                        }
                        ui.add_space(6.0);

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Monitor,
                            TEXT_MUTED,
                            "Background Brightness",
                            "Adjust wallpaper dimming for contrast behind translucent UI",
                            |ui| {
                                let br_col = sweep_color(ui.cursor().right_top(), accent.color());
                                ui.label(
                                    RichText::new(format!(
                                        "{}%",
                                        state.snapshot.config.background_brightness
                                    ))
                                    .size(13.0)
                                    .strong()
                                    .color(br_col),
                                );
                            },
                        );
                        ui.add_space(4.0);
                        let mut bright_f = state.snapshot.config.background_brightness as f32;
                        if custom_slider(
                            ui,
                            "bg_brightness_slider",
                            &mut bright_f,
                            5.0,
                            100.0,
                            accent.color(),
                        ) {
                            let next_b = bright_f.round() as u32;
                            if next_b != state.snapshot.config.background_brightness {
                                state.snapshot.config.background_brightness = next_b;
                                cfg_changed = true;
                            }
                        }
                        ui.add_space(6.0);

                        settings_divider(ui);

                        let has_bg = !state.snapshot.config.background_image_path.trim().is_empty();
                        if !has_bg && state.snapshot.config.auto_adjust_palette {
                            state.snapshot.config.auto_adjust_palette = false;
                            cfg_changed = true;
                        }
                        let auto_row = ui.add_enabled_ui(has_bg, |ui| {
                            settings_row(
                                ui,
                                UiIcon::Palette,
                                if has_bg { accent.color() } else { TEXT_DIM },
                                "Auto-Adjust Palette from Background",
                                if has_bg {
                                    "Automatically theme accent and gradients from your chosen image"
                                } else {
                                    "Choose a Background Picture above to enable auto palette"
                                },
                                |ui| {
                                    if toggle_switch(
                                        ui,
                                        "auto_palette_switch",
                                        &mut state.snapshot.config.auto_adjust_palette,
                                        accent.color(),
                                    ) {
                                        state.start_theme_reveal(
                                            ui.min_rect().center(),
                                            now_secs,
                                            accent.color(),
                                            state.snapshot.config.background_brightness,
                                        );
                                        if state.snapshot.config.auto_adjust_palette {
                                            if !state.snapshot.config.background_image_path.is_empty() {
                                                state.bg_cache_key = None;
                                                if let Some(rgb) = state.ensure_background_loaded(ui.ctx()) {
                                                    if state.snapshot.config.auto_adjust_palette {
                                                        state.snapshot.config.custom_accent_rgb = Some(rgb);
                                                    }
                                                }
                                            }
                                        } else {
                                            state.snapshot.config.custom_accent_rgb = None;
                                        }
                                        cfg_changed = true;
                                    }
                                },
                            );
                        });
                        if !has_bg {
                            auto_row
                                .response
                                .on_disabled_hover_text("Choose a Background Picture first");
                        }

                        let show_accent = !state.snapshot.config.auto_adjust_palette;
                        let accent_anim = ui.ctx().animate_bool_with_time(
                            Id::new("accent_row_anim"),
                            show_accent,
                            0.18,
                        );
                        if accent_anim > 0.01 {
                            ui.scope(|ui| {
                                ui.multiply_opacity(accent_anim);
                                settings_divider(ui);

                                settings_row(
                                    ui,
                                    UiIcon::Palette,
                                    accent.color(),
                                    "Windows 11 Accent Color",
                                    "Themes active indicators, buttons, storage ring, and Mica glow",
                                    |ui| {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 8.0;
                                            for swatch in AccentColor::ALL {
                                                let active = state.snapshot.config.custom_accent_rgb.is_none()
                                                    && state.snapshot.config.accent_color == swatch;
                                                let (s_rect, s_resp) =
                                                    ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
                                                if active {
                                                    ui.painter().circle_stroke(
                                                        s_rect.center(),
                                                        12.5,
                                                        Stroke::new(1.8_f32, Color32::WHITE),
                                                    );
                                                }
                                                ui.painter().circle_filled(s_rect.center(), 9.5, swatch.color());
                                                if s_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                                    state.start_theme_reveal(
                                                        s_rect.center(),
                                                        now_secs,
                                                        accent.color(),
                                                        state.snapshot.config.background_brightness,
                                                    );
                                                    state.snapshot.config.accent_color = swatch;
                                                    state.snapshot.config.custom_accent_rgb = None;
                                                    cfg_changed = true;
                                                }
                                            }
                                            let disp_ac = sweep_color(
                                                ui.cursor().right_top() - Vec2::new(18.0, -12.0),
                                                accent.color(),
                                            );
                                            let mut rgb = [
                                                disp_ac.r(),
                                                disp_ac.g(),
                                                disp_ac.b(),
                                            ];
                                            if ui.color_edit_button_srgb(&mut rgb).changed() {
                                                state.snapshot.config.custom_accent_rgb = Some(rgb);
                                                cfg_changed = true;
                                            }
                                        });
                                    },
                                );
                            });
                        }

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Library,
                            accent.color(),
                            "SteamGridDB Game Icons (Optional)",
                            "Fetches real game cover icons for library cards instead of letter badges",
                            |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    let key_bg_idx = ui.painter().add(Shape::Noop);
                                    let key_frame = egui::Frame::none()
                                        .fill(Color32::TRANSPARENT)
                                        .stroke(Stroke::new(1.0_f32, border_col()))
                                        .rounding(Rounding::same(6.0))
                                        .inner_margin(Margin::symmetric(8.0, 5.0))
                                        .show(ui, |ui| {
                                            ui.add(
                                                TextEdit::singleline(
                                                    &mut state.snapshot.config.steamgriddb_api_key,
                                                )
                                                .password(true)
                                                .frame(false)
                                                .desired_width(145.0)
                                                .hint_text(tr_ui("Paste API key...")),
                                            )
                                        });
                                    let kf_rect = key_frame.response.rect;
                                    let kf_shapes =
                                        build_swept_panel_shapes(kf_rect, pill_bg(), ui_pal_new().pill_bg, 6.0);
                                    ui.painter()
                                        .with_clip_rect(kf_rect)
                                        .set(key_bg_idx, Shape::Vec(kf_shapes));
                                    let key_resp = key_frame.inner.on_hover_text(tr_ui(
                                        "Optional: paste a free API key from steamgriddb.com/profile/preferences/api to download real game cover icons for Home, Folders, and filter pills. Leave blank for default letter badges.",
                                    ));
                                    if key_resp.changed() {
                                        state.clear_game_icon_cache();
                                        cfg_changed = true;
                                    }
                                    if key_resp.lost_focus() {
                                        state.clear_game_icon_cache();
                                        cfg_changed = true;
                                    }
                                    if modal_action_pill(
                                        ui,
                                        UiIcon::Link,
                                        "Get Key",
                                        TEXT_PRIMARY,
                                        pill_bg(),
                                        border_col(),
                                        TEXT_MUTED,
                                    ) {
                                        open_url(STEAMGRIDDB_API_KEY_URL);
                                    }
                                    let rf_fg = contrasting_fg(accent.color());
                                    if modal_action_pill(
                                        ui,
                                        UiIcon::Check,
                                        "Refresh",
                                        rf_fg,
                                        accent.color(),
                                        accent.color(),
                                        rf_fg,
                                    ) {
                                        state.refresh_all_game_assets();
                                        cfg_changed = true;
                                    }
                                });
                            },
                        );
                    });

                    ui.add_space(18.0);
                }

                if show_cat(
                    SettingsCategory::Updates,
                    "updates version github release check install",
                ) {
                    let lang = state.snapshot.config.language;
                    settings_section_header(
                        ui,
                        rewind::i18n::tr(lang, "Updates"),
                        Some("github.com/BioBuch/Rewind/releases"),
                    );
                    settings_card(ui, |ui| {
                        let status_sub = match &state.update_status {
                            UpdateStatus::Idle => format!("{} v{CURRENT_VERSION}", tr_ui("Installed version:")),
                            UpdateStatus::Checking => tr_ui("Checking GitHub Releases...").to_owned(),
                            UpdateStatus::UpToDate => {
                                format!("Up to date (v{CURRENT_VERSION} is the latest release)")
                            }
                            UpdateStatus::Available(info) => {
                                format!("Update required: {} available", info.tag_name)
                            }
                            UpdateStatus::Downloading(info) => {
                                format!("Downloading {} installer...", info.tag_name)
                            }
                            UpdateStatus::Error(_, err) => format!("Update failed: {err}"),
                            UpdateStatus::CheckFailed(err) => err.clone(),
                        };
                        ui.horizontal(|ui| {
                            let (icon_box, _) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
                            if let Some(tex) = &state.app_icon_texture {
                                ui.painter().image(
                                    tex.id(),
                                    icon_box,
                                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                            }
                            ui.add_space(8.0);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                ui.label(
                                    RichText::new(format!("Rewind v{CURRENT_VERSION}"))
                                        .size(13.0)
                                        .strong()
                                        .color(TEXT_PRIMARY),
                                );
                                ui.label(
                                    RichText::new(&status_sub)
                                        .size(12.0)
                                        .color(TEXT_MUTED),
                                );
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    if modal_action_pill(
                                        ui,
                                        UiIcon::Link,
                                        "Releases",
                                        TEXT_PRIMARY,
                                        pill_bg(),
                                        border_col(),
                                        TEXT_MUTED,
                                    ) {
                                        open_url(RELEASES_PAGE_URL);
                                    }
                                    let checking = matches!(
                                        state.update_status,
                                        UpdateStatus::Checking | UpdateStatus::Downloading(_)
                                    );
                                    let chk_lbl = if checking { "Checking..." } else { "Check Now" };
                                    let chk_fg = contrasting_fg(accent.color());
                                    if modal_action_pill(
                                        ui,
                                        UiIcon::Check,
                                        chk_lbl,
                                        chk_fg,
                                        accent.color(),
                                        accent.color(),
                                        chk_fg,
                                    ) && !checking
                                    {
                                        state.trigger_update_check(true);
                                    }
                                });
                            });
                        });
                    });

                    ui.add_space(28.0);
                }
            });
        });
            },
        );
    });

    if cfg_changed {
        state.pending_config_update = Some(state.snapshot.config.clone());
        state.pending_config_at = now_secs;
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(80));
    }
}

fn render_active_popover(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    anchor: Option<Rect>,
    now_secs: f64,
) -> Option<Rect> {
    if state.active_popup == ActivePopup::None {
        return None;
    }
    let anchor = anchor?;
    let accent = ThemeAccent::from_config(&state.snapshot.config);

    let (width, right_align) = match state.active_popup {
        ActivePopup::CaptureSource => (256.0, false),
        ActivePopup::ClipLength => (216.0, false),
        ActivePopup::VideoQuality => (356.0, false),
        ActivePopup::Notifications => (296.0, true),
        ActivePopup::Profile => (236.0, true),
        ActivePopup::SortMenu => (132.0, true),
        ActivePopup::SettingsClipLength => (144.0, true),
        ActivePopup::SettingsPostClipTail => (144.0, true),
        ActivePopup::SettingsResolution => (292.0, true),
        ActivePopup::SettingsFps => (228.0, true),
        ActivePopup::SettingsCodec => (160.0, true),
        ActivePopup::SettingsEncoder => (172.0, true),
        ActivePopup::SettingsRateControl => (150.0, true),
        ActivePopup::SettingsContainer => (132.0, true),
        ActivePopup::SettingsGameAudio
        | ActivePopup::SettingsMicDevice
        | ActivePopup::SettingsVoiceApp
        | ActivePopup::SettingsMusicApp => (240.0, true),
        ActivePopup::SettingsCustomGameApp | ActivePopup::SettingsIgnoredGameApp => (284.0, true),
        ActivePopup::SettingsLanguage => (184.0, true),
        ActivePopup::None => return None,
    };

    let screen = ctx.screen_rect();
    let x = if right_align {
        (anchor.right() - width).max(8.0)
    } else {
        anchor.left().min(screen.right() - width - 8.0)
    };
    let anim_t = anim_open_progress(
        ctx,
        Id::new("popover_open_anim"),
        state.active_popup as u64,
        now_secs,
        0.16,
    );
    let y = (anchor.bottom() + 6.0).min(screen.bottom() - 220.0) - (1.0 - anim_t) * 8.0;

    let area_resp = egui::Area::new(Id::new("floating_popover"))
        .order(Order::Foreground)
        .fixed_pos(Pos2::new(x, y))
        .show(ctx, |ui| {
            ui.set_opacity(anim_t);
            egui::Frame::none()
                .fill(popover_bg())
                .stroke(Stroke::new(1.0_f32, border_bright()))
                .rounding(Rounding::same(14.0))
                .inner_margin(Margin::same(8.0))
                .shadow(Shadow {
                    offset: Vec2::new(0.0, 8.0),
                    blur: 24.0,
                    spread: 2.0,
                    color: Color32::from_rgba_unmultiplied(0, 0, 0, (150.0 * anim_t) as u8),
                })
                .show(ui, |ui| {
                    ui.set_width(width - 16.0);
                    match state.active_popup {
                        ActivePopup::CaptureSource => {
                            popover_section_title(ui, "CAPTURE SOURCE");
                            let auto_sel = state.snapshot.manual_source.is_none();
                            let auto_lbl = if let Some(g) = &state.snapshot.active_game {
                                format!("Auto ({g})")
                            } else {
                                tr_ui("Auto (Active Game)").to_owned()
                            };
                            if popover_check_item(ui, &auto_lbl, None, auto_sel, accent) {
                                state.dispatch_ipc(IpcRequest::SetCaptureSource(None), now_secs);
                                state.active_popup = ActivePopup::None;
                            }
                            let desk_sel = state.snapshot.manual_source.as_deref() == Some("Desktop");
                            if popover_check_item(
                                ui,
                                tr_ui("Desktop (DXGI / WGC)"),
                                Some(tr_ui("Capture primary monitor")),
                                desk_sel,
                                accent,
                            ) {
                                state.dispatch_ipc(
                                    IpcRequest::SetCaptureSource(Some("Desktop".to_owned())),
                                    now_secs,
                                );
                                state.active_popup = ActivePopup::None;
                            }
                            ui.add_space(4.0);
                            settings_divider(ui);
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.add_space(6.0);
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new(tr_ui("Auto-Switch to Game"))
                                            .size(12.0)
                                            .color(TEXT_PRIMARY),
                                    );
                                    ui.label(
                                        RichText::new(tr_ui("Switch from Desktop on launch"))
                                            .size(11.0)
                                            .color(TEXT_MUTED),
                                    );
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.add_space(4.0);
                                    if toggle_switch(
                                        ui,
                                        "auto_switch_game_pop",
                                        &mut state.snapshot.config.auto_switch_to_game,
                                        accent.color(),
                                    ) {
                                        state.push_config_update(now_secs);
                                    }
                                });
                            });
                        }
                        ActivePopup::ClipLength => {
                            popover_section_title(ui, "CLIP LENGTH");
                            ui.label(
                                RichText::new(format!(
                                    "Current: {}",
                                    state.snapshot.config.clip_length.settings_label()
                                ))
                                .size(12.0)
                                .color(TEXT_MUTED),
                            );
                            ui.add_space(8.0);
                            if popover_settings_link_btn(ui, "Go to Clipping Settings", accent) {
                                state.settings_category = SettingsCategory::Clipping;
                                state.settings_search.clear();
                                state.navigate(NavTab::Settings);
                            }
                        }
                        ActivePopup::VideoQuality => {
                            popover_section_title(ui, "RESOLUTION");
                            for res in Resolution::ALL {
                                if popover_check_item(
                                    ui,
                                    res.label(),
                                    res.sublabel(),
                                    state.snapshot.config.resolution == res,
                                    accent,
                                ) {
                                    state.snapshot.config.resolution = res;
                                    state.push_config_update(now_secs);
                                    state.active_popup = ActivePopup::None;
                                }
                            }
                            ui.add_space(4.0);
                            settings_divider(ui);
                            ui.add_space(4.0);
                            popover_section_title(ui, "FRAME RATE");
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                for fps in FrameRate::ALL {
                                    let codec_ok = true;
                                    let active = state.snapshot.config.fps == fps;
                                    let bg = if active {
                                        accent.soft_bg()
                                    } else {
                                        Color32::from_rgba_unmultiplied(255, 255, 255, 10)
                                    };
                                    let stroke_col = if active {
                                        accent.color()
                                    } else {
                                        border_col()
                                    };
                                    let txt_col = if !codec_ok {
                                        TEXT_DIM
                                    } else if active {
                                        accent.color()
                                    } else {
                                        TEXT_MUTED
                                    };
                                    let btn = ui.add_enabled(
                                        codec_ok,
                                        egui::Button::new(
                                            RichText::new(fps.compact_label())
                                                .size(12.0)
                                                .color(txt_col),
                                        )
                                        .fill(bg)
                                        .stroke(Stroke::new(1.0_f32, stroke_col))
                                        .rounding(Rounding::same(6.0))
                                        .min_size(Vec2::new(58.0, 26.0)),
                                    );
                                    if btn.clicked() && codec_ok {
                                        state.snapshot.config.fps = fps;
                                        state.push_config_update(now_secs);
                                        state.active_popup = ActivePopup::None;
                                    }
                                }
                            });
                            ui.add_space(4.0);
                            let budget = state.snapshot.hardware.encode_budget_pixels_per_sec;
                            let h264_warn = state.snapshot.config.codec == VideoCodec::H264
                                && state.snapshot.config.fps == FrameRate::Fps120
                                && budget > 0
                                && !state.snapshot.config.h264_120fps_ok;
                            let over_budget = budget > 0
                                && !state.snapshot.config.fits_encode_budget(budget);
                            if h264_warn || over_budget {
                                let warn_txt = if h264_warn {
                                    "H.264 120fps may drop frames on this GPU — HEVC/AV1 recommended"
                                } else {
                                    "Selected preset exceeds measured GPU budget — may drop frames"
                                };
                                ui.label(
                                    RichText::new(warn_txt)
                                        .size(11.0)
                                        .color(Color32::from_rgb(245, 190, 90)),
                                );
                                ui.add_space(4.0);
                            }
                            if popover_settings_link_btn(ui, "More Capture Settings", accent) {
                                state.settings_category = SettingsCategory::Capture;
                                state.settings_search.clear();
                                state.navigate(NavTab::Settings);
                            }
                        }
                        ActivePopup::Notifications => {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(tr_ui("Recent Events"))
                                        .size(13.0)
                                        .strong()
                                        .color(TEXT_PRIMARY),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let link = ui.add(
                                        egui::Button::new(
                                            RichText::new(tr_ui("View Library"))
                                                .size(12.0)
                                                .color(accent.color()),
                                        )
                                        .frame(false),
                                    );
                                    if link.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                        state.navigate(NavTab::AllClips);
                                    }
                                });
                            });
                            ui.add_space(6.0);
                            if state.snapshot.recent_events.is_empty() && state.snapshot.clips.is_empty()
                            {
                                ui.label(
                                    RichText::new(tr_ui("No captures or daemon events yet."))
                                        .size(12.0)
                                        .color(TEXT_MUTED),
                                );
                            } else {
                                for ev in state.snapshot.recent_events.iter().take(5) {
                                    ui.label(
                                        RichText::new(format!(
                                            "• {} ({})",
                                            ev.message,
                                            RewindUiState::format_relative_unix(ev.unix_secs)
                                        ))
                                        .size(11.0)
                                        .color(TEXT_PRIMARY),
                                    );
                                    ui.add_space(3.0);
                                }
                            }
                        }
                        ActivePopup::Profile => {
                            ui.add_space(4.0);
                            let fallback_user = std::env::var("USERNAME")
                                .unwrap_or_else(|_| "Local User".to_owned());
                            let display_name = if state.snapshot.config.profile_name.trim().is_empty() {
                                fallback_user
                            } else {
                                state.snapshot.config.profile_name.trim().to_owned()
                            };
                            ui.horizontal(|ui| {
                                let (av_r, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
                                paint_user_avatar(
                                    ui.painter(),
                                    av_r,
                                    state.profile_avatar_texture.as_ref(),
                                    accent.color(),
                                    false,
                                );
                                ui.add_space(6.0);
                                ui.vertical(|ui| {
                                    ui.label(RichText::new(&display_name).size(13.0).strong().color(TEXT_PRIMARY));
                                    ui.label(
                                        RichText::new(format!(
                                            "{} • {:.1} MB",
                                            state.snapshot.hardware.encoder_backend,
                                            state.snapshot.daemon_ram_mb
                                        ))
                                        .size(11.0)
                                        .color(TEXT_MUTED),
                                    );
                                });
                            });
                            ui.add_space(8.0);
                            settings_divider(ui);
                            ui.add_space(4.0);
                            if popover_simple_item(ui, "Edit Profile") {
                                state.settings_category = SettingsCategory::Personalization;
                                state.navigate(NavTab::Settings);
                            }
                            if popover_simple_item(ui, "Manage Storage") {
                                state.settings_category = SettingsCategory::Storage;
                                state.navigate(NavTab::Settings);
                            }
                            if popover_simple_item(ui, "Recorder Settings") {
                                state.settings_category = SettingsCategory::Capture;
                                state.navigate(NavTab::Settings);
                            }
                            if popover_simple_item(ui, "Rescan Clips Folder") {
                                state.dispatch_ipc(IpcRequest::SyncLibrary, now_secs);
                                state.active_popup = ActivePopup::None;
                            }
                        }
                        ActivePopup::SortMenu => {
                            for ord in SortOrder::ALL {
                                if popover_check_item(
                                    ui,
                                    ord.label(),
                                    None,
                                    state.sort_order == ord,
                                    accent,
                                ) {
                                    state.sort_order = ord;
                                    state.active_popup = ActivePopup::None;
                                }
                            }
                        }
                        ActivePopup::SettingsClipLength => {
                            for len in ClipLength::ALL {
                                if popover_check_item(
                                    ui,
                                    len.settings_label(),
                                    None,
                                    state.snapshot.config.clip_length == len,
                                    accent,
                                ) {
                                    state.snapshot.config.clip_length = len;
                                    state.push_config_update(now_secs);
                                    state.active_popup = ActivePopup::None;
                                }
                            }
                        }
                        ActivePopup::SettingsPostClipTail => {
                            for (secs, lbl) in [
                                (0_u32, "Instant"),
                                (5, "5 seconds"),
                                (10, "10 seconds"),
                                (15, "15 seconds"),
                            ] {
                                if popover_check_item(
                                    ui,
                                    lbl,
                                    None,
                                    state.snapshot.config.clip_post_buffer_secs == secs,
                                    accent,
                                ) {
                                    state.snapshot.config.clip_post_buffer_secs = secs;
                                    state.push_config_update(now_secs);
                                    state.active_popup = ActivePopup::None;
                                }
                            }
                        }
                        ActivePopup::SettingsResolution => {
                            let budget = state.snapshot.hardware.encode_budget_pixels_per_sec;
                            for res in Resolution::ALL {
                                if popover_check_item(
                                    ui,
                                    res.label(),
                                    res.sublabel(),
                                    state.snapshot.config.resolution == res,
                                    accent,
                                ) {
                                    state.snapshot.config.resolution = res;
                                    if budget > 0 && !state.snapshot.config.fits_encode_budget(budget)
                                    {
                                        let mut matched = false;
                                        for candidate in [
                                            FrameRate::Fps120,
                                            FrameRate::Fps60,
                                            FrameRate::Fps30,
                                        ] {
                                            if state.snapshot.config.codec == VideoCodec::H264
                                                && candidate == FrameRate::Fps120
                                            {
                                                continue;
                                            }
                                            let mut probe = state.snapshot.config.clone();
                                            probe.fps = candidate;
                                            if probe.fits_encode_budget(budget) {
                                                state.snapshot.config.fps = candidate;
                                                matched = true;
                                                break;
                                            }
                                        }
                                        if !matched {
                                            state.snapshot.config.fps = FrameRate::Fps30;
                                        }
                                    }
                                    state.push_config_update(now_secs);
                                    state.active_popup = ActivePopup::None;
                                }
                            }
                        }
                        ActivePopup::SettingsFps => {
                            let budget = state.snapshot.hardware.encode_budget_pixels_per_sec;
                            for fps in FrameRate::ALL {
                                let h264_120 = state.snapshot.config.codec == VideoCodec::H264
                                    && fps == FrameRate::Fps120;
                                let sub = h264_120.then_some("Requires HEVC or AV1");
                                if popover_check_item_enabled(
                                    ui,
                                    fps.label(),
                                    sub,
                                    state.snapshot.config.fps == fps,
                                    accent,
                                    !h264_120,
                                ) {
                                    state.snapshot.config.fps = fps;
                                    if budget > 0 && !state.snapshot.config.fits_encode_budget(budget)
                                    {
                                        let mut matched = false;
                                        for candidate in [
                                            Resolution::P1440,
                                            Resolution::P1080,
                                            Resolution::P720,
                                        ] {
                                            let mut probe = state.snapshot.config.clone();
                                            probe.resolution = candidate;
                                            if probe.fits_encode_budget(budget) {
                                                state.snapshot.config.resolution = candidate;
                                                matched = true;
                                                break;
                                            }
                                        }
                                        if !matched {
                                            state.snapshot.config.resolution = Resolution::P720;
                                        }
                                    }
                                    state.push_config_update(now_secs);
                                    state.active_popup = ActivePopup::None;
                                }
                            }
                        }
                        ActivePopup::SettingsCodec => {
                            for codec in VideoCodec::ALL {
                                let supported = state.snapshot.hardware.is_codec_supported(codec);
                                let sub = (!supported).then_some("Unsupported on this GPU");
                                if popover_check_item_enabled(
                                    ui,
                                    codec.label(),
                                    sub,
                                    state.snapshot.config.codec == codec,
                                    accent,
                                    supported,
                                ) && supported
                                {
                                    state.snapshot.config.codec = codec;
                                    state.push_config_update(now_secs);
                                    state.active_popup = ActivePopup::None;
                                }
                            }
                        }
                        ActivePopup::SettingsEncoder => {
                            for enc in [
                                EncoderPreference::Nvenc,
                                EncoderPreference::Amf,
                                EncoderPreference::Qsv,
                            ] {
                                let supported = state.snapshot.hardware.is_encoder_supported(enc);
                                let sub = if supported {
                                    Some("Detected on your GPU")
                                } else {
                                    Some("Not available on this GPU")
                                };
                                if popover_check_item_enabled(
                                    ui,
                                    enc.label(),
                                    sub,
                                    state.snapshot.config.encoder_preference == enc,
                                    accent,
                                    supported,
                                ) && supported
                                {
                                    state.snapshot.config.encoder_preference = enc;
                                    state.push_config_update(now_secs);
                                    state.active_popup = ActivePopup::None;
                                }
                            }
                        }
                        ActivePopup::SettingsRateControl => {
                            for rc in [RateControl::Cqp, RateControl::Cbr] {
                                if popover_check_item(
                                    ui,
                                    rc.label(),
                                    None,
                                    state.snapshot.config.rate_control == rc,
                                    accent,
                                ) {
                                    state.snapshot.config.rate_control = rc;
                                    state.push_config_update(now_secs);
                                    state.active_popup = ActivePopup::None;
                                }
                            }
                        }
                        ActivePopup::SettingsContainer => {
                            for ct in [ContainerFormat::Mp4, ContainerFormat::Mkv] {
                                if popover_check_item(
                                    ui,
                                    ct.label(),
                                    None,
                                    state.snapshot.config.container == ct,
                                    accent,
                                ) {
                                    state.snapshot.config.container = ct;
                                    state.push_config_update(now_secs);
                                    state.active_popup = ActivePopup::None;
                                }
                            }
                        }
                        ActivePopup::SettingsGameAudio => {
                            let devs = state.snapshot.audio_outputs.clone();
                            for dev in devs {
                                let sel = state.snapshot.config.game_audio_device == dev;
                                if popover_check_item(ui, &dev, None, sel, accent) {
                                    state.snapshot.config.game_audio_device = dev;
                                    state.push_config_update(now_secs);
                                    state.active_popup = ActivePopup::None;
                                }
                            }
                        }
                        ActivePopup::SettingsMicDevice => {
                            let devs = state.snapshot.audio_inputs.clone();
                            for dev in devs {
                                let sel = state.snapshot.config.mic_device == dev;
                                if popover_check_item(ui, &dev, None, sel, accent) {
                                    state.snapshot.config.mic_device = dev;
                                    state.push_config_update(now_secs);
                                    state.active_popup = ActivePopup::None;
                                }
                            }
                        }
                        ActivePopup::SettingsVoiceApp => {
                            let mut options = vec!["None".to_owned()];
                            for app in &state.snapshot.active_audio_apps {
                                if !app.eq_ignore_ascii_case("rewind.exe")
                                    && !app.eq_ignore_ascii_case("rewind-daemon.exe")
                                    && !options.iter().any(|o| o.eq_ignore_ascii_case(app))
                                {
                                    options.push(app.clone());
                                }
                            }
                            for app in options {
                                let sel = if app == "None" {
                                    state.snapshot.config.voice_comms_app.trim().is_empty()
                                        || state
                                            .snapshot
                                            .config
                                            .voice_comms_app
                                            .eq_ignore_ascii_case("None")
                                } else {
                                    state
                                        .snapshot
                                        .config
                                        .voice_comms_app
                                        .eq_ignore_ascii_case(&app)
                                };
                                if popover_check_item(ui, &app, None, sel, accent) {
                                    state.snapshot.config.voice_comms_app = if app == "None" {
                                        String::new()
                                    } else {
                                        app
                                    };
                                    state.push_config_update(now_secs);
                                    state.active_popup = ActivePopup::None;
                                }
                            }
                        }
                        ActivePopup::SettingsMusicApp => {
                            let mut options = vec!["None".to_owned()];
                            for app in &state.snapshot.active_audio_apps {
                                if !app.eq_ignore_ascii_case("rewind.exe")
                                    && !app.eq_ignore_ascii_case("rewind-daemon.exe")
                                    && !options.iter().any(|o| o.eq_ignore_ascii_case(app))
                                {
                                    options.push(app.clone());
                                }
                            }
                            for app in options {
                                let sel = if app == "None" {
                                    state.snapshot.config.music_app.trim().is_empty()
                                        || state.snapshot.config.music_app.eq_ignore_ascii_case("None")
                                } else {
                                    state.snapshot.config.music_app.eq_ignore_ascii_case(&app)
                                };
                                if popover_check_item(ui, &app, None, sel, accent) {
                                    state.snapshot.config.music_app = if app == "None" {
                                        String::new()
                                    } else {
                                        app
                                    };
                                    state.push_config_update(now_secs);
                                    state.active_popup = ActivePopup::None;
                                }
                            }
                        }
                        ActivePopup::SettingsCustomGameApp | ActivePopup::SettingsIgnoredGameApp => {
                            let is_custom =
                                state.active_popup == ActivePopup::SettingsCustomGameApp;
                            let apps = state.running_window_apps.clone();
                            if apps.is_empty() {
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(tr_ui("No running apps found"))
                                        .size(12.0)
                                        .color(TEXT_MUTED),
                                );
                                ui.add_space(4.0);
                            } else {
                                egui::ScrollArea::vertical()
                                    .id_salt("running_game_apps_scroll")
                                    .max_height(280.0)
                                    .show(ui, |ui| {
                                        for app in apps {
                                            let entry = normalize_game_entry(&app.exe_name);
                                            let in_custom = state
                                                .snapshot
                                                .config
                                                .custom_games
                                                .iter()
                                                .any(|x| x.eq_ignore_ascii_case(&entry));
                                            let in_ignored = state
                                                .snapshot
                                                .config
                                                .ignored_games
                                                .iter()
                                                .any(|x| x.eq_ignore_ascii_case(&entry));
                                            let is_active = state
                                                .snapshot
                                                .active_game
                                                .as_deref()
                                                .is_some_and(|g| {
                                                    g.eq_ignore_ascii_case(&app.exe_name)
                                                        || g.eq_ignore_ascii_case(&app.window_title)
                                                });
                                            let sel = if is_custom { in_custom } else { in_ignored };
                                            let status_tag = if is_active {
                                                Some(tr_ui("Active"))
                                            } else if is_custom && in_ignored {
                                                Some(tr_ui("In Ignored"))
                                            } else if !is_custom && in_custom {
                                                Some(tr_ui("In Recognized"))
                                            } else {
                                                None
                                            };
                                            let sub = match status_tag {
                                                Some(tag) => format!("{}  •  {tag}", app.exe_name),
                                                None => app.exe_name.clone(),
                                            };
                                            if popover_check_item(
                                                ui,
                                                &app.window_title,
                                                Some(&sub),
                                                sel,
                                                accent,
                                            ) {
                                                let (primary, opposite) = if is_custom {
                                                    (
                                                        &mut state.snapshot.config.custom_games,
                                                        &mut state.snapshot.config.ignored_games,
                                                    )
                                                } else {
                                                    (
                                                        &mut state.snapshot.config.ignored_games,
                                                        &mut state.snapshot.config.custom_games,
                                                    )
                                                };
                                                if sel {
                                                    primary
                                                        .retain(|x| !x.eq_ignore_ascii_case(&entry));
                                                } else {
                                                    opposite
                                                        .retain(|x| !x.eq_ignore_ascii_case(&entry));
                                                    primary.push(entry);
                                                }
                                                state.push_config_update(now_secs);
                                                state.active_popup = ActivePopup::None;
                                            }
                                        }
                                    });
                            }
                        }
                        ActivePopup::SettingsLanguage => {
                            for lang in rewind::config::AppLanguage::ALL {
                                let sel = state.snapshot.config.language == lang;
                                if popover_check_item(ui, lang.label(), None, sel, accent) {
                                    state.snapshot.config.language = lang;
                                    state.push_config_update(now_secs);
                                    state.active_popup = ActivePopup::None;
                                }
                            }
                        }
                        ActivePopup::None => {}
                    }
                });
        });

    Some(area_resp.response.rect)
}

fn format_m_ss(secs: f32) -> String {
    let s = secs.max(0.0).floor() as u32;
    format!("{}:{:02}", s / 60, s % 60)
}

fn format_file_size(bytes: u64) -> String {
    let mb = (bytes as f32) / (1024.0 * 1024.0);
    if mb >= 1024.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else {
        format!("{:.1} MB", mb)
    }
}

fn snap_rect_to_pixels(rect: Rect, ppp: f32) -> Rect {
    let snap = |v: f32| (v * ppp).round() / ppp;
    Rect::from_min_max(
        Pos2::new(snap(rect.left()), snap(rect.top())),
        Pos2::new(snap(rect.right()), snap(rect.bottom())),
    )
}

fn preview_fit_and_filter(
    avail: Rect,
    tw: usize,
    th: usize,
    ppp: f32,
    stretch_16_9: bool,
) -> (Rect, bool) {
    if tw == 0 || th == 0 {
        return (snap_rect_to_pixels(avail, ppp), false);
    }
    let tw_f = tw as f32;
    let th_f = th as f32;
    let native_ar = tw_f / th_f;
    let vid_ar = if stretch_16_9 {
        16.0 / 9.0
    } else {
        native_ar
    };
    let rw = (avail.width() * ppp) / tw_f;
    let rh = (avail.height() * ppp) / th_f;
    let ratio = rw.min(rh);
    let want_nearest = (!stretch_16_9 || (native_ar - 16.0 / 9.0).abs() < 0.01)
        && (ratio - 1.0).abs() <= 0.02;
    let draw_sz = if want_nearest {
        Vec2::new(tw_f / ppp, th_f / ppp)
    } else {
        let box_ar = avail.width() / avail.height().max(1.0);
        if box_ar > vid_ar {
            Vec2::new(avail.height() * vid_ar, avail.height())
        } else {
            Vec2::new(avail.width(), avail.width() / vid_ar)
        }
    };
    (
        snap_rect_to_pixels(Rect::from_center_size(avail.center(), draw_sz), ppp),
        want_nearest,
    )
}

const TRIM_SNAP_PX: f32 = 7.0;

fn snap_secs_to_playhead(t: f32, playhead: f32, px_per_sec: f32) -> f32 {
    if px_per_sec > 0.0 && (t - playhead).abs() * px_per_sec <= TRIM_SNAP_PX {
        playhead
    } else {
        t
    }
}

fn render_clip_modal(ctx: &egui::Context, state: &mut RewindUiState, now_secs: f64) {
    let Some(clip_id) = state.selected_clip_id else {
        return;
    };
    let Some(clip) = state.snapshot.clips.iter().find(|c| c.id == clip_id).cloned() else {
        state.close_clip_modal();
        return;
    };

    let dur = clip.duration_secs.max(0.5);
    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let ac = accent.color();

    let (prev_clip_id, next_clip_id) = {
        let filtered = state.filtered_clips();
        let cur_pos = filtered.iter().position(|c| c.id == clip_id);
        (
            cur_pos.and_then(|i| if i > 0 { Some(filtered[i - 1].id) } else { None }),
            cur_pos.and_then(|i| filtered.get(i + 1).map(|c| c.id)),
        )
    };
    let has_unsaved_edits = state.trim_start_secs > 0.05
        || (dur - state.trim_end_secs) > 0.05
        || !state.edit_muted_tracks.is_empty()
        || !state.edit_cut_ranges.is_empty()
        || !state.edit_audio_mute_ranges.is_empty()
        || !state.edit_track_volumes.is_empty()
        || state.edit_solo_track.is_some();

    let modal_blocked = state.edit_discard_prompt_open || state.trim_replace_confirm.is_some();
    let wants_kb = ctx.wants_keyboard_input();
    if !wants_kb {
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            if modal_blocked {
                state.edit_discard_prompt_open = false;
                state.trim_replace_confirm = None;
            } else if state.modal_fullscreen {
                state.modal_fullscreen = false;
            } else {
                state.close_clip_modal();
            }
            return;
        }
        if !modal_blocked && ctx.input(|i| i.key_pressed(Key::F)) {
            state.modal_fullscreen = !state.modal_fullscreen;
        }
        if !modal_blocked && ctx.input(|i| i.key_pressed(Key::ArrowLeft)) {
            if let Some(pid) = prev_clip_id {
                if try_nav_clip_id(ctx, state, pid, now_secs, has_unsaved_edits) {
                    return;
                }
            }
        }
        if !modal_blocked && ctx.input(|i| i.key_pressed(Key::ArrowRight)) {
            if let Some(nid) = next_clip_id {
                if try_nav_clip_id(ctx, state, nid, now_secs, has_unsaved_edits) {
                    return;
                }
            }
        }
        if !modal_blocked && ctx.input(|i| i.key_pressed(Key::Delete)) && !state.modal_fullscreen {
            delete_clip_from_modal(ctx, state, clip.id, next_clip_id, prev_clip_id, now_secs);
            return;
        }
        let mut space_toggled = false;
        if !modal_blocked && ctx.input(|i| i.key_pressed(Key::Space)) {
            state.player_playing = !state.player_playing;
            if let Some(dec) = &state.decoder {
                dec.set_playing(state.player_playing);
            }
            space_toggled = true;
        }
        if space_toggled {
            ctx.data_mut(|d| {
                d.insert_temp(Id::new(("player_hud_active", clip.id)), now_secs);
            });
        }
    }

    let want_fs = state.modal_fullscreen || state.app_fullscreen;
    if state.viewport_fullscreen_applied != want_fs {
        set_active_window_borderless_fullscreen(want_fs);
        state.viewport_fullscreen_applied = want_fs;
    }

    let gain = if state.player_muted { 0.0 } else { state.player_volume };
    let (preload_ready, preload_pct) = state
        .decoder
        .as_ref()
        .map(|d| d.preload_progress())
        .unwrap_or((true, 1.0));
    let scrub_id = Id::new(("trim_scrub_drag", clip_id));
    let player_scrub_id = Id::new(("player_scrub_drag", clip_id));
    let was_scrubbing = ctx.data(|d| d.get_temp::<bool>(scrub_id)).unwrap_or(false)
        || ctx.data(|d| d.get_temp::<bool>(player_scrub_id)).unwrap_or(false);
    let pointer_down = ctx.input(|i| i.pointer.any_down());
    let scrubbing = was_scrubbing && pointer_down;
    if was_scrubbing && !scrubbing {
        ctx.data_mut(|d| {
            d.insert_temp(scrub_id, false);
            d.insert_temp(player_scrub_id, false);
        });
        if let Some(dec) = &state.decoder {
            dec.seek(state.player_pos_secs.clamp(0.0, dur));
        }
    }
    if let Some(hp) = &state.hover_preview {
        if let Some((bucket, img)) = hp.take_ready() {
            let tex = ctx.load_texture(
                format!("hover_prev_{clip_id}_{bucket}"),
                img,
                TextureOptions::LINEAR,
            );
            state.hover_preview_cache.retain(|(b, _)| *b != bucket);
            if state.hover_preview_cache.len() >= 64 {
                state.hover_preview_cache.pop_front();
            }
            state.hover_preview_cache.push_back((bucket, tex));
        }
    }
    if let Some(dec) = &state.decoder {
        let last_scrub_id = Id::new(("player_last_scrub_sent", clip_id));
        let prev_scrub = ctx.data(|d| d.get_temp::<bool>(last_scrub_id).unwrap_or(false));
        if prev_scrub != scrubbing {
            ctx.data_mut(|d| d.insert_temp(last_scrub_id, scrubbing));
            dec.set_scrubbing(scrubbing);
        }
        dec.set_audio_gain(gain);
        dec.set_unfocused(!ctx.input(|i| i.focused));
        dec.set_playing(state.player_playing && !scrubbing);
        if scrubbing {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
        let zc_ok = state
            .player_zc_supported
            .load(std::sync::atomic::Ordering::Acquire);
        if zc_ok {
            if !preload_ready {
                if let Some(wzc) = dec.take_warmup_zero_copy() {
                    state.player_warmup_zc = Some(wzc);
                }
            }
            if let Some(zc) = dec.take_latest_zero_copy(&mut state.player_frame_seq) {
                state.player_zero_copy = Some(zc);
                state.player_texture = None;
                state.last_player_frame = None;
            }
        } else if state.player_zero_copy.is_some() || state.player_warmup_zc.is_some() {
            state.player_zero_copy = None;
            state.player_warmup_zc = None;
            dec.set_zero_copy(false);
            dec.seek(state.player_pos_secs);
            ctx.request_repaint();
        }
        if let Some(wzc) = state.player_warmup_zc.take() {
            let zc_flag = state.player_zc_supported.clone();
            let warmed_flag = dec.gl_warmed_flag();
            let ctx_cb = ctx.clone();
            let r = Rect::from_min_size(ctx.screen_rect().left_top(), Vec2::splat(2.0));
            ctx.layer_painter(egui::LayerId::new(
                Order::Background,
                Id::new("gl_ring_prewarm"),
            ))
            .add(egui::PaintCallback {
                rect: r,
                callback: std::sync::Arc::new(eframe::egui_glow::CallbackFn::new(
                    move |_info, painter| {
                        if !crate::gl_interop::prewarm_ring(painter.gl(), &wzc) {
                            zc_flag.store(false, std::sync::atomic::Ordering::Release);
                        }
                        warmed_flag.store(true, std::sync::atomic::Ordering::Release);
                        ctx_cb.request_repaint();
                    },
                )),
            });
        }
        if let Some(img) = dec.take_latest_frame(&mut state.player_frame_seq) {
            state.player_zero_copy = None;
            if let Some(prev_arc) = state.last_player_frame.take() {
                if let Ok(prev_img) = std::sync::Arc::try_unwrap(prev_arc) {
                    dec.recycle_frame_pixels(prev_img.pixels);
                }
            }
            let sz = img.size;
            let arc = std::sync::Arc::new(img);
            let img_data = egui::ImageData::Color(arc.clone());
            let player_tex_opts = if state.player_texture_nearest {
                TextureOptions::NEAREST
            } else {
                TextureOptions::LINEAR
            };
            if let Some(tex) = &mut state.player_texture {
                if tex.size() == sz {
                    tex.set(img_data, player_tex_opts);
                } else {
                    *tex = ctx.load_texture(
                        format!("player_frame_{clip_id}"),
                        img_data,
                        player_tex_opts,
                    );
                }
            } else {
                state.player_texture = Some(ctx.load_texture(
                    format!("player_frame_{clip_id}"),
                    img_data,
                    player_tex_opts,
                ));
            }
            state.last_player_frame = Some(arc);
        }
        if !preload_ready {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        } else if state.player_playing && dur > 0.2 {
            let t_min = state.trim_start_secs.clamp(0.0, dur);
            let t_max = state.trim_end_secs.clamp((t_min + 0.1).min(dur), dur);
            let cur = dec.current_pos_secs().clamp(0.0, dur);
            let seek_id = Id::new("trim_loop_seek_ts");
            let loop_seek_pending_id = Id::new(("trim_loop_seek_t_min", clip_id));
            if cur >= t_min - 0.08 && cur < t_max {
                ctx.data_mut(|d| d.remove_temp::<f32>(loop_seek_pending_id));
                state.player_pos_secs = cur;
            } else {
                let already_sought_t_min = cur < t_min - 0.08
                    && ctx
                        .data(|d| d.get_temp::<f32>(loop_seek_pending_id))
                        .is_some_and(|prev| (prev - t_min).abs() < 0.05);
                if !already_sought_t_min {
                    let last_seek = ctx.data(|d| d.get_temp::<f64>(seek_id).unwrap_or(-10.0));
                    if (now_secs - last_seek) > 0.35 {
                        ctx.data_mut(|d| {
                            d.insert_temp(seek_id, now_secs);
                            d.insert_temp(loop_seek_pending_id, t_min);
                        });
                        state.player_pos_secs = t_min;
                        dec.seek(t_min);
                    }
                }
            }
            if state.player_texture.is_none() && state.player_zero_copy.is_none() {
                ctx.request_repaint_after(std::time::Duration::from_millis(33));
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
            }
        } else if state.player_texture.is_none() && state.player_zero_copy.is_none() {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
    }

    let screen = ctx.screen_rect();
    let modal_thumb = state.get_or_load_thumbnail(ctx, &clip.thumb_path);

    if !state.modal_fullscreen && state.modal_blur_tex.is_none() && !state.is_eco_active() {
        let mut captured: Option<std::sync::Arc<egui::ColorImage>> = None;
        ctx.input(|i| {
            for ev in &i.raw.events {
                if let egui::Event::Screenshot { image, .. } = ev {
                    captured = Some(image.clone());
                    break;
                }
            }
        });
        if let Some(shot) = captured {
            let [sw, sh] = shot.size;
            let dw = (sw / 4).max(1);
            let dh = (sh / 4).max(1);
            let mut small = vec![0_u8; dw * dh * 4];
            for y in 0..dh {
                let sy = (y * 4).min(sh.saturating_sub(1));
                for x in 0..dw {
                    let sx = (x * 4).min(sw.saturating_sub(1));
                    let c = shot.pixels[sy * sw + sx];
                    let off = (y * dw + x) * 4;
                    small[off] = c.r();
                    small[off + 1] = c.g();
                    small[off + 2] = c.b();
                    small[off + 3] = 255;
                }
            }
            if let Some(buf) = image::RgbaImage::from_raw(dw as u32, dh as u32, small) {
                let blurred = image::imageops::fast_blur(&buf, 1.5);
                let ci = egui::ColorImage::from_rgba_unmultiplied([dw, dh], blurred.as_raw());
                state.modal_blur_tex = Some(ctx.load_texture(
                    "modal_blur_bg",
                    ci,
                    TextureOptions::LINEAR,
                ));
                state.modal_opened_at = now_secs;
            }
        } else if let Some(req_t) = state.modal_blur_requested_at {
            if now_secs - req_t < 0.035 {
                ctx.request_repaint();
                return;
            }
        } else {
            state.modal_blur_requested_at = Some(now_secs);
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
            ctx.request_repaint();
            return;
        }
    }

    let modal_t = ease_out_cubic(((now_secs - state.modal_opened_at) as f32 / 0.20).clamp(0.0, 1.0));
    if modal_t < 1.0 {
        ctx.request_repaint();
    }
    let editor_enabled = state.snapshot.config.clip_editor_enabled;
    if !editor_enabled {
        state.modal_editor_open = false;
    }
    let editor_anim = ctx.animate_bool_with_time(
        Id::new(("modal_editor_anim", clip.id)),
        state.modal_editor_open && editor_enabled,
        0.28,
    );
    if editor_anim > 0.002 && editor_anim < 0.998 {
        ctx.request_repaint();
    }
    let editor_t = editor_anim * editor_anim * (3.0 - 2.0 * editor_anim);
    let smooth_pos = state.player_pos_secs;

    let ppp = ctx.pixels_per_point().max(0.1);
    let (native_w, native_h) = state
        .player_texture
        .as_ref()
        .map(|t| {
            let s = t.size();
            (s[0] as f32, s[1] as f32)
        })
        .filter(|(w, h)| *w >= 2.0 && *h >= 2.0)
        .unwrap_or((
            if clip.width > 0 { clip.width as f32 } else { 1920.0 },
            if clip.height > 0 { clip.height as f32 } else { 1080.0 },
        ));
    let native_pts = Vec2::new(native_w / ppp, native_h / ppp);
    let modal_h_pad = if native_pts.x <= screen.width() {
        ((screen.width() - native_pts.x) * 0.5).clamp(0.0, 14.0)
    } else {
        14.0
    };
    let modal_w = if native_pts.x <= screen.width() {
        (native_pts.x + modal_h_pad * 2.0).max(560.0).min(screen.width())
    } else {
        (native_pts.x + 28.0)
            .min((screen.width() - 120.0).max(560.0))
            .max(560.0)
    };
    let content_w_est = (modal_w - modal_h_pad * 2.0).max(320.0);
    let audio_tracks = state
        .decoder
        .as_ref()
        .map(|d| d.audio_tracks())
        .unwrap_or_default();
    let track_rows = (audio_tracks.len().max(1) as f32) * 30.0;
    let quick_trim_h = 54.0_f32;
    let editor_h = 108.0 + track_rows;
    let panel_h = quick_trim_h + (editor_h - quick_trim_h) * editor_t;
    let extra_edit_h = (editor_h - quick_trim_h) * editor_t;
    let modal_max_h = (screen.height() - 72.0).max(420.0);
    let chrome_h = 194.0_f32;
    let max_vid_h = (modal_max_h - chrome_h - extra_edit_h).max(180.0);
    let video_h_est = native_pts.y.min(max_vid_h).max(180.0);
    let modal_h = (video_h_est + chrome_h + extra_edit_h)
        .min(modal_max_h)
        .max(420.0);
    let modal_center = screen.center() + Vec2::new(0.0, (1.0 - modal_t) * 14.0);
    let modal_rect = Rect::from_center_size(modal_center, Vec2::new(modal_w, modal_h));
    let hud_hit_rect = if state.modal_fullscreen {
        screen
    } else {
        Rect::from_min_size(
            Pos2::new(modal_rect.left() + 14.0, modal_rect.top() + 58.0),
            Vec2::new(content_w_est, video_h_est),
        )
    };
    let fs_nav_band = Rect::from_min_max(
        Pos2::new(screen.left(), screen.center().y - 170.0),
        Pos2::new(screen.right(), screen.center().y + 170.0),
    );
    let edge_nav_hover = state.modal_fullscreen
        && ctx.input(|i| {
            i.pointer
                .hover_pos()
                .map(|p| {
                    fs_nav_band.contains(p)
                        && (p.x < screen.left() + 150.0 || p.x > screen.right() - 150.0)
                })
                .unwrap_or(false)
        });

    let hud_id = Id::new(("player_hud_active", clip.id));
    let mut hud_last_active =
        ctx.data_mut(|d| d.get_temp::<f64>(hud_id).unwrap_or(state.modal_opened_at));
    let pointer_moved = ctx.input(|i| {
        let active = i.pointer.delta().length_sq() > 0.5
            || i.pointer.any_pressed()
            || i.pointer.any_released();
        let in_player = i
            .pointer
            .hover_pos()
            .or_else(|| i.pointer.interact_pos())
            .map(|p| hud_hit_rect.contains(p))
            .unwrap_or(false);
        active && in_player
    });
    if pointer_moved {
        hud_last_active = now_secs;
        ctx.data_mut(|d| d.insert_temp(hud_id, hud_last_active));
    }
    let hud_age = (now_secs - hud_last_active).max(0.0) as f32;
    let hud_on = hud_age < 2.0 || edge_nav_hover;
    let hud_alpha = ctx.animate_bool_with_time(
        Id::new(("player_hud_vis", clip.id)),
        hud_on,
        if hud_on { 0.14 } else { 0.30 },
    );
    if hud_on {
        ctx.request_repaint_after(std::time::Duration::from_secs_f32(
            (2.0 - hud_age).max(0.016),
        ));
    }
    if hud_alpha > 0.01 && hud_alpha < 0.99 {
        ctx.request_repaint();
    }

    if state.modal_fullscreen {
        let (pl, pt, pr, pb) = rewind::win_ffi::fullscreen_pad_px();
        let fs_screen = Rect::from_min_max(
            Pos2::new(screen.left() + (pl as f32) / ppp, screen.top() + (pt as f32) / ppp),
            Pos2::new(
                (screen.right() - (pr as f32) / ppp).max(screen.left() + 1.0),
                (screen.bottom() - (pb as f32) / ppp).max(screen.top() + 1.0),
            ),
        );
        egui::Area::new(Id::new("clip_modal_overlay"))
            .order(Order::Foreground)
            .fixed_pos(screen.left_top())
            .show(ctx, |ui| {
                ui.set_min_size(screen.size());
                ui.set_max_size(screen.size());
                ui.painter().rect_filled(screen, Rounding::ZERO, Color32::BLACK);

                let vid_ar = if let Some(t) = &state.player_texture {
                    let [tw, th] = t.size();
                    (tw.max(1) as f32) / (th.max(1) as f32)
                } else if clip.width > 0 && clip.height > 0 {
                    (clip.width as f32) / (clip.height as f32)
                } else {
                    16.0 / 9.0
                };
                let stretch_16_9 = state.snapshot.config.stretch_clips_16_9;
                let scr_ar = fs_screen.width().max(1.0) / fs_screen.height().max(1.0);
                let vid_sz = if vid_ar > scr_ar {
                    Vec2::new(fs_screen.width(), fs_screen.width() / vid_ar)
                } else {
                    Vec2::new(fs_screen.height() * vid_ar, fs_screen.height())
                };
                let (video_rect, want_nearest) = if let Some(zc) = &state.player_zero_copy {
                    preview_fit_and_filter(fs_screen, zc.width as usize, zc.height as usize, ppp, stretch_16_9)
                } else if let Some(ptex) = &state.player_texture {
                    let [tw, th] = ptex.size();
                    preview_fit_and_filter(fs_screen, tw, th, ppp, stretch_16_9)
                } else {
                    (snap_rect_to_pixels(Rect::from_center_size(fs_screen.center(), vid_sz), ppp), false)
                };
                if !state.player_zc_supported.load(std::sync::atomic::Ordering::Acquire) {
                    if let Some(dec) = &state.decoder {
                        let eco_cap = if state.is_eco_active() { 1920 } else { 3840 };
                        let tw = (((video_rect.width() * ppp).ceil() as u32).div_ceil(64) * 64)
                            .clamp(256, eco_cap);
                        let th = (((video_rect.height() * ppp).ceil() as u32).div_ceil(64) * 64)
                            .clamp(144, eco_cap);
                        if tw.abs_diff(state.player_last_target_dims.0) >= 64
                            || th.abs_diff(state.player_last_target_dims.1) >= 64
                        {
                            state.player_last_target_dims = (tw, th);
                            dec.set_target_dims(tw, th);
                        }
                    }
                }
                if let Some(ptex) = &mut state.player_texture {
                    if want_nearest != state.player_texture_nearest {
                        state.player_texture_nearest = want_nearest;
                        if let Some(arc) = &state.last_player_frame {
                            ptex.set(
                                egui::ImageData::Color(arc.clone()),
                                if want_nearest {
                                    TextureOptions::NEAREST
                                } else {
                                    TextureOptions::LINEAR
                                },
                            );
                        }
                    }
                }
                if state.player_zc_supported.load(std::sync::atomic::Ordering::Acquire)
                    && state.player_zero_copy.is_some()
                {
                    let zc = state.player_zero_copy.clone().unwrap();
                    let zc_flag = state.player_zc_supported.clone();
                    let cb = egui::PaintCallback {
                        rect: video_rect,
                        callback: std::sync::Arc::new(eframe::egui_glow::CallbackFn::new(
                            move |info, painter| {
                                if !crate::gl_interop::paint_dx11_frame(painter.gl(), &info, &zc, want_nearest, 0.0) {
                                    zc_flag.store(false, std::sync::atomic::Ordering::Release);
                                }
                            },
                        )),
                    };
                    ui.painter().add(cb);
                } else if let Some(tex) = state.player_texture.as_ref().or(modal_thumb.as_ref()) {
                    ui.painter().image(
                        tex.id(),
                        video_rect,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                } else {
                    paint_empty_thumb_surface(ui.painter(), video_rect, Rounding::ZERO);
                }

                if !preload_ready {
                    paint_preload_overlay(ui.painter(), video_rect, preload_pct, ac);
                }

                render_player_controls_overlay(ui, state, fs_screen, video_rect, dur, ac, hud_alpha);
                if hud_alpha > 0.01 && !modal_blocked {
                    let btn = Vec2::new(36.0, 52.0);
                    let cy = fs_screen.center().y;
                    let left_rect =
                        Rect::from_center_size(Pos2::new(fs_screen.left() + 14.0, cy), btn)
                            .intersect(fs_screen);
                    let right_rect =
                        Rect::from_center_size(Pos2::new(fs_screen.right() - 14.0, cy), btn)
                            .intersect(fs_screen);
                    let prev_tip = tr_ui("Previous clip").to_owned();
                    let next_tip = tr_ui("Next clip").to_owned();
                    if nav_chevron_button_at(
                        ui,
                        "fs_nav_prev",
                        left_rect,
                        false,
                        &prev_tip,
                        prev_clip_id.is_some(),
                        hud_alpha,
                        fs_screen,
                    ) {
                        if let Some(pid) = prev_clip_id {
                            let _ = try_nav_clip_id(ctx, state, pid, now_secs, has_unsaved_edits);
                        }
                    }
                    if nav_chevron_button_at(
                        ui,
                        "fs_nav_next",
                        right_rect,
                        true,
                        &next_tip,
                        next_clip_id.is_some(),
                        hud_alpha,
                        fs_screen,
                    ) {
                        if let Some(nid) = next_clip_id {
                            let _ = try_nav_clip_id(ctx, state, nid, now_secs, has_unsaved_edits);
                        }
                    }
                }
            });
        return;
    }

    let prev_rect = Rect::from_center_size(
        Pos2::new(screen.left() + 14.0, screen.center().y),
        Vec2::new(36.0, 52.0),
    )
    .intersect(screen);
    let next_rect = Rect::from_center_size(
        Pos2::new(screen.right() - 14.0, screen.center().y),
        Vec2::new(36.0, 52.0),
    )
    .intersect(screen);

    let now_unix = rewind::win_ffi::unix_now_secs();
    let mut should_close = false;
    let mut deleted_in_modal = false;

    egui::Area::new(Id::new("clip_modal_overlay"))
        .order(Order::Foreground)
        .fixed_pos(screen.left_top())
        .show(ctx, |ui| {
            ui.set_min_size(screen.size());
            ui.set_max_size(screen.size());
            ui.set_opacity(modal_t);
            if let Some(blur_tex) = &state.modal_blur_tex {
                ui.painter().image(
                    blur_tex.id(),
                    screen,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::from_rgba_unmultiplied(255, 255, 255, (255.0 * modal_t) as u8),
                );
                ui.painter().rect_filled(
                    screen,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(6, 8, 13, (150.0 * modal_t) as u8),
                );
            } else {
                ui.painter().rect_filled(
                    screen,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(6, 8, 13, (218.0 * modal_t) as u8),
                );
            }

            let prev_tip = tr_ui("Previous clip").to_owned();
            let next_tip = tr_ui("Next clip").to_owned();
            if nav_chevron_button_at(
                ui,
                "modal_nav_prev",
                prev_rect,
                false,
                &prev_tip,
                prev_clip_id.is_some(),
                1.0,
                screen,
            ) && !modal_blocked
            {
                if let Some(pid) = prev_clip_id {
                    let _ = try_nav_clip_id(ctx, state, pid, now_secs, has_unsaved_edits);
                }
            }
            if nav_chevron_button_at(
                ui,
                "modal_nav_next",
                next_rect,
                true,
                &next_tip,
                next_clip_id.is_some(),
                1.0,
                screen,
            ) && !modal_blocked
            {
                if let Some(nid) = next_clip_id {
                    let _ = try_nav_clip_id(ctx, state, nid, now_secs, has_unsaved_edits);
                }
            }

            let modal_shadow = Shadow {
                offset: Vec2::new(0.0, 20.0),
                blur: 48.0,
                spread: 8.0,
                color: Color32::from_rgba_unmultiplied(0, 0, 0, 175),
            };
            ui.painter()
                .add(modal_shadow.as_shape(modal_rect, Rounding::same(10.0)));
            ui.painter().rect_filled(
                modal_rect,
                Rounding::same(10.0),
                card_bg(),
            );
            ui.painter().rect_stroke(
                modal_rect,
                Rounding::same(10.0),
                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 26)),
            );

            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(modal_rect), |ui| {
                ui.vertical(|ui| {
                    ui.set_width(modal_w);
                    ui.spacing_mut().item_spacing.y = 0.0;

                    let header_r = Rect::from_min_size(
                        modal_rect.left_top(),
                        Vec2::new(modal_w, 50.0),
                    );
                    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(header_r.shrink2(Vec2::new(18.0, 10.0))), |ui| {
                        ui.horizontal_centered(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;

                            let game_lbl = format!("{}  •  {}", clip.game, clip.relative_time(now_unix));
                            let g_text_w = ui
                                .painter()
                                .layout_no_wrap(game_lbl.clone(), FontId::proportional(11.0), TEXT_MUTED)
                                .size()
                                .x;
                            let g_w = (g_text_w + 34.0).clamp(72.0, 210.0);
                            let (g_rect, _) =
                                ui.allocate_exact_size(Vec2::new(g_w, 24.0), Sense::hover());
                            ui.painter().rect_filled(
                                g_rect,
                                Rounding::same(6.0),
                                pill_bg(),
                            );
                            ui.painter().rect_stroke(
                                g_rect,
                                Rounding::same(6.0),
                                Stroke::new(1.0_f32, border_col()),
                            );
                            let g_icon_r = Rect::from_min_size(
                                Pos2::new(g_rect.left() + 6.0, g_rect.center().y - 7.0),
                                Vec2::splat(14.0),
                            );
                            paint_game_badge(ui, state, g_icon_r, &clip.game, ac);
                            ui.painter().text(
                                Pos2::new(g_icon_r.right() + 6.0, g_rect.center().y),
                                egui::Align2::LEFT_CENTER,
                                game_lbl,
                                FontId::proportional(11.0),
                                TEXT_MUTED,
                            );

                            if state.rename_editing {
                                let resp = ui.add(
                                    TextEdit::singleline(&mut state.rename_buf)
                                        .desired_width(270.0)
                                        .font(FontId::proportional(14.5)),
                                );
                                if state.editor_rename_just_opened {
                                    resp.request_focus();
                                    state.editor_rename_just_opened = false;
                                }
                                let enter = ui.input(|i| i.key_pressed(Key::Enter));
                                let esc = ui.input(|i| i.key_pressed(Key::Escape));
                                let save_fg = contrasting_fg(ac);
                                let save_clicked = modal_action_pill(
                                    ui,
                                    UiIcon::Check,
                                    "Save",
                                    save_fg,
                                    ac,
                                    ac,
                                    save_fg,
                                );
                                if esc {
                                    state.rename_editing = false;
                                } else if save_clicked || (enter && resp.lost_focus()) || enter {
                                    state.rename_editing = false;
                                    if !state.rename_buf.trim().is_empty() {
                                        let new_name = state.rename_buf.trim().to_owned();
                                        state.dispatch_ipc(
                                            IpcRequest::RenameClip {
                                                id: clip.id,
                                                title: new_name,
                                            },
                                            now_secs,
                                        );
                                    }
                                }
                            } else {
                                let disp_title = friendly_clip_title(&clip.title, &clip.game);
                                let galley = ui.painter().layout_no_wrap(
                                    disp_title,
                                    FontId::proportional(15.0),
                                    TEXT_PRIMARY,
                                );
                                let pad_x = 8.0;
                                let pen_w = 13.0;
                                let gap = 7.0;
                                let total_w =
                                    (galley.size().x + pad_x * 2.0 + gap + pen_w).min(460.0);
                                let (t_rect, title_resp) = ui.allocate_exact_size(
                                    Vec2::new(total_w, 28.0),
                                    Sense::click(),
                                );
                                let hov = title_resp.hovered();
                                if hov {
                                    ui.painter().rect_filled(
                                        t_rect,
                                        Rounding::same(6.0),
                                        pill_bg(),
                                    );
                                }
                                ui.painter().galley(
                                    Pos2::new(
                                        t_rect.left() + pad_x,
                                        t_rect.center().y - galley.size().y * 0.5,
                                    ),
                                    galley,
                                    TEXT_PRIMARY,
                                );
                                let pen_rect = Rect::from_center_size(
                                    Pos2::new(t_rect.right() - pad_x - pen_w * 0.5, t_rect.center().y),
                                    Vec2::splat(pen_w),
                                );
                                paint_icon(
                                    ui.painter(),
                                    pen_rect,
                                    UiIcon::Edit,
                                    if hov { TEXT_PRIMARY } else { TEXT_DIM },
                                );
                                if title_resp
                                    .on_hover_text(tr_ui("Click to rename"))
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    state.rename_buf = clip.title.clone();
                                    state.rename_editing = true;
                                    state.editor_rename_just_opened = true;
                                }
                            }

                            let (fr, fresp) =
                                ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
                            ui.painter().rect_filled(
                                fr,
                                Rounding::same(6.0),
                                if fresp.hovered() {
                                    card_hover()
                                } else {
                                    pill_bg()
                                },
                            );
                            paint_icon(
                                ui.painter(),
                                fr.shrink(6.0),
                                UiIcon::Folder,
                                if fresp.hovered() {
                                    TEXT_PRIMARY
                                } else {
                                    TEXT_MUTED
                                },
                            );
                            if fresp
                                .on_hover_text(tr_ui("Show folder location"))
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                reveal_clip_with_toast(state, &clip.file_path, now_secs);
                            }

                            let res_fps = if clip.fps > 0 {
                                format!("{} {}fps", clip.resolution_badge(), clip.fps)
                            } else {
                                clip.resolution_badge()
                            };
                            ui.label(
                                RichText::new(format!(
                                    "•  {}  •  {}  •  {}",
                                    res_fps,
                                    format_file_size(clip.size_bytes),
                                    clip.relative_time(now_unix)
                                ))
                                .size(12.0)
                                .color(TEXT_DIM),
                            );

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let (cr, cresp) =
                                    ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                                ui.painter().rect_filled(
                                    cr,
                                    Rounding::same(8.0),
                                    if cresp.hovered() {
                                        Color32::from_rgb(25, 27, 34)
                                    } else {
                                        Color32::TRANSPARENT
                                    },
                                );
                                paint_icon(ui.painter(), cr.shrink(8.0), UiIcon::Close, TEXT_MUTED);
                                if cresp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                    should_close = true;
                                }
                            });
                        });
                    });

                    let body_rect = Rect::from_min_max(
                        Pos2::new(modal_rect.left() + 14.0, header_r.bottom() + 8.0),
                        Pos2::new(modal_rect.right() - 14.0, modal_rect.bottom() - 20.0),
                    );
                    let content_w = body_rect.width().max(320.0);
                    let video_h = video_h_est;

                    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(body_rect), |ui| {
                        ui.vertical(|ui| {
                            ui.set_width(content_w);
                            ui.spacing_mut().item_spacing.y = 8.0;

                            let (video_rect, _) = ui.allocate_exact_size(
                                Vec2::new(content_w, video_h),
                                Sense::hover(),
                            );
                            let mut controls_bounds = video_rect;
                            let tex_sz_opt = state
                                .player_zero_copy
                                .as_ref()
                                .map(|z| [z.width as usize, z.height as usize])
                                .or_else(|| {
                                    state
                                        .player_texture
                                        .as_ref()
                                        .or(modal_thumb.as_ref())
                                        .map(|t| t.size())
                                });
                            if let Some(sz) = tex_sz_opt {
                                let (fit_rect, want_nearest) = preview_fit_and_filter(
                                    video_rect,
                                    sz[0],
                                    sz[1],
                                    ppp,
                                    state.snapshot.config.stretch_clips_16_9,
                                );
                                if !state
                                    .player_zc_supported
                                    .load(std::sync::atomic::Ordering::Acquire)
                                {
                                    if let Some(dec) = &state.decoder {
                                        let eco_cap = if state.is_eco_active() { 1920 } else { 3840 };
                                        let tw = (((fit_rect.width() * ppp).ceil() as u32).div_ceil(64) * 64)
                                            .clamp(256, eco_cap);
                                        let th = (((fit_rect.height() * ppp).ceil() as u32).div_ceil(64) * 64)
                                            .clamp(144, eco_cap);
                                        if tw.abs_diff(state.player_last_target_dims.0) >= 64
                                            || th.abs_diff(state.player_last_target_dims.1) >= 64
                                        {
                                            state.player_last_target_dims = (tw, th);
                                            dec.set_target_dims(tw, th);
                                        }
                                    }
                                }
                                if let Some(ptex) = &mut state.player_texture {
                                    if want_nearest != state.player_texture_nearest {
                                        state.player_texture_nearest = want_nearest;
                                        if let Some(arc) = &state.last_player_frame {
                                            ptex.set(
                                                egui::ImageData::Color(arc.clone()),
                                                if want_nearest {
                                                    TextureOptions::NEAREST
                                                } else {
                                                    TextureOptions::LINEAR
                                                },
                                            );
                                        }
                                    }
                                }
                                controls_bounds = fit_rect;
                                if state
                                    .player_zc_supported
                                    .load(std::sync::atomic::Ordering::Acquire)
                                    && state.player_zero_copy.is_some()
                                {
                                    let zc = state.player_zero_copy.clone().unwrap();
                                    let zc_flag = state.player_zc_supported.clone();
                                    let radius_px = 10.0_f32 * ppp;
                                    let cb = egui::PaintCallback {
                                        rect: fit_rect,
                                        callback: std::sync::Arc::new(
                                            eframe::egui_glow::CallbackFn::new(
                                                move |info, painter| {
                                                    if !crate::gl_interop::paint_dx11_frame(
                                                        painter.gl(),
                                                        &info,
                                                        &zc,
                                                        want_nearest,
                                                        radius_px,
                                                    ) {
                                                        zc_flag.store(
                                                            false,
                                                            std::sync::atomic::Ordering::Release,
                                                        );
                                                    }
                                                },
                                            ),
                                        ),
                                    };
                                    ui.painter().add(cb);
                                    ui.painter().rect_stroke(
                                        fit_rect,
                                        Rounding::same(10.0),
                                        Stroke::new(
                                            1.0_f32,
                                            Color32::from_rgba_unmultiplied(255, 255, 255, 22),
                                        ),
                                    );
                                } else if let Some(tex) =
                                    state.player_texture.as_ref().or(modal_thumb.as_ref())
                                {
                                    paint_rounded_image(
                                        ui.painter(),
                                        tex.id(),
                                        fit_rect,
                                        Rounding::same(10.0),
                                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                        Color32::WHITE,
                                    );
                                    ui.painter().rect_stroke(
                                        fit_rect,
                                        Rounding::same(10.0),
                                        Stroke::new(
                                            1.0_f32,
                                            Color32::from_rgba_unmultiplied(255, 255, 255, 22),
                                        ),
                                    );
                                }
                            } else {
                                paint_empty_thumb_surface(
                                    ui.painter(),
                                    video_rect,
                                    Rounding::same(10.0),
                                );
                            }

                            if !preload_ready {
                                paint_preload_overlay(ui.painter(), controls_bounds, preload_pct, ac);
                            }

                            let mut overlay_ui =
                                ui.new_child(egui::UiBuilder::new().max_rect(controls_bounds));
                            render_player_controls_overlay(
                                &mut overlay_ui,
                                state,
                                controls_bounds,
                                controls_bounds,
                                dur,
                                ac,
                                hud_alpha,
                            );

                            let (panel_rect, _) = ui.allocate_exact_size(
                                Vec2::new(content_w, panel_h),
                                Sense::hover(),
                            );
                            if editor_t < 0.99 {
                            let qt_alpha = (1.0 - editor_t * 1.45).clamp(0.0, 1.0);
                            if qt_alpha > 0.01 {
                            let mut qt_ui = ui.new_child(egui::UiBuilder::new().max_rect(panel_rect));
                            qt_ui.set_clip_rect(panel_rect);
                            qt_ui.multiply_opacity(qt_alpha);
                            egui::Frame::none()
                                .inner_margin(Margin::ZERO)
                                .show(&mut qt_ui, |ui| {
                                    ui.set_width(content_w);
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 4.0;

                                        ui.horizontal(|ui| {
                                            let (sc_r, _) = ui.allocate_exact_size(
                                                Vec2::splat(16.0),
                                                Sense::hover(),
                                            );
                                            paint_icon(ui.painter(), sc_r, UiIcon::Scissors, ac);
                                            ui.label(
                                                RichText::new(tr_ui("Quick Trim"))
                                                    .size(13.0)
                                                    .strong()
                                                    .color(TEXT_PRIMARY),
                                            );
                                            ui.label(
                                                RichText::new(format!(
                                                    "•  {} - {}",
                                                    format_m_ss(state.trim_start_secs),
                                                    format_m_ss(state.trim_end_secs)
                                                ))
                                                .size(12.0)
                                                .color(TEXT_MUTED),
                                            );

                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    let span_s = (state.trim_end_secs
                                                        - state.trim_start_secs)
                                                        .max(0.1);
                                                    let span_lbl = format!("{span_s:.1}s");
                                                    let bw =
                                                        (span_lbl.len() as f32 * 6.8 + 16.0)
                                                            .max(46.0);
                                                    let (db_r, _) = ui.allocate_exact_size(
                                                        Vec2::new(bw, 22.0),
                                                        Sense::hover(),
                                                    );
                                                    ui.painter().rect_filled(
                                                        db_r,
                                                        Rounding::same(8.0),
                                                        Color32::from_rgb(25, 27, 34),
                                                    );
                                                    ui.painter().text(
                                                        db_r.center(),
                                                        egui::Align2::CENTER_CENTER,
                                                        span_lbl,
                                                        FontId::monospace(11.0),
                                                        TEXT_PRIMARY,
                                                    );
                                                    ui.add_space(6.0);
                                                    let est_sz = ((clip.size_bytes as f32)
                                                        * (span_s / dur).clamp(0.0, 1.0))
                                                    .round()
                                                        as u64;
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "~{}",
                                                            format_file_size(est_sz)
                                                        ))
                                                        .size(11.0)
                                                        .color(TEXT_DIM),
                                                    );
                                                },
                                            );
                                        });

                                        let tl_w = ui.available_width().max(200.0);
                                        let (tl_rect, tl_resp) = ui.allocate_exact_size(
                                            Vec2::new(tl_w, 28.0),
                                            Sense::click_and_drag(),
                                        );
                                        let handle_w = 12.0_f32;
                                        let inner_left = tl_rect.left() + handle_w * 0.5;
                                        let inner_right = tl_rect.right() - handle_w * 0.5;
                                        let inner_w = (inner_right - inner_left).max(1.0);

                                        let mut start_x = inner_left
                                            + ((state.trim_start_secs / dur).clamp(0.0, 1.0))
                                                * inner_w;
                                        let mut end_x = inner_left
                                            + ((state.trim_end_secs / dur).clamp(0.0, 1.0))
                                                * inner_w;

                                        let drag_id = Id::new("trim_tl_drag_mode");
                                        if tl_resp.drag_started() {
                                            let mut mode = 3_u8;
                                            if let Some(pos) = tl_resp.interact_pointer_pos() {
                                                let d_s = (pos.x - start_x).abs();
                                                let d_e = (pos.x - end_x).abs();
                                                if d_s <= 16.0 && d_s <= d_e {
                                                    mode = 1;
                                                } else if d_e <= 16.0 {
                                                    mode = 2;
                                                }
                                            }
                                            ctx.data_mut(|d| d.insert_temp(drag_id, mode));
                                        }
                                        if tl_resp.drag_stopped() {
                                            ctx.data_mut(|d| d.insert_temp(drag_id, 0_u8));
                                        }
                                        if tl_resp.dragged() || tl_resp.clicked() {
                                            let mode = if tl_resp.dragged() {
                                                ctx.data_mut(|d| {
                                                    d.get_temp::<u8>(drag_id).unwrap_or(3)
                                                })
                                            } else if let Some(pos) = tl_resp.interact_pointer_pos()
                                            {
                                                let d_s = (pos.x - start_x).abs();
                                                let d_e = (pos.x - end_x).abs();
                                                if d_s <= 16.0 && d_s <= d_e {
                                                    1
                                                } else if d_e <= 16.0 {
                                                    2
                                                } else {
                                                    3
                                                }
                                            } else {
                                                3
                                            };

                                            if let Some(pos) = tl_resp.interact_pointer_pos() {
                                                let frac = ((pos.x - inner_left) / inner_w)
                                                    .clamp(0.0, 1.0);
                                                let t_val = frac * dur;
                                                match mode {
                                                    1 => {
                                                        let px_per_sec = inner_w / dur.max(0.001);
                                                        let t_snap = snap_secs_to_playhead(
                                                            t_val,
                                                            state.player_pos_secs.clamp(0.0, dur),
                                                            px_per_sec,
                                                        );
                                                        state.trim_start_secs = t_snap
                                                            .min((state.trim_end_secs - 0.2).max(0.0));
                                                        let scrub_t = state.trim_start_secs;
                                                        state.player_pos_secs = scrub_t;
                                                        ctx.data_mut(|d| d.insert_temp(scrub_id, true));
                                                        if let Some(dec) = &state.decoder {
                                                            let seek_id = Id::new("trim_scrub_seek");
                                                            let last = ctx.data(|d| d.get_temp::<(f64, f32)>(seek_id));
                                                            let send = match last {
                                                                Some((ts, tv)) => now_secs - ts >= 0.05 || (tv - scrub_t).abs() >= 0.02,
                                                                None => true,
                                                            };
                                                            if send {
                                                                ctx.data_mut(|d| d.insert_temp(seek_id, (now_secs, scrub_t)));
                                                                dec.seek(scrub_t.max(0.0));
                                                                ctx.request_repaint_after(std::time::Duration::from_millis(16));
                                                            }
                                                        }
                                                    }
                                                    2 => {
                                                        let px_per_sec = inner_w / dur.max(0.001);
                                                        let t_snap = snap_secs_to_playhead(
                                                            t_val,
                                                            state.player_pos_secs.clamp(0.0, dur),
                                                            px_per_sec,
                                                        );
                                                        state.trim_end_secs = t_snap
                                                            .max((state.trim_start_secs + 0.2).min(dur));
                                                        let scrub_t = state.trim_end_secs;
                                                        state.player_pos_secs = scrub_t;
                                                        ctx.data_mut(|d| d.insert_temp(scrub_id, true));
                                                        if let Some(dec) = &state.decoder {
                                                            let seek_id = Id::new("trim_scrub_seek");
                                                            let last = ctx.data(|d| d.get_temp::<(f64, f32)>(seek_id));
                                                            let send = match last {
                                                                Some((ts, tv)) => now_secs - ts >= 0.05 || (tv - scrub_t).abs() >= 0.02,
                                                                None => true,
                                                            };
                                                            if send {
                                                                ctx.data_mut(|d| d.insert_temp(seek_id, (now_secs, scrub_t)));
                                                                dec.seek(scrub_t.max(0.0));
                                                                ctx.request_repaint_after(std::time::Duration::from_millis(16));
                                                            }
                                                        }
                                                    }
                                                    _ => {
                                                        let clamped = t_val.clamp(
                                                            state.trim_start_secs,
                                                            state.trim_end_secs,
                                                        );
                                                        state.player_pos_secs = clamped;
                                                        if let Some(dec) = &state.decoder {
                                                            dec.seek(clamped);
                                                        }
                                                    }
                                                }
                                            }
                                            start_x = inner_left
                                                + ((state.trim_start_secs / dur).clamp(0.0, 1.0))
                                                    * inner_w;
                                            end_x = inner_left
                                                + ((state.trim_end_secs / dur).clamp(0.0, 1.0))
                                                    * inner_w;
                                        }

                                        ui.painter().rect_filled(
                                            tl_rect,
                                            Rounding::same(8.0),
                                            Color32::from_rgb(25, 27, 34),
                                        );

                                        let sel_rect = Rect::from_min_max(
                                            Pos2::new(start_x, tl_rect.top() + 1.0),
                                            Pos2::new(end_x, tl_rect.bottom() - 1.0),
                                        );
                                        ui.painter().rect_filled(
                                            sel_rect,
                                            Rounding::ZERO,
                                            Color32::from_rgba_unmultiplied(
                                                ac.r(),
                                                ac.g(),
                                                ac.b(),
                                                16,
                                            ),
                                        );
                                        ui.painter().line_segment(
                                            [sel_rect.left_top(), sel_rect.right_top()],
                                            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(ac.r(), ac.g(), ac.b(), 140)),
                                        );
                                        ui.painter().line_segment(
                                            [sel_rect.left_bottom(), sel_rect.right_bottom()],
                                            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(ac.r(), ac.g(), ac.b(), 140)),
                                        );

                                        let bar_count = ((inner_w / 5.5).floor() as usize).clamp(32, 140);
                                        let main_peaks = audio_tracks.first().map(|t| t.peaks.as_slice());
                                        for b_idx in 0..bar_count {
                                            let bx = inner_left
                                                + ((b_idx as f32 + 0.5) / bar_count as f32)
                                                    * inner_w;
                                            let amp = if let Some(pks) = main_peaks {
                                                let pi = (b_idx * pks.len()) / bar_count;
                                                pks.get(pi).copied().unwrap_or(0.25)
                                            } else {
                                                let seed = ((clip.id as u64)
                                                    .wrapping_mul(6364136223846793005)
                                                    ^ (b_idx as u64)
                                                        .wrapping_mul(1442695040888963407))
                                                .rotate_left(13);
                                                0.25 + ((seed % 100) as f32 / 100.0) * 0.70
                                            };
                                            let half_h = (amp * 10.0).max(2.5);
                                            let bar_t = ((b_idx as f32 + 0.5) / bar_count as f32) * dur;
                                            let in_cut = state
                                                .edit_cut_ranges
                                                .iter()
                                                .any(|&(cs, ce)| bar_t >= cs && bar_t <= ce);
                                            let in_range = bx >= start_x && bx <= end_x;
                                            let bar_col = if in_cut {
                                                Color32::from_rgba_unmultiplied(255, 255, 255, 18)
                                            } else if in_range {
                                                Color32::from_rgba_unmultiplied(
                                                    ac.r(),
                                                    ac.g(),
                                                    ac.b(),
                                                    220,
                                                )
                                            } else {
                                                Color32::from_rgba_unmultiplied(255, 255, 255, 52)
                                            };
                                            ui.painter().line_segment(
                                                [
                                                    Pos2::new(bx, tl_rect.center().y - half_h),
                                                    Pos2::new(bx, tl_rect.center().y + half_h),
                                                ],
                                                Stroke::new(2.0_f32, bar_col),
                                            );
                                        }

                                        for &(cs, ce) in &state.edit_cut_ranges {
                                            let cx0 = inner_left + ((cs / dur).clamp(0.0, 1.0)) * inner_w;
                                            let cx1 = inner_left + ((ce / dur).clamp(0.0, 1.0)) * inner_w;
                                            if cx1 > cx0 {
                                                ui.painter().rect_filled(
                                                    Rect::from_min_max(
                                                        Pos2::new(cx0, tl_rect.top() + 2.0),
                                                        Pos2::new(cx1, tl_rect.bottom() - 2.0),
                                                    ),
                                                    Rounding::ZERO,
                                                    Color32::from_rgb(17, 18, 22),
                                                );
                                            }
                                        }

                                        let playhead_x = inner_left
                                            + ((smooth_pos / dur).clamp(0.0, 1.0))
                                                * inner_w;
                                        ui.painter().line_segment(
                                            [
                                                Pos2::new(playhead_x, tl_rect.top() + 2.0),
                                                Pos2::new(playhead_x, tl_rect.bottom() - 2.0),
                                            ],
                                            Stroke::new(1.6_f32, ac),
                                        );
                                        ui.painter().circle_filled(
                                            Pos2::new(playhead_x, tl_rect.top() + 2.0),
                                            3.5,
                                            ac,
                                        );

                                        let grip_col = Color32::from_rgb(40, 46, 58);
                                        for hx in [start_x, end_x] {
                                            let h_rect = Rect::from_center_size(
                                                Pos2::new(hx, tl_rect.center().y),
                                                Vec2::new(handle_w, 28.0),
                                            );
                                            ui.painter().rect_filled(
                                                h_rect,
                                                Rounding::same(5.0),
                                                Color32::WHITE,
                                            );
                                            ui.painter().line_segment(
                                                [
                                                    Pos2::new(hx, h_rect.top() + 8.0),
                                                    Pos2::new(hx, h_rect.bottom() - 8.0),
                                                ],
                                                Stroke::new(1.6_f32, grip_col),
                                            );
                                        }
                                        let _ = tl_resp
                                            .on_hover_cursor(CursorIcon::ResizeHorizontal);
                                    });
                                });
                            }
                            }

                            if editor_t > 0.01 {
                                let ed_alpha = ((editor_t - 0.12) / 0.88).clamp(0.0, 1.0);
                                if ed_alpha > 0.01 {
                                let mut ed_ui = ui.new_child(egui::UiBuilder::new().max_rect(panel_rect));
                                ed_ui.set_clip_rect(panel_rect);
                                ed_ui.multiply_opacity(ed_alpha);
                                let ui = &mut ed_ui;
                                let mut edit_changed = false;
                                let vid_segs = compute_timeline_segments(
                                    state.trim_start_secs,
                                    state.trim_end_secs,
                                    &state.edit_cut_ranges,
                                    &state.edit_split_points,
                                );
                                egui::Frame::none()
                                    .fill(Color32::TRANSPARENT)
                                    .stroke(Stroke::NONE)
                                    .rounding(Rounding::same(8.0))
                                    .inner_margin(Margin::symmetric(2.0, 4.0))
                                    .show(ui, |ui| {
                                        ui.set_width((content_w - 4.0).max(200.0));
                                        ui.spacing_mut().item_spacing.y = 4.0;

                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            let ph = state.player_pos_secs.clamp(0.0, dur);
                                            let can_split = vid_segs
                                                .iter()
                                                .any(|&(s, e)| ph > s + 0.15 && ph < e - 0.15);
                                            if modal_action_pill_ex(
                                                ui,
                                                UiIcon::Scissors,
                                                "Split",
                                                if can_split { TEXT_PRIMARY } else { TEXT_DIM },
                                                Color32::from_rgb(28, 31, 39),
                                                Color32::TRANSPARENT,
                                                if can_split { ac } else { TEXT_DIM },
                                                can_split,
                                                Some("Split clip at playhead"),
                                            ) {
                                                if let Some((ti, _, _)) = state.edit_selected_aud_seg {
                                                    state.edit_audio_split_points.push((ti, ph));
                                                    state.edit_selected_aud_seg = None;
                                                } else {
                                                    state.edit_split_points.push(ph);
                                                    state.edit_selected_vid_seg = None;
                                                }
                                            }

                                            let can_del_vid = state.edit_selected_vid_seg.is_some()
                                                && vid_segs.len() > 1;
                                            if modal_action_pill_ex(
                                                ui,
                                                UiIcon::Trash,
                                                "Delete Segment",
                                                if can_del_vid { TEXT_PRIMARY } else { TEXT_DIM },
                                                Color32::from_rgb(28, 31, 39),
                                                Color32::TRANSPARENT,
                                                if can_del_vid { Color32::from_rgb(244, 63, 94) } else { TEXT_DIM },
                                                can_del_vid,
                                                Some("Click a split clip segment below, then Delete Segment"),
                                            ) {
                                                if let Some((ss, se)) = state.edit_selected_vid_seg.take() {
                                                    state.edit_cut_ranges.push((ss, se));
                                                    edit_changed = true;
                                                }
                                            }

                                            let seg_sel_muted = if let Some((ti, ss, se)) = state.edit_selected_aud_seg {
                                                state.edit_audio_mute_ranges.iter().any(|&(mt, ms, me)| {
                                                    mt == ti && ms.min(me) < se - 0.05 && ms.max(me) > ss + 0.05
                                                })
                                            } else if let Some((ss, se)) = state.edit_selected_vid_seg {
                                                !audio_tracks.is_empty()
                                                    && audio_tracks.iter().all(|tr| {
                                                        state.edit_audio_mute_ranges.iter().any(|&(mt, ms, me)| {
                                                            mt == tr.track_idx
                                                                && ms.min(me) < se - 0.05
                                                                && ms.max(me) > ss + 0.05
                                                        })
                                                    })
                                            } else {
                                                false
                                            };
                                            let can_mute_seg = state.edit_selected_aud_seg.is_some()
                                                || (state.edit_selected_vid_seg.is_some() && !audio_tracks.is_empty());
                                            if modal_action_pill_ex(
                                                ui,
                                                UiIcon::Speaker,
                                                if seg_sel_muted { "Unmute Segment" } else { "Mute Segment" },
                                                if can_mute_seg { TEXT_PRIMARY } else { TEXT_DIM },
                                                Color32::from_rgb(28, 31, 39),
                                                Color32::TRANSPARENT,
                                                if can_mute_seg { ac } else { TEXT_DIM },
                                                can_mute_seg,
                                                Some("Click a split clip or audio segment below, then Mute Segment"),
                                            ) {
                                                let unmute_range = |ranges: &mut Vec<(usize, f32, f32)>, target_ti: usize, ss: f32, se: f32| {
                                                    let mut next = Vec::with_capacity(ranges.len());
                                                    for (mt, ms, me) in ranges.drain(..) {
                                                        let lo = ms.min(me);
                                                        let hi = ms.max(me);
                                                        if mt != target_ti || hi <= ss + 0.05 || lo >= se - 0.05 {
                                                            next.push((mt, ms, me));
                                                        } else {
                                                            if lo + 0.05 < ss {
                                                                next.push((mt, lo, ss));
                                                            }
                                                            if hi > se + 0.05 {
                                                                next.push((mt, se, hi));
                                                            }
                                                        }
                                                    }
                                                    *ranges = next;
                                                };
                                                if let Some((ti, ss, se)) = state.edit_selected_aud_seg {
                                                    if seg_sel_muted {
                                                        unmute_range(&mut state.edit_audio_mute_ranges, ti, ss, se);
                                                    } else {
                                                        state.edit_audio_mute_ranges.push((ti, ss, se));
                                                    }
                                                    edit_changed = true;
                                                } else if let Some((ss, se)) = state.edit_selected_vid_seg {
                                                    if seg_sel_muted {
                                                        for tr in &audio_tracks {
                                                            unmute_range(&mut state.edit_audio_mute_ranges, tr.track_idx, ss, se);
                                                        }
                                                    } else {
                                                        for tr in &audio_tracks {
                                                            let exists = state.edit_audio_mute_ranges.iter().any(|&(mt, ms, me)| {
                                                                mt == tr.track_idx && ms.min(me) < se - 0.05 && ms.max(me) > ss + 0.05
                                                            });
                                                            if !exists {
                                                                state.edit_audio_mute_ranges.push((tr.track_idx, ss, se));
                                                            }
                                                        }
                                                    }
                                                    edit_changed = true;
                                                }
                                            }

                                            let has_any = !state.edit_split_points.is_empty()
                                                || !state.edit_cut_ranges.is_empty()
                                                || !state.edit_audio_split_points.is_empty()
                                                || !state.edit_audio_mute_ranges.is_empty()
                                                || !state.edit_muted_tracks.is_empty()
                                                || !state.edit_track_volumes.is_empty()
                                                || state.edit_solo_track.is_some();
                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                let span_s = (state.trim_end_secs - state.trim_start_secs).max(0.1);
                                                ui.label(
                                                    RichText::new(format!(
                                                        "{} - {}  ({span_s:.1}s)",
                                                        format_m_ss(state.trim_start_secs),
                                                        format_m_ss(state.trim_end_secs)
                                                    ))
                                                    .size(11.0)
                                                    .color(TEXT_MUTED),
                                                );
                                                if has_any
                                                    && ui
                                                        .small_button(RichText::new(tr_ui("Reset")).size(11.0).color(TEXT_MUTED))
                                                        .on_hover_cursor(CursorIcon::PointingHand)
                                                        .clicked()
                                                {
                                                    state.edit_split_points.clear();
                                                    state.edit_cut_ranges.clear();
                                                    state.edit_audio_split_points.clear();
                                                    state.edit_audio_mute_ranges.clear();
                                                    state.edit_muted_tracks.clear();
                                                    state.edit_track_volumes.clear();
                                                    state.edit_solo_track = None;
                                                    state.edit_selected_vid_seg = None;
                                                    state.edit_selected_aud_seg = None;
                                                    edit_changed = true;
                                                }
                                            });
                                        });

                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            ui.allocate_exact_size(Vec2::new(112.0, 18.0), Sense::hover());
                                            let rw = ui.available_width().max(80.0);
                                            let (ruler_r, ruler_resp) =
                                                ui.allocate_exact_size(Vec2::new(rw, 18.0), Sense::click_and_drag());
                                            let step_secs = if dur <= 15.0 {
                                                2.0_f32
                                            } else if dur <= 45.0 {
                                                5.0_f32
                                            } else {
                                                10.0_f32
                                            };
                                            let mut t_tick = 0.0_f32;
                                            while t_tick <= dur + 0.01 {
                                                let tx = ruler_r.left() + (t_tick / dur).clamp(0.0, 1.0) * rw;
                                                ui.painter().line_segment(
                                                    [Pos2::new(tx, ruler_r.bottom() - 5.0), Pos2::new(tx, ruler_r.bottom())],
                                                    Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 45)),
                                                );
                                                ui.painter().text(
                                                    Pos2::new(tx + 2.0, ruler_r.top() + 1.0),
                                                    egui::Align2::LEFT_TOP,
                                                    format_m_ss(t_tick),
                                                    FontId::monospace(9.5),
                                                    TEXT_DIM,
                                                );
                                                t_tick += step_secs;
                                            }
                                            let ph_x = ruler_r.left() + (smooth_pos / dur).clamp(0.0, 1.0) * rw;
                                            ui.painter().circle_filled(Pos2::new(ph_x, ruler_r.bottom() - 2.0), 3.0, ac);
                                            if (ruler_resp.clicked() || ruler_resp.dragged()) && ruler_resp.interact_pointer_pos().is_some() {
                                                if let Some(pos) = ruler_resp.interact_pointer_pos() {
                                                    let t = (((pos.x - ruler_r.left()) / rw.max(1.0)).clamp(0.0, 1.0)) * dur;
                                                    state.player_pos_secs = t;
                                                    if let Some(d) = &state.decoder {
                                                        d.seek(t);
                                                    }
                                                }
                                            }
                                        });

                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            let (vl_r, _) = ui.allocate_exact_size(Vec2::new(112.0, 26.0), Sense::hover());
                                            ui.painter().rect_filled(vl_r, Rounding::same(6.0), Color32::from_rgb(27, 30, 38));
                                            let v_ic = Rect::from_center_size(Pos2::new(vl_r.left() + 13.0, vl_r.center().y), Vec2::splat(13.0));
                                            paint_icon(ui.painter(), v_ic, UiIcon::Scissors, ac);
                                            ui.painter().text(
                                                Pos2::new(vl_r.left() + 24.0, vl_r.center().y),
                                                egui::Align2::LEFT_CENTER,
                                                tr_ui("Clip"),
                                                FontId::proportional(11.0),
                                                TEXT_PRIMARY,
                                            );

                                            let vw = ui.available_width().max(80.0);
                                            let (vt_r, _) = ui.allocate_exact_size(Vec2::new(vw, 26.0), Sense::hover());
                                            ui.painter().rect_filled(vt_r, Rounding::same(6.0), Color32::from_rgb(17, 18, 22));
                                            let gap = if vid_segs.len() > 1 { 2.0_f32 } else { 0.0 };
                                            for &(ss, se) in &vid_segs {
                                                let x0 = vt_r.left() + ((ss / dur).clamp(0.0, 1.0)) * vw + gap * 0.5;
                                                let x1 = vt_r.left() + ((se / dur).clamp(0.0, 1.0)) * vw - gap * 0.5;
                                                if x1 <= x0 + 2.0 {
                                                    continue;
                                                }
                                                let seg_r = Rect::from_min_max(Pos2::new(x0, vt_r.top() + 1.0), Pos2::new(x1, vt_r.bottom() - 1.0));
                                                let is_sel = state
                                                    .edit_selected_vid_seg
                                                    .map(|(a, b)| (a - ss).abs() < 0.05 && (b - se).abs() < 0.05)
                                                    .unwrap_or(false);
                                                ui.painter().rect_filled(seg_r, Rounding::same(5.0), Color32::from_rgb(28, 32, 42));
                                                if is_sel {
                                                    ui.painter().rect_stroke(
                                                        seg_r,
                                                        Rounding::same(5.0),
                                                        Stroke::new(1.5_f32, ac),
                                                    );
                                                }
                                                if seg_r.width() > 48.0 {
                                                    ui.painter().text(
                                                        Pos2::new(seg_r.left() + 14.0, seg_r.center().y),
                                                        egui::Align2::LEFT_CENTER,
                                                        format!("{:.1}s", se - ss),
                                                        FontId::monospace(10.0),
                                                        if is_sel { TEXT_PRIMARY } else { TEXT_MUTED },
                                                    );
                                                }
                                                let resp = ui.interact(seg_r, Id::new(("vid_seg", (ss * 100.0) as i32)), Sense::click());
                                                if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                                    state.edit_selected_vid_seg = if is_sel { None } else { Some((ss, se)) };
                                                    state.edit_selected_aud_seg = None;
                                                }
                                            }
                                            let ph_x = vt_r.left() + (smooth_pos / dur).clamp(0.0, 1.0) * vw;
                                            ui.painter().line_segment(
                                                [Pos2::new(ph_x, vt_r.top()), Pos2::new(ph_x, vt_r.bottom())],
                                                Stroke::new(1.4_f32, ac),
                                            );

                                            let handle_w = 10.0_f32;
                                            let grip_col = Color32::from_rgb(40, 46, 58);
                                            for (is_start, hx_t) in [(true, state.trim_start_secs), (false, state.trim_end_secs)] {
                                                let hx = (vt_r.left() + ((hx_t / dur).clamp(0.0, 1.0)) * vw)
                                                    .clamp(vt_r.left() + handle_w * 0.5, vt_r.right() - handle_w * 0.5);
                                                let h_rect = Rect::from_center_size(Pos2::new(hx, vt_r.center().y), Vec2::new(handle_w, 26.0));
                                                let h_resp = ui.interact(h_rect.expand(3.0), Id::new(("ed_trim_h", is_start)), Sense::drag());
                                                if h_resp.dragged() {
                                                    if let Some(pos) = h_resp.interact_pointer_pos() {
                                                        let px_per_sec = vw / dur.max(0.001);
                                                        let t_raw = (((pos.x - vt_r.left()) / vw.max(1.0)).clamp(0.0, 1.0)) * dur;
                                                        let t_val = snap_secs_to_playhead(t_raw, state.player_pos_secs.clamp(0.0, dur), px_per_sec);
                                                        if is_start {
                                                            state.trim_start_secs = t_val.min((state.trim_end_secs - 0.2).max(0.0));
                                                            if state.player_pos_secs < state.trim_start_secs {
                                                                state.player_pos_secs = state.trim_start_secs;
                                                            }
                                                        } else {
                                                            state.trim_end_secs = t_val.max((state.trim_start_secs + 0.2).min(dur));
                                                            if state.player_pos_secs > state.trim_end_secs {
                                                                state.player_pos_secs = state.trim_end_secs;
                                                            }
                                                        }
                                                        let scrub_t = if is_start { state.trim_start_secs } else { state.trim_end_secs };
                                                        ctx.data_mut(|d| d.insert_temp(scrub_id, true));
                                                        if let Some(dec) = &state.decoder {
                                                            let seek_id = Id::new("trim_scrub_seek");
                                                            let last = ctx.data(|d| d.get_temp::<(f64, f32)>(seek_id));
                                                            let send = match last {
                                                                Some((ts, tv)) => now_secs - ts >= 0.05 || (tv - scrub_t).abs() >= 0.02,
                                                                None => true,
                                                            };
                                                            if send {
                                                                ctx.data_mut(|d| d.insert_temp(seek_id, (now_secs, scrub_t)));
                                                                dec.seek(scrub_t.max(0.0));
                                                                ctx.request_repaint_after(std::time::Duration::from_millis(16));
                                                            }
                                                        }
                                                    }
                                                }
                                                let _ = h_resp.on_hover_cursor(CursorIcon::ResizeHorizontal);
                                                ui.painter().rect_filled(h_rect, Rounding::same(4.0), Color32::WHITE);
                                                ui.painter().line_segment(
                                                    [Pos2::new(hx, h_rect.top() + 7.0), Pos2::new(hx, h_rect.bottom() - 7.0)],
                                                    Stroke::new(1.4_f32, grip_col),
                                                );
                                            }
                                        });

                                        if audio_tracks.is_empty() {
                                            ui.label(
                                                RichText::new(tr_ui("Loading audio tracks..."))
                                                    .size(11.0)
                                                    .color(TEXT_DIM),
                                            );
                                        } else {
                                            for tr in &audio_tracks {
                                                let is_muted = state.edit_muted_tracks.contains(&tr.track_idx);
                                                let mut tr_splits = state.edit_split_points.clone();
                                                for &(ti, sp) in &state.edit_audio_split_points {
                                                    if ti == tr.track_idx {
                                                        tr_splits.push(sp);
                                                    }
                                                }
                                                let aud_segs = compute_timeline_segments(
                                                    state.trim_start_secs,
                                                    state.trim_end_secs,
                                                    &state.edit_cut_ranges,
                                                    &tr_splits,
                                                );
                                                ui.horizontal(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 6.0;
                                                    let tr_lbl = tr_ui(&tr.label);
                                                    let m_lbl = if is_muted {
                                                        format!("{tr_lbl} {}", tr_ui("(Muted)"))
                                                    } else {
                                                        tr_lbl.to_owned()
                                                    };
                                                    let (mb_r, mb_resp) = ui.allocate_exact_size(
                                                        Vec2::new(112.0, 24.0),
                                                        Sense::click(),
                                                    );
                                                    let mb_bg = if is_muted {
                                                        Color32::from_rgba_unmultiplied(244, 63, 94, 34)
                                                    } else if mb_resp.hovered() {
                                                        Color32::from_rgb(34, 37, 46)
                                                    } else {
                                                        Color32::from_rgb(27, 30, 38)
                                                    };
                                                    ui.painter().rect_filled(mb_r, Rounding::same(6.0), mb_bg);
                                                    let ic_r = Rect::from_center_size(
                                                        Pos2::new(mb_r.left() + 13.0, mb_r.center().y),
                                                        Vec2::splat(13.0),
                                                    );
                                                    paint_icon(
                                                        ui.painter(),
                                                        ic_r,
                                                        UiIcon::Speaker,
                                                        if is_muted { Color32::from_rgb(244, 63, 94) } else { ac },
                                                    );
                                                    ui.painter().text(
                                                        Pos2::new(mb_r.left() + 24.0, mb_r.center().y),
                                                        egui::Align2::LEFT_CENTER,
                                                        m_lbl,
                                                        FontId::proportional(11.0),
                                                        if is_muted { Color32::from_rgb(244, 63, 94) } else { TEXT_PRIMARY },
                                                    );
                                                    if mb_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                                        if let Some(pos) = state.edit_muted_tracks.iter().position(|&x| x == tr.track_idx) {
                                                            state.edit_muted_tracks.remove(pos);
                                                        } else {
                                                            state.edit_muted_tracks.push(tr.track_idx);
                                                        }
                                                        edit_changed = true;
                                                    }
                                                    let is_solo = state.edit_solo_track == Some(tr.track_idx);
                                                    let (sr, sresp) = ui.allocate_exact_size(
                                                        Vec2::new(22.0, 24.0),
                                                        Sense::click(),
                                                    );
                                                    ui.painter().rect_filled(
                                                        sr,
                                                        Rounding::same(6.0),
                                                        if is_solo {
                                                            Color32::from_rgba_unmultiplied(ac.r(), ac.g(), ac.b(), 54)
                                                        } else if sresp.hovered() {
                                                            Color32::from_rgb(34, 37, 46)
                                                        } else {
                                                            Color32::from_rgb(27, 30, 38)
                                                        },
                                                    );
                                                    ui.painter().text(
                                                        sr.center(),
                                                        egui::Align2::CENTER_CENTER,
                                                        "S",
                                                        FontId::proportional(11.0),
                                                        if is_solo { ac } else { TEXT_MUTED },
                                                    );
                                                    if sresp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                                        state.edit_solo_track = if is_solo {
                                                            None
                                                        } else {
                                                            Some(tr.track_idx)
                                                        };
                                                        edit_changed = true;
                                                    }
                                                    let mut pct = ((state
                                                        .edit_track_volumes
                                                        .get(&tr.track_idx)
                                                        .copied()
                                                        .unwrap_or(1.0)
                                                        * 100.0)
                                                        .round()
                                                        as u32)
                                                        .clamp(0, 150);
                                                    let sl = ui.add_sized(
                                                        Vec2::new(58.0, 20.0),
                                                        egui::Slider::new(&mut pct, 0..=150)
                                                            .show_value(false),
                                                    );
                                                    if sl.changed() {
                                                        state.edit_track_volumes.insert(
                                                            tr.track_idx,
                                                            pct as f32 / 100.0,
                                                        );
                                                        edit_changed = true;
                                                    }

                                                    let wf_w = ui.available_width().max(80.0);
                                                    let (wf_r, _) = ui.allocate_exact_size(
                                                        Vec2::new(wf_w, 24.0),
                                                        Sense::hover(),
                                                    );
                                                    ui.painter().rect_filled(
                                                        wf_r,
                                                        Rounding::same(6.0),
                                                        Color32::from_rgb(17, 18, 22),
                                                    );
                                                    let gap = if aud_segs.len() > 1 { 2.0_f32 } else { 0.0 };
                                                    for &(ss, se) in &aud_segs {
                                                        let x0 = wf_r.left() + ((ss / dur).clamp(0.0, 1.0)) * wf_w + gap * 0.5;
                                                        let x1 = wf_r.left() + ((se / dur).clamp(0.0, 1.0)) * wf_w - gap * 0.5;
                                                        if x1 <= x0 + 2.0 {
                                                            continue;
                                                        }
                                                        let seg_r = Rect::from_min_max(Pos2::new(x0, wf_r.top() + 1.0), Pos2::new(x1, wf_r.bottom() - 1.0));
                                                        let seg_muted = is_muted || state.edit_audio_mute_ranges.iter().any(|&(ti, ms, me)| {
                                                            ti == tr.track_idx && ss >= ms - 0.05 && se <= me + 0.05
                                                        });
                                                        let is_sel = state
                                                            .edit_selected_aud_seg
                                                            .map(|(ti, a, b)| ti == tr.track_idx && (a - ss).abs() < 0.05 && (b - se).abs() < 0.05)
                                                            .unwrap_or(false);
                                                        ui.painter().rect_filled(
                                                            seg_r,
                                                            Rounding::same(5.0),
                                                            if seg_muted { Color32::from_rgb(22, 23, 28) } else { Color32::from_rgb(25, 27, 34) },
                                                        );
                                                        let seg_w = seg_r.width();
                                                        let nb = ((seg_w / 4.5).floor() as usize).clamp(4, 128);
                                                        for bi in 0..nb {
                                                            let bx = seg_r.left() + 3.0 + ((bi as f32 + 0.5) / nb as f32) * (seg_w - 6.0).max(1.0);
                                                            let bt = ss + ((bi as f32 + 0.5) / nb as f32) * (se - ss);
                                                            let pi = (((bt / dur).clamp(0.0, 0.999)) * tr.peaks.len() as f32) as usize;
                                                            let amp = tr.peaks.get(pi).copied().unwrap_or(0.1);
                                                            let hh = (amp * 8.5).max(1.5);
                                                            let col = if seg_muted {
                                                                Color32::from_rgba_unmultiplied(255, 255, 255, 28)
                                                            } else {
                                                                Color32::from_rgba_unmultiplied(ac.r(), ac.g(), ac.b(), 185)
                                                            };
                                                            ui.painter().line_segment(
                                                                [Pos2::new(bx, seg_r.center().y - hh), Pos2::new(bx, seg_r.center().y + hh)],
                                                                Stroke::new(1.8_f32, col),
                                                            );
                                                        }
                                                        if is_sel {
                                                            ui.painter().rect_stroke(
                                                                seg_r,
                                                                Rounding::same(5.0),
                                                                Stroke::new(1.5_f32, ac),
                                                            );
                                                        }
                                                        let resp = ui.interact(seg_r, Id::new(("aud_seg", tr.track_idx, (ss * 100.0) as i32)), Sense::click());
                                                        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                                            state.edit_selected_aud_seg = if is_sel { None } else { Some((tr.track_idx, ss, se)) };
                                                            state.edit_selected_vid_seg = None;
                                                        }
                                                    }
                                                    let ph_x = wf_r.left() + (smooth_pos / dur).clamp(0.0, 1.0) * wf_w;
                                                    ui.painter().line_segment(
                                                        [Pos2::new(ph_x, wf_r.top()), Pos2::new(ph_x, wf_r.bottom())],
                                                        Stroke::new(1.4_f32, ac),
                                                    );
                                                });
                                            }
                                        }
                                    });
                                if edit_changed {
                                    if let Some(d) = &state.decoder {
                                        let track_cnt = audio_tracks.len();
                                        d.set_edit_state(
                                            state.effective_muted_tracks(track_cnt),
                                            state.edit_audio_mute_ranges.clone(),
                                            state.edit_cut_ranges.clone(),
                                        );
                                        d.set_track_volumes(
                                            state.active_stem_gains_vec(track_cnt),
                                        );
                                    }
                                }
                                }
                            }

                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;

                                let lang = state.snapshot.config.language;
                                if editor_enabled {
                                    let ed_on = state.modal_editor_open;
                                    if modal_action_pill(
                                        ui,
                                        UiIcon::Edit,
                                        rewind::i18n::tr(lang, "Edit"),
                                        if ed_on { contrasting_fg(ac) } else { TEXT_PRIMARY },
                                        if ed_on { ac } else { Color32::TRANSPARENT },
                                        Color32::TRANSPARENT,
                                        if ed_on { contrasting_fg(ac) } else { TEXT_MUTED },
                                    ) {
                                        state.modal_editor_open = !state.modal_editor_open;
                                    }
                                } else {
                                    let fav_lbl = rewind::i18n::tr(
                                        lang,
                                        if clip.favorite { "Favorited" } else { "Favorite" },
                                    );
                                    if modal_action_pill(
                                        ui,
                                        if clip.favorite {
                                            UiIcon::StarFilled
                                        } else {
                                            UiIcon::StarOutline
                                        },
                                        fav_lbl,
                                        if clip.favorite { STAR_GOLD } else { TEXT_PRIMARY },
                                        if clip.favorite {
                                            Color32::from_rgba_unmultiplied(250, 204, 21, 24)
                                        } else {
                                            Color32::TRANSPARENT
                                        },
                                        Color32::TRANSPARENT,
                                        if clip.favorite { STAR_GOLD } else { TEXT_MUTED },
                                    ) {
                                        state.dispatch_ipc(
                                            IpcRequest::ToggleFavorite { id: clip.id },
                                            now_secs,
                                        );
                                    }
                                }

                                if modal_action_pill(
                                    ui,
                                    UiIcon::Library,
                                    rewind::i18n::tr(lang, "Copy Video"),
                                    TEXT_PRIMARY,
                                    Color32::TRANSPARENT,
                                    Color32::TRANSPARENT,
                                    TEXT_MUTED,
                                ) {
                                    let track_cnt = audio_tracks.len();
                                    let custom_mix = track_cnt > 1
                                        && (!state.edit_muted_tracks.is_empty()
                                            || !state.edit_track_volumes.is_empty()
                                            || state.edit_solo_track.is_some());
                                    if custom_mix {
                                        let clip_id = clip.id;
                                        let clip_fp = clip.file_path.clone();
                                        let t_start = state.trim_start_secs;
                                        let t_end = state.trim_end_secs;
                                        let cuts = state.edit_cut_ranges.clone();
                                        let amutes = state.edit_audio_mute_ranges.clone();
                                        let mt = state.effective_muted_tracks(track_cnt);
                                        let tv = state.active_stem_gains_vec(track_cnt);
                                        state.status_banner = Some((
                                            "Preparing mixed video for clipboard...".to_owned(),
                                            now_secs,
                                        ));
                                        std::thread::spawn(move || {
                                            let temp_dir = std::env::temp_dir();
                                            let mut prior: Vec<(std::time::SystemTime, std::path::PathBuf)> =
                                                std::fs::read_dir(&temp_dir)
                                                    .ok()
                                                    .into_iter()
                                                    .flatten()
                                                    .flatten()
                                                    .filter_map(|e| {
                                                        let name = e.file_name();
                                                        let ns = name.to_string_lossy();
                                                        if ns.starts_with("rewind_copy_") && ns.ends_with(".mp4") {
                                                            let m = e
                                                                .metadata()
                                                                .and_then(|md| md.modified())
                                                                .unwrap_or(std::time::UNIX_EPOCH);
                                                            Some((m, e.path()))
                                                        } else {
                                                            None
                                                        }
                                                    })
                                                    .collect();
                                            prior.sort_by_key(|(t, _)| *t);
                                            if prior.len() > 1 {
                                                for (_, old_p) in &prior[..prior.len() - 1] {
                                                    let _ = std::fs::remove_file(old_p);
                                                }
                                            }
                                            let unix_secs = std::time::SystemTime::now()
                                                .duration_since(std::time::UNIX_EPOCH)
                                                .map(|d| d.as_secs())
                                                .unwrap_or(0);
                                            let tmp = temp_dir.join(format!(
                                                "rewind_copy_{clip_id}_{unix_secs}.mp4"
                                            ));
                                            let spec = rewind::remuxer::ClipEditSpec {
                                                start_secs: t_start,
                                                end_secs: t_end,
                                                vertical_9_16: false,
                                                cut_ranges: &cuts,
                                                muted_audio_tracks: &mt,
                                                audio_mute_ranges: &amutes,
                                                track_volumes: &tv,
                                                cancel: None,
                                            };
                                            let target = if rewind::remuxer::edit_mp4_lossless(
                                                std::path::Path::new(&clip_fp),
                                                &tmp,
                                                &spec,
                                            )
                                            .is_ok()
                                            {
                                                tmp.to_string_lossy().into_owned()
                                            } else {
                                                clip_fp
                                            };
                                            let _ = copy_file_to_clipboard(&target);
                                        });
                                    } else if copy_file_to_clipboard(&clip.file_path) {
                                        state.status_banner = Some((
                                            "Copied video file to clipboard".to_owned(),
                                            now_secs,
                                        ));
                                    } else {
                                        state.status_banner = Some((
                                            "Failed to copy video to clipboard".to_owned(),
                                            now_secs,
                                        ));
                                    }
                                }

                                let enc_busy = state.export_progress.is_some();
                                let trim = if state.trim_start_secs > 0.05
                                    || (dur - state.trim_end_secs) > 0.05
                                {
                                    Some((state.trim_start_secs, state.trim_end_secs))
                                } else {
                                    None
                                };
                                export_split_pill(
                                    ui,
                                    state,
                                    &clip,
                                    trim,
                                    !enc_busy,
                                    now_secs,
                                );

                                let is_trimmed = state.trim_start_secs > 0.05
                                    || (dur - state.trim_end_secs) > 0.05;
                                let has_edits = is_trimmed
                                    || !state.edit_muted_tracks.is_empty()
                                    || !state.edit_track_volumes.is_empty()
                                    || state.edit_solo_track.is_some()
                                    || !state.edit_cut_ranges.is_empty()
                                    || !state.edit_audio_mute_ranges.is_empty();
                                let save_vis = ui.ctx().animate_bool_with_time(
                                    Id::new(("save_trim_vis", clip.id)),
                                    has_edits,
                                    0.18,
                                );
                                if save_vis > 0.02 {
                                    let save_fg = Color32::from_rgb(14, 18, 26);
                                    let can_save = save_vis > 0.5;
                                    let mut clicked_copy = false;
                                    let mut clicked_overwrite = false;
                                    ui.scope(|ui| {
                                        ui.multiply_opacity(save_vis);
                                        let copy_lbl = if editor_enabled {
                                            tr_ui("Save as Copy")
                                        } else {
                                            tr_ui("Save Trim")
                                        };
                                        let pill_w = if editor_enabled { Some(156.0) } else { Some(132.0) };
                                        clicked_copy = modal_action_pill_sized(
                                            ui,
                                            UiIcon::Library,
                                            copy_lbl,
                                            save_fg,
                                            Color32::WHITE,
                                            Color32::TRANSPARENT,
                                            save_fg,
                                            can_save,
                                            None,
                                            pill_w,
                                        );
                                        clicked_overwrite = modal_action_pill_sized(
                                            ui,
                                            UiIcon::Check,
                                            tr_ui("Save & Replace"),
                                            save_fg,
                                            Color32::WHITE,
                                            Color32::TRANSPARENT,
                                            save_fg,
                                            can_save,
                                            None,
                                            pill_w,
                                        );
                                    });
                                    if clicked_copy {
                                        let cid = clip.id;
                                        let s = state.trim_start_secs;
                                        let e = state.trim_end_secs;
                                        let track_cnt = audio_tracks.len();
                                        let mt = state.effective_muted_tracks(track_cnt);
                                        let tv = state.active_stem_gains_vec(track_cnt);
                                        let cr = state.edit_cut_ranges.clone();
                                        let amr = state.edit_audio_mute_ranges.clone();
                                        state.dispatch_ipc(
                                            IpcRequest::TrimClip {
                                                id: cid,
                                                start_secs: s,
                                                end_secs: e,
                                                vertical_9_16: false,
                                                overwrite: false,
                                                muted_audio_tracks: mt,
                                                cut_ranges: cr,
                                                audio_mute_ranges: amr,
                                                track_volumes: tv,
                                            },
                                            now_secs,
                                        );
                                        if editor_enabled {
                                            state.close_clip_modal();
                                        }
                                    } else if clicked_overwrite {
                                        state.trim_replace_confirm = Some(clip.id);
                                    }
                                }

                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let del_col = Color32::from_rgb(244, 63, 94);
                                    if modal_action_pill(
                                        ui,
                                        UiIcon::Trash,
                                        rewind::i18n::tr(lang, "Delete"),
                                        del_col,
                                        Color32::TRANSPARENT,
                                        Color32::TRANSPARENT,
                                        del_col,
                                    ) {
                                        deleted_in_modal = true;
                                    }
                                });
                            });
                        });
                    });
                });
            });

            let can_backdrop_close = (now_secs - state.modal_opened_at) > 0.20
                && !state.edit_discard_prompt_open;
            let clicked_outside = can_backdrop_close
                && ctx.input(|i| {
                    i.pointer.primary_clicked()
                        && i.pointer
                            .interact_pos()
                            .map(|p| {
                                !modal_rect.contains(p)
                                    && !prev_rect.contains(p)
                                    && !next_rect.contains(p)
                            })
                            .unwrap_or(false)
                });
            if clicked_outside {
                should_close = true;
            }
        });

    if deleted_in_modal {
        delete_clip_from_modal(ctx, state, clip.id, next_clip_id, prev_clip_id, now_secs);
        return;
    }
    if should_close {
        if has_unsaved_edits {
            state.edit_discard_prompt_open = true;
        } else {
            state.close_clip_modal();
            return;
        }
    }

    if state.trim_replace_confirm == Some(clip.id) {
        egui::Area::new(Id::new("clip_trim_replace_confirm_popup"))
            .order(Order::Tooltip)
            .fixed_pos(screen.left_top())
            .show(ctx, |ui| {
                ui.set_min_size(screen.size());
                ui.set_max_size(screen.size());
                let _ = ui.interact(screen, Id::new("trim_replace_backdrop"), Sense::click());
                ui.painter().rect_filled(
                    screen,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(6, 8, 13, 170),
                );
                let pop_sz = Vec2::new(340.0, 132.0);
                let pop_rect = Rect::from_center_size(screen.center(), pop_sz);
                ui.painter().rect_filled(pop_rect, Rounding::same(10.0), Color32::from_rgb(20, 22, 28));
                ui.painter().rect_stroke(
                    pop_rect,
                    Rounding::same(10.0),
                    Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 28)),
                );
                ui.allocate_new_ui(
                    egui::UiBuilder::new().max_rect(pop_rect.shrink2(Vec2::new(18.0, 16.0))),
                    |ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 8.0;
                            ui.label(
                                RichText::new(tr_ui("Save & Replace"))
                                    .size(15.0)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            ui.label(
                                RichText::new(tr_ui(
                                    "Replace the original clip? This cannot be undone.",
                                ))
                                .size(12.0)
                                .color(TEXT_MUTED),
                            );
                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                if modal_action_pill(
                                    ui,
                                    UiIcon::Close,
                                    tr_ui("Cancel"),
                                    TEXT_PRIMARY,
                                    Color32::from_rgb(32, 35, 44),
                                    Color32::TRANSPARENT,
                                    TEXT_MUTED,
                                ) {
                                    state.trim_replace_confirm = None;
                                }
                                if modal_action_pill_sized(
                                    ui,
                                    UiIcon::Check,
                                    tr_ui("Save & Replace"),
                                    contrasting_fg(ac),
                                    ac,
                                    Color32::TRANSPARENT,
                                    contrasting_fg(ac),
                                    true,
                                    None,
                                    Some(148.0),
                                ) {
                                    let cid = clip.id;
                                    let s = state.trim_start_secs;
                                    let e = state.trim_end_secs;
                                    let track_cnt = audio_tracks.len();
                                    let mt = state.effective_muted_tracks(track_cnt);
                                    let tv = state.active_stem_gains_vec(track_cnt);
                                    let cr = state.edit_cut_ranges.clone();
                                    let amr = state.edit_audio_mute_ranges.clone();
                                    if let Some(old) = state.decoder.take() {
                                        drop(old);
                                    }
                                    state.player_texture = None;
                                    state.invalidate_thumb_cache(&clip.thumb_path);
                                    state.trim_replace_confirm = None;
                                    state.dispatch_ipc(
                                        IpcRequest::TrimClip {
                                            id: cid,
                                            start_secs: s,
                                            end_secs: e,
                                            vertical_9_16: false,
                                            overwrite: true,
                                            muted_audio_tracks: mt,
                                            cut_ranges: cr,
                                            audio_mute_ranges: amr,
                                            track_volumes: tv,
                                        },
                                        now_secs,
                                    );
                                    state.close_clip_modal();
                                }
                            });
                        });
                    },
                );
            });
    }

    if state.edit_discard_prompt_open {
        egui::Area::new(Id::new("clip_edit_discard_popup"))
            .order(Order::Tooltip)
            .fixed_pos(screen.left_top())
            .show(ctx, |ui| {
                ui.set_min_size(screen.size());
                ui.set_max_size(screen.size());
                let _ = ui.interact(screen, Id::new("edit_discard_backdrop"), Sense::click());
                ui.painter().rect_filled(
                    screen,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(6, 8, 13, 170),
                );
                let pop_sz = Vec2::new(340.0, 132.0);
                let pop_rect = Rect::from_center_size(screen.center(), pop_sz);
                ui.painter().rect_filled(pop_rect, Rounding::same(10.0), Color32::from_rgb(20, 22, 28));
                ui.painter().rect_stroke(
                    pop_rect,
                    Rounding::same(10.0),
                    Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 28)),
                );
                ui.allocate_new_ui(
                    egui::UiBuilder::new().max_rect(pop_rect.shrink2(Vec2::new(18.0, 16.0))),
                    |ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 8.0;
                            ui.label(
                                RichText::new(tr_ui("Unsaved edits"))
                                    .size(15.0)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            ui.label(
                                RichText::new(tr_ui(
                                    "You have unsaved changes to this clip. Continue editing or exit?",
                                ))
                                .size(12.0)
                                .color(TEXT_MUTED),
                            );
                            ui.add_space(4.0);
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                if modal_action_pill(
                                    ui,
                                    UiIcon::Edit,
                                    "Continue Editing",
                                    contrasting_fg(ac),
                                    ac,
                                    Color32::TRANSPARENT,
                                    contrasting_fg(ac),
                                ) {
                                    state.edit_discard_prompt_open = false;
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let ex_col = Color32::from_rgb(244, 63, 94);
                                    if modal_action_pill(
                                        ui,
                                        UiIcon::Close,
                                        "Exit",
                                        ex_col,
                                        Color32::from_rgba_unmultiplied(244, 63, 94, 24),
                                        Color32::TRANSPARENT,
                                        ex_col,
                                    ) {
                                        state.edit_discard_prompt_open = false;
                                        state.close_clip_modal();
                                    }
                                });
                            });
                        });
                    },
                );
            });
    }
}

fn render_daemon_connecting_overlay(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    now_secs: f64,
) {
    let connecting = !state.snapshot_loaded || state.restarting_from_pid.is_some();
    if connecting {
        state.daemon_connecting_since.get_or_insert(now_secs);
    } else {
        state.daemon_connecting_since = None;
    }
    let waited = if connecting {
        now_secs - state.daemon_connecting_since.unwrap_or(now_secs)
    } else {
        0.0
    };
    let fade = ctx.animate_bool_with_time(
        Id::new("daemon_connecting_visible"),
        connecting,
        0.18,
    );
    if fade <= 0.001 {
        return;
    }

    let sub_text = if waited < 15.0 {
        tr_ui("Starting the capture engine…")
    } else if waited < 30.0 {
        tr_ui("Still waiting for rewind-daemon…")
    } else {
        tr_ui("Still waiting for rewind-daemon — it may need a restart")
    };
    let sweep = if waited < 15.0 { 0.9 } else { 0.55 };

    let ac = ThemeAccent::from_config(&state.snapshot.config).color();
    let screen = ctx.screen_rect();
    let box_rect = Rect::from_center_size(screen.center(), Vec2::new(260.0, 136.0));

    egui::Area::new(Id::new("daemon_connecting_overlay"))
        .order(Order::Foreground)
        .fixed_pos(screen.left_top())
        .show(ctx, |ui| {
            ui.set_min_size(screen.size());
            ui.set_max_size(screen.size());
            ui.set_opacity(fade);
            let _ = ui.interact(
                screen,
                Id::new("daemon_connecting_backdrop"),
                Sense::click_and_drag(),
            );
            ui.painter().rect_filled(
                screen,
                Rounding::ZERO,
                Color32::from_rgba_unmultiplied(6, 8, 13, (170.0 * fade) as u8),
            );

            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(box_rect), |ui| {
                ui.vertical_centered(|ui| {
                    if let Some(tex) = &state.app_icon_texture {
                        let (ic_r, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
                        ui.painter().image(
                            tex.id(),
                            ic_r,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::from_rgba_unmultiplied(255, 255, 255, (150.0 * fade) as u8),
                        );
                        ui.add_space(12.0);
                    }
                    ui.label(
                        RichText::new(tr_ui("Connecting to daemon"))
                            .size(15.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(4.0);
                    let (sub_rect, _) =
                        ui.allocate_exact_size(Vec2::new(260.0, 32.0), Sense::hover());
                    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(sub_rect), |ui| {
                        ui.vertical_centered(|ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(sub_text).size(12.0).color(TEXT_MUTED),
                                )
                                .wrap(),
                            );
                        });
                    });
                    ui.add_space(14.0);

                    let (track, _) =
                        ui.allocate_exact_size(Vec2::new(220.0, 4.0), Sense::hover());
                    ui.painter().rect_filled(
                        track,
                        Rounding::same(2.0),
                        Color32::from_rgba_unmultiplied(255, 255, 255, (20.0 * fade) as u8),
                    );
                    let phase = ((now_secs as f32) * sweep).rem_euclid(1.0);
                    let e = phase * phase * (3.0 - 2.0 * phase);
                    let band_w = track.width() * 0.35;
                    let band_x = track.left() + (-0.35 + 1.35 * e) * track.width();
                    let band = Rect::from_min_size(
                        Pos2::new(band_x, track.top()),
                        Vec2::new(band_w, track.height()),
                    );
                    let clipped = ui.painter().with_clip_rect(track);
                    clipped.rect_filled(
                        band,
                        Rounding::same(2.0),
                        Color32::from_rgba_unmultiplied(
                            ac.r(),
                            ac.g(),
                            ac.b(),
                            (200.0 * fade) as u8,
                        ),
                    );
                });
            });
        });

    if fade > 0.01 || connecting {
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
    }
}

fn render_mandatory_update_modal(ctx: &egui::Context, state: &mut RewindUiState) {
    let (info, is_downloading, err_msg) = match &state.update_status {
        UpdateStatus::Available(info) => (info.clone(), false, None),
        UpdateStatus::Downloading(info) => (info.clone(), true, None),
        UpdateStatus::Error(info, err) => (info.clone(), false, Some(err.clone())),
        _ => return,
    };

    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let ac = accent.color();
    let screen = ctx.screen_rect();
    let modal_w = 480.0_f32.min(screen.width() - 48.0);
    let modal_h = 316.0_f32;
    let modal_rect = Rect::from_center_size(screen.center(), Vec2::new(modal_w, modal_h));

    egui::Area::new(Id::new("mandatory_update_overlay"))
        .order(Order::Foreground)
        .fixed_pos(screen.left_top())
        .show(ctx, |ui| {
            ui.set_min_size(screen.size());
            ui.set_max_size(screen.size());
            let _ = ui.interact(screen, Id::new("mandatory_update_backdrop"), Sense::click());
            ui.painter().rect_filled(
                screen,
                Rounding::ZERO,
                Color32::from_rgba_unmultiplied(6, 8, 13, 210),
            );

            ui.painter().rect_filled(
                modal_rect,
                Rounding::same(14.0),
                Color32::from_rgba_unmultiplied(15, 19, 27, 250),
            );
            ui.painter().rect_stroke(
                modal_rect,
                Rounding::same(14.0),
                Stroke::new(1.2_f32, ac),
            );

            ui.allocate_new_ui(
                egui::UiBuilder::new().max_rect(modal_rect.shrink2(Vec2::new(24.0, 22.0))),
                |ui| {
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            let (ic_r, _) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
                            if let Some(tex) = &state.app_icon_texture {
                                ui.painter().image(
                                    tex.id(),
                                    ic_r,
                                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                            }
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(format!("Update Required  •  {}", info.tag_name))
                                    .size(17.0)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                        });
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(format!(
                                "A newer Rewind release ({}) is available on GitHub (installed: v{CURRENT_VERSION}). Update to continue.",
                                info.tag_name
                            ))
                            .size(13.0)
                            .color(TEXT_MUTED),
                        );
                        ui.add_space(12.0);

                        egui::Frame::none()
                            .fill(Color32::from_rgba_unmultiplied(22, 28, 39, 220))
                            .stroke(Stroke::new(1.0_f32, border_col()))
                            .rounding(Rounding::same(8.0))
                            .inner_margin(Margin::symmetric(12.0, 10.0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.set_min_height(74.0);
                                let preview = if info.notes.trim().is_empty() {
                                    "Includes latest capture, audio/video sync, and stability fixes."
                                } else {
                                    info.notes.trim()
                                };
                                ui.label(
                                    RichText::new(truncate_text(preview, 220))
                                        .size(12.0)
                                        .color(TEXT_PRIMARY),
                                );
                            });

                        if let Some(err) = err_msg {
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(err)
                                    .size(12.0)
                                    .color(Color32::from_rgb(244, 63, 94)),
                            );
                        }

                        ui.add_space(10.0);

                        ui.label(
                            RichText::new(tr_ui(
                                "Binaries are unsigned and updates are verified by SHA-256 digest only.",
                            ))
                            .size(11.0)
                            .color(TEXT_DIM),
                        );

                        ui.add_space(12.0);

                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            let upd_lbl = if is_downloading {
                                "Downloading Installer..."
                            } else {
                                "Update Now"
                            };
                            let save_fg = contrasting_fg(ac);
                            if modal_action_pill(
                                ui,
                                UiIcon::Check,
                                upd_lbl,
                                save_fg,
                                ac,
                                ac,
                                save_fg,
                            ) && !is_downloading
                            {
                                state.start_update_install(info.clone());
                            }

                            if modal_action_pill(
                                ui,
                                UiIcon::Link,
                                "Open Releases Page",
                                TEXT_PRIMARY,
                                pill_bg(),
                                border_col(),
                                TEXT_MUTED,
                            ) {
                                open_url(&info.html_url);
                            }
                        });
                    });
                },
            );
        });
}

fn export_cap_chip(ui: &mut Ui, label: &str, selected: bool, accent: ThemeAccent) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(52.0, 22.0), Sense::click());
    let bg = if selected {
        accent.color()
    } else if resp.hovered() {
        card_hover()
    } else {
        pill_bg()
    };
    let fg = if selected {
        contrasting_fg(accent.color())
    } else {
        TEXT_MUTED
    };
    ui.painter().rect_filled(rect, Rounding::same(6.0), bg);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        FontId::proportional(11.0),
        fg,
    );
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// Split pill: the label runs the last-used preset, the chevron opens an
/// upward popover with every built-in preset and a live output preview.
fn export_split_pill(
    ui: &mut Ui,
    state: &mut RewindUiState,
    clip: &ClipRecord,
    trim_range: Option<(f32, f32)>,
    enabled: bool,
    now_secs: f64,
) {
    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let ac = accent.color();
    let custom_cap_mb = state.snapshot.config.custom_export_cap_mb;
    let last_preset = state.last_export_preset();
    let label = if enabled {
        tr_ui(&last_preset.short_label(custom_cap_mb)).to_owned()
    } else {
        tr_ui("Encoding...").to_owned()
    };
    let fg = if enabled { TEXT_PRIMARY } else { contrasting_fg(ac) };
    let fill = if enabled { Color32::TRANSPARENT } else { ac };
    let icon_col = if enabled { ac } else { contrasting_fg(ac) };
    let text_w = ui
        .painter()
        .layout_no_wrap(label.clone(), FontId::proportional(12.0), fg)
        .size()
        .x;
    let main_w = (13.0 + 7.0 + text_w + 22.0).max(96.0);
    let arrow_w = 24.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(main_w + arrow_w, 34.0), Sense::hover());
    let arrow_rect = Rect::from_min_max(
        Pos2::new(rect.right() - arrow_w, rect.top()),
        rect.max,
    );
    let main_rect = Rect::from_min_max(rect.min, Pos2::new(arrow_rect.left(), rect.bottom()));
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let main_resp = ui.interact(main_rect, Id::new(("export_pill_main", clip.id)), sense);
    let arrow_resp = ui.interact(arrow_rect, Id::new(("export_pill_arrow", clip.id)), sense);

    let main_fill = if enabled && main_resp.hovered() {
        Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), 18)
    } else {
        fill
    };
    let arrow_fill = if enabled && arrow_resp.hovered() {
        Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), 18)
    } else {
        fill
    };
    ui.painter().rect_filled(
        main_rect,
        Rounding {
            nw: 8.0,
            sw: 8.0,
            ne: 0.0,
            se: 0.0,
        },
        main_fill,
    );
    ui.painter().rect_filled(
        arrow_rect,
        Rounding {
            nw: 0.0,
            sw: 0.0,
            ne: 8.0,
            se: 8.0,
        },
        arrow_fill,
    );
    ui.painter().line_segment(
        [
            Pos2::new(arrow_rect.left(), arrow_rect.top() + 7.0),
            Pos2::new(arrow_rect.left(), arrow_rect.bottom() - 7.0),
        ],
        Stroke::new(1.0_f32, border_col()),
    );
    let ic_rect = Rect::from_center_size(
        Pos2::new(main_rect.left() + 16.5, rect.center().y),
        Vec2::splat(13.0),
    );
    paint_icon(ui.painter(), ic_rect, UiIcon::Codec, icon_col);
    ui.painter().text(
        Pos2::new(ic_rect.right() + 7.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        &label,
        FontId::proportional(12.0),
        fg,
    );
    paint_icon(
        ui.painter(),
        Rect::from_center_size(arrow_rect.center(), Vec2::splat(12.0)),
        UiIcon::ChevronDown,
        if enabled { TEXT_MUTED } else { contrasting_fg(ac) },
    );

    let seg_dur = trim_range
        .map(|(s, e)| (e - s).max(0.0))
        .unwrap_or(clip.duration_secs);
    if let Some(tip) = export_long_clip_warning(clip, seg_dur, last_preset) {
        main_resp.clone().on_hover_text(tip);
    } else {
        main_resp.clone().on_hover_text(tr_ui("Runs the last used export preset"));
    }

    if main_resp.clicked() {
        state.start_last_export(clip, trim_range, now_secs);
        return;
    }
    if arrow_resp.clicked() {
        state.export_preset_menu_clip = if state.export_preset_menu_clip == Some(clip.id) {
            None
        } else {
            Some(clip.id)
        };
    }
    if state.export_preset_menu_clip != Some(clip.id) {
        return;
    }

    let mut chosen: Option<rewind::transcoder::ExportPreset> = None;
    let mut new_cap: Option<u32> = None;
    let is_mp4 = clip.file_path.to_ascii_lowercase().ends_with(".mp4");
    let area = egui::Area::new(Id::new(("export_preset_menu", clip.id)))
        .order(Order::Tooltip)
        .pivot(egui::Align2::LEFT_BOTTOM)
        .fixed_pos(rect.left_top() - Vec2::new(0.0, 6.0))
        .constrain(true)
        .show(ui.ctx(), |ui| {
            egui::Frame::none()
                .fill(popover_bg())
                .stroke(Stroke::new(
                    1.0_f32,
                    Color32::from_rgba_unmultiplied(255, 255, 255, 24),
                ))
                .rounding(Rounding::same(10.0))
                .inner_margin(Margin::same(10.0))
                .shadow(Shadow {
                    offset: Vec2::new(0.0, 12.0),
                    blur: 30.0,
                    spread: 2.0,
                    color: Color32::from_rgba_unmultiplied(0, 0, 0, 150),
                })
                .show(ui, |ui| {
                    ui.set_min_width(312.0);
                    popover_section_title(ui, "Export preset");
                    for kind in rewind::transcoder::ExportPresetKind::ALL {
                        let preset =
                            rewind::transcoder::preset_for_kind(kind, custom_cap_mb);
                        let mut preview = export_preview_text(preset, clip, seg_dur);
                        let row_enabled = kind
                            != rewind::transcoder::ExportPresetKind::OriginalQuality
                            || is_mp4;
                        if kind == rewind::transcoder::ExportPresetKind::OriginalQuality
                            && !is_mp4
                        {
                            preview = tr_ui("MP4 clips only").to_owned();
                        }
                        if popover_check_item_enabled(
                            ui,
                            kind.label(),
                            Some(&preview),
                            last_preset.kind == kind,
                            accent,
                            row_enabled,
                        ) {
                            chosen = Some(preset);
                        }
                        if kind == rewind::transcoder::ExportPresetKind::CustomSizeCap {
                            ui.horizontal(|ui| {
                                ui.add_space(10.0);
                                ui.spacing_mut().item_spacing.x = 6.0;
                                for mb in [10_u32, 25, 50, 100] {
                                    if export_cap_chip(
                                        ui,
                                        &format!("{mb} MB"),
                                        mb == custom_cap_mb,
                                        accent,
                                    ) {
                                        new_cap = Some(mb);
                                    }
                                }
                            });
                            ui.add_space(4.0);
                        }
                    }
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(tr_ui("Exports are saved to %APPDATA%\\Rewind\\exports and copied to the clipboard."))
                            .size(10.0)
                            .color(TEXT_DIM),
                    );
                });
        });
    let pop_rect = area.response.rect;
    if ui.ctx().input(|i| i.pointer.any_click()) {
        if let Some(pos) = ui.ctx().pointer_interact_pos() {
            if !pop_rect.contains(pos) && !rect.contains(pos) {
                state.export_preset_menu_clip = None;
            }
        }
    }
    if let Some(cap) = new_cap {
        // Chips only change the cap; the Custom row starts the export.
        state.snapshot.config.custom_export_cap_mb = cap;
        state.push_config_update(now_secs);
    }
    if let Some(preset) = chosen {
        state.export_preset_menu_clip = None;
        if preset.kind == rewind::transcoder::ExportPresetKind::Discord {
            state.start_discord_encode(clip, trim_range, now_secs);
        } else {
            state.start_export(clip, preset, trim_range, now_secs);
        }
    }
}

fn modal_action_pill(
    ui: &mut Ui,
    icon: UiIcon,
    label: &str,
    fg: Color32,
    fill: Color32,
    stroke: Color32,
    icon_col: Color32,
) -> bool {
    modal_action_pill_ex(ui, icon, label, fg, fill, stroke, icon_col, true, None)
}

#[allow(clippy::too_many_arguments)]
fn modal_action_pill_ex(
    ui: &mut Ui,
    icon: UiIcon,
    label: &str,
    fg: Color32,
    fill: Color32,
    stroke: Color32,
    icon_col: Color32,
    enabled: bool,
    tooltip: Option<&str>,
) -> bool {
    modal_action_pill_sized(
        ui,
        icon,
        label,
        fg,
        fill,
        stroke,
        icon_col,
        enabled,
        tooltip,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn modal_action_pill_sized(
    ui: &mut Ui,
    icon: UiIcon,
    label: &str,
    fg: Color32,
    fill: Color32,
    stroke: Color32,
    icon_col: Color32,
    enabled: bool,
    tooltip: Option<&str>,
    fixed_w: Option<f32>,
) -> bool {
    let label = tr_ui(label);
    let tooltip = tooltip.map(tr_ui);
    let w = fixed_w.unwrap_or_else(|| (label.chars().count() as f32 * 6.8 + 42.0).max(86.0));
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 34.0), sense);
    let draw_fill = if enabled && resp.hovered() {
        if fill == Color32::TRANSPARENT {
            Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), 20)
        } else if fill == pill_bg() {
            card_hover()
        } else {
            fill
        }
    } else {
        fill
    };
    let text_w = ui.painter().layout_no_wrap(label.to_owned(), FontId::proportional(12.0), fg).size().x;
    let content_left = if fixed_w.is_some() {
        rect.center().x - (13.0 + 7.0 + text_w) * 0.5
    } else {
        rect.left() + 10.5
    };
    let ic_rect = Rect::from_center_size(
        Pos2::new(content_left + 6.5, rect.center().y),
        Vec2::splat(13.0),
    );
    let draw_pill = |painter: &egui::Painter, p_fill: Color32, p_stroke: Color32, p_fg: Color32, p_ic: Color32| {
        let p_rect = if p_fill == Color32::WHITE && fixed_w.is_none() {
            rect.shrink2(Vec2::new(0.0, 1.5))
        } else {
            rect
        };
        painter.rect_filled(p_rect, Rounding::same(8.0), p_fill);
        if p_stroke.a() > 0 {
            painter.rect_stroke(p_rect, Rounding::same(8.0), Stroke::new(1.0_f32, p_stroke));
        }
        paint_icon(painter, ic_rect, icon, p_ic);
        painter.text(
            Pos2::new(ic_rect.right() + 7.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            FontId::proportional(12.0),
            p_fg,
        );
    };
    if let Some((origin, radius, old_ac, new_ac)) = THEME_SWEEP.with(|c| c.get()) {
        let (p_old_fill, p_new_fill, p_old_st, p_new_st, p_old_fg, p_new_fg) = if fill == new_ac {
            let old_fg = contrasting_fg(old_ac);
            let new_fg = contrasting_fg(new_ac);
            (old_ac, new_ac, old_ac, new_ac, old_fg, new_fg)
        } else if fill == pill_bg() {
            (
                draw_fill,
                if enabled && resp.hovered() { ui_pal_new().card_hover } else { ui_pal_new().pill_bg },
                stroke,
                if stroke.a() > 0 { ui_pal_new().border } else { stroke },
                fg,
                fg,
            )
        } else {
            (draw_fill, draw_fill, stroke, stroke, fg, fg)
        };
        if p_old_fill != p_new_fill {
            let p_old_ic = if fill == new_ac { p_old_fg } else { icon_col };
            let p_new_ic = if fill == new_ac { p_new_fg } else { icon_col };
            let p = ui.painter().with_clip_rect(rect);
            for s in build_swept_panel_shapes(rect, p_old_fill, p_new_fill, 8.0) {
                p.add(s);
            }
            if p_old_st.a() > 0 || p_new_st.a() > 0 {
                let st_col = if p_old_st == p_new_st {
                    p_old_st
                } else {
                    let dist = rect.center().distance(origin);
                    let blend = ((radius - dist) * 0.5).clamp(0.0, 1.0);
                    lerp_color(p_old_st, p_new_st, blend)
                };
                if st_col.a() > 0 {
                    ui.painter().rect_stroke(rect, Rounding::same(8.0), Stroke::new(1.0_f32, st_col));
                }
            }
            let ic_col = if p_old_ic == p_new_ic {
                p_old_ic
            } else {
                let dist = ic_rect.center().distance(origin);
                let blend = ((radius - dist) * 0.5).clamp(0.0, 1.0);
                lerp_color(p_old_ic, p_new_ic, blend)
            };
            let fg_col = if p_old_fg == p_new_fg {
                p_old_fg
            } else {
                let dist = rect.center().distance(origin);
                let blend = ((radius - dist) * 0.5).clamp(0.0, 1.0);
                lerp_color(p_old_fg, p_new_fg, blend)
            };
            paint_icon(ui.painter(), ic_rect, icon, ic_col);
            ui.painter().text(
                Pos2::new(ic_rect.right() + 7.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                label,
                FontId::proportional(12.0),
                fg_col,
            );
        } else {
            draw_pill(ui.painter(), draw_fill, stroke, fg, icon_col);
        }
    } else {
        draw_pill(ui.painter(), draw_fill, stroke, fg, icon_col);
    }
    let resp = if let Some(tip) = tooltip {
        resp.on_hover_text(tip)
    } else {
        resp
    };
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
    } else {
        false
    }
}

fn delete_clip_from_modal(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    clip_id: i64,
    next_clip_id: Option<i64>,
    prev_clip_id: Option<i64>,
    now_secs: f64,
) {
    state.dispatch_ipc(IpcRequest::DeleteClip { id: clip_id }, now_secs);
    let target_id = next_clip_id.or(prev_clip_id);
    if let Some(target) = target_id
        .and_then(|tid| state.snapshot.clips.iter().find(|c| c.id == tid).cloned())
    {
        let keep_fs = state.modal_fullscreen;
        state.open_clip_modal_with_ctx(ctx, &target, now_secs);
        state.modal_fullscreen = keep_fs;
    } else {
        state.close_clip_modal();
    }
}

fn try_nav_clip_id(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    target_id: i64,
    now_secs: f64,
    has_unsaved_edits: bool,
) -> bool {
    if state.edit_discard_prompt_open || state.trim_replace_confirm.is_some() {
        return false;
    }
    if has_unsaved_edits {
        state.edit_discard_prompt_open = true;
        return false;
    }
    let Some(target) = state
        .snapshot
        .clips
        .iter()
        .find(|c| c.id == target_id)
        .cloned()
    else {
        return false;
    };
    let keep_fs = state.modal_fullscreen;
    state.open_clip_modal_with_ctx(ctx, &target, now_secs);
    state.modal_fullscreen = keep_fs;
    true
}

#[allow(clippy::too_many_arguments)]
fn nav_chevron_button_at(
    ui: &mut Ui,
    id: &str,
    rect: Rect,
    is_next: bool,
    tip: &str,
    enabled: bool,
    alpha: f32,
    screen: Rect,
) -> bool {
    let resp = ui.interact(
        rect,
        Id::new(id),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    let hov = ui.ctx().animate_bool_with_time(
        Id::new((id, "hov")),
        enabled && resp.hovered(),
        0.12,
    );
    let ease = 1.0 - (1.0 - hov) * (1.0 - hov);
    let glyph_alpha = if enabled {
        (0.80 + 0.20 * ease) * alpha
    } else {
        0.30 * alpha
    };
    let col = Color32::from_rgba_unmultiplied(
        242,
        242,
        244,
        (glyph_alpha * 255.0).clamp(0.0, 255.0) as u8,
    );
    let c = rect.center();
    let pts = if is_next {
        vec![
            Pos2::new(c.x - 6.0, c.y - 11.0),
            Pos2::new(c.x + 6.0, c.y),
            Pos2::new(c.x - 6.0, c.y + 11.0),
        ]
    } else {
        vec![
            Pos2::new(c.x + 6.0, c.y - 11.0),
            Pos2::new(c.x - 6.0, c.y),
            Pos2::new(c.x + 6.0, c.y + 11.0),
        ]
    };
    ui.painter()
        .add(egui::Shape::line(pts, Stroke::new(2.0_f32, col)));
    if enabled && resp.hovered() && alpha > 0.05 {
        let layer = ui
            .ctx()
            .layer_painter(egui::LayerId::new(Order::Tooltip, Id::new("nav_arrow_tip")));
        let galley = ui.fonts(|f| {
            f.layout_no_wrap(
                tip.to_owned(),
                egui::FontId::proportional(12.5),
                Color32::WHITE,
            )
        });
        let tip_w = galley.size().x + 24.0;
        let tip_h = galley.size().y + 12.0;
        let tip_bottom = c.y - 11.0 - 12.0;
        let max_tip_left = (screen.right() - 8.0 - tip_w).max(screen.left() + 8.0);
        let tip_left = if is_next {
            (screen.right() - 8.0 - tip_w).clamp(screen.left() + 8.0, max_tip_left)
        } else {
            (screen.left() + 8.0).clamp(screen.left() + 8.0, max_tip_left)
        };
        let tip_top = (tip_bottom - tip_h).max(screen.top() + 8.0);
        let tip_rect = Rect::from_min_size(Pos2::new(tip_left, tip_top), Vec2::new(tip_w, tip_h));
        layer.rect_filled(
            tip_rect,
            Rounding::same(8.0),
            Color32::from_rgba_unmultiplied(14, 26, 33, (235.0 * alpha).clamp(0.0, 255.0) as u8),
        );
        layer.galley(
            Pos2::new(tip_rect.left() + 12.0, tip_rect.top() + 6.0),
            galley,
            Color32::from_rgba_unmultiplied(255, 255, 255, (255.0 * alpha).clamp(0.0, 255.0) as u8),
        );
    }
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
    } else {
        false
    }
}

fn render_undo_or_status_toast(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    now_secs: f64,
    modal_blocking: bool,
) {
    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let undo_id = state.snapshot.pending_undo_clip_id;
    let bulk_bar_active = state.should_show_bulk_action_bar(modal_blocking);
    let active_y_target = if bulk_bar_active { -74.0_f32 } else { -22.0_f32 };
    let enc_pct = state
        .export_progress
        .as_ref()
        .map(|p| p.load(std::sync::atomic::Ordering::Acquire).min(100));

    let (msg_opt, banner_age) = if let Some(pct) = enc_pct {
        ctx.request_repaint_after(std::time::Duration::from_millis(80));
        let label = state
            .export_active_kind
            .map(|k| tr_ui(k.label()))
            .unwrap_or("clip");
        (Some(format!("Exporting {label}... {pct}%")), None)
    } else if let Some((msg, t)) = &state.status_banner {
        let age = (now_secs - *t).max(0.0) as f32;
        (Some(msg.clone()), Some(age))
    } else if undo_id.is_some() {
        (Some(tr_ui("Clip moved to trash").to_owned()), None)
    } else {
        (None, None)
    };

    let spring_id = Id::new("status_toast_spring");
    let Some(msg) = msg_opt else {
        ctx.data_mut(|d| d.insert_temp(spring_id, (48.0_f32, 0.0_f32)));
        return;
    };

    let (y_offset, alpha) = if let Some(age) = banner_age {
        let exit_start = 3.5_f32;
        let exiting = undo_id.is_none() && age >= exit_start;
        let y_target = if exiting { 52.0_f32 } else { active_y_target };
        let (stiffness, damping) = if exiting {
            (240.0_f32, 28.0_f32)
        } else {
            (320.0_f32, 22.0_f32)
        };
        let dt = ctx.input(|i| i.stable_dt).clamp(0.001, 0.033);
        let (mut y_pos, mut y_vel) =
            ctx.data_mut(|d| d.get_temp::<(f32, f32)>(spring_id).unwrap_or((48.0, 0.0)));
        let accel = stiffness * (y_target - y_pos) - damping * y_vel;
        y_vel += accel * dt;
        y_pos += y_vel * dt;
        if exiting && y_pos >= 44.0 {
            state.status_banner = None;
            ctx.data_mut(|d| d.insert_temp(spring_id, (48.0_f32, 0.0_f32)));
            return;
        }
        ctx.data_mut(|d| d.insert_temp(spring_id, (y_pos, y_vel)));
        let settled = !exiting && (y_pos - y_target).abs() < 0.15 && y_vel.abs() < 1.0;
        if settled {
            if undo_id.is_none() {
                ctx.request_repaint_after(std::time::Duration::from_secs_f32(
                    (exit_start - age).max(0.008),
                ));
            }
        } else {
            ctx.request_repaint();
        }
        (y_pos, 1.0_f32)
    } else {
        let toast_t = anim_open_progress(
            ctx,
            Id::new("status_toast_anim"),
            if enc_pct.is_some() { 1 } else { 2 },
            now_secs,
            0.22,
        );
        let y_pos = active_y_target + (1.0 - toast_t) * 28.0;
        ctx.data_mut(|d| d.insert_temp(spring_id, (y_pos, 0.0_f32)));
        (y_pos, toast_t)
    };

    egui::Area::new(Id::new("status_toast"))
        .order(Order::Tooltip)
        .constrain(false)
        .anchor(egui::Align2::CENTER_BOTTOM, Vec2::new(0.0, y_offset))
        .show(ctx, |ui| {
            ui.set_opacity(alpha.clamp(0.0, 1.0));
            let toast_bg_idx = ui.painter().add(Shape::Noop);
            let toast_ac = sweep_color(
                Pos2::new(ctx.screen_rect().center().x, ctx.screen_rect().bottom() + y_offset - 18.0),
                accent.color(),
            );
            let toast_frame = egui::Frame::none()
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::new(1.0_f32, toast_ac))
                .rounding(Rounding::same(8.0))
                .inner_margin(Margin::symmetric(14.0, 8.0))
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(msg).size(12.0).color(TEXT_PRIMARY));
                            if enc_pct.is_some() {
                                ui.add_space(10.0);
                                let cancel_btn = ui.add(
                                    egui::Button::new(
                                        RichText::new(tr_ui("Cancel")).size(12.0).color(toast_ac),
                                    )
                                    .frame(false),
                                );
                                if cancel_btn
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    state.cancel_export(now_secs);
                                }
                            } else if let Some(id) = undo_id {
                                ui.add_space(10.0);
                                if ui
                                    .button(RichText::new(tr_ui("Undo")).size(12.0).color(toast_ac))
                                    .clicked()
                                {
                                    state.dispatch_ipc(IpcRequest::UndoDelete { id }, now_secs);
                                }
                            }
                        });
                        if let Some(pct) = enc_pct {
                            ui.add_space(5.0);
                            let (bar_r, _) =
                                ui.allocate_exact_size(Vec2::new(250.0, 4.0), Sense::hover());
                            ui.painter().rect_filled(bar_r, Rounding::same(2.0), pill_bg());
                            let fill_w = (bar_r.width() * (pct as f32 / 100.0)).max(4.0);
                            let fill_r =
                                Rect::from_min_size(bar_r.left_top(), Vec2::new(fill_w, 4.0));
                            ui.painter()
                                .rect_filled(fill_r, Rounding::same(2.0), toast_ac);
                        }
                    });
                });
            let tf_rect = toast_frame.response.rect;
            let tf_shapes =
                build_swept_panel_shapes(tf_rect, popover_bg(), ui_pal_new().popover_bg, 8.0);
            ui.painter()
                .with_clip_rect(tf_rect)
                .set(toast_bg_idx, Shape::Vec(tf_shapes));
        });
}

fn render_encoder_capacity_alert(ctx: &egui::Context, state: &mut RewindUiState) {
    const ALERT_SECS: f32 = 6.5;
    let alert_id = Id::new("encoder_capacity_alert");
    let seen_id = Id::new("encoder_capacity_alert_seen");
    let hover_id = Id::new("encoder_capacity_alert_hover");
    let budget = state.snapshot.hardware.encode_budget_pixels_per_sec;
    let overloaded = budget > 0 && !state.snapshot.config.fits_encode_budget(budget);
    let signature = format!(
        "{}|{}|{}",
        state.snapshot.config.resolution.label(),
        state.snapshot.config.fps.compact_label(),
        state.snapshot.config.codec.short_name()
    );
    if !overloaded {
        ctx.data_mut(|d| {
            d.remove_temp::<(String, String, f32)>(alert_id);
            d.remove_temp::<String>(seen_id);
        });
        return;
    }
    let already_shown = ctx
        .data(|d| d.get_temp::<String>(seen_id))
        .as_deref()
        == Some(signature.as_str());
    if already_shown {
        ctx.data_mut(|d| d.remove_temp::<(String, String, f32)>(alert_id));
        return;
    }
    let (msg, mut remaining) = ctx.data_mut(|d| {
        if let Some((sig, msg, rem)) = d.get_temp::<(String, String, f32)>(alert_id) {
            if sig == signature {
                return (msg, rem);
            }
        }
        let msg = format!(
            "{} exceeds this GPU encoder's capacity — frames may drop",
            state.snapshot.config.top_bar_quality_label()
        );
        d.insert_temp(alert_id, (signature.clone(), msg.clone(), ALERT_SECS));
        (msg, ALERT_SECS)
    });
    if remaining <= 0.0 {
        ctx.data_mut(|d| {
            d.insert_temp(seen_id, signature);
            d.remove_temp::<(String, String, f32)>(alert_id);
        });
        return;
    }
    let dt = ctx.input(|i| i.stable_dt).clamp(0.0, 0.1);
    let paused = ctx.data(|d| d.get_temp::<bool>(hover_id)).unwrap_or(false);
    if !paused {
        remaining = (remaining - dt).max(0.0);
    }
    ctx.request_repaint_after(std::time::Duration::from_millis(50));

    let fill = Color32::from_rgb(0x2a, 0x12, 0x15);
    let border = Color32::from_rgb(0x99, 0x1b, 0x1b);
    let text = Color32::from_rgb(0xfc, 0xa5, 0xa5);
    let area = egui::Area::new(Id::new("encoder_capacity_alert_area"))
        .order(Order::Foreground)
        .constrain(false)
        .anchor(egui::Align2::CENTER_BOTTOM, Vec2::new(0.0, -66.0))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(fill)
                .stroke(Stroke::new(1.0_f32, border))
                .rounding(Rounding::same(8.0))
                .inner_margin(Margin::symmetric(14.0, 9.0))
                .show(ui, |ui| {
                    ui.label(RichText::new(msg.clone()).size(12.0).color(text));
                    ui.add_space(6.0);
                    let (bar, _) = ui.allocate_exact_size(Vec2::new(250.0, 3.0), Sense::hover());
                    ui.painter()
                        .rect_filled(bar, Rounding::same(2.0), Color32::from_rgb(0x3a, 0x18, 0x1b));
                    let frac = (remaining / ALERT_SECS).clamp(0.0, 1.0);
                    let fill_r = Rect::from_min_size(bar.left_top(), Vec2::new(bar.width() * frac, 3.0));
                    ui.painter().rect_filled(fill_r, Rounding::same(2.0), border);
                })
        });
    let hovered = area.response.hovered();
    ctx.data_mut(|d| d.insert_temp(hover_id, hovered));
    if !hovered {
        ctx.data_mut(|d| d.insert_temp(alert_id, (signature.clone(), msg, remaining)));
    }
    if remaining <= 0.0 {
        ctx.data_mut(|d| {
            d.insert_temp(seen_id, signature);
            d.remove_temp::<(String, String, f32)>(alert_id);
        });
    }
}

fn split_clip_pill(
    ui: &mut Ui,
    label: &str,
    keycap: &str,
    popup_open: bool,
    accent_color: Color32,
    flash_alpha: f32,
) -> (bool, bool, Rect) {
    let show_keycap = !keycap.trim().is_empty() && !keycap.eq_ignore_ascii_case("None");
    let main_w = if show_keycap {
        keycap.chars().count() as f32 * 6.4 + label.chars().count() as f32 * 6.5 + 32.0
    } else {
        label.chars().count() as f32 * 6.5 + 22.0
    };
    let total_w = (main_w + 24.0).max(if show_keycap { 124.0 } else { 96.0 });
    let (rect, _) = ui.allocate_exact_size(Vec2::new(total_w, 28.0), Sense::hover());

    let main_r = Rect::from_min_max(rect.left_top(), Pos2::new(rect.right() - 24.0, rect.bottom()));
    let chev_r = Rect::from_min_max(Pos2::new(rect.right() - 24.0, rect.top()), rect.right_bottom());

    let main_resp = ui.interact(main_r, Id::new("split_save_btn"), Sense::click());
    let chev_resp = ui.interact(chev_r, Id::new("split_len_btn"), Sense::click());

    let hovered = popup_open || main_resp.hovered() || chev_resp.hovered();
    let base_bg = if hovered { card_hover() } else { pill_bg() };
    let new_pal = ui_pal_new();
    let new_base_bg = if hovered { new_pal.card_hover } else { new_pal.pill_bg };
    let base_border = if popup_open { border_bright() } else { border_col() };
    let bg = lerp_color(base_bg, accent_color, flash_alpha * 0.28);
    let new_bg = lerp_color(new_base_bg, accent_color, flash_alpha * 0.28);
    let border = lerp_color(base_border, accent_color, flash_alpha * 0.92);

    if flash_alpha > 0.01 {
        ui.painter().rect_stroke(
            rect.expand(1.5),
            Rounding::same(8.5),
            Stroke::new(
                2.0_f32,
                Color32::from_rgba_unmultiplied(
                    accent_color.r(),
                    accent_color.g(),
                    accent_color.b(),
                    (flash_alpha * 95.0) as u8,
                ),
            ),
        );
    }
    paint_swept_rounded_rect(ui.painter(), rect, 7.0, bg, new_bg, Stroke::new(1.0_f32, border));
    ui.painter().line_segment(
        [
            Pos2::new(chev_r.left(), rect.top() + 5.0),
            Pos2::new(chev_r.left(), rect.bottom() - 5.0),
        ],
        Stroke::new(1.0_f32, border_col()),
    );

    let label_x = if show_keycap {
        let kw = keycap.len() as f32 * 6.2 + 12.0;
        let k_rect = Rect::from_min_size(
            Pos2::new(rect.left() + 8.0, rect.center().y - 9.0),
            Vec2::new(kw, 18.0),
        );
        ui.painter()
            .rect_filled(k_rect, Rounding::same(4.0), Color32::from_rgb(36, 36, 40));
        ui.painter().rect_stroke(
            k_rect,
            Rounding::same(4.0),
            Stroke::new(1.0_f32, Color32::from_rgb(63, 63, 70)),
        );
        ui.painter().text(
            k_rect.center(),
            egui::Align2::CENTER_CENTER,
            keycap,
            FontId::proportional(10.0),
            TEXT_PRIMARY,
        );
        k_rect.right() + 7.0
    } else {
        rect.left() + 10.0
    };
    ui.painter().text(
        Pos2::new(label_x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        FontId::proportional(12.0),
        TEXT_PRIMARY,
    );

    paint_icon(
        ui.painter(),
        Rect::from_center_size(chev_r.center(), Vec2::splat(10.0)),
        UiIcon::ChevronDown,
        TEXT_MUTED,
    );

    (
        main_resp.on_hover_cursor(CursorIcon::PointingHand).clicked(),
        chev_resp.on_hover_cursor(CursorIcon::PointingHand).clicked(),
        rect,
    )
}

fn dropdown_pill(
    ui: &mut Ui,
    label: &str,
    dot_color: Option<Color32>,
    keycap: Option<&str>,
    active: bool,
    min_w: f32,
) -> Response {
    let label = tr_ui(label);
    let text_w = ui
        .painter()
        .layout_no_wrap(label.to_owned(), FontId::proportional(12.0), TEXT_PRIMARY)
        .size()
        .x;
    let keycap_w = keycap
        .map(|k| {
            ui.painter()
                .layout_no_wrap(k.to_owned(), FontId::proportional(10.0), TEXT_PRIMARY)
                .size()
                .x
                + 18.0
        })
        .unwrap_or(0.0);
    let dot_w = if dot_color.is_some() { 14.0 } else { 0.0 };
    let w = (text_w + keycap_w + dot_w + 34.0).max(min_w);

    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 28.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    paint_swept_pill_box(ui.painter(), rect, 7.0, active || resp.hovered(), active);

    let mut x = rect.left() + 10.0;
    if let Some(dot) = dot_color {
        ui.painter()
            .circle_filled(Pos2::new(x + 3.0, rect.center().y), 3.3, dot);
        x += 12.0;
    }

    ui.painter().text(
        Pos2::new(x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        FontId::proportional(12.0),
        TEXT_PRIMARY,
    );

    let chev_r =
        Rect::from_center_size(Pos2::new(rect.right() - 12.0, rect.center().y), Vec2::splat(10.0));
    paint_icon(ui.painter(), chev_r, UiIcon::ChevronDown, TEXT_MUTED);

    resp.on_hover_cursor(CursorIcon::PointingHand)
}

fn icon_button(
    ui: &mut Ui,
    size: Vec2,
    icon: UiIcon,
    color: Color32,
    bg: Color32,
    enabled: bool,
) -> Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let hov_t = ui.ctx().animate_bool_with_time(
        resp.id.with("icon_btn_hov"),
        enabled && resp.hovered(),
        0.12,
    );
    if bg != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, Rounding::same(6.0), bg);
    }
    if hov_t > 0.01 {
        let ch = card_hover();
        ui.painter().rect_filled(
            rect,
            Rounding::same(6.0),
            Color32::from_rgba_unmultiplied(ch.r(), ch.g(), ch.b(), ((ch.a() as f32) * hov_t) as u8),
        );
    }
    paint_icon(ui.painter(), rect.shrink(6.0), icon, color);
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    }
}

fn window_ctrl_button(ui: &mut Ui, icon: UiIcon, is_close: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(30.0, 26.0), Sense::click());
    if resp.hovered() {
        let hover_bg = if is_close {
            Color32::from_rgb(196, 43, 28)
        } else {
            card_hover()
        };
        ui.painter().rect_filled(rect, Rounding::same(5.0), hover_bg);
    }
    let fg = if resp.hovered() { TEXT_PRIMARY } else { TEXT_MUTED };
    paint_icon(ui.painter(), rect.shrink(7.0), icon, fg);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

fn paint_user_avatar(
    painter: &egui::Painter,
    rect: Rect,
    avatar_tex: Option<&egui::TextureHandle>,
    accent: Color32,
    active: bool,
) {
    let rad = rect.width().min(rect.height()) * 0.5 - 1.5;
    let c = rect.center();
    let av_ac = sweep_color(c, accent);
    let border = if active { border_bright() } else { border_col() };
    if let Some(tex) = avatar_tex {
        let img_rect = Rect::from_center_size(c, Vec2::splat(rad * 2.0));
        paint_rounded_image(
            painter,
            tex.id(),
            img_rect,
            Rounding::same(rad),
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        let fill = if active {
            Color32::from_rgba_unmultiplied(av_ac.r(), av_ac.g(), av_ac.b(), 36)
        } else {
            Color32::from_rgb(24, 34, 52)
        };
        painter.circle_filled(c, rad, fill);
        let head_r = rad * 0.30;
        painter.circle_filled(c + Vec2::new(0.0, -rad * 0.20), head_r, av_ac);
        let body_rect = Rect::from_center_size(
            c + Vec2::new(0.0, rad * 0.42),
            Vec2::new(rad * 1.05, rad * 0.56),
        );
        painter.rect_filled(
            body_rect,
            Rounding {
                nw: rad * 0.45,
                ne: rad * 0.45,
                sw: rad * 0.25,
                se: rad * 0.25,
            },
            av_ac,
        );
    }
    painter.circle_stroke(c, rad, Stroke::new(1.0_f32, border));
}

fn encoder_load_badge(ui: &mut Ui, budget: u64, config: &AppConfig) {
    if budget == 0 || config.fits_encode_budget(budget) {
        return;
    }
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(112.0, 20.0), Sense::hover());
    let amber = Color32::from_rgb(226, 178, 96);
    ui.painter().rect_filled(
        rect,
        Rounding::same(5.0),
        Color32::from_rgba_unmultiplied(217, 170, 90, 26),
    );
    ui.painter().rect_stroke(
        rect,
        Rounding::same(5.0),
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(217, 170, 90, 76)),
    );
    ui.painter()
        .circle_filled(Pos2::new(rect.left() + 11.0, rect.center().y), 2.6, amber);
    ui.painter().text(
        Pos2::new(rect.left() + 19.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        tr_ui("High encoder load"),
        FontId::proportional(11.0),
        Color32::from_rgb(232, 200, 138),
    );
    resp.on_hover_text(tr_ui(
        "This mode is above your GPU encoder's measured capacity. Recording still runs; steps are taken automatically if frames are dropped.",
    ));
}

fn avatar_button(
    ui: &mut Ui,
    avatar_tex: Option<&egui::TextureHandle>,
    active: bool,
    accent: ThemeAccent,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    paint_user_avatar(
        ui.painter(),
        rect,
        avatar_tex,
        accent.color(),
        active || resp.hovered(),
    );
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

fn settings_section_header(ui: &mut Ui, title: &str, right_hint: Option<&str>) {
    let title = tr_ui(title);
    let right_hint = right_hint.map(tr_ui);
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).size(13.0).strong().color(TEXT_PRIMARY));
        if let Some(hint) = right_hint {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(hint).size(11.0).color(TEXT_DIM));
            });
        }
    });
    ui.add_space(8.0);
}

fn settings_card(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    let old_bg = card_bg();
    let new_bg = ui_pal_new().card_bg;
    let bg_idx = ui.painter().add(Shape::Noop);
    let resp = egui::Frame::none()
        .fill(Color32::TRANSPARENT)
        .stroke(Stroke::new(1.0_f32, border_col()))
        .rounding(Rounding::same(7.0))
        .inner_margin(Margin::symmetric(16.0, 12.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui);
        });
    let card_rect = resp.response.rect;
    let shapes = build_swept_panel_shapes(card_rect, old_bg, new_bg, 7.0);
    ui.painter().with_clip_rect(card_rect).set(bg_idx, Shape::Vec(shapes));
}

fn settings_divider(ui: &mut Ui) {
    ui.add_space(8.0);
    let (_, rect) = ui.allocate_space(Vec2::new(ui.available_width(), 1.0));
    ui.painter().line_segment(
        [rect.left_center(), rect.right_center()],
        Stroke::new(1.0_f32, divider_col()),
    );
    ui.add_space(8.0);
}

fn settings_row(
    ui: &mut Ui,
    icon: UiIcon,
    _icon_color: Color32,
    title: &str,
    subtitle: &str,
    right_ctrl: impl FnOnce(&mut Ui),
) {
    let title = tr_ui(title);
    let subtitle = tr_ui(subtitle);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let (icon_box, _) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
        ui.painter()
            .rect_filled(icon_box, Rounding::same(8.0), icon_box_bg());
        paint_icon(
            ui.painter(),
            icon_box.shrink(8.0),
            icon,
            Color32::from_rgb(212, 216, 222),
        );

        let rw_id = Id::new(("settings_row_rw", title));
        let cached_rw = ui.ctx().data(|d| d.get_temp::<f32>(rw_id)).unwrap_or(160.0);
        let text_max_w = (ui.available_width() - cached_rw - 12.0).max(80.0);
        ui.allocate_ui_with_layout(
            Vec2::new(text_max_w, 32.0),
            Layout::top_down(Align::Min),
            |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(RichText::new(title).size(13.0).strong().color(TEXT_PRIMARY));
                ui.label(RichText::new(subtitle).size(12.0).color(TEXT_MUTED));
            },
        );

        let mut measured_rw = 0.0_f32;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let inner = ui.scope(|ui| {
                right_ctrl(ui);
            });
            measured_rw = inner.response.rect.width().max(0.0);
        });
        if (measured_rw - cached_rw).abs() > 1.0 {
            ui.ctx().data_mut(|d| d.insert_temp(rw_id, measured_rw));
            ui.ctx().request_repaint();
        }
    });
}

fn volume_row(ui: &mut Ui, id_salt: &str, vol: &mut u32, accent: Color32) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.add_space(44.0);
        ui.label(RichText::new(tr_ui("Volume")).size(11.0).color(TEXT_MUTED));
        ui.add_space(8.0);
        let slider_w = (ui.available_width() - 48.0).max(120.0);
        ui.allocate_ui(Vec2::new(slider_w, 18.0), |ui| {
            let mut v = *vol as f32;
            if custom_slider(ui, id_salt, &mut v, 0.0, 100.0, accent) {
                *vol = v.round() as u32;
                changed = true;
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(format!("{}%", *vol)).size(12.0).color(TEXT_PRIMARY));
        });
    });
    changed
}

fn hotkey_row(
    ui: &mut Ui,
    title: &str,
    subtitle: &str,
    keycap: &str,
    rebinding: bool,
    accent: Color32,
    on_click: impl FnOnce(),
) {
    let title = tr_ui(title);
    let subtitle = tr_ui(subtitle);
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.label(RichText::new(title).size(13.0).strong().color(TEXT_PRIMARY));
            ui.label(RichText::new(subtitle).size(12.0).color(TEXT_MUTED));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let is_disabled = keycap.trim().is_empty() || keycap.eq_ignore_ascii_case("None");
            let display_owned = if rebinding || is_disabled {
                String::new()
            } else {
                rewind::win_ffi::hotkey_display_label(keycap)
            };
            let label = if rebinding {
                tr_ui("Press key...")
            } else if is_disabled {
                tr_ui("None")
            } else {
                &display_owned
            };
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(98.0, 30.0), Sense::click());
            let bg = if rebinding {
                Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 35)
            } else if resp.hovered() {
                card_hover()
            } else {
                pill_bg()
            };
            let border = if rebinding {
                accent
            } else {
                border_bright()
            };
            ui.painter().rect_filled(rect, Rounding::same(6.0), bg);
            ui.painter()
                .rect_stroke(rect, Rounding::same(6.0), Stroke::new(1.0_f32, border));
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                label,
                FontId::proportional(12.0),
                if rebinding {
                    accent
                } else if is_disabled {
                    TEXT_MUTED
                } else {
                    TEXT_PRIMARY
                },
            );
            if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                on_click();
            }
        });
    });
}

fn toggle_switch(ui: &mut Ui, id_salt: &str, on: &mut bool, accent: Color32) -> bool {
    ui.push_id(id_salt, |ui| {
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(38.0, 20.0), Sense::click());
        let anim_t = ui
            .ctx()
            .animate_bool_with_time(Id::new(("toggle_anim", id_salt)), *on, 0.14);
        let local_ac = sweep_color(rect.center(), accent);
        let bg = lerp_color(track_bg(), local_ac, anim_t);
        ui.painter().rect_filled(rect, Rounding::same(10.0), bg);
        let x0 = rect.left() + 10.0;
        let x1 = rect.right() - 10.0;
        let knob_x = x0 + (x1 - x0) * anim_t;
        let knob_col = lerp_color(Color32::WHITE, contrasting_fg(local_ac), anim_t);
        ui.painter()
            .circle_filled(Pos2::new(knob_x, rect.center().y), 7.5, knob_col);
        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            *on = !*on;
            return true;
        }
        false
    })
    .inner
}

fn custom_slider(
    ui: &mut Ui,
    id_salt: &str,
    val: &mut f32,
    min: f32,
    max: f32,
    accent: Color32,
) -> bool {
    custom_slider_ex(ui, id_salt, val, min, max, accent, 2.0, 6.5)
}

#[allow(clippy::too_many_arguments)]
fn custom_slider_ex(
    ui: &mut Ui,
    id_salt: &str,
    val: &mut f32,
    min: f32,
    max: f32,
    accent: Color32,
    track_half_h: f32,
    thumb_base_r: f32,
) -> bool {
    ui.push_id(id_salt, |ui| {
        let w = ui.available_width().max(60.0);
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 18.0), Sense::click_and_drag());
        let track_r = Rect::from_min_max(
            Pos2::new(rect.left() + 6.0, rect.center().y - track_half_h),
            Pos2::new(rect.right() - 6.0, rect.center().y + track_half_h),
        );
        let mut changed = false;
        let span = (max - min).max(0.0001);
        let mut raw_frac = None;
        if resp.dragged() || resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let t = ((pos.x - track_r.left()) / track_r.width()).clamp(0.0, 1.0);
                *val = min + t * span;
                raw_frac = Some(t);
                changed = true;
            }
        }
        let target_frac = raw_frac.unwrap_or_else(|| ((*val - min) / span).clamp(0.0, 1.0));
        let anim_time = if resp.dragged() { 0.0 } else { 0.12 };
        let vis_frac = ui
            .ctx()
            .animate_value_with_time(Id::new(("slider_vis", id_salt)), target_frac, anim_time)
            .clamp(0.0, 1.0);
        let thumb_x = track_r.left() + vis_frac * track_r.width();
        let active_scale = ui.ctx().animate_bool_with_time(
            Id::new(("slider_hover", id_salt)),
            resp.hovered() || resp.dragged(),
            0.12,
        );
        let thumb_r = thumb_base_r + active_scale * 1.2;

        let local_ac = sweep_color(Pos2::new(thumb_x, rect.center().y), accent);
        ui.painter()
            .rect_filled(track_r, Rounding::same(track_half_h), track_bg());
        let active_r = Rect::from_min_max(track_r.left_top(), Pos2::new(thumb_x, track_r.bottom()));
        if let Some((origin, radius, old_ac, new_ac)) = THEME_SWEEP.with(|c| c.get()).filter(|(_, _, _, na)| *na == accent) {
            ui.painter()
                .rect_filled(active_r, Rounding::same(track_half_h), old_ac);
            let dy = (rect.center().y - origin.y).abs();
            if dy < radius {
                let dx = (radius * radius - dy * dy).sqrt();
                let ix0 = (origin.x - dx).max(active_r.left());
                let ix1 = (origin.x + dx).min(active_r.right());
                if ix1 > ix0 {
                    let clip_in = Rect::from_min_max(
                        Pos2::new(ix0, active_r.top() - 1.0),
                        Pos2::new(ix1, active_r.bottom() + 1.0),
                    );
                    ui.painter()
                        .with_clip_rect(clip_in)
                        .rect_filled(active_r, Rounding::same(track_half_h), new_ac);
                }
            }
        } else {
            ui.painter()
                .rect_filled(active_r, Rounding::same(track_half_h), local_ac);
        }

        if thumb_r > 0.5 {
            ui.painter()
                .circle_filled(Pos2::new(thumb_x, rect.center().y), thumb_r, Color32::WHITE);
            ui.painter().circle_stroke(
                Pos2::new(thumb_x, rect.center().y),
                thumb_r,
                Stroke::new((thumb_base_r * 0.34).max(1.4), local_ac),
            );
        }

        let _ = resp.on_hover_cursor(CursorIcon::PointingHand);
        changed
    })
    .inner
}

fn popover_section_title(ui: &mut Ui, title: &str) {
    let title = tr_ui(title);
    ui.add_space(2.0);
    ui.label(RichText::new(title).size(10.0).strong().color(TEXT_DIM));
    ui.add_space(4.0);
}

fn popover_settings_link_btn(ui: &mut Ui, label: &str, accent: ThemeAccent) -> bool {
    let label = tr_ui(label);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::click());
    let bg = if resp.hovered() {
        accent.color()
    } else {
        accent.soft_bg()
    };
    let fg = if resp.hovered() {
        contrasting_fg(accent.color())
    } else {
        accent.color()
    };
    ui.painter().rect_filled(rect, Rounding::same(7.0), bg);
    ui.painter()
        .rect_stroke(rect, Rounding::same(7.0), Stroke::new(1.0_f32, accent.color()));
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        FontId::proportional(12.0),
        fg,
    );
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

#[allow(clippy::too_many_arguments)]
fn render_exe_list_block(
    ui: &mut Ui,
    title: &str,
    subtitle: &str,
    hint: &str,
    add_label: &str,
    input: &mut String,
    entries: &[String],
    accent: ThemeAccent,
    popup_kind: ActivePopup,
    active_popup: &mut ActivePopup,
    popup_anchor: &mut Option<Rect>,
    popup_toggled: &mut bool,
    running_apps_cache: &mut Vec<rewind::game_detector::RunningWindowApp>,
    add_out: &mut Option<String>,
    remove_out: &mut Option<usize>,
) -> bool {
    let hint = tr_ui(hint);
    let add_label = tr_ui(add_label);
    let mut interacted = false;
    settings_row(ui, UiIcon::Monitor, accent.color(), title, subtitle, |ui| {
        if !entries.is_empty() {
            ui.label(
                RichText::new(format!("{}", entries.len()))
                    .size(11.0)
                    .strong()
                    .color(TEXT_MUTED),
            );
        }
    });

    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(44.0);
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let row_h = 28.0_f32;
            let mut enter_pressed = false;
            let frame_resp = egui::Frame::none()
                .fill(pill_bg())
                .stroke(Stroke::new(1.0_f32, border_col()))
                .rounding(Rounding::same(7.0))
                .inner_margin(Margin::symmetric(10.0, 5.0))
                .show(ui, |ui| {
                    ui.set_min_height(row_h - 10.0);
                    ui.set_max_height(row_h - 10.0);
                    let txt_resp = ui.add(
                        TextEdit::singleline(input)
                            .desired_width(188.0)
                            .frame(false)
                            .font(FontId::proportional(12.0))
                            .hint_text(hint),
                    );
                    enter_pressed =
                        txt_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                });

            let btn_h = frame_resp.response.rect.height().max(row_h);
            let add_fg = contrasting_fg(accent.color());
            let label_w = ui
                .painter()
                .layout_no_wrap(add_label.to_owned(), FontId::proportional(12.0), add_fg)
                .size()
                .x;
            let btn_w = (label_w + 42.0).max(78.0);
            let (btn_rect, btn_resp) =
                ui.allocate_exact_size(Vec2::new(btn_w, btn_h), Sense::click());
            let btn_bg = if btn_resp.hovered() {
                accent.color().lerp_to_gamma(Color32::WHITE, 0.12)
            } else {
                accent.color()
            };
            ui.painter()
                .rect_filled(btn_rect, Rounding::same(7.0), btn_bg);
            paint_icon(
                ui.painter(),
                Rect::from_center_size(
                    Pos2::new(btn_rect.left() + 16.0, btn_rect.center().y),
                    Vec2::splat(12.0),
                ),
                UiIcon::Check,
                add_fg,
            );
            ui.painter().text(
                Pos2::new(btn_rect.left() + 28.0, btn_rect.center().y),
                egui::Align2::LEFT_CENTER,
                add_label,
                FontId::proportional(12.0),
                add_fg,
            );
            let clicked = btn_resp.on_hover_cursor(CursorIcon::PointingHand).clicked();
            if (clicked || enter_pressed) && !input.trim().is_empty() {
                *add_out = Some(input.trim().to_owned());
                input.clear();
                interacted = true;
            }

            let resp = dropdown_pill(
                ui,
                "Running apps",
                None,
                None,
                *active_popup == popup_kind,
                132.0,
            );
            if resp.clicked() {
                *running_apps_cache = rewind::game_detector::enumerate_running_window_apps();
                *active_popup = if *active_popup == popup_kind {
                    ActivePopup::None
                } else {
                    popup_kind
                };
                *popup_toggled = true;
            }
            if *active_popup == popup_kind {
                *popup_anchor = Some(resp.rect);
            }

            let browse_lbl = tr_ui("Browse .exe...");
            let browse_text_w = ui
                .painter()
                .layout_no_wrap(
                    browse_lbl.to_owned(),
                    FontId::proportional(12.0),
                    TEXT_PRIMARY,
                )
                .size()
                .x;
            let browse_w = (browse_text_w + 40.0).max(108.0);
            let (browse_rect, browse_resp) =
                ui.allocate_exact_size(Vec2::new(browse_w, row_h), Sense::click());
            paint_swept_pill_box(
                ui.painter(),
                browse_rect,
                7.0,
                browse_resp.hovered(),
                false,
            );
            paint_icon(
                ui.painter(),
                Rect::from_center_size(
                    Pos2::new(browse_rect.left() + 15.0, browse_rect.center().y),
                    Vec2::splat(13.0),
                ),
                UiIcon::Folder,
                TEXT_MUTED,
            );
            ui.painter().text(
                Pos2::new(browse_rect.left() + 27.0, browse_rect.center().y),
                egui::Align2::LEFT_CENTER,
                browse_lbl,
                FontId::proportional(12.0),
                TEXT_PRIMARY,
            );
            if browse_resp
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                if let Some(chosen) = pick_exe_file_dialog() {
                    *add_out = Some(chosen);
                    interacted = true;
                }
            }
        });
    });

    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(44.0);
        if entries.is_empty() {
            ui.label(
                RichText::new(tr_ui("None configured"))
                    .size(11.5)
                    .color(TEXT_MUTED),
            );
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                for (idx, item) in entries.iter().enumerate() {
                    let chip_text = format!("{item}  ×");
                    let text_w = ui
                        .painter()
                        .layout_no_wrap(chip_text.clone(), FontId::proportional(12.0), TEXT_PRIMARY)
                        .size()
                        .x;
                    let w = (text_w + 20.0).clamp(58.0, 260.0);
                    let (rect, resp) =
                        ui.allocate_exact_size(Vec2::new(w, 24.0), Sense::click());
                    ui.painter().rect_filled(
                        rect,
                        Rounding::same(12.0),
                        if resp.hovered() { card_hover() } else { pill_bg() },
                    );
                    ui.painter().rect_stroke(
                        rect,
                        Rounding::same(12.0),
                        Stroke::new(
                            1.0_f32,
                            if resp.hovered() {
                                accent.color()
                            } else {
                                border_col()
                            },
                        ),
                    );
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        chip_text,
                        FontId::proportional(12.0),
                        TEXT_PRIMARY,
                    );
                    if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        *remove_out = Some(idx);
                        interacted = true;
                    }
                }
            });
        }
    });
    interacted
}

fn popover_check_item(
    ui: &mut Ui,
    title: &str,
    subtitle: Option<&str>,
    selected: bool,
    accent: ThemeAccent,
) -> bool {
    popover_check_item_enabled(ui, title, subtitle, selected, accent, true)
}

fn popover_check_item_enabled(
    ui: &mut Ui,
    title: &str,
    subtitle: Option<&str>,
    selected: bool,
    accent: ThemeAccent,
    enabled: bool,
) -> bool {
    let title = tr_ui(title);
    let subtitle = subtitle.map(tr_ui);
    let h = if subtitle.is_some() { 42.0 } else { 28.0 };
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), sense);
    if selected {
        ui.painter().rect_filled(rect, Rounding::same(6.0), accent.soft_bg());
    } else if enabled && resp.hovered() {
        ui.painter().rect_filled(rect, Rounding::same(6.0), card_hover());
    }

    let fg = if enabled { TEXT_PRIMARY } else { TEXT_DIM };
    let sub_fg = if enabled { TEXT_MUTED } else { TEXT_DIM };
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let text_max = (rect.width() - 34.0).max(24.0);
    let title_font = FontId::proportional(12.0);
    let sub_font = FontId::proportional(11.0);

    if let Some(sub) = subtitle {
        painter.text(
            Pos2::new(rect.left() + 10.0, rect.top() + 13.5),
            egui::Align2::LEFT_CENTER,
            fit_text_width(&painter, title, title_font.clone(), text_max),
            title_font,
            fg,
        );
        painter.text(
            Pos2::new(rect.left() + 10.0, rect.top() + 29.0),
            egui::Align2::LEFT_CENTER,
            fit_text_width(&painter, sub, sub_font, text_max),
            FontId::proportional(11.0),
            sub_fg,
        );
    } else {
        painter.text(
            Pos2::new(rect.left() + 10.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            fit_text_width(&painter, title, title_font.clone(), text_max),
            title_font,
            fg,
        );
    }

    if selected {
        let chk =
            Rect::from_center_size(Pos2::new(rect.right() - 14.0, rect.center().y), Vec2::splat(11.0));
        paint_icon(&painter, chk, UiIcon::Check, accent.color());
    }
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
    } else {
        false
    }
}

fn fit_text_width(painter: &egui::Painter, text: &str, font: FontId, max_w: f32) -> String {
    if max_w <= 0.0 {
        return String::new();
    }
    let galley = painter.layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE);
    if galley.size().x <= max_w {
        return text.to_owned();
    }
    let mut trimmed = text.to_owned();
    while !trimmed.is_empty() {
        trimmed.pop();
        let candidate = format!("{}…", trimmed.trim_end());
        let probe = painter.layout_no_wrap(candidate.clone(), font.clone(), Color32::WHITE);
        if probe.size().x <= max_w {
            return candidate;
        }
    }
    String::new()
}

fn popover_simple_item(ui: &mut Ui, title: &str) -> bool {
    let title = tr_ui(title);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, Rounding::same(6.0), card_hover());
    }
    ui.painter().text(
        Pos2::new(rect.left() + 10.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        title,
        FontId::proportional(12.0),
        TEXT_PRIMARY,
    );
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn truncate_text(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars || max_chars < 2 {
        s.to_owned()
    } else {
        let mut out: String = s.chars().take(max_chars - 1).collect();
        out.push('…');
        out
    }
}

fn compute_clip_flash_alpha(ctx: &egui::Context, state: &mut RewindUiState, now_secs: f64) -> f32 {
    let Some(start) = state.clip_flash_start else {
        return 0.0;
    };
    let dt = (now_secs - start) as f32;
    if dt < 0.0 {
        return 0.0;
    }
    if dt >= 1.10 {
        state.clip_flash_start = None;
        return 0.0;
    }
    ctx.request_repaint();
    if dt < 0.18 {
        let u = (dt / 0.18).clamp(0.0, 1.0);
        u * u * (3.0 - 2.0 * u)
    } else {
        let v = ((dt - 0.18) / 0.92).clamp(0.0, 1.0);
        0.5 * (1.0 + (std::f32::consts::PI * v).cos())
    }
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let lerp_u8 = |x: u8, y: u8| -> u8 {
        ((x as f32) + ((y as f32) - (x as f32)) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color32::from_rgba_unmultiplied(
        lerp_u8(a.r(), b.r()),
        lerp_u8(a.g(), b.g()),
        lerp_u8(a.b(), b.b()),
        lerp_u8(a.a(), b.a()),
    )
}

fn render_player_controls_overlay(
    ui: &mut Ui,
    state: &mut RewindUiState,
    click_rect: Rect,
    ctrl_bounds: Rect,
    dur: f32,
    ac: Color32,
    hud_alpha: f32,
) {
    if hud_alpha > 0.01 {
        let vig_top = (ctrl_bounds.bottom() - 72.0).max(ctrl_bounds.top());
        let vig_mid = (ctrl_bounds.bottom() - 32.0).max(vig_top);
        let mut vig = egui::Mesh::default();
        let clear = Color32::from_rgba_unmultiplied(0, 0, 0, 0);
        let mid = Color32::from_rgba_unmultiplied(0, 0, 0, (92.0 * hud_alpha) as u8);
        let dark = Color32::from_rgba_unmultiplied(0, 0, 0, (204.0 * hud_alpha) as u8);
        vig.colored_vertex(Pos2::new(ctrl_bounds.left(), vig_top), clear);
        vig.colored_vertex(Pos2::new(ctrl_bounds.right(), vig_top), clear);
        vig.colored_vertex(Pos2::new(ctrl_bounds.right(), vig_mid), mid);
        vig.colored_vertex(Pos2::new(ctrl_bounds.left(), vig_mid), mid);
        vig.colored_vertex(ctrl_bounds.right_bottom(), dark);
        vig.colored_vertex(ctrl_bounds.left_bottom(), dark);
        vig.add_triangle(0, 1, 2);
        vig.add_triangle(0, 2, 3);
        vig.add_triangle(3, 2, 4);
        vig.add_triangle(3, 4, 5);
        ui.painter().add(vig);
    }

    let play_click_rect = Rect::from_min_max(
        click_rect.left_top(),
        Pos2::new(click_rect.right(), (ctrl_bounds.bottom() - 62.0).max(click_rect.top())),
    );
    let play_click_resp =
        ui.interact(play_click_rect, Id::new("video_surface_click"), Sense::click());
    if play_click_resp.double_clicked() {
        state.modal_fullscreen = !state.modal_fullscreen;
    } else if play_click_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        state.player_playing = !state.player_playing;
        if let Some(dec) = &state.decoder {
            dec.set_playing(state.player_playing);
        }
    }

    if hud_alpha <= 0.01 {
        return;
    }

    ui.scope(|ui| {
        ui.multiply_opacity(hud_alpha);
        let scrub_rect = Rect::from_min_max(
            Pos2::new(ctrl_bounds.left() + 14.0, ctrl_bounds.bottom() - 56.0),
            Pos2::new(ctrl_bounds.right() - 14.0, ctrl_bounds.bottom() - 40.0),
        );
        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(scrub_rect), |ui| {
            ui.set_opacity(hud_alpha);
            let t_min = state.trim_start_secs.clamp(0.0, dur);
            let t_max = state.trim_end_secs.clamp((t_min + 0.1).min(dur), dur);
            let mut pos = state.player_pos_secs.clamp(t_min, t_max);
            if custom_slider_ex(ui, "player_scrub", &mut pos, 0.0, dur, ac, 1.25, 4.0) {
                let clamped = pos.clamp(t_min, t_max);
                state.player_pos_secs = clamped;
                let c_id = state.selected_clip_id.unwrap_or(0);
                let t_now = ui.input(|i| i.time);
                ui.ctx().data_mut(|d| d.insert_temp(Id::new(("player_scrub_drag", c_id)), true));
                let throttle_id = Id::new(("player_scrub_last_seek", c_id));
                let last_seek = ui.ctx().data(|d| d.get_temp::<f64>(throttle_id).unwrap_or(-10.0));
                if (t_now - last_seek) >= 0.05 {
                    ui.ctx().data_mut(|d| d.insert_temp(throttle_id, t_now));
                    if let Some(dec) = &state.decoder {
                        dec.seek(clamped);
                    }
                }
            }
            let c_id = state.selected_clip_id.unwrap_or(0);
            let is_dragging = ui.ctx().data(|d| {
                d.get_temp::<bool>(Id::new(("player_scrub_drag", c_id)))
                    .unwrap_or(false)
            });
            if !is_dragging {
                if let Some(ptr) = ui.input(|i| i.pointer.hover_pos()) {
                    if scrub_rect.expand2(Vec2::new(0.0, 6.0)).contains(ptr) && dur > 0.2 {
                        if state.hover_preview.is_none() {
                            if let Some(fp) = &state.hover_preview_path {
                                state.hover_preview = rewind::player::HoverPreviewDecoder::open(
                                    std::path::Path::new(fp),
                                    Some(ui.ctx().clone()),
                                );
                            }
                        }
                        if let Some(hp) = &state.hover_preview {
                            let frac = ((ptr.x - scrub_rect.left()) / scrub_rect.width().max(1.0)).clamp(0.0, 1.0);
                            let hov_t = frac * dur;
                            let bucket_step = if dur > 45.0 { 1.0_f32 } else { 0.5_f32 };
                            let bucket = (hov_t / bucket_step).round() as u32;
                            let bucket_t = (bucket as f32) * bucket_step;
                            let now_t = ui.input(|i| i.time);
                            let debounce = if state.is_eco_active() {
                                0.16
                            } else if state.player_playing {
                                0.12
                            } else {
                                0.045
                            };
                            if !state.hover_preview_cache.iter().any(|(b, _)| *b == bucket)
                                && state.hover_preview_bucket.map(|(b, _)| b) != Some(bucket)
                                && (now_t - state.hover_preview_requested_at) >= debounce
                            {
                                state.hover_preview_bucket = Some((bucket, bucket_t));
                                state.hover_preview_requested_at = now_t;
                                hp.request(bucket, bucket_t);
                            }
                            let tex_opt = state
                                .hover_preview_cache
                                .iter()
                                .min_by_key(|(b, _)| b.abs_diff(bucket))
                                .map(|(_, t)| t);
                            let card_w = 144.0_f32;
                            let card_h = 81.0_f32;
                            let cx = ptr.x.clamp(
                                scrub_rect.left() + card_w * 0.5,
                                scrub_rect.right() - card_w * 0.5,
                            );
                            let card_r = Rect::from_min_size(
                                Pos2::new(cx - card_w * 0.5, scrub_rect.top() - card_h - 10.0),
                                Vec2::new(card_w, card_h),
                            );
                            ui.painter().rect_filled(
                                card_r.expand(2.0),
                                Rounding::same(8.0),
                                Color32::from_rgba_unmultiplied(12, 14, 18, 235),
                            );
                            if let Some(tex) = tex_opt {
                                paint_rounded_image(
                                    ui.painter(),
                                    tex.id(),
                                    card_r,
                                    Rounding::same(6.0),
                                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                            }
                            ui.painter().rect_stroke(
                                card_r,
                                Rounding::same(6.0),
                                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 40)),
                            );
                            let ts_lbl = format_m_ss(hov_t);
                            let pill_r = Rect::from_center_size(
                                Pos2::new(card_r.center().x, card_r.bottom() - 10.0),
                                Vec2::new(44.0, 15.0),
                            );
                            ui.painter().rect_filled(
                                pill_r,
                                Rounding::same(4.0),
                                Color32::from_rgba_unmultiplied(8, 10, 14, 210),
                            );
                            ui.painter().text(
                                pill_r.center(),
                                egui::Align2::CENTER_CENTER,
                                ts_lbl,
                                FontId::monospace(10.0),
                                TEXT_PRIMARY,
                            );
                        }
                    }
                }
            }
        });

        let ctrl_rect = Rect::from_min_max(
            Pos2::new(ctrl_bounds.left() + 14.0, ctrl_bounds.bottom() - 36.0),
            Pos2::new(ctrl_bounds.right() - 14.0, ctrl_bounds.bottom() - 8.0),
        );
        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(ctrl_rect), |ui| {
        ui.set_opacity(hud_alpha);
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;

            let (pp_r, pp_resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
            ui.painter().rect_filled(
                pp_r,
                Rounding::same(8.0),
                if pp_resp.hovered() {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 24)
                } else {
                    Color32::TRANSPARENT
                },
            );
            paint_icon(
                ui.painter(),
                pp_r.shrink(7.0),
                if state.player_playing {
                    UiIcon::Pause
                } else {
                    UiIcon::Play
                },
                TEXT_PRIMARY,
            );
            if pp_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                state.player_playing = !state.player_playing;
                if let Some(dec) = &state.decoder {
                    dec.set_playing(state.player_playing);
                }
            }

            let (sp_r, sp_resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
            ui.painter().rect_filled(
                sp_r,
                Rounding::same(8.0),
                if sp_resp.hovered() {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 24)
                } else {
                    Color32::TRANSPARENT
                },
            );
            paint_icon(
                ui.painter(),
                sp_r.shrink(7.0),
                UiIcon::Speaker,
                if state.player_muted { TEXT_DIM } else { TEXT_PRIMARY },
            );
            if sp_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                state.player_muted = !state.player_muted;
                if !state.player_muted && state.player_volume <= 0.01 {
                    state.player_volume = 0.85;
                }
            }

            ui.allocate_ui(Vec2::new(82.0, 18.0), |ui| {
                let mut vol = if state.player_muted {
                    0.0
                } else {
                    state.player_volume
                };
                if custom_slider_ex(ui, "player_vol_slider", &mut vol, 0.0, 1.0, ac, 1.25, 4.0) {
                    state.player_volume = vol;
                    state.player_muted = vol <= 0.01;
                }
            });

            ui.label(
                RichText::new(format!(
                    "{} / {}",
                    format_m_ss(state.player_pos_secs),
                    format_m_ss(dur)
                ))
                .size(12.0)
                .color(TEXT_PRIMARY),
            );

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (fs_r, fs_resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                ui.painter().rect_filled(
                    fs_r,
                    Rounding::same(8.0),
                    if fs_resp.hovered() {
                        Color32::from_rgba_unmultiplied(255, 255, 255, 24)
                    } else {
                        Color32::TRANSPARENT
                    },
                );
                paint_icon(
                    ui.painter(),
                    fs_r.shrink(7.0),
                    if state.modal_fullscreen {
                        UiIcon::Minimize
                    } else {
                        UiIcon::Maximize
                    },
                    TEXT_PRIMARY,
                );
                let tip = if state.modal_fullscreen {
                    "Exit Fullscreen (Esc)"
                } else {
                    "Fullscreen (F)"
                };
                if fs_resp
                    .on_hover_text(tip)
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    state.modal_fullscreen = !state.modal_fullscreen;
                }
            });
        });
    });
    });
}

fn render_clip_context_menu(ctx: &egui::Context, state: &mut RewindUiState, now_secs: f64) {
    let Some((clip_id, raw_pos)) = state.clip_context_menu else {
        return;
    };
    let Some(clip) = state.snapshot.clips.iter().find(|c| c.id == clip_id).cloned() else {
        state.clip_context_menu = None;
        return;
    };

    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        state.clip_context_menu = None;
        return;
    }

    let screen = ctx.screen_rect();
    let menu_size = Vec2::new(196.0, 158.0);
    let anim_t = anim_open_progress(
        ctx,
        Id::new("ctx_menu_open_anim"),
        clip_id as u64,
        now_secs,
        0.14,
    );
    let pos = Pos2::new(
        raw_pos.x.clamp(8.0, (screen.right() - menu_size.x - 8.0).max(8.0)),
        raw_pos.y.clamp(8.0, (screen.bottom() - menu_size.y - 8.0).max(8.0)) - (1.0 - anim_t) * 6.0,
    );
    let menu_rect = Rect::from_min_size(pos, menu_size);

    egui::Area::new(Id::new("clip_context_menu"))
        .order(Order::Tooltip)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            ui.set_opacity(anim_t);
            egui::Frame::none()
                .fill(Color32::from_rgba_unmultiplied(18, 20, 26, 232))
                .stroke(Stroke::new(
                    1.0_f32,
                    Color32::from_rgba_unmultiplied(255, 255, 255, 20),
                ))
                .rounding(Rounding::same(9.0))
                .inner_margin(Margin::same(5.0))
                .shadow(Shadow {
                    offset: Vec2::new(0.0, 14.0),
                    blur: 32.0,
                    spread: 4.0,
                    color: Color32::from_rgba_unmultiplied(0, 0, 0, (175.0 * anim_t) as u8),
                })
                .show(ui, |ui| {
                    ui.set_min_size(menu_size - Vec2::splat(10.0));
                    ui.set_max_width(menu_size.x - 10.0);
                    ui.spacing_mut().item_spacing.y = 2.0;

                    if context_menu_item(ui, UiIcon::Edit, "Edit Clip Name", TEXT_PRIMARY) {
                        state.rename_modal_clip = Some((clip_id, clip.title.clone()));
                        state.rename_modal_just_opened = true;
                        state.clip_context_menu = None;
                    }

                    if context_menu_item(ui, UiIcon::Link, "Share Clip", TEXT_PRIMARY) {
                        let copied = rewind::win_ffi::copy_file_to_clipboard(&clip.file_path);
                        state.status_banner = Some((
                            if copied {
                                "Clip copied — press Ctrl+V to share".to_owned()
                            } else {
                                "Failed to copy clip to clipboard".to_owned()
                            },
                            now_secs,
                        ));
                        state.clip_context_menu = None;
                    }

                    if context_menu_item(ui, UiIcon::Folder, tr_ui("Show in folder"), TEXT_PRIMARY) {
                        reveal_clip_with_toast(state, &clip.file_path, now_secs);
                        state.clip_context_menu = None;
                    }

                    let last_preset = state.last_export_preset();
                    let disc_tip =
                        export_long_clip_warning(&clip, clip.duration_secs, last_preset);
                    let menu_label = format!(
                        "{}: {}",
                        tr_ui("Export"),
                        tr_ui(&last_preset.short_label(
                            state.snapshot.config.custom_export_cap_mb
                        ))
                    );
                    if context_menu_item_ex(
                        ui,
                        UiIcon::Codec,
                        &menu_label,
                        TEXT_PRIMARY,
                        true,
                        disc_tip.as_deref(),
                    ) {
                        state.start_last_export(&clip, None, now_secs);
                        state.clip_context_menu = None;
                    }

                    let (div_r, _) =
                        ui.allocate_exact_size(Vec2::new(ui.available_width(), 5.0), Sense::hover());
                    ui.painter().line_segment(
                        [
                            Pos2::new(div_r.left() + 4.0, div_r.center().y),
                            Pos2::new(div_r.right() - 4.0, div_r.center().y),
                        ],
                        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 20)),
                    );

                    let del_col = Color32::from_rgb(244, 63, 94);
                    if context_menu_item(ui, UiIcon::Trash, "Delete", del_col) {
                        state.clip_context_menu = None;
                        state.dispatch_ipc(IpcRequest::DeleteClip { id: clip_id }, now_secs);
                    }
                });
        });

    let opened_this_frame = ctx
        .data_mut(|d| {
            let k = Id::new("ctx_menu_opened_frame");
            let v = d.get_temp::<bool>(k).unwrap_or(false);
            d.insert_temp(k, false);
            v
        });
    let clicked_outside = !opened_this_frame
        && ctx.input(|i| {
            (i.pointer.primary_clicked() || i.pointer.secondary_clicked())
                && i.pointer
                    .interact_pos()
                    .map(|p| !menu_rect.contains(p))
                    .unwrap_or(true)
        });
    if clicked_outside {
        state.clip_context_menu = None;
    }
}

fn context_menu_item(ui: &mut Ui, icon: UiIcon, label: &str, color: Color32) -> bool {
    context_menu_item_ex(ui, icon, label, color, true, None)
}

fn context_menu_item_ex(
    ui: &mut Ui,
    icon: UiIcon,
    label: &str,
    color: Color32,
    enabled: bool,
    tooltip: Option<&str>,
) -> bool {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 26.0), sense);
    if enabled && resp.hovered() {
        ui.painter().rect_filled(
            rect,
            Rounding::same(6.0),
            Color32::from_rgba_unmultiplied(255, 255, 255, 15),
        );
    }
    let ic_r = Rect::from_center_size(Pos2::new(rect.left() + 16.0, rect.center().y), Vec2::splat(13.0));
    paint_icon(ui.painter(), ic_r, icon, color);
    ui.painter().text(
        Pos2::new(rect.left() + 32.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        tr_ui(label),
        FontId::proportional(13.0),
        color,
    );
    let resp = if let Some(tip) = tooltip {
        resp.on_hover_text(tip)
    } else {
        resp
    };
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
    } else {
        false
    }
}

fn render_close_notice_modal(ctx: &egui::Context, state: &mut RewindUiState) {
    if !state.show_close_recording_notice {
        return;
    }

    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        state.show_close_recording_notice = false;
        return;
    }

    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let ac = accent.color();
    let screen = ctx.screen_rect();
    let modal_w = 430.0_f32.min(screen.width() - 48.0);
    let modal_h = 160.0_f32;
    let modal_rect = Rect::from_center_size(screen.center(), Vec2::new(modal_w, modal_h));

    egui::Area::new(Id::new("close_recording_notice"))
        .order(Order::Tooltip)
        .fixed_pos(screen.left_top())
        .show(ctx, |ui| {
            ui.set_min_size(screen.size());
            ui.set_max_size(screen.size());
            let _ = ui.interact(screen, Id::new("close_notice_backdrop"), Sense::click());
            ui.painter().rect_filled(
                screen,
                Rounding::ZERO,
                Color32::from_rgba_unmultiplied(6, 8, 13, 195),
            );

            ui.painter().rect_filled(
                modal_rect,
                Rounding::same(14.0),
                Color32::from_rgba_unmultiplied(15, 19, 27, 250),
            );
            ui.painter().rect_stroke(
                modal_rect,
                Rounding::same(14.0),
                Stroke::new(1.2_f32, ac),
            );

            ui.allocate_new_ui(
                egui::UiBuilder::new().max_rect(modal_rect.shrink2(Vec2::new(22.0, 18.0))),
                |ui| {
                    ui.vertical(|ui| {
                        let (notice_title, notice_body) = if state.snapshot.recording_active {
                            (
                                "Manual recording is active",
                                "Closing this window keeps Rewind recording in your system tray until you stop it via hotkey or tray menu.",
                            )
                        } else {
                            (
                                "Rewind is still running",
                                "Closing this window keeps Rewind running in your system tray so your hotkeys stay active. Open it anytime from the tray icon.",
                            )
                        };
                        ui.label(
                            RichText::new(tr_ui(notice_title))
                                .size(16.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(tr_ui(notice_body))
                                .size(13.0)
                                .color(TEXT_MUTED),
                        );
                        ui.add_space(16.0);
                        let chk_id = Id::new("dont_remind_close_chk");
                        let mut dont_remind = ui
                            .ctx()
                            .data_mut(|d| d.get_temp::<bool>(chk_id).unwrap_or(false));
                        ui.horizontal_centered(|ui| {
                            let (c_rect, c_resp) =
                                ui.allocate_exact_size(Vec2::new(166.0, 32.0), Sense::click());
                            let box_r = Rect::from_center_size(
                                Pos2::new(c_rect.left() + 9.0, c_rect.center().y),
                                Vec2::splat(16.0),
                            );
                            ui.painter().rect_filled(
                                box_r,
                                Rounding::same(4.0),
                                if dont_remind { ac } else { pill_bg() },
                            );
                            ui.painter().rect_stroke(
                                box_r,
                                Rounding::same(4.0),
                                Stroke::new(1.0_f32, if dont_remind { ac } else { border_col() }),
                            );
                            if dont_remind {
                                paint_icon(
                                    ui.painter(),
                                    box_r.shrink(3.0),
                                    UiIcon::Check,
                                    contrasting_fg(ac),
                                );
                            }
                            ui.painter().text(
                                Pos2::new(box_r.right() + 8.0, c_rect.center().y),
                                egui::Align2::LEFT_CENTER,
                                tr_ui("Don't remind me again"),
                                FontId::proportional(12.0),
                                TEXT_MUTED,
                            );
                            if c_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                dont_remind = !dont_remind;
                                ui.ctx().data_mut(|d| d.insert_temp(chk_id, dont_remind));
                            }

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 10.0;
                                let ok_fg = contrasting_fg(ac);
                                if modal_action_pill(
                                    ui,
                                    UiIcon::Check,
                                    "Okay",
                                    ok_fg,
                                    ac,
                                    ac,
                                    ok_fg,
                                ) {
                                    if dont_remind {
                                        state.snapshot.config.suppress_recording_close_prompt =
                                            true;
                                        state.push_config_update(ctx.input(|i| i.time));
                                    }
                                    state.show_close_recording_notice = false;
                                    state.allow_close_now = true;
                                    ctx.send_viewport_cmd(ViewportCommand::Close);
                                }
                                if modal_action_pill(
                                    ui,
                                    UiIcon::Close,
                                    "Cancel",
                                    TEXT_PRIMARY,
                                    pill_bg(),
                                    border_col(),
                                    TEXT_MUTED,
                                ) {
                                    state.show_close_recording_notice = false;
                                }
                            });
                        });
                    });
                },
            );
        });
}

fn paint_desktop_badge(painter: &egui::Painter, rect: Rect, color: Color32) {
    let s = rect.width().min(rect.height());
    let b = Rect::from_center_size(rect.center(), Vec2::splat(s));
    let x0 = b.left() + s * 0.04;
    let x1 = b.right() - s * 0.04;
    let r = (s * 0.10).clamp(1.2, 3.0);

    let top_rect = Rect::from_min_max(
        Pos2::new(x0, b.top() + s * 0.08),
        Pos2::new(x1, b.top() + s * 0.63),
    );
    painter.rect_filled(
        top_rect,
        Rounding {
            nw: r,
            ne: r,
            sw: 0.0,
            se: 0.0,
        },
        color,
    );

    let chin_rect = Rect::from_min_max(
        Pos2::new(x0, b.top() + s * 0.71),
        Pos2::new(x1, b.top() + s * 0.81),
    );
    painter.rect_filled(
        chin_rect,
        Rounding {
            nw: 0.0,
            ne: 0.0,
            sw: r,
            se: r,
        },
        color,
    );

    let cx = b.center().x;
    let stand = vec![
        Pos2::new(cx - s * 0.14, b.top() + s * 0.81),
        Pos2::new(cx + s * 0.14, b.top() + s * 0.81),
        Pos2::new(cx + s * 0.21, b.top() + s * 0.96),
        Pos2::new(cx - s * 0.21, b.top() + s * 0.96),
    ];
    painter.add(egui::Shape::convex_polygon(stand, color, Stroke::NONE));
}

fn paint_game_badge(
    ui: &mut Ui,
    state: &mut RewindUiState,
    rect: Rect,
    game_name: &str,
    accent: Color32,
) {
    if game_name.eq_ignore_ascii_case("Desktop") {
        paint_desktop_badge(ui.painter(), rect, Color32::from_rgb(186, 196, 214));
        return;
    }
    if game_name.eq_ignore_ascii_case("Rewind") {
        if let Some(tex) = &state.app_icon_texture {
            paint_rounded_image(
                ui.painter(),
                tex.id(),
                rect,
                Rounding::same(rect.width().min(rect.height()) * 0.22),
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
            return;
        }
    }
    if let Some(tex) = state.get_or_fetch_game_icon(ui.ctx(), game_name) {
        let rad = rect.width().min(rect.height()) * 0.5;
        paint_rounded_image(
            ui.painter(),
            tex.id(),
            rect,
            Rounding::same(rad),
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
        ui.painter().circle_stroke(
            rect.center(),
            rad,
            Stroke::new(0.8_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 28)),
        );
    } else {
        paint_game_badge_initial(ui.painter(), rect, game_name, accent);
    }
}

fn paint_preload_overlay(painter: &egui::Painter, rect: Rect, _pct: f32, accent: Color32) {
    let t = painter.ctx().input(|i| i.time);
    painter
        .ctx()
        .request_repaint_after(std::time::Duration::from_millis(16));

    painter.rect_filled(
        rect,
        Rounding::same(10.0),
        Color32::from_rgba_unmultiplied(8, 10, 14, 115),
    );

    let center = rect.center() - Vec2::new(0.0, 12.0);
    let r = 20.0_f32;
    painter.circle_stroke(
        center,
        r,
        Stroke::new(3.5_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 20)),
    );

    let tau = std::f32::consts::TAU;
    let base_rot = ((t / 2.0) as f32).fract() * tau;
    let phase = ((t / 1.45) as f32).fract();
    let ease = |x: f32| {
        let x = x.clamp(0.0, 1.0);
        x * x * (3.0 - 2.0 * x)
    };
    let (arc_span, arc_off) = if phase < 0.5 {
        let u = ease(phase * 2.0);
        (0.03 + u * 0.60, u * 0.24)
    } else {
        let u = ease((phase - 0.5) * 2.0);
        (0.63 - u * 0.60, 0.24 + u * 0.76)
    };

    let start_a = base_rot + arc_off * tau;
    let sweep = arc_span * tau;
    let steps = 32_usize;
    let pts: Vec<Pos2> = (0..=steps)
        .map(|i| {
            let a = start_a + (i as f32 / steps as f32) * sweep;
            Pos2::new(center.x + a.cos() * r, center.y + a.sin() * r)
        })
        .collect();
    if let (Some(&first), Some(&last)) = (pts.first(), pts.last()) {
        painter.circle_filled(first, 1.75, accent);
        painter.circle_filled(last, 1.75, accent);
    }
    painter.add(egui::Shape::line(pts, Stroke::new(3.5_f32, accent)));

    painter.text(
        center + Vec2::new(0.0, 36.0),
        egui::Align2::CENTER_CENTER,
        "Loading",
        FontId::proportional(13.0),
        TEXT_MUTED,
    );
}

fn render_rename_clip_modal(ctx: &egui::Context, state: &mut RewindUiState, now_secs: f64) {
    let Some((clip_id, mut buf)) = state.rename_modal_clip.take() else {
        return;
    };

    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        state.rename_modal_just_opened = false;
        return;
    }

    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let ac = accent.color();
    let screen = ctx.screen_rect();
    let modal_w = 410.0_f32.min(screen.width() - 48.0);
    let modal_h = 166.0_f32;
    let modal_rect = Rect::from_center_size(screen.center(), Vec2::new(modal_w, modal_h));
    let mut keep_open = true;

    egui::Area::new(Id::new("rename_clip_modal"))
        .order(Order::Tooltip)
        .fixed_pos(screen.left_top())
        .show(ctx, |ui| {
            ui.set_min_size(screen.size());
            ui.set_max_size(screen.size());
            let _ = ui.interact(screen, Id::new("rename_clip_backdrop"), Sense::click());
            ui.painter().rect_filled(
                screen,
                Rounding::ZERO,
                Color32::from_rgba_unmultiplied(6, 8, 13, 195),
            );

            ui.painter().rect_filled(
                modal_rect,
                Rounding::same(14.0),
                Color32::from_rgba_unmultiplied(15, 19, 27, 250),
            );
            ui.painter().rect_stroke(
                modal_rect,
                Rounding::same(14.0),
                Stroke::new(1.2_f32, ac),
            );

            ui.allocate_new_ui(
                egui::UiBuilder::new().max_rect(modal_rect.shrink2(Vec2::new(22.0, 18.0))),
                |ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(tr_ui("Edit Clip Name"))
                                .size(16.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.add_space(12.0);
                        let resp = ui.add(
                            TextEdit::singleline(&mut buf)
                                .desired_width(ui.available_width())
                                .font(FontId::proportional(13.0)),
                        );
                        if state.rename_modal_just_opened {
                            resp.request_focus();
                            state.rename_modal_just_opened = false;
                        }
                        ui.add_space(16.0);
                        let enter = ui.input(|i| i.key_pressed(Key::Enter));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            let ok_fg = contrasting_fg(ac);
                            let save_clicked = modal_action_pill(
                                ui,
                                UiIcon::Check,
                                "Save",
                                ok_fg,
                                ac,
                                ac,
                                ok_fg,
                            );
                            if (save_clicked || enter) && !buf.trim().is_empty() {
                                state.dispatch_ipc(
                                    IpcRequest::RenameClip {
                                        id: clip_id,
                                        title: buf.trim().to_owned(),
                                    },
                                    now_secs,
                                );
                                keep_open = false;
                            }
                            if modal_action_pill(
                                ui,
                                UiIcon::Close,
                                "Cancel",
                                TEXT_PRIMARY,
                                pill_bg(),
                                border_col(),
                                TEXT_MUTED,
                            ) {
                                keep_open = false;
                            }
                        });
                    });
                },
            );
        });

    if keep_open {
        state.rename_modal_clip = Some((clip_id, buf));
    }
}

fn format_bytes_human(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.1} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    } else {
        format!("{:.0} MB", (bytes as f64 / (1024.0 * 1024.0)).max(1.0))
    }
}

fn shadcn_button(
    ui: &mut Ui,
    label: &str,
    primary: bool,
    enabled: bool,
    size: Vec2,
) -> bool {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let hovered = enabled && resp.hovered();
    let (bg, border, fg) = if !enabled {
        (
            Color32::from_rgb(24, 24, 27),
            Color32::from_rgb(39, 39, 42),
            Color32::from_rgb(113, 113, 122),
        )
    } else if primary {
        (
            if hovered {
                Color32::from_rgb(228, 228, 231)
            } else {
                Color32::from_rgb(250, 250, 250)
            },
            Color32::TRANSPARENT,
            Color32::from_rgb(9, 9, 11),
        )
    } else {
        (
            if hovered {
                Color32::from_rgb(39, 39, 42)
            } else {
                Color32::from_rgb(24, 24, 27)
            },
            Color32::from_rgb(39, 39, 42),
            Color32::from_rgb(244, 244, 245),
        )
    };
    ui.painter().rect_filled(rect, Rounding::same(6.0), bg);
    if border != Color32::TRANSPARENT {
        ui.painter()
            .rect_stroke(rect, Rounding::same(6.0), Stroke::new(1.0_f32, border));
    }
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        FontId::proportional(12.0),
        fg,
    );
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
    } else {
        false
    }
}

fn render_external_import_body(
    ui: &mut Ui,
    state: &mut RewindUiState,
    ac: Color32,
    now_secs: f64,
    close_on_import: bool,
) {
    let zinc_border = Color32::from_rgb(39, 39, 42);
    let zinc_muted = Color32::from_rgb(161, 161, 170);

    if state.external_sources.is_empty() {
        let (empty_rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 92.0), Sense::hover());
        ui.painter().rect_filled(
            empty_rect,
            Rounding::same(8.0),
            Color32::from_rgb(15, 15, 18),
        );
        ui.painter().rect_stroke(
            empty_rect,
            Rounding::same(8.0),
            Stroke::new(1.0_f32, zinc_border),
        );
        ui.painter().text(
            Pos2::new(empty_rect.center().x, empty_rect.center().y - 9.0),
            egui::Align2::CENTER_CENTER,
            tr_ui("No external clippers detected"),
            FontId::proportional(13.0),
            Color32::from_rgb(228, 228, 231),
        );
        ui.painter().text(
            Pos2::new(empty_rect.center().x, empty_rect.center().y + 11.0),
            egui::Align2::CENTER_CENTER,
            tr_ui("Checked Medal, ShadowPlay, OBS, SteelSeries, Outplayed, and Game Bar"),
            FontId::proportional(11.0),
            zinc_muted,
        );
    } else {
        egui::ScrollArea::vertical()
            .max_height(210.0)
            .show(ui, |ui| {
                for i in 0..state.external_sources.len() {
                    let src = state.external_sources[i].clone();
                    let checked = state.external_selected.get(i).copied().unwrap_or(true);
                    let preview_open = state.external_preview_idx == Some(i);
                    let row_w = ui.available_width();
                    let (row_rect, row_resp) =
                        ui.allocate_exact_size(Vec2::new(row_w, 54.0), Sense::click());

                    let prev_lbl = tr_ui(if preview_open { "Hide" } else { "Preview" });
                    let prev_w = 60.0_f32;
                    let prev_rect = Rect::from_center_size(
                        Pos2::new(row_rect.right() - prev_w * 0.5 - 12.0, row_rect.center().y),
                        Vec2::new(prev_w, 26.0),
                    );
                    let prev_resp = ui.interact(
                        prev_rect,
                        Id::new(("ext_prev_btn", i)),
                        Sense::click(),
                    );
                    let hovered = row_resp.hovered() && !prev_resp.hovered();
                    let row_bg = if checked {
                        Color32::from_rgb(24, 24, 27)
                    } else if hovered {
                        Color32::from_rgb(20, 20, 24)
                    } else {
                        Color32::from_rgb(14, 14, 17)
                    };
                    let row_stroke = if checked {
                        Color32::from_rgb(63, 63, 70)
                    } else {
                        zinc_border
                    };
                    ui.painter().rect_filled(row_rect, Rounding::same(8.0), row_bg);
                    ui.painter()
                        .rect_stroke(row_rect, Rounding::same(8.0), Stroke::new(1.0_f32, row_stroke));

                    let chk_rect = Rect::from_center_size(
                        Pos2::new(row_rect.left() + 22.0, row_rect.center().y),
                        Vec2::splat(16.0),
                    );
                    if checked {
                        ui.painter().rect_filled(
                            chk_rect,
                            Rounding::same(4.0),
                            Color32::from_rgb(250, 250, 250),
                        );
                        paint_icon(
                            ui.painter(),
                            chk_rect.shrink(3.0),
                            UiIcon::Check,
                            Color32::from_rgb(9, 9, 11),
                        );
                    } else {
                        ui.painter().rect_stroke(
                            chk_rect,
                            Rounding::same(4.0),
                            Stroke::new(1.2_f32, Color32::from_rgb(82, 82, 91)),
                        );
                    }

                    let text_x = row_rect.left() + 42.0;
                    ui.painter().text(
                        Pos2::new(text_x, row_rect.top() + 18.0),
                        egui::Align2::LEFT_CENTER,
                        &src.app_name,
                        FontId::proportional(13.0),
                        Color32::from_rgb(250, 250, 250),
                    );
                    let badge_txt = format!(
                        "{} clips • {}",
                        src.clip_count,
                        format_bytes_human(src.total_bytes)
                    );
                    let badge_w = (badge_txt.len() as f32 * 6.4 + 18.0).max(86.0);
                    let badge_rect = Rect::from_center_size(
                        Pos2::new(prev_rect.left() - badge_w * 0.5 - 8.0, row_rect.center().y),
                        Vec2::new(badge_w, 24.0),
                    );
                    let folder_fit = fit_text_width(
                        ui.painter(),
                        src.folder.to_string_lossy().as_ref(),
                        FontId::proportional(11.0),
                        (badge_rect.left() - text_x - 8.0).max(40.0),
                    );
                    ui.painter().text(
                        Pos2::new(text_x, row_rect.top() + 36.0),
                        egui::Align2::LEFT_CENTER,
                        folder_fit,
                        FontId::proportional(11.0),
                        Color32::from_rgb(161, 161, 170),
                    );
                    ui.painter().rect_filled(
                        badge_rect,
                        Rounding::same(6.0),
                        Color32::from_rgb(39, 39, 42),
                    );
                    ui.painter().text(
                        badge_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        badge_txt,
                        FontId::proportional(11.0),
                        Color32::from_rgb(228, 228, 231),
                    );

                    ui.painter().rect_filled(
                        prev_rect,
                        Rounding::same(6.0),
                        if prev_resp.hovered() {
                            Color32::from_rgb(48, 48, 54)
                        } else {
                            Color32::from_rgb(24, 24, 27)
                        },
                    );
                    ui.painter().rect_stroke(
                        prev_rect,
                        Rounding::same(6.0),
                        Stroke::new(1.0_f32, zinc_border),
                    );
                    ui.painter().text(
                        prev_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        prev_lbl,
                        FontId::proportional(11.0),
                        Color32::from_rgb(228, 228, 231),
                    );

                    if prev_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        state.external_preview_idx = if preview_open { None } else { Some(i) };
                    } else if row_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        if let Some(slot) = state.external_selected.get_mut(i) {
                            *slot = !checked;
                        }
                    }

                    if preview_open {
                        ui.add_space(4.0);
                        egui::Frame::none()
                            .fill(Color32::from_rgb(13, 13, 16))
                            .stroke(Stroke::new(1.0_f32, zinc_border))
                            .rounding(Rounding::same(8.0))
                            .inner_margin(Margin::symmetric(10.0, 8.0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                for clip in src.clips.iter().take(25) {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(&clip.file_name)
                                                .size(11.0)
                                                .color(Color32::from_rgb(228, 228, 231)),
                                        );
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            ui.label(
                                                RichText::new(format_bytes_human(clip.size_bytes))
                                                    .size(11.0)
                                                    .color(Color32::from_rgb(161, 161, 170)),
                                            );
                                            ui.add_space(6.0);
                                            ui.label(
                                                RichText::new(format!("-> {}", clip.target_game))
                                                    .size(11.0)
                                                    .color(ac),
                                            );
                                        });
                                    });
                                }
                                if src.clips.len() > 25 {
                                    ui.label(
                                        RichText::new(format!("+ {} more clip(s)", src.clips.len() - 25))
                                            .size(11.0)
                                            .color(zinc_muted),
                                    );
                                }
                            });
                    }
                    ui.add_space(6.0);
                }
            });
    }

    ui.add_space(10.0);
    let div_y = ui.cursor().top();
    ui.painter().line_segment(
        [
            Pos2::new(ui.available_rect_before_wrap().left(), div_y),
            Pos2::new(ui.available_rect_before_wrap().right(), div_y),
        ],
        Stroke::new(1.0_f32, zinc_border),
    );
    ui.add_space(14.0);

    ui.horizontal(|ui| {
        toggle_switch(
            ui,
            "ext_import_move_sw",
            &mut state.external_move_files,
            ac,
        );
        ui.add_space(6.0);
        ui.label(
            RichText::new(tr_ui("Move files"))
                .size(12.0)
                .color(Color32::from_rgb(228, 228, 231)),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let selected_folders: Vec<String> = state
                .external_sources
                .iter()
                .enumerate()
                .filter_map(|(i, s)| {
                    if state.external_selected.get(i).copied().unwrap_or(false) {
                        Some(s.folder.to_string_lossy().into_owned())
                    } else {
                        None
                    }
                })
                .collect();
            let sel_clips: usize = state
                .external_sources
                .iter()
                .enumerate()
                .filter_map(|(i, s)| {
                    if state.external_selected.get(i).copied().unwrap_or(false) {
                        Some(s.clip_count)
                    } else {
                        None
                    }
                })
                .sum();
            let imp_lbl = if sel_clips > 0 {
                format!("Import ({sel_clips})")
            } else {
                "Import Selected".to_owned()
            };
            if shadcn_button(
                ui,
                &imp_lbl,
                true,
                !selected_folders.is_empty(),
                Vec2::new(124.0, 34.0),
            ) {
                state.send_async(IpcRequest::ImportExternalClips {
                    folders: selected_folders,
                    move_files: state.external_move_files,
                });
                if close_on_import {
                    state.show_import_modal = false;
                }
            }
            ui.add_space(8.0);
            if shadcn_button(ui, "Browse Folder", false, true, Vec2::new(112.0, 34.0)) {
                if let Some(folder) = rewind::win_ffi::pick_folder_dialog("") {
                    if let Some(src) = rewind::library::inspect_clip_folder(
                        "Custom Folder",
                        std::path::Path::new(&folder),
                    ) {
                        if !state.external_sources.iter().any(|s| s.folder == src.folder) {
                            state.external_sources.push(src);
                            state.external_selected.push(true);
                        }
                    } else {
                        state.status_banner = Some((
                            "No .mp4 or .mkv clips found in that folder".to_owned(),
                            now_secs,
                        ));
                    }
                }
            }
        });
    });
}

fn render_import_modal(ctx: &egui::Context, state: &mut RewindUiState, now_secs: f64) {
    if !state.show_import_modal {
        return;
    }
    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        state.show_import_modal = false;
        return;
    }
    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let ac = accent.color();
    let screen = ctx.screen_rect();
    let target_h = if state.external_sources.is_empty() {
        262.0
    } else if state.external_preview_idx.is_some() {
        410.0
    } else {
        (190.0 + (state.external_sources.len().min(3) as f32) * 60.0).min(360.0)
    };
    let card_h = ctx.animate_value_with_time(Id::new("import_modal_h"), target_h, 0.18);
    let mod_t = anim_open_progress(ctx, Id::new("import_modal_open"), 1, now_secs, 0.18);
    let card_rect = Rect::from_center_size(
        screen.center() + Vec2::new(0.0, (1.0 - mod_t) * 10.0),
        Vec2::new(540.0, card_h),
    );

    egui::Area::new(Id::new("rewind_import_modal"))
        .order(Order::Foreground)
        .fixed_pos(screen.left_top())
        .show(ctx, |ui| {
            ui.set_min_size(screen.size());
            ui.set_max_size(screen.size());
            ui.painter()
                .rect_filled(screen, Rounding::ZERO, Color32::from_rgba_unmultiplied(0, 0, 0, (195.0 * mod_t) as u8));
            let _ = ui.interact(screen, Id::new("import_modal_bg"), Sense::click());
            ui.painter().rect_filled(
                card_rect,
                Rounding::same(12.0),
                Color32::from_rgb(9, 9, 11),
            );
            ui.painter().rect_stroke(
                card_rect,
                Rounding::same(12.0),
                Stroke::new(1.0_f32, Color32::from_rgb(39, 39, 42)),
            );
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(card_rect.shrink(24.0)), |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(tr_ui("Import from Another Clipper"))
                            .size(16.0)
                            .strong()
                            .color(Color32::from_rgb(250, 250, 250)),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (cr, cresp) =
                            ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                        if cresp.hovered() {
                            ui.painter().rect_filled(
                                cr,
                                Rounding::same(6.0),
                                Color32::from_rgb(39, 39, 42),
                            );
                        }
                        paint_icon(
                            ui.painter(),
                            cr.shrink(7.5),
                            UiIcon::Close,
                            Color32::from_rgb(161, 161, 170),
                        );
                        if cresp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            state.show_import_modal = false;
                        }
                    });
                });
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Select detected folders to copy or move into your Rewind library.")
                        .size(12.0)
                        .color(Color32::from_rgb(161, 161, 170)),
                );
                ui.add_space(16.0);
                render_external_import_body(ui, state, ac, now_secs, true);
            });
        });
}

fn render_onboarding_and_tour(ctx: &egui::Context, state: &mut RewindUiState, now_secs: f64) {
    if !state.daemon_connected {
        return;
    }
    if state.snapshot.config.onboarding_completed
        && !state.force_onboarding_preview
        && state.tour_step.is_none()
    {
        return;
    }

    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let ac = accent.color();
    let screen = ctx.screen_rect();

    if let Some(tour_idx) = state.tour_step {
        let t = anim_open_progress(ctx, Id::new("tour_step_anim"), tour_idx as u64, now_secs, 0.22);
        let first_clip_rect = ctx
            .data(|d| d.get_temp::<Rect>(Id::new("tour_first_clip_rect")))
            .unwrap_or_else(|| Rect::from_center_size(screen.center(), Vec2::new(300.0, 180.0)));
        let (target_rect, title, body) = match tour_idx {
            0 => (
                Rect::from_min_max(
                    Pos2::new(screen.left() + 102.0, screen.top() + 5.0),
                    Pos2::new(
                        (screen.right() - 102.0).max(screen.left() + 260.0),
                        screen.top() + 41.0,
                    ),
                ),
                "Capture & Instant Replay",
                "Choose your capture source, replay length, and toggle Instant Replay on or off anytime.",
            ),
            1 => (
                Rect::from_min_max(
                    Pos2::new(screen.left() + 5.0, screen.top() + 54.0),
                    Pos2::new(screen.left() + 49.0, screen.top() + 236.0),
                ),
                "Games & Clip Library",
                "Browse your games on Home, filter All Clips or Favorites, and right-click any clip for quick actions.",
            ),
            2 => (
                first_clip_rect,
                "Clip Editor & Exports",
                "Click any clip to trim frame-by-frame or choose an export preset; longer clips export at reduced quality.",
            ),
            _ => (
                Rect::from_min_max(
                    Pos2::new(screen.left() + 5.0, (screen.bottom() - 54.0).max(120.0)),
                    Pos2::new(screen.left() + 49.0, (screen.bottom() - 10.0).max(164.0)),
                ),
                "Settings & Customization",
                "Configure hotkeys, 120fps quality, custom games, or replay this tour whenever you want.",
            ),
        };

        let card_w = 348.0_f32;
        let card_h = 204.0_f32;
        let card_pos = match tour_idx {
            0 => Pos2::new(
                (target_rect.center().x - card_w * 0.5)
                    .clamp(24.0, (screen.right() - card_w - 24.0).max(24.0)),
                target_rect.bottom() + 16.0 + (1.0 - t) * 10.0,
            ),
            1 => Pos2::new(
                (target_rect.right() + 18.0).min((screen.right() - card_w - 24.0).max(24.0)),
                target_rect.top() + (1.0 - t) * 10.0,
            ),
            2 => {
                if target_rect.right() + 20.0 + card_w <= screen.right() - 16.0 {
                    Pos2::new(
                        target_rect.right() + 20.0,
                        target_rect
                            .top()
                            .clamp(64.0, (screen.bottom() - card_h - 20.0).max(64.0))
                            + (1.0 - t) * 10.0,
                    )
                } else {
                    Pos2::new(
                        (target_rect.center().x - card_w * 0.5)
                            .clamp(24.0, (screen.right() - card_w - 24.0).max(24.0)),
                        (target_rect.bottom() + 16.0)
                            .min((screen.bottom() - card_h - 20.0).max(64.0))
                            + (1.0 - t) * 10.0,
                    )
                }
            }
            _ => Pos2::new(
                (target_rect.right() + 18.0).min((screen.right() - card_w - 24.0).max(24.0)),
                (target_rect.bottom() - card_h).max(24.0) + (1.0 - t) * 10.0,
            ),
        };
        let card_rect = Rect::from_min_size(card_pos, Vec2::new(card_w, card_h));

        egui::Area::new(Id::new("rewind_tour_overlay"))
            .order(Order::Tooltip)
            .fixed_pos(screen.left_top())
            .show(ctx, |ui| {
                ui.set_min_size(screen.size());
                ui.set_max_size(screen.size());
                let _ = ui.interact(screen, Id::new("tour_backdrop"), Sense::click());
                paint_tour_spotlight(ui.painter(), screen, target_rect, ac, t);

                ui.painter().rect_filled(
                    card_rect,
                    Rounding::same(18.0),
                    Color32::from_rgba_unmultiplied(16, 20, 30, (248.0 * t) as u8),
                );
                ui.painter().rect_stroke(
                    card_rect,
                    Rounding::same(18.0),
                    Stroke::new(
                        1.0_f32,
                        Color32::from_rgba_unmultiplied(255, 255, 255, (32.0 * t) as u8),
                    ),
                );

                ui.allocate_new_ui(
                    egui::UiBuilder::new().max_rect(card_rect.shrink(18.0)),
                    |ui| {
                        ui.set_opacity(t);
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!("{}  {} / 4", tr_ui("TOUR"), tour_idx + 1))
                                        .size(11.0)
                                        .strong()
                                        .color(ac),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let skip = ui.add(
                                        egui::Label::new(
                                            RichText::new(tr_ui("Skip")).size(12.0).color(TEXT_MUTED),
                                        )
                                        .sense(Sense::click()),
                                    );
                                    if skip.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                        state.tour_step = None;
                                        state.active_tab = NavTab::Home;
                                        if !state.snapshot.config.onboarding_completed {
                                            state.snapshot.config.onboarding_completed = true;
                                            state.push_config_update(ctx.input(|i| i.time));
                                        }
                                    }
                                });
                            });
                            ui.add_space(6.0);
                            ui.label(RichText::new(tr_ui(title)).size(16.0).strong().color(TEXT_PRIMARY));
                            ui.add_space(6.0);
                            ui.label(RichText::new(tr_ui(body)).size(13.0).color(TEXT_MUTED));
                            ui.add_space(16.0);
                            ui.horizontal(|ui| {
                                for i in 0..4 {
                                    let col = if i == tour_idx { ac } else { border_bright() };
                                    let w = if i == tour_idx { 16.0 } else { 6.0 };
                                    let (dr, _) =
                                        ui.allocate_exact_size(Vec2::new(w, 6.0), Sense::hover());
                                    ui.painter().rect_filled(dr, Rounding::same(3.0), col);
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let next_lbl = if tour_idx == 3 { "Get Started" } else { "Next" };
                                    if onboarding_pill(ui, next_lbl, true, ac) {
                                        if tour_idx >= 3 {
                                            state.tour_step = None;
                                            state.active_tab = NavTab::Home;
                                            if !state.snapshot.config.onboarding_completed {
                                                state.snapshot.config.onboarding_completed = true;
                                                state.push_config_update(ctx.input(|i| i.time));
                                            }
                                        } else {
                                            let next = tour_idx + 1;
                                            state.tour_step = Some(next);
                                            state.active_tab = match next {
                                                1 | 2 => NavTab::AllClips,
                                                3 => NavTab::Settings,
                                                _ => NavTab::Home,
                                            };
                                        }
                                    }
                                    if tour_idx > 0 {
                                        ui.add_space(6.0);
                                        if onboarding_pill(ui, "Back", false, ac) {
                                            let prev = tour_idx - 1;
                                            state.tour_step = Some(prev);
                                            state.active_tab = match prev {
                                                1 | 2 => NavTab::AllClips,
                                                3 => NavTab::Settings,
                                                _ => NavTab::Home,
                                            };
                                        }
                                    }
                                });
                            });
                        });
                    },
                );
            });
        return;
    }

    let step = state.onboarding_step.min(3);
    let t = anim_open_progress(
        ctx,
        Id::new("onboarding_modal_open"),
        1,
        now_secs,
        0.22,
    );
    let (prev_step, step_t, raw_step, slide_dir, need_repaint) = ctx.data_mut(|d| {
        let entry = d.get_temp_mut_or_insert_with(
            Id::new("onboarding_step_slide"),
            || (step, step, now_secs - 1.0, 1.0_f32),
        );
        if entry.0 != step {
            let dir = if step > entry.0 { 1.0_f32 } else { -1.0_f32 };
            *entry = (step, entry.0, now_secs, dir);
        }
        let raw = ((now_secs - entry.2) as f32 / 0.26).clamp(0.0, 1.0);
        let inv = 1.0 - raw;
        let ease = 1.0 - inv * inv * inv * inv;
        (entry.1, ease, raw, entry.3, raw < 1.0)
    });
    if need_repaint {
        ctx.request_repaint();
    }
    let in_dx = slide_dir * (1.0 - step_t) * 22.0;
    let in_alpha = (raw_step * 1.4).clamp(0.0, 1.0);
    let out_dx = -slide_dir * step_t * 22.0;
    let out_alpha = (1.0 - raw_step * 1.9).clamp(0.0, 1.0);
    let card_w = 488.0_f32.min(screen.width() - 48.0);
    let target_h = match step {
        0..=2 => 554.0_f32,
        _ => 420.0_f32,
    };
    let card_h = ctx.animate_value_with_time(Id::new("onboarding_card_h"), target_h, 0.24);
    let card_center = screen.center() + Vec2::new(0.0, (1.0 - t) * 10.0);
    let card_rect = Rect::from_center_size(card_center, Vec2::new(card_w, card_h));

    egui::Area::new(Id::new("rewind_onboarding_modal"))
        .order(Order::Tooltip)
        .fixed_pos(screen.left_top())
        .show(ctx, |ui| {
            ui.set_min_size(screen.size());
            ui.set_max_size(screen.size());
            let _ = ui.interact(screen, Id::new("onboard_backdrop"), Sense::click());
            ui.painter().rect_filled(
                screen,
                Rounding::ZERO,
                Color32::from_rgba_unmultiplied(6, 7, 10, (218.0 * t) as u8),
            );
            let modal_shadow = Shadow {
                offset: Vec2::new(0.0, 22.0),
                blur: 54.0,
                spread: 4.0,
                color: Color32::from_rgba_unmultiplied(0, 0, 0, (210.0 * t) as u8),
            };
            ui.painter()
                .add(modal_shadow.as_shape(card_rect, Rounding::same(14.0)));
            ui.painter().rect_filled(
                card_rect,
                Rounding::same(14.0),
                Color32::from_rgba_unmultiplied(15, 16, 20, (252.0 * t) as u8),
            );
            let glow_h = 110.0_f32;
            let glow_rect = Rect::from_min_max(
                card_rect.left_top(),
                Pos2::new(card_rect.right(), card_rect.top() + glow_h),
            );
            let mut glow_mesh = egui::Mesh::default();
            let g_top = Color32::from_rgba_unmultiplied(ac.r(), ac.g(), ac.b(), (30.0 * t) as u8);
            let g_bot = Color32::TRANSPARENT;
            glow_mesh.colored_vertex(glow_rect.left_top(), g_top);
            glow_mesh.colored_vertex(glow_rect.right_top(), g_top);
            glow_mesh.colored_vertex(glow_rect.right_bottom(), g_bot);
            glow_mesh.colored_vertex(glow_rect.left_bottom(), g_bot);
            glow_mesh.add_triangle(0, 1, 2);
            glow_mesh.add_triangle(0, 2, 3);
            ui.painter()
                .with_clip_rect(card_rect.shrink(1.0))
                .add(Shape::mesh(glow_mesh));
            ui.painter().rect_stroke(
                card_rect,
                Rounding::same(14.0),
                Stroke::new(
                    1.0_f32,
                    Color32::from_rgba_unmultiplied(255, 255, 255, (28.0 * t) as u8),
                ),
            );

            let inner_rect = card_rect.shrink(26.0);
            ui.allocate_new_ui(
                egui::UiBuilder::new().max_rect(inner_rect),
                |ui| {
                    ui.set_opacity(t);
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            for i in 0..4 {
                                let w = ctx.animate_value_with_time(
                                    Id::new(("ob_prog_w", i)),
                                    if i == step { 24.0 } else { 8.0 },
                                    0.22,
                                );
                                let pt = ctx.animate_bool_with_time(
                                    Id::new(("ob_prog_on", i)),
                                    i == step,
                                    0.20,
                                );
                                let col = Color32::from_rgb(
                                    (48.0 + (ac.r() as f32 - 48.0) * pt) as u8,
                                    (50.0 + (ac.g() as f32 - 50.0) * pt) as u8,
                                    (58.0 + (ac.b() as f32 - 58.0) * pt) as u8,
                                );
                                let (dr, _) =
                                    ui.allocate_exact_size(Vec2::new(w, 4.0), Sense::hover());
                                ui.painter().rect_filled(dr, Rounding::same(2.0), col);
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let skip = ui.add(
                                    egui::Label::new(
                                        RichText::new(tr_ui("Skip Setup")).size(12.0).color(TEXT_DIM),
                                    )
                                    .sense(Sense::click()),
                                );
                                if skip.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                    state.rebind_target = RebindTarget::None;
                                    state.force_onboarding_preview = false;
                                    state.snapshot.config.onboarding_completed = true;
                                    state.push_config_update(now_secs);
                                }
                                ui.add_space(10.0);
                                let lang_code = match state.snapshot.config.language {
                                    rewind::config::AppLanguage::English => "EN",
                                    rewind::config::AppLanguage::Deutsch => "DE",
                                    rewind::config::AppLanguage::Greek => "EL",
                                };
                                let lang_resp = ui.add(
                                    egui::Label::new(
                                        RichText::new(lang_code).size(11.0).strong().color(TEXT_MUTED),
                                    )
                                    .sense(Sense::click()),
                                );
                                if lang_resp
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(state.snapshot.config.language.label())
                                    .clicked()
                                {
                                    let idx = rewind::config::AppLanguage::ALL
                                        .iter()
                                        .position(|l| *l == state.snapshot.config.language)
                                        .unwrap_or(0);
                                    state.snapshot.config.language = rewind::config::AppLanguage::ALL
                                        [(idx + 1) % rewind::config::AppLanguage::ALL.len()];
                                    state.push_config_update(now_secs);
                                }
                            });
                        });
                        ui.add_space(14.0);

                        let body_top = ui.cursor().top();
                        let body_bot = (inner_rect.bottom() - 44.0).max(body_top + 40.0);
                        let body_clip = Rect::from_min_max(
                            Pos2::new(card_rect.left() + 2.0, body_top),
                            Pos2::new(card_rect.right() - 2.0, body_bot),
                        );
                        let body_base = Rect::from_min_max(
                            Pos2::new(inner_rect.left(), body_top),
                            Pos2::new(inner_rect.right(), body_bot),
                        );
                        if need_repaint && prev_step != step && out_alpha > 0.01 {
                            ui.allocate_new_ui(
                                egui::UiBuilder::new().max_rect(body_base.translate(Vec2::new(out_dx, 0.0))),
                                |ui| {
                                    ui.set_clip_rect(body_clip);
                                    ui.set_opacity(t * out_alpha);
                                    ui.disable();
                                    render_onboarding_step_body(ui, ctx, state, prev_step, ac, now_secs);
                                },
                            );
                        }
                        ui.allocate_new_ui(
                            egui::UiBuilder::new().max_rect(body_base.translate(Vec2::new(in_dx, 0.0))),
                            |ui| {
                                ui.set_clip_rect(body_clip);
                                ui.set_opacity(t * in_alpha);
                                render_onboarding_step_body(ui, ctx, state, step, ac, now_secs);
                            },
                        );

                        ui.with_layout(Layout::bottom_up(Align::RIGHT), |ui| {
                            ui.horizontal(|ui| {
                                if step == 0 {
                                    if onboarding_pill(ui, "Continue", true, ac) {
                                        state.rebind_target = RebindTarget::None;
                                        state.onboarding_step = 1;
                                    }
                                } else if step == 1 || step == 2 {
                                    if onboarding_pill(ui, "Continue", true, ac) {
                                        state.rebind_target = RebindTarget::None;
                                        state.onboarding_step = step + 1;
                                    }
                                    ui.add_space(8.0);
                                    if onboarding_pill(ui, "Back", false, ac) {
                                        state.rebind_target = RebindTarget::None;
                                        state.onboarding_step = step - 1;
                                    }
                                } else {
                                    if onboarding_pill(ui, "Start Quick Tour", true, ac) {
                                        state.rebind_target = RebindTarget::None;
                                        state.force_onboarding_preview = false;
                                        state.snapshot.config.onboarding_completed = true;
                                        state.push_config_update(ctx.input(|i| i.time));
                                        state.tour_step = Some(0);
                                        state.active_tab = NavTab::Home;
                                    }
                                    ui.add_space(8.0);
                                    if onboarding_pill(ui, "Back", false, ac) {
                                        state.rebind_target = RebindTarget::None;
                                        state.onboarding_step = 2;
                                    }
                                }
                            });
                        });
                    });
                },
            );
        });
}

fn render_onboarding_step_body(
    ui: &mut Ui,
    ctx: &egui::Context,
    state: &mut RewindUiState,
    step: usize,
    ac: Color32,
    now_secs: f64,
) {
                                match step {
                            0 => {
                                let logo_key = Id::new("ob_logo_tex_entry");
                                let cached_logo =
                                    ctx.data(|d| d.get_temp::<(Color32, egui::TextureHandle)>(logo_key));
                                let logo_tex = match cached_logo {
                                    Some((prev_col, h)) if prev_col == ac => h,
                                    _ => {
                                        let rgba = rewind::app_icon::render_icon_rgba(ac, 96);
                                        let h = ctx.load_texture(
                                            "ob_logo_tex",
                                            egui::ColorImage::from_rgba_unmultiplied([96, 96], &rgba),
                                            TextureOptions::LINEAR,
                                        );
                                        ctx.data_mut(|d| {
                                            d.insert_temp(logo_key, (ac, h.clone()));
                                        });
                                        h
                                    }
                                };
                                let hk_disp = rewind::win_ffi::hotkey_display_label(
                                    &state.snapshot.config.hotkey_save_clip,
                                );
                                ui.horizontal(|ui| {
                                    let (lr, _) =
                                        ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
                                    ui.painter().circle_filled(
                                        lr.center(),
                                        20.0,
                                        Color32::from_rgba_unmultiplied(ac.r(), ac.g(), ac.b(), 34),
                                    );
                                    ui.painter().image(
                                        logo_tex.id(),
                                        lr,
                                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                        Color32::WHITE,
                                    );
                                    ui.add_space(8.0);
                                    ui.vertical(|ui| {
                                        ui.label(
                                            RichText::new(tr_ui("Never miss the clip."))
                                                .size(21.0)
                                                .strong()
                                                .color(TEXT_PRIMARY),
                                        );
                                        ui.add_space(2.0);
                                        ui.label(
                                            RichText::new(format!(
                                                "{} {hk_disp} {}",
                                                tr_ui("Zero bloat. Zero accounts. Hit"),
                                                tr_ui("when something crazy happens."),
                                            ))
                                            .size(12.0)
                                            .color(TEXT_MUTED),
                                        );
                                    });
                                });
                                ui.add_space(12.0);
                                let hw = state.snapshot.hardware.clone();
                                let pulse = ((now_secs * 2.8).sin() * 0.5 + 0.5) as f32;
                                ctx.request_repaint_after(std::time::Duration::from_millis(60));
                                egui::Frame::none()
                                    .fill(Color32::from_rgb(22, 23, 28))
                                    .stroke(Stroke::new(
                                        1.0_f32,
                                        Color32::from_rgba_unmultiplied(255, 255, 255, 20),
                                    ))
                                    .rounding(Rounding::same(10.0))
                                    .inner_margin(Margin::symmetric(14.0, 10.0))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.vertical(|ui| {
                                            ui.horizontal(|ui| {
                                                let (dot_r, _) =
                                                    ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                                                ui.painter().circle_filled(
                                                    dot_r.center(),
                                                    5.5 + pulse * 1.6,
                                                    Color32::from_rgba_unmultiplied(
                                                        REPLAY_GREEN.r(),
                                                        REPLAY_GREEN.g(),
                                                        REPLAY_GREEN.b(),
                                                        (45.0 + pulse * 45.0) as u8,
                                                    ),
                                                );
                                                ui.painter().circle_filled(
                                                    dot_r.center(),
                                                    3.6,
                                                    REPLAY_GREEN,
                                                );
                                                ui.label(
                                                    RichText::new(truncate_text(&hw.gpu_name, 26))
                                                        .size(12.5)
                                                        .strong()
                                                        .color(TEXT_PRIMARY),
                                                );
                                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                    let enc_txt = format!("{}  •  {}", hw.encoder_backend, tr_ui("READY"));
                                                    let enc_w = ui
                                                        .painter()
                                                        .layout_no_wrap(
                                                            enc_txt.clone(),
                                                            FontId::proportional(10.0),
                                                            REPLAY_GREEN,
                                                        )
                                                        .size()
                                                        .x
                                                        + 14.0;
                                                    let (er, _) = ui.allocate_exact_size(
                                                        Vec2::new(enc_w, 20.0),
                                                        Sense::hover(),
                                                    );
                                                    ui.painter().rect_filled(
                                                        er,
                                                        Rounding::same(5.0),
                                                        Color32::from_rgba_unmultiplied(16, 185, 129, 26),
                                                    );
                                                    ui.painter().rect_stroke(
                                                        er,
                                                        Rounding::same(5.0),
                                                        Stroke::new(1.0_f32, Color32::from_rgb(30, 96, 72)),
                                                    );
                                                    ui.painter().text(
                                                        er.center(),
                                                        egui::Align2::CENTER_CENTER,
                                                        enc_txt,
                                                        FontId::proportional(10.0),
                                                        Color32::from_rgb(167, 243, 208),
                                                    );
                                                });
                                            });
                                            ui.add_space(7.0);
                                            let (div_r, _) = ui.allocate_exact_size(
                                                Vec2::new(ui.available_width(), 1.0),
                                                Sense::hover(),
                                            );
                                            ui.painter().rect_filled(
                                                div_r,
                                                Rounding::ZERO,
                                                Color32::from_rgba_unmultiplied(255, 255, 255, 14),
                                            );
                                            ui.add_space(7.0);
                                            ui.horizontal(|ui| {
                                                let mic_on = state.snapshot.config.mic_enabled;
                                                let mic_col = if mic_on {
                                                    REPLAY_GREEN
                                                } else {
                                                    Color32::from_rgb(248, 113, 113)
                                                };
                                                let (ic_r, _) = ui.allocate_exact_size(
                                                    Vec2::splat(15.0),
                                                    Sense::hover(),
                                                );
                                                paint_icon(ui.painter(), ic_r, UiIcon::Mic, mic_col);
                                                if !mic_on {
                                                    ui.painter().line_segment(
                                                        [
                                                            Pos2::new(ic_r.left() + 1.5, ic_r.bottom() - 1.5),
                                                            Pos2::new(ic_r.right() - 1.5, ic_r.top() + 1.5),
                                                        ],
                                                        Stroke::new(1.4_f32, mic_col),
                                                    );
                                                }
                                                ui.add_space(2.0);
                                                ui.label(
                                                    RichText::new(tr_ui(if mic_on {
                                                        "Mic On"
                                                    } else {
                                                        "Mic Muted"
                                                    }))
                                                    .size(12.5)
                                                    .strong()
                                                    .color(TEXT_PRIMARY),
                                                );
                                                let devs = &state.snapshot.audio_inputs;
                                                let dev_lbl = truncate_text(&state.snapshot.config.mic_device, 24);
                                                if devs.len() > 1 {
                                                    let dev_resp = ui.add(
                                                        egui::Label::new(
                                                            RichText::new(format!("•  {dev_lbl}  ▾"))
                                                                .size(11.5)
                                                                .color(TEXT_MUTED),
                                                        )
                                                        .sense(Sense::click()),
                                                    );
                                                    if dev_resp
                                                        .on_hover_cursor(CursorIcon::PointingHand)
                                                        .on_hover_text(tr_ui("Click to switch microphone"))
                                                        .clicked()
                                                    {
                                                        let cur = devs
                                                            .iter()
                                                            .position(|d| *d == state.snapshot.config.mic_device)
                                                            .unwrap_or(0);
                                                        state.snapshot.config.mic_device =
                                                            devs[(cur + 1) % devs.len()].clone();
                                                        state.push_config_update(now_secs);
                                                    }
                                                } else {
                                                    ui.label(
                                                        RichText::new(format!("•  {dev_lbl}"))
                                                            .size(11.5)
                                                            .color(TEXT_MUTED),
                                                    );
                                                }
                                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                    let mut mic_val = state.snapshot.config.mic_enabled;
                                                    if toggle_switch(ui, "ob_mic_toggle", &mut mic_val, ac) {
                                                        state.snapshot.config.mic_enabled = mic_val;
                                                        state.dispatch_ipc(
                                                            IpcRequest::SetMicEnabled(mic_val),
                                                            now_secs,
                                                        );
                                                    }
                                                });
                                            });
                                        });
                                    });

                                ui.add_space(12.0);
                                ui.label(
                                    RichText::new(tr_ui("Capture Preset"))
                                        .size(12.5)
                                        .strong()
                                        .color(TEXT_PRIMARY),
                                );
                                ui.add_space(6.0);
                                let preset_gap = 8.0_f32;
                                let preset_w = ((ui.available_width() - preset_gap * 3.0) / 4.0).max(80.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = preset_gap;
                                    for (title, sub, res, fps, mbps, qp) in [
                                        ("Lite", "720p · 60", Resolution::P720, FrameRate::Fps60, 20, 22),
                                        ("Balanced", "1080p · 60", Resolution::P1080, FrameRate::Fps60, 40, 19),
                                        ("High", "1440p · 60", Resolution::P1440, FrameRate::Fps60, 55, 18),
                                        ("Max", "Native · 120", Resolution::Native, FrameRate::Fps120, 60, 16),
                                    ] {
                                        let sel = state.snapshot.config.resolution == res
                                            && state.snapshot.config.fps == fps;
                                        let (pr, presp) = ui.allocate_exact_size(
                                            Vec2::new(preset_w, 46.0),
                                            Sense::click(),
                                        );
                                        let fill = if sel {
                                            ac
                                        } else if presp.hovered() {
                                            Color32::from_rgb(32, 34, 41)
                                        } else {
                                            Color32::from_rgb(22, 23, 28)
                                        };
                                        ui.painter().rect_filled(pr, Rounding::same(8.0), fill);
                                        if !sel {
                                            ui.painter().rect_stroke(
                                                pr,
                                                Rounding::same(8.0),
                                                Stroke::new(
                                                    1.0_f32,
                                                    Color32::from_rgba_unmultiplied(255, 255, 255, 20),
                                                ),
                                            );
                                        }
                                        let fg = if sel { contrasting_fg(ac) } else { TEXT_PRIMARY };
                                        let sub_fg = if sel {
                                            contrasting_fg(ac).gamma_multiply(0.82)
                                        } else {
                                            TEXT_MUTED
                                        };
                                        ui.painter().text(
                                            Pos2::new(pr.center().x, pr.top() + 16.0),
                                            egui::Align2::CENTER_CENTER,
                                            tr_ui(title),
                                            FontId::proportional(12.0),
                                            fg,
                                        );
                                        ui.painter().text(
                                            Pos2::new(pr.center().x, pr.top() + 33.0),
                                            egui::Align2::CENTER_CENTER,
                                            sub,
                                            FontId::proportional(10.5),
                                            sub_fg,
                                        );
                                        if presp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                            state.snapshot.config.resolution = res;
                                            state.snapshot.config.fps = fps;
                                            state.snapshot.config.bitrate_mbps = mbps;
                                            state.snapshot.config.cqp_qp = qp;
                                            state.push_config_update(now_secs);
                                        }
                                    }
                                });

                                ui.add_space(12.0);
                                ui.label(
                                    RichText::new(tr_ui("Default Replay Clip Length"))
                                        .size(12.5)
                                        .strong()
                                        .color(TEXT_PRIMARY),
                                );
                                ui.add_space(6.0);
                                let len_gap = 8.0_f32;
                                let len_w = ((ui.available_width() - len_gap * 2.0) / 3.0).max(80.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = len_gap;
                                    for (cl, lbl) in [
                                        (ClipLength::Sec30, "30 seconds"),
                                        (ClipLength::Min1, "1 minute"),
                                        (ClipLength::Min2, "2 minutes"),
                                    ] {
                                        if onboarding_seg_btn(
                                            ui,
                                            len_w,
                                            32.0,
                                            lbl,
                                            state.snapshot.config.clip_length == cl,
                                            ac,
                                        ) {
                                            state.snapshot.config.clip_length = cl;
                                            state.push_config_update(now_secs);
                                        }
                                    }
                                });

                                ui.add_space(14.0);
                                egui::Frame::none()
                                    .fill(Color32::from_rgb(22, 23, 28))
                                    .stroke(Stroke::new(
                                        1.0_f32,
                                        Color32::from_rgba_unmultiplied(255, 255, 255, 20),
                                    ))
                                    .rounding(Rounding::same(10.0))
                                    .inner_margin(Margin::symmetric(14.0, 10.0))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.vertical(|ui| {
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new(tr_ui("Start Rewind with Windows"))
                                                        .size(12.5)
                                                        .strong()
                                                        .color(TEXT_PRIMARY),
                                                );
                                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                    if toggle_switch(
                                                        ui,
                                                        "ob_autostart",
                                                        &mut state.snapshot.config.start_with_windows,
                                                        ac,
                                                    ) {
                                                        state.push_config_update(now_secs);
                                                    }
                                                });
                                            });
                                            ui.add_space(7.0);
                                            let (div_r, _) = ui.allocate_exact_size(
                                                Vec2::new(ui.available_width(), 1.0),
                                                Sense::hover(),
                                            );
                                            ui.painter().rect_filled(
                                                div_r,
                                                Rounding::ZERO,
                                                Color32::from_rgba_unmultiplied(255, 255, 255, 14),
                                            );
                                            ui.add_space(7.0);
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new(tr_ui("Clips Folder"))
                                                        .size(12.0)
                                                        .strong()
                                                        .color(TEXT_PRIMARY),
                                                );
                                                ui.label(
                                                    RichText::new(truncate_text(
                                                        &state.snapshot.config.clips_folder,
                                                        28,
                                                    ))
                                                    .size(11.5)
                                                    .color(TEXT_MUTED),
                                                );
                                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                    let browse_lbl = tr_ui("Browse");
                                                    let bw = (ui
                                                        .painter()
                                                        .layout_no_wrap(
                                                            browse_lbl.to_owned(),
                                                            FontId::proportional(11.0),
                                                            TEXT_PRIMARY,
                                                        )
                                                        .size()
                                                        .x
                                                        + 18.0)
                                                        .max(60.0);
                                                    let (br, bresp) = ui.allocate_exact_size(
                                                        Vec2::new(bw, 24.0),
                                                        Sense::click(),
                                                    );
                                                    ui.painter().rect_filled(
                                                        br,
                                                        Rounding::same(6.0),
                                                        if bresp.hovered() {
                                                            Color32::from_rgb(38, 40, 48)
                                                        } else {
                                                            Color32::from_rgb(28, 30, 36)
                                                        },
                                                    );
                                                    ui.painter().rect_stroke(
                                                        br,
                                                        Rounding::same(6.0),
                                                        Stroke::new(
                                                            1.0_f32,
                                                            Color32::from_rgba_unmultiplied(255, 255, 255, 24),
                                                        ),
                                                    );
                                                    ui.painter().text(
                                                        br.center(),
                                                        egui::Align2::CENTER_CENTER,
                                                        browse_lbl,
                                                        FontId::proportional(11.0),
                                                        TEXT_PRIMARY,
                                                    );
                                                    if bresp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                                        state.dispatch_ipc(IpcRequest::PickFolder, now_secs);
                                                    }
                                                });
                                            });
                                        });
                                    });
                            }
                            1 => {
                                ui.label(
                                    RichText::new(tr_ui("Your shortcuts, your way."))
                                        .size(21.0)
                                        .strong()
                                        .color(TEXT_PRIMARY),
                                );
                                ui.add_space(3.0);
                                ui.label(
                                    RichText::new(tr_ui(
                                        "Pick a preset or click any keycap to rebind. Press Esc to disable.",
                                    ))
                                    .size(12.0)
                                    .color(TEXT_MUTED),
                                );
                                ui.add_space(12.0);

                                let p_gap = 8.0_f32;
                                let p_w = ((ui.available_width() - p_gap * 2.0) / 3.0).max(90.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = p_gap;
                                    for (lbl, clip, mic, bm, rec) in [
                                        ("Rewind Default", "F8", "Ctrl+M", "F9", "F10"),
                                        ("ShadowPlay", "Alt+F10", "Alt+M", "Alt+F8", "Alt+F9"),
                                        ("Medal", "F8", "F6", "None", "F7"),
                                    ] {
                                        let sel = state.snapshot.config.hotkey_save_clip == clip
                                            && state.snapshot.config.hotkey_toggle_mic == mic
                                            && state.snapshot.config.hotkey_add_bookmark == bm
                                            && state.snapshot.config.hotkey_toggle_recording == rec;
                                        if onboarding_seg_btn(ui, p_w, 30.0, lbl, sel, ac) {
                                            state.snapshot.config.hotkey_save_clip = clip.to_owned();
                                            state.snapshot.config.hotkey_toggle_mic = mic.to_owned();
                                            state.snapshot.config.hotkey_add_bookmark = bm.to_owned();
                                            state.snapshot.config.hotkey_toggle_recording = rec.to_owned();
                                            state.rebind_target = RebindTarget::None;
                                            state.push_config_update(now_secs);
                                        }
                                    }
                                });

                                ui.add_space(12.0);
                                egui::Frame::none()
                                    .fill(Color32::from_rgb(22, 23, 28))
                                    .stroke(Stroke::new(
                                        1.0_f32,
                                        Color32::from_rgba_unmultiplied(255, 255, 255, 20),
                                    ))
                                    .rounding(Rounding::same(10.0))
                                    .inner_margin(Margin::symmetric(14.0, 10.0))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.vertical(|ui| {
                                            hotkey_row(
                                                ui,
                                                "Save Clip",
                                                "Save instant replay immediately",
                                                &state.snapshot.config.hotkey_save_clip,
                                                state.rebind_target == RebindTarget::SaveClip,
                                                ac,
                                                || state.rebind_target = RebindTarget::SaveClip,
                                            );
                                            settings_divider(ui);
                                            hotkey_row(
                                                ui,
                                                "Toggle Microphone",
                                                "Mute or unmute mic globally",
                                                &state.snapshot.config.hotkey_toggle_mic,
                                                state.rebind_target == RebindTarget::ToggleMic,
                                                ac,
                                                || state.rebind_target = RebindTarget::ToggleMic,
                                            );
                                            settings_divider(ui);
                                            hotkey_row(
                                                ui,
                                                "Add Bookmark",
                                                "Mark a highlight in the active buffer",
                                                &state.snapshot.config.hotkey_add_bookmark,
                                                state.rebind_target == RebindTarget::AddBookmark,
                                                ac,
                                                || state.rebind_target = RebindTarget::AddBookmark,
                                            );
                                            settings_divider(ui);
                                            hotkey_row(
                                                ui,
                                                "Toggle Recording",
                                                "Start or stop manual recording",
                                                &state.snapshot.config.hotkey_toggle_recording,
                                                state.rebind_target == RebindTarget::ToggleRecording,
                                                ac,
                                                || state.rebind_target = RebindTarget::ToggleRecording,
                                            );
                                            settings_divider(ui);
                                            hotkey_row(
                                                ui,
                                                "Toggle Instant Replay",
                                                "Turn instant replay buffer on or off",
                                                &state.snapshot.config.hotkey_toggle_replay,
                                                state.rebind_target == RebindTarget::ToggleReplay,
                                                ac,
                                                || state.rebind_target = RebindTarget::ToggleReplay,
                                            );
                                        });
                                    });
                            }
                            2 => {
                                let mut cfg_changed = false;
                                ui.label(
                                    RichText::new(tr_ui("Make it yours."))
                                        .size(21.0)
                                        .strong()
                                        .color(TEXT_PRIMARY),
                                );
                                ui.add_space(3.0);
                                ui.label(
                                    RichText::new(tr_ui(
                                        "Drop in a wallpaper, match your accent, or keep it stealth dark.",
                                    ))
                                    .size(12.0)
                                    .color(TEXT_MUTED),
                                );
                                ui.add_space(14.0);

                                let bg_path = state.snapshot.config.background_image_path.clone();
                                let has_bg = !bg_path.trim().is_empty();
                                if !has_bg && state.snapshot.config.auto_adjust_palette {
                                    state.snapshot.config.auto_adjust_palette = false;
                                    cfg_changed = true;
                                }

                                let banner_w = ui.available_width();
                                let banner_h = 98.0_f32;
                                let (banner_rect, _) = ui.allocate_exact_size(
                                    Vec2::new(banner_w, banner_h),
                                    Sense::hover(),
                                );
                                ui.painter().rect_filled(
                                    banner_rect,
                                    Rounding::same(10.0),
                                    Color32::from_rgb(18, 19, 24),
                                );
                                if let Some(bg_tex) = state.bg_texture.as_ref() {
                                    let tex_sz = bg_tex.size_vec2();
                                    let tex_aspect = (tex_sz.x / tex_sz.y.max(1.0)).max(0.01);
                                    let rect_aspect =
                                        (banner_rect.width() / banner_rect.height().max(1.0)).max(0.01);
                                    let uv = if tex_aspect > rect_aspect {
                                        let keep = rect_aspect / tex_aspect;
                                        let pad = (1.0 - keep) * 0.5;
                                        Rect::from_min_max(Pos2::new(pad, 0.0), Pos2::new(1.0 - pad, 1.0))
                                    } else {
                                        let keep = tex_aspect / rect_aspect;
                                        let pad = (1.0 - keep) * 0.5;
                                        Rect::from_min_max(Pos2::new(0.0, pad), Pos2::new(1.0, 1.0 - pad))
                                    };
                                    let br = ((state.snapshot.config.background_brightness as f32 / 100.0)
                                        .clamp(0.18, 1.0)
                                        * 255.0) as u8;
                                    egui::Image::from_texture((bg_tex.id(), tex_sz))
                                        .rounding(Rounding::same(10.0))
                                        .uv(uv)
                                        .tint(Color32::from_rgb(br, br, br))
                                        .paint_at(ui, banner_rect);
                                    let mut scrim = egui::Mesh::default();
                                    let s_top = Color32::from_rgba_unmultiplied(8, 9, 12, 24);
                                    let s_bot = Color32::from_rgba_unmultiplied(8, 9, 12, 185);
                                    scrim.colored_vertex(banner_rect.left_top(), s_top);
                                    scrim.colored_vertex(banner_rect.right_top(), s_top);
                                    scrim.colored_vertex(banner_rect.right_bottom(), s_bot);
                                    scrim.colored_vertex(banner_rect.left_bottom(), s_bot);
                                    scrim.add_triangle(0, 1, 2);
                                    scrim.add_triangle(0, 2, 3);
                                    ui.painter()
                                        .with_clip_rect(banner_rect.shrink(1.0))
                                        .add(Shape::mesh(scrim));
                                } else {
                                    let mut empty_glow = egui::Mesh::default();
                                    let g0 = Color32::from_rgba_unmultiplied(ac.r(), ac.g(), ac.b(), 36);
                                    let g1 = Color32::TRANSPARENT;
                                    empty_glow.colored_vertex(banner_rect.left_top(), g0);
                                    empty_glow.colored_vertex(banner_rect.right_top(), g1);
                                    empty_glow.colored_vertex(banner_rect.right_bottom(), g1);
                                    empty_glow.colored_vertex(banner_rect.left_bottom(), g1);
                                    empty_glow.add_triangle(0, 1, 2);
                                    empty_glow.add_triangle(0, 2, 3);
                                    ui.painter()
                                        .with_clip_rect(banner_rect.shrink(1.0))
                                        .add(Shape::mesh(empty_glow));
                                    ui.painter().text(
                                        banner_rect.center() - Vec2::new(0.0, 10.0),
                                        egui::Align2::CENTER_CENTER,
                                        tr_ui("No background image"),
                                        FontId::proportional(12.5),
                                        TEXT_MUTED,
                                    );
                                }
                                ui.painter().rect_stroke(
                                    banner_rect,
                                    Rounding::same(10.0),
                                    Stroke::new(
                                        1.0_f32,
                                        Color32::from_rgba_unmultiplied(255, 255, 255, 24),
                                    ),
                                );

                                let hk_disp = rewind::win_ffi::hotkey_display_label(
                                    &state.snapshot.config.hotkey_save_clip,
                                );
                                let chip_txt = format!("{hk_disp}  •  {}", tr_ui("Clip"));
                                let chip_w = ui
                                    .painter()
                                    .layout_no_wrap(chip_txt.clone(), FontId::proportional(10.5), TEXT_PRIMARY)
                                    .size()
                                    .x
                                    + 16.0;
                                let chip_r = Rect::from_min_size(
                                    banner_rect.left_top() + Vec2::new(10.0, 10.0),
                                    Vec2::new(chip_w, 22.0),
                                );
                                ui.painter().rect_filled(chip_r, Rounding::same(6.0), ac);
                                ui.painter().text(
                                    chip_r.center(),
                                    egui::Align2::CENTER_CENTER,
                                    chip_txt,
                                    FontId::proportional(10.5),
                                    contrasting_fg(ac),
                                );

                                let live_txt = tr_ui("Replay On");
                                let live_tw = ui
                                    .painter()
                                    .layout_no_wrap(live_txt.to_owned(), FontId::proportional(10.0), TEXT_PRIMARY)
                                    .size()
                                    .x;
                                let live_w = (live_tw + 26.0).max(74.0);
                                let live_r = Rect::from_min_size(
                                    Pos2::new(banner_rect.right() - live_w - 10.0, banner_rect.top() + 10.0),
                                    Vec2::new(live_w, 22.0),
                                );
                                ui.painter().rect_filled(
                                    live_r,
                                    Rounding::same(6.0),
                                    Color32::from_rgba_unmultiplied(12, 14, 18, 200),
                                );
                                ui.painter().rect_stroke(
                                    live_r,
                                    Rounding::same(6.0),
                                    Stroke::new(1.0_f32, Color32::from_rgb(30, 96, 72)),
                                );
                                ui.painter().circle_filled(
                                    Pos2::new(live_r.left() + 11.0, live_r.center().y),
                                    3.2,
                                    REPLAY_GREEN,
                                );
                                ui.painter().text(
                                    Pos2::new(live_r.left() + 20.0, live_r.center().y),
                                    egui::Align2::LEFT_CENTER,
                                    live_txt,
                                    FontId::proportional(10.0),
                                    Color32::from_rgb(167, 243, 208),
                                );

                                let btn_area = Rect::from_min_max(
                                    Pos2::new(banner_rect.left() + 10.0, banner_rect.bottom() - 36.0),
                                    Pos2::new(banner_rect.right() - 10.0, banner_rect.bottom() - 8.0),
                                );
                                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(btn_area), |ui| {
                                    ui.horizontal(|ui| {
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            let (b_rect, b_resp) = ui.allocate_exact_size(
                                                Vec2::new(112.0, 26.0),
                                                Sense::click(),
                                            );
                                            ui.painter().rect_filled(
                                                b_rect,
                                                Rounding::same(6.0),
                                                if b_resp.hovered() {
                                                    Color32::from_rgba_unmultiplied(46, 48, 58, 238)
                                                } else {
                                                    Color32::from_rgba_unmultiplied(26, 28, 34, 226)
                                                },
                                            );
                                            ui.painter().rect_stroke(
                                                b_rect,
                                                Rounding::same(6.0),
                                                Stroke::new(
                                                    1.0_f32,
                                                    Color32::from_rgba_unmultiplied(255, 255, 255, 36),
                                                ),
                                            );
                                            ui.painter().text(
                                                b_rect.center(),
                                                egui::Align2::CENTER_CENTER,
                                                tr_ui("Choose Image..."),
                                                FontId::proportional(11.5),
                                                TEXT_PRIMARY,
                                            );
                                            if b_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                                if let Some(chosen) = pick_image_file_dialog() {
                                                    state.start_theme_reveal(
                                                        b_rect.center(),
                                                        now_secs,
                                                        ac,
                                                        state.snapshot.config.background_brightness,
                                                    );
                                                    state.snapshot.config.background_image_path = chosen;
                                                    state.bg_cache_key = None;
                                                    if let Some(rgb) = state.ensure_background_loaded(ui.ctx()) {
                                                        if state.snapshot.config.auto_adjust_palette {
                                                            state.snapshot.config.custom_accent_rgb = Some(rgb);
                                                        }
                                                    }
                                                    cfg_changed = true;
                                                }
                                            }
                                            if has_bg {
                                                ui.add_space(6.0);
                                                let (r_rect, r_resp) = ui.allocate_exact_size(
                                                    Vec2::new(54.0, 26.0),
                                                    Sense::click(),
                                                );
                                                ui.painter().rect_filled(
                                                    r_rect,
                                                    Rounding::same(6.0),
                                                    if r_resp.hovered() {
                                                        Color32::from_rgba_unmultiplied(46, 48, 58, 238)
                                                    } else {
                                                        Color32::from_rgba_unmultiplied(26, 28, 34, 210)
                                                    },
                                                );
                                                ui.painter().rect_stroke(
                                                    r_rect,
                                                    Rounding::same(6.0),
                                                    Stroke::new(
                                                        1.0_f32,
                                                        Color32::from_rgba_unmultiplied(255, 255, 255, 28),
                                                    ),
                                                );
                                                ui.painter().text(
                                                    r_rect.center(),
                                                    egui::Align2::CENTER_CENTER,
                                                    tr_ui("Reset"),
                                                    FontId::proportional(11.5),
                                                    TEXT_MUTED,
                                                );
                                                if r_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                                    state.start_theme_reveal(
                                                        r_rect.center(),
                                                        now_secs,
                                                        ac,
                                                        state.snapshot.config.background_brightness,
                                                    );
                                                    state.snapshot.config.background_image_path.clear();
                                                    state.snapshot.config.auto_adjust_palette = false;
                                                    state.snapshot.config.custom_accent_rgb = None;
                                                    state.bg_cache_key = None;
                                                    state.bg_texture = None;
                                                    state.bg_ambient_tint = None;
                                                    cfg_changed = true;
                                                }
                                            }
                                        });
                                    });
                                });

                                ui.add_space(12.0);
                                egui::Frame::none()
                                    .fill(Color32::from_rgb(22, 23, 28))
                                    .stroke(Stroke::new(
                                        1.0_f32,
                                        Color32::from_rgba_unmultiplied(255, 255, 255, 20),
                                    ))
                                    .rounding(Rounding::same(10.0))
                                    .inner_margin(Margin::symmetric(14.0, 12.0))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.vertical(|ui| {
                                            ui.add_enabled_ui(has_bg, |ui| {
                                                ui.horizontal(|ui| {
                                                    let (ic_r, _) = ui.allocate_exact_size(
                                                        Vec2::splat(16.0),
                                                        Sense::hover(),
                                                    );
                                                    paint_icon(
                                                        ui.painter(),
                                                        ic_r,
                                                        UiIcon::Palette,
                                                        if has_bg { ac } else { TEXT_DIM },
                                                    );
                                                    ui.add_space(4.0);
                                                    ui.vertical(|ui| {
                                                        ui.set_max_width(ui.available_width() - 48.0);
                                                        ui.label(
                                                            RichText::new(tr_ui("Auto-Adjust Palette"))
                                                                .size(12.5)
                                                                .strong()
                                                                .color(TEXT_PRIMARY),
                                                        );
                                                        ui.label(
                                                            RichText::new(tr_ui(if has_bg {
                                                                "Pulls your accent color straight from your wallpaper."
                                                            } else {
                                                                "Pick a background above to unlock auto palette."
                                                            }))
                                                            .size(11.5)
                                                            .color(TEXT_MUTED),
                                                        );
                                                    });
                                                    ui.with_layout(
                                                        Layout::right_to_left(Align::Center),
                                                        |ui| {
                                                            if toggle_switch(
                                                                ui,
                                                                "ob_auto_palette",
                                                                &mut state.snapshot.config.auto_adjust_palette,
                                                                ac,
                                                            ) {
                                                                state.start_theme_reveal(
                                                                    ui.min_rect().center(),
                                                                    now_secs,
                                                                    ac,
                                                                    state.snapshot.config.background_brightness,
                                                                );
                                                                if state.snapshot.config.auto_adjust_palette {
                                                                    state.bg_cache_key = None;
                                                                    if let Some(rgb) =
                                                                        state.ensure_background_loaded(ui.ctx())
                                                                    {
                                                                        state.snapshot.config.custom_accent_rgb =
                                                                            Some(rgb);
                                                                    }
                                                                } else {
                                                                    state.snapshot.config.custom_accent_rgb = None;
                                                                }
                                                                cfg_changed = true;
                                                            }
                                                        },
                                                    );
                                                });
                                            });

                                            if has_bg {
                                                ui.add_space(10.0);
                                                let (div_r, _) = ui.allocate_exact_size(
                                                    Vec2::new(ui.available_width(), 1.0),
                                                    Sense::hover(),
                                                );
                                                ui.painter().rect_filled(
                                                    div_r,
                                                    Rounding::ZERO,
                                                    Color32::from_rgba_unmultiplied(255, 255, 255, 14),
                                                );
                                                ui.add_space(10.0);
                                                let half_w = ((ui.available_width() - 16.0) * 0.5).max(120.0);
                                                ui.horizontal(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 16.0;
                                                    ui.allocate_ui_with_layout(
                                                        Vec2::new(half_w, 38.0),
                                                        Layout::top_down(Align::LEFT),
                                                        |ui| {
                                                            ui.horizontal(|ui| {
                                                                ui.label(
                                                                    RichText::new(tr_ui("Blur"))
                                                                        .size(11.5)
                                                                        .color(TEXT_MUTED),
                                                                );
                                                                ui.with_layout(
                                                                    Layout::right_to_left(Align::Center),
                                                                    |ui| {
                                                                        ui.label(
                                                                            RichText::new(format!(
                                                                                "{} px",
                                                                                state.snapshot.config.background_blur
                                                                            ))
                                                                            .size(11.5)
                                                                            .strong()
                                                                            .color(TEXT_PRIMARY),
                                                                        );
                                                                    },
                                                                );
                                                            });
                                                            let mut blur_f =
                                                                state.snapshot.config.background_blur as f32;
                                                            if custom_slider(
                                                                ui,
                                                                "ob_bg_blur",
                                                                &mut blur_f,
                                                                0.0,
                                                                40.0,
                                                                ac,
                                                            ) {
                                                                let next_blur = blur_f.round() as u32;
                                                                if next_blur != state.snapshot.config.background_blur
                                                                {
                                                                    state.snapshot.config.background_blur = next_blur;
                                                                    cfg_changed = true;
                                                                }
                                                            }
                                                        },
                                                    );
                                                    ui.allocate_ui_with_layout(
                                                        Vec2::new(half_w, 38.0),
                                                        Layout::top_down(Align::LEFT),
                                                        |ui| {
                                                            ui.horizontal(|ui| {
                                                                ui.label(
                                                                    RichText::new(tr_ui("Brightness"))
                                                                        .size(11.5)
                                                                        .color(TEXT_MUTED),
                                                                );
                                                                ui.with_layout(
                                                                    Layout::right_to_left(Align::Center),
                                                                    |ui| {
                                                                        ui.label(
                                                                            RichText::new(format!(
                                                                                "{}%",
                                                                                state
                                                                                    .snapshot
                                                                                    .config
                                                                                    .background_brightness
                                                                            ))
                                                                            .size(11.5)
                                                                            .strong()
                                                                            .color(TEXT_PRIMARY),
                                                                        );
                                                                    },
                                                                );
                                                            });
                                                            let mut br_f =
                                                                state.snapshot.config.background_brightness as f32;
                                                            if custom_slider(
                                                                ui,
                                                                "ob_bg_bright",
                                                                &mut br_f,
                                                                5.0,
                                                                100.0,
                                                                ac,
                                                            ) {
                                                                let next_b = br_f.round() as u32;
                                                                if next_b
                                                                    != state.snapshot.config.background_brightness
                                                                {
                                                                    state.snapshot.config.background_brightness =
                                                                        next_b;
                                                                    cfg_changed = true;
                                                                }
                                                            }
                                                        },
                                                    );
                                                });
                                            }
                                        });
                                    });

                                ui.add_space(12.0);
                                egui::Frame::none()
                                    .fill(Color32::from_rgb(22, 23, 28))
                                    .stroke(Stroke::new(
                                        1.0_f32,
                                        Color32::from_rgba_unmultiplied(255, 255, 255, 20),
                                    ))
                                    .rounding(Rounding::same(10.0))
                                    .inner_margin(Margin::symmetric(14.0, 12.0))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.vertical(|ui| {
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new(tr_ui("Accent Color"))
                                                        .size(12.5)
                                                        .strong()
                                                        .color(TEXT_PRIMARY),
                                                );
                                                if state.snapshot.config.auto_adjust_palette && has_bg {
                                                    ui.with_layout(
                                                        Layout::right_to_left(Align::Center),
                                                        |ui| {
                                                            ui.label(
                                                                RichText::new(tr_ui("Auto from wallpaper"))
                                                                    .size(11.0)
                                                                    .color(ac),
                                                            );
                                                        },
                                                    );
                                                }
                                            });
                                            ui.add_space(10.0);
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 10.0;
                                                for swatch in AccentColor::ALL {
                                                    let active =
                                                        !state.snapshot.config.auto_adjust_palette
                                                            && state.snapshot.config.custom_accent_rgb.is_none()
                                                            && state.snapshot.config.accent_color == swatch;
                                                    let (sr, sresp) = ui.allocate_exact_size(
                                                        Vec2::splat(28.0),
                                                        Sense::click(),
                                                    );
                                                    if active {
                                                        ui.painter().circle_stroke(
                                                            sr.center(),
                                                            13.0,
                                                            Stroke::new(2.0_f32, TEXT_PRIMARY),
                                                        );
                                                    } else if sresp.hovered() {
                                                        ui.painter().circle_stroke(
                                                            sr.center(),
                                                            12.5,
                                                            Stroke::new(1.2_f32, TEXT_MUTED),
                                                        );
                                                    }
                                                    ui.painter().circle_filled(sr.center(), 9.8, swatch.color());
                                                    if sresp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                                        state.start_theme_reveal(
                                                            sr.center(),
                                                            now_secs,
                                                            ac,
                                                            state.snapshot.config.background_brightness,
                                                        );
                                                        state.snapshot.config.auto_adjust_palette = false;
                                                        state.snapshot.config.accent_color = swatch;
                                                        state.snapshot.config.custom_accent_rgb = None;
                                                        cfg_changed = true;
                                                    }
                                                }
                                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                    let mut rgb = [ac.r(), ac.g(), ac.b()];
                                                    if ui.color_edit_button_srgb(&mut rgb).changed() {
                                                        state.snapshot.config.auto_adjust_palette = false;
                                                        state.snapshot.config.custom_accent_rgb = Some(rgb);
                                                        cfg_changed = true;
                                                    }
                                                });
                                            });
                                        });
                                    });

                                if cfg_changed {
                                    state.push_config_update(now_secs);
                                }
                            }
                            _ => {
                                if !state.external_scan_done {
                                    state.external_scan_done = true;
                                    state.send_async(IpcRequest::ScanExternalClips);
                                }
                                ui.label(
                                    RichText::new(tr_ui("Coming from another clipper?"))
                                        .size(21.0)
                                        .strong()
                                        .color(TEXT_PRIMARY),
                                );
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(tr_ui(
                                        "We can import your existing clips into Rewind with your permission.",
                                    ))
                                    .size(12.0)
                                    .color(TEXT_MUTED),
                                );
                                ui.add_space(12.0);
                                render_external_import_body(ui, state, ac, now_secs, false);
                            }
                        }
}

fn onboarding_seg_btn(
    ui: &mut Ui,
    w: f32,
    h: f32,
    label: &str,
    sel: bool,
    ac: Color32,
) -> bool {
    let text = tr_ui(label);
    let (sr, sresp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    sresp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, text));
    let fill = if sel {
        ac
    } else if sresp.hovered() {
        Color32::from_rgb(32, 34, 41)
    } else {
        Color32::from_rgb(22, 23, 28)
    };
    ui.painter().rect_filled(sr, Rounding::same(8.0), fill);
    if !sel {
        ui.painter().rect_stroke(
            sr,
            Rounding::same(8.0),
            Stroke::new(
                1.0_f32,
                Color32::from_rgba_unmultiplied(255, 255, 255, 20),
            ),
        );
    }
    ui.painter().text(
        sr.center(),
        egui::Align2::CENTER_CENTER,
        text,
        FontId::proportional(11.5),
        if sel { contrasting_fg(ac) } else { TEXT_PRIMARY },
    );
    sresp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn onboarding_pill(ui: &mut Ui, label: &str, primary: bool, accent: Color32) -> bool {
    let label = tr_ui(label);
    let text_w = ui
        .painter()
        .layout_no_wrap(label.to_owned(), FontId::proportional(13.0), TEXT_PRIMARY)
        .size()
        .x;
    let w = (text_w + 30.0).max(80.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 34.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    let hov = resp.hovered();
    let fill = if primary {
        if hov { accent.gamma_multiply(1.10) } else { accent }
    } else if hov {
        Color32::from_rgb(32, 34, 41)
    } else {
        Color32::from_rgb(22, 23, 28)
    };
    let fg = if primary { contrasting_fg(accent) } else { TEXT_PRIMARY };
    ui.painter().rect_filled(rect, Rounding::same(8.0), fill);
    if !primary {
        ui.painter().rect_stroke(
            rect,
            Rounding::same(8.0),
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 22)),
        );
    }
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        FontId::proportional(13.0),
        fg,
    );
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn paint_tour_spotlight(
    painter: &egui::Painter,
    screen: Rect,
    target: Rect,
    accent: Color32,
    t: f32,
) {
    let dim = Color32::from_rgba_unmultiplied(6, 8, 13, (175.0 * t) as u8);
    let top = Rect::from_min_max(screen.left_top(), Pos2::new(screen.right(), target.top()));
    let bottom = Rect::from_min_max(Pos2::new(screen.left(), target.bottom()), screen.right_bottom());
    let left = Rect::from_min_max(
        Pos2::new(screen.left(), target.top()),
        Pos2::new(target.left(), target.bottom()),
    );
    let right = Rect::from_min_max(
        Pos2::new(target.right(), target.top()),
        Pos2::new(screen.right(), target.bottom()),
    );
    for r in [top, bottom, left, right] {
        if r.width() > 0.0 && r.height() > 0.0 {
            painter.rect_filled(r, Rounding::ZERO, dim);
        }
    }
    painter.rect_stroke(
        target.expand(3.0),
        Rounding::same(14.0),
        Stroke::new(
            2.0_f32,
            Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), (230.0 * t) as u8),
        ),
    );
}

fn compute_timeline_segments(
    start: f32,
    end: f32,
    cuts: &[(f32, f32)],
    splits: &[f32],
) -> Vec<(f32, f32)> {
    let s0 = start.max(0.0);
    let e0 = end.max(s0 + 0.1);
    let mut c: Vec<(f32, f32)> = cuts
        .iter()
        .filter_map(|&(a, b)| {
            let cs = a.min(b).clamp(s0, e0);
            let ce = a.max(b).clamp(s0, e0);
            if ce - cs > 0.05 { Some((cs, ce)) } else { None }
        })
        .collect();
    c.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut merged: Vec<(f32, f32)> = Vec::new();
    for (cs, ce) in c {
        if let Some(last) = merged.last_mut() {
            if cs <= last.1 + 0.02 {
                last.1 = last.1.max(ce);
                continue;
            }
        }
        merged.push((cs, ce));
    }
    let mut kept = Vec::new();
    let mut cur = s0;
    for (cs, ce) in merged {
        if cs - cur > 0.05 {
            kept.push((cur, cs));
        }
        cur = cur.max(ce);
    }
    if e0 - cur > 0.05 {
        kept.push((cur, e0));
    }

    let mut sp = splits.to_vec();
    sp.sort_by(|x, y| x.total_cmp(y));
    let mut out = Vec::new();
    for (ks, ke) in kept {
        let mut c_s = ks;
        for &p in &sp {
            if p > c_s + 0.12 && p < ke - 0.12 {
                out.push((c_s, p));
                c_s = p;
            }
        }
        out.push((c_s, ke));
    }
    out
}
