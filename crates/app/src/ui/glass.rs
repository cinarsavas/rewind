//! Drawing the Liquid Glass look (optional add-on).
//!
//! Glass shows what is behind it, so it can't be an ordinary egui shape. Each sheet of glass
//! is a paint callback: when egui's OpenGL painter reaches it, everything below has already
//! been drawn, and the shader (`shaders/glass.frag`, ported from rust-glass) bends and blurs
//! a copy of that.
//!
//! Two copies are kept, each with a chain of smaller, softer versions for the blur:
//! - **page**: the window background only. It is taken again only when the background
//!   changes (theme, window size), so cards, buttons and the side bar cost one draw each.
//! - **live**: whatever is on screen right now, taken for the few things that float over
//!   other content (dialogs, notifications, a moving switch), and only around them.
//!
//! Nothing here runs unless the add-on is installed and switched on, and an idle window
//! still draws nothing. If the graphics driver can't do it, the normal look comes back.

use std::cell::{Cell, RefCell};
use std::sync::{Arc, Mutex, MutexGuard};

use eframe::egui::{
    self, pos2, vec2, Color32, CornerRadius, Id, Pos2, Rect, Shape, Stroke, StrokeKind, Ui, Vec2,
};
use eframe::egui_glow::{self, ShaderVersion};
use eframe::glow::{self, HasContext as _};
use rewind_core::glass::{self as optics, GlassMaterial, GlassMaterials, Spring};
use rewind_core::theme::{Palette, Rgb};

use super::theme::{self, pal};

// ---------------------------------------------------------------- what is switched on

/// The glass look in use, worked out once and kept until something changes.
#[derive(Clone, Copy, PartialEq)]
struct Look {
    materials: GlassMaterials,
    setting: f32,
    dark: bool,
    /// How strongly cards and floating sheets are coloured, enough to keep text readable.
    card_tint: f32,
    float_tint: f32,
    /// Colours of the drawn backdrop, or `None` when the theme brings its own.
    backdrop: Option<[Rgb; 3]>,
}

/// What a [`Look`] was worked out from: materials, setting, theme and its background.
type Source = (GlassMaterials, f32, Palette, Vec<Rgb>);

thread_local! {
    static LOOK: Cell<Option<Look>> = const { Cell::new(None) };
    static MADE_FROM: RefCell<Option<Source>> = const { RefCell::new(None) };
}

/// Switch glass on with these materials, or off with `None`. Call once per frame before
/// drawing. Returns true when the look changed.
pub fn set(materials: Option<GlassMaterials>, setting: f32) -> bool {
    let before = LOOK.get();
    let Some(materials) = materials.filter(|_| failure().is_none()) else {
        LOOK.set(None);
        MADE_FROM.with(|m| *m.borrow_mut() = None);
        return before.is_some();
    };
    let palette = theme::target_palette();
    let own = theme::background_colors();
    let made_from = (materials, setting, palette, own);
    if MADE_FROM.with(|m| m.borrow().as_ref() == Some(&made_from)) {
        return false;
    }
    let own = &made_from.3;
    let backdrop = own.is_empty().then(|| optics::backdrop_colors(&palette));
    let behind: Vec<Rgb> = match backdrop {
        Some(b) => b.into_iter().chain([palette.panel]).collect(),
        None => own.clone(),
    };
    LOOK.set(Some(Look {
        materials,
        setting,
        dark: optics::is_dark(&palette),
        card_tint: optics::card_tint(&palette, &materials.regular, setting, &behind),
        // These can end up over anything, such as a bright thumbnail.
        float_tint: optics::card_tint(
            &palette,
            &materials.thick,
            setting,
            &[[0, 0, 0], [128, 128, 128], [255, 255, 255]],
        ),
        backdrop,
    }));
    MADE_FROM.with(|m| *m.borrow_mut() = Some(made_from));
    LOOK.get() != before
}

pub fn on() -> bool {
    LOOK.get().is_some()
}

/// `solid` normally, a see-through version of it on glass.
pub fn thin(solid: Color32, alpha: f32) -> Color32 {
    if on() {
        solid.gamma_multiply(alpha)
    } else {
        solid
    }
}

// ---------------------------------------------------------------- sheets

#[derive(Clone, Copy)]
struct Sheet {
    rect: Rect,
    /// Corner radius in points; anything over half the height is a capsule.
    radius: f32,
    material: GlassMaterial,
    face: optics::Face,
    dark: bool,
    tint: Color32,
    tint_alpha: f32,
    /// How much the tint follows the brightness behind it.
    follow: f32,
    /// How formed the glass is, 0..=1: it appears by thickening, not only by fading in.
    presence: f32,
    glow: Option<(Pos2, f32)>,
    live: bool,
}

impl Sheet {
    fn new(look: &Look, material: GlassMaterial, rect: Rect, radius: f32, presence: f32) -> Self {
        Self {
            rect,
            radius,
            material,
            face: material.face(look.setting, look.dark),
            dark: look.dark,
            tint: pal().card,
            tint_alpha: look.card_tint,
            follow: 1.0,
            presence: presence.clamp(0.0, 1.0),
            glow: None,
            live: false,
        }
    }

    /// Everything the shader may touch, shadow included.
    fn bounds(&self) -> Rect {
        let m = &self.material;
        self.rect
            .expand(m.shadow_radius * 2.0 + m.shadow_y.abs() + 3.0)
    }

    fn shape(self) -> Shape {
        if self.presence <= 0.004 || !self.rect.is_positive() {
            return Shape::Noop;
        }
        Shape::Callback(egui::PaintCallback {
            rect: self.bounds(),
            callback: Arc::new(egui_glow::CallbackFn::new(move |info, painter| {
                with_gpu(painter, |gpu, gl| unsafe { gpu.sheet(gl, &info, &self) });
            })),
        })
    }
}

/// The surface of a card or bar whose size is known only after its content was laid out:
/// draws `frame` with glass in place of its fill and border while glass is on.
pub fn framed<R>(
    ui: &mut Ui,
    frame: egui::Frame,
    kind: Kind,
    add: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    let Some(look) = LOOK.get() else {
        return frame.show(ui, add);
    };
    // Reserve the place under the content, fill it in once the size is known.
    let slot = ui.painter().add(Shape::Noop);
    let radius = frame.corner_radius.average();
    let bare = frame.fill(Color32::TRANSPARENT).stroke(Stroke::NONE);
    let out = bare.show(ui, add);
    let sheet = kind.sheet(&look, out.response.rect, radius, ui.opacity());
    ui.painter().set(slot, sheet.shape());
    out
}

#[derive(Clone, Copy)]
pub enum Kind {
    /// Cards and bars that lie on the page.
    Card,
    /// A card with a meaning: a warning, a note, the recording panel.
    Tinted(Color32),
    /// Floats over other content and shows it.
    Floating(Color32),
}

impl Kind {
    fn sheet(self, look: &Look, rect: Rect, radius: f32, presence: f32) -> Sheet {
        let m = &look.materials;
        match self {
            Kind::Card => Sheet::new(look, m.regular, rect, radius, presence),
            Kind::Tinted(c) => Sheet {
                tint: c,
                tint_alpha: look.card_tint.max(0.6),
                ..Sheet::new(look, m.regular, rect, radius, presence)
            },
            Kind::Floating(c) => Sheet {
                tint: c,
                tint_alpha: look.float_tint,
                live: true,
                ..Sheet::new(look, m.thick, rect, radius, presence)
            },
        }
    }
}

/// Paint a sheet of known size now. Does nothing while glass is off.
pub fn paint(ui: &Ui, rect: Rect, radius: f32, kind: Kind) {
    if let Some(look) = LOOK.get() {
        ui.painter()
            .add(kind.sheet(&look, rect, radius, ui.opacity()).shape());
    }
}

/// A button face. `strength` is how solid the colour is; `press` lights the glass under the
/// pointer. Returns false when glass is off and the caller should draw its normal face.
pub fn button(
    ui: &Ui,
    id: Id,
    rect: Rect,
    radius: f32,
    color: Color32,
    strength: f32,
    pressed: bool,
) -> bool {
    let Some(look) = LOOK.get() else {
        return false;
    };
    let press =
        ui.ctx()
            .animate_bool_with_time(id.with("glass-press"), pressed, theme::anim_time(0.18));
    let at = ui
        .ctx()
        .pointer_latest_pos()
        .map(|p| rect.clamp(p))
        .unwrap_or(rect.center());
    let sheet = Sheet {
        tint: color,
        tint_alpha: strength,
        follow: 0.0,
        glow: (press > 0.0).then_some((at, press)),
        // It swells a little under the finger.
        ..Sheet::new(
            &look,
            look.materials.regular,
            rect.expand(1.5 * press),
            radius + 1.5 * press,
            ui.opacity(),
        )
    };
    ui.painter().add(sheet.shape());
    true
}

/// The background of an egui window that was just shown. The window itself must be drawn
/// without a frame, in the foreground order (see [`window`]).
pub fn behind_window(ctx: &egui::Context, response: &egui::Response) {
    let Some(look) = LOOK.get() else { return };
    let grown = appear(ctx, response.id.with("glass-window"));
    let sheet = Kind::Floating(pal().card).sheet(
        &look,
        response.rect,
        theme::card_radius().max(20) as f32,
        grown,
    );
    // Window layers are sorted at the end of the frame, so this lands below the window even
    // though it is painted after it, and never lags behind while it's dragged.
    ctx.layer_painter(egui::LayerId::new(
        egui::Order::Middle,
        Id::unique("rewind-glass-windows"),
    ))
    .add(sheet.shape());
}

/// Open a dialog in the middle of the window, ready for [`behind_window`] on glass.
pub fn window<'a>(ctx: &egui::Context, w: egui::Window<'a>) -> egui::Window<'a> {
    let w = w
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center());
    if !on() {
        return w;
    }
    let frame = egui::Frame::window(&ctx.global_style())
        .fill(Color32::TRANSPARENT)
        .stroke(Stroke::NONE)
        .shadow(egui::Shadow::NONE)
        .inner_margin(egui::Margin::same(16));
    w.frame(frame).order(egui::Order::Foreground)
}

/// 0..=1, springing up from the first frame `id` is used. Starts over when it was away.
fn appear(ctx: &egui::Context, id: Id) -> f32 {
    if !theme::animations_on() {
        return 1.0;
    }
    let frame = ctx.cumulative_frame_nr();
    let (mut s, last) = ctx
        .data(|d| d.get_temp::<(Spring, u64)>(id))
        .filter(|(_, last)| last + 1 >= frame)
        .unwrap_or((Spring::at(0.35), frame));
    if last != frame {
        s.step(1.0, 0.32, 0.9, frame_time(ctx), 0.004);
    }
    if s != Spring::at(1.0) {
        ctx.request_repaint();
    }
    ctx.data_mut(|d| d.insert_temp(id, (s, frame)));
    s.value
}

fn frame_time(ctx: &egui::Context) -> f32 {
    // After an idle pause the first frame would otherwise jump half the way.
    ctx.input(|i| i.stable_dt).clamp(0.0, 1.0 / 30.0)
}

// ---------------------------------------------------------------- the thumb

/// The moving part of a switch or segmented control: a solid knob at rest that lifts into a
/// clear lens while it is held or travels, and stretches as it speeds up. The feel (sizes,
/// springs) is rust-glass's.
#[derive(Clone, Copy, Default)]
pub struct Thumb {
    pos: Spring,
    width: Spring,
    lift: Spring,
    chase: Spring,
    /// Size of the track. Ids can move on to another control when a page changes; a different
    /// track means this motion belonged to something else.
    track: Vec2,
}

pub struct ThumbLook {
    pub rect: Rect,
    /// 0 a solid knob, 1 a lens.
    pub lift: f32,
}

/// Move the thumb of the control `id` towards `target` and say where it is now. `grow` is
/// how much larger the lifted lens is than the knob. `track` is what the thumb moves along:
/// positions are kept relative to it, so a resized window isn't a motion.
pub fn thumb(ui: &Ui, id: Id, track: Rect, target: Rect, held: bool, grow: Vec2) -> ThumbLook {
    thumb_with(ui, id, track, target, held, grow, TRAVEL)
}

/// Response and damping of a thumb on its way to a place it wasn't dragged to.
pub const TRAVEL: (f32, f32) = (0.30, 0.82);

/// [`thumb`] with its own spring towards the target.
pub fn thumb_with(
    ui: &Ui,
    id: Id,
    track: Rect,
    target: Rect,
    held: bool,
    grow: Vec2,
    follow: (f32, f32),
) -> ThumbLook {
    let ctx = ui.ctx();
    let id = id.with("glass-thumb");
    let origin = track.left();
    let goal = target.center().x - origin;
    let known = ctx.data(|d| d.get_temp::<Thumb>(id));
    let mut t = match known {
        Some(t) if theme::animations_on() && t.track == track.size() => t,
        // First seen, or animations are off: it's simply there.
        _ => Thumb {
            pos: Spring::at(goal),
            width: Spring::at(target.width()),
            track: track.size(),
            ..Thumb::default()
        },
    };
    let dt = frame_time(ctx);
    let mut moving = t.pos.step(goal, follow.0, follow.1, dt, 0.02);
    moving |= t.width.step(target.width(), 0.30, 0.9, dt, 0.05);
    let far = (t.pos.value - goal).abs() > target.width() * 0.18;
    if far && t.lift.value < 0.3 && theme::animations_on() {
        t.lift.value = 0.31;
    }
    let up = theme::animations_on() && (held || far);
    let (response, damping) = if up { (0.27, 0.72) } else { (0.36, 0.76) };
    moving |= t.lift.step(f32::from(up), response, damping, dt, 0.002);
    // The speed's own rate of change shapes the drop: speeding up stretches it along its
    // path, stopping squeezes it.
    moving |= t.chase.step(t.pos.velocity.abs(), 0.628, 0.5, dt, 2.0);
    if moving {
        ctx.request_repaint();
    }
    ctx.data_mut(|d| d.insert_temp(id, t));

    let lift = t.lift.value.max(0.0);
    let stretch =
        1.0 + 0.159 * (t.chase.velocity / 1000.0 / 2.4).tanh() * (0.2 + 0.8 * lift.min(1.0));
    let size = vec2(t.width.value, target.height()) + grow * lift;
    ThumbLook {
        rect: Rect::from_center_size(
            pos2(origin + t.pos.value, target.center().y),
            vec2(size.x * stretch, size.y / stretch),
        ),
        lift: lift.clamp(0.0, 1.0),
    }
}

/// [`thumb`] for a list: it travels up and down, and stretches that way too.
pub fn thumb_vertical(
    ui: &Ui,
    id: Id,
    track: Rect,
    target: Rect,
    held: bool,
    grow: Vec2,
    follow: (f32, f32),
) -> ThumbLook {
    // The same motion with the axes swapped.
    let swap = |r: Rect| Rect::from_min_max(pos2(r.top(), r.left()), pos2(r.bottom(), r.right()));
    let look = thumb_with(
        ui,
        id,
        swap(track),
        swap(target),
        held,
        vec2(grow.y, grow.x),
        follow,
    );
    ThumbLook {
        rect: swap(look.rect),
        lift: look.lift,
    }
}

/// The selected row of the side bar at rest: a sheet of glass in the accent colour. It gives
/// way to the lens as that lifts. For a place reserved under the labels.
pub fn selected_row(ui: &Ui, t: &ThumbLook) -> Shape {
    let Some(look) = LOOK.get() else {
        return Shape::Noop;
    };
    Sheet {
        tint: pal().accent,
        tint_alpha: 0.30,
        follow: 0.0,
        ..Sheet::new(
            &look,
            look.materials.regular,
            t.rect,
            t.rect.height() / 2.0,
            ui.opacity() * (1.0 - t.lift),
        )
    }
    .shape()
}

/// Paint a thumb whose knob has the colour `knob`. At rest that's two plain shapes; only a
/// lifted one is glass.
pub fn paint_thumb(ui: &Ui, t: &ThumbLook, knob: Color32) {
    let radius = t.rect.height() / 2.0;
    let Some(look) = LOOK.get().filter(|_| t.lift > 0.01) else {
        let r = CornerRadius::same(radius.min(255.0) as u8);
        ui.painter().rect_filled(
            t.rect.translate(vec2(0.0, 1.5)).expand(0.5),
            r,
            Color32::from_black_alpha(34),
        );
        ui.painter().rect_filled(t.rect, r, knob);
        return;
    };
    // The bend grows with the lift, and the knob turns clear early in it.
    let mut m = look.materials.lens;
    m.refraction *= t.lift;
    m.outer_refraction *= t.lift;
    m.dark_edge *= t.lift;
    // A lens without a knob (over labels) has nothing to turn back into: it thins out as it
    // sinks instead.
    let solid = f32::from(knob.a()) / 255.0;
    let presence = solid + (1.0 - solid) * (t.lift * 2.5).min(1.0);
    let sheet = Sheet {
        tint: knob,
        tint_alpha: solid * (1.0 - t.lift * 1.35).max(0.0).powf(1.2),
        follow: 0.0,
        live: true,
        ..Sheet::new(&look, m, t.rect, radius, ui.opacity() * presence)
    };
    ui.painter().add(sheet.shape());
}

/// The highlight of a selected segment.
pub fn selection(ui: &Ui, rect: Rect, radius: f32, strength: f32) {
    let p = pal();
    let r = CornerRadius::same(radius.min(255.0) as u8);
    ui.painter()
        .rect_filled(rect, r, p.accent.gamma_multiply(0.24 * strength));
    ui.painter().rect_stroke(
        rect,
        r,
        Stroke::new(1.0, p.accent.gamma_multiply(0.45 * strength)),
        StrokeKind::Inside,
    );
}

// ---------------------------------------------------------------- the page behind

/// Draw the backdrop when the theme has none, and keep a copy of the page for the glass on
/// it. Call right after the theme's own background was painted.
pub fn page(ui: &Ui) {
    let Some(look) = LOOK.get() else {
        // Switched off: give the graphics memory back.
        if HELD.replace(false) {
            ui.painter().add(Shape::Callback(egui::PaintCallback {
                rect: ui.max_rect(),
                callback: Arc::new(egui_glow::CallbackFn::new(|_, painter| {
                    release(painter.gl());
                })),
            }));
        }
        return;
    };
    HELD.set(true);
    let page = pal().panel;
    let backdrop = look.backdrop;
    // What the page looks like; the copy is good for as long as this and the size stay.
    let key = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (page, backdrop, theme::background_key()).hash(&mut h);
        h.finish()
    };
    ui.painter().add(Shape::Callback(egui::PaintCallback {
        rect: ui.max_rect(),
        callback: Arc::new(egui_glow::CallbackFn::new(move |info, painter| {
            with_gpu(painter, |gpu, gl| unsafe {
                gpu.page(gl, &info, page, backdrop, key)
            });
        })),
    }));
}

thread_local! {
    static HELD: Cell<bool> = const { Cell::new(false) };
}

// ---------------------------------------------------------------- OpenGL

/// Levels of the blur chain below the full-size copy.
const LEVELS: i32 = 5;

enum Gpu {
    Untried,
    Ready(Box<Renderer>),
    Failed(String),
}

static GPU: Mutex<Gpu> = Mutex::new(Gpu::Untried);

fn gpu() -> MutexGuard<'static, Gpu> {
    GPU.lock().unwrap_or_else(|p| p.into_inner())
}

/// Why glass can't be drawn on this PC, once that is known.
pub fn failure() -> Option<String> {
    match &*gpu() {
        Gpu::Failed(e) => Some(e.clone()),
        _ => None,
    }
}

fn with_gpu(
    painter: &egui_glow::Painter,
    draw: impl FnOnce(&mut Renderer, &glow::Context) -> Result<(), String>,
) {
    let gl = painter.gl();
    let mut state = gpu();
    if matches!(*state, Gpu::Untried) {
        *state = match unsafe { Renderer::new(gl) } {
            Ok(r) => Gpu::Ready(Box::new(r)),
            Err(e) => {
                log::warn!("Liquid Glass isn't available: {e}");
                Gpu::Failed(e)
            }
        };
    }
    if let Gpu::Ready(r) = &mut *state {
        r.target = painter.intermediate_fbo();
        if let Err(e) = draw(r, gl) {
            log::warn!("Liquid Glass stopped: {e}");
            unsafe { r.destroy(gl) };
            *state = Gpu::Failed(e);
        }
    }
}

fn release(gl: &glow::Context) {
    let mut state = gpu();
    if let Gpu::Ready(r) = &mut *state {
        unsafe { r.destroy(gl) };
        *state = Gpu::Untried;
    }
}

/// A copy of the screen with its blur chain, in the mip levels of one texture.
struct Copy {
    texture: glow::Texture,
    size: [i32; 2],
    key: Option<u64>,
}

struct Program {
    program: glow::Program,
    area: Option<glow::UniformLocation>,
    screen: Option<glow::UniformLocation>,
}

struct Renderer {
    glass: Program,
    glass_u: Option<glow::UniformLocation>,
    blur: Program,
    backdrop: Program,
    backdrop_page: Option<glow::UniformLocation>,
    backdrop_hue: Option<glow::UniformLocation>,
    vao: glow::VertexArray,
    fbo: glow::Framebuffer,
    page: Copy,
    live: Copy,
    /// Where egui draws; put back after every pass of our own.
    target: Option<glow::Framebuffer>,
    /// Ten bits per colour, where the driver allows it, keep dark blurs smooth.
    format: (i32, u32, u32),
}

/// A rectangle in physical pixels: left, top, right, bottom.
type Px = [i32; 4];

impl Renderer {
    unsafe fn new(gl: &glow::Context) -> Result<Self, String> {
        let version = ShaderVersion::get(gl);
        if !version.is_new_shader_interface() {
            return Err("it needs OpenGL 3.1 or newer".into());
        }
        let head = |fragment: bool| {
            let mut s = version.version_declaration().to_string();
            if version.is_embedded() && fragment {
                s.push_str("precision highp float;\nprecision highp int;\n");
            }
            s
        };
        let vert = format!("{}{}", head(false), include_str!("shaders/quad.vert"));
        let program = |body: &str, defines: &str| unsafe {
            build(gl, &vert, &format!("{}{defines}{body}", head(true)))
        };
        let glass = program(
            include_str!("shaders/glass.frag"),
            &format!("#define MAX_LOD {LEVELS}.0\n"),
        )?;
        let blur = program(include_str!("shaders/blur.frag"), "")?;
        let backdrop = program(include_str!("shaders/backdrop.frag"), "")?;
        let format = if version.is_embedded() {
            (glow::RGBA8 as i32, glow::RGBA, glow::UNSIGNED_BYTE)
        } else {
            (
                glow::RGB10_A2 as i32,
                glow::RGBA,
                glow::UNSIGNED_INT_2_10_10_10_REV,
            )
        };
        unsafe {
            Ok(Self {
                glass_u: gl.get_uniform_location(glass.program, "u"),
                backdrop_page: gl.get_uniform_location(backdrop.program, "page"),
                backdrop_hue: gl.get_uniform_location(backdrop.program, "hue"),
                glass,
                blur,
                backdrop,
                vao: gl.create_vertex_array()?,
                fbo: gl.create_framebuffer()?,
                page: Copy::new(gl)?,
                live: Copy::new(gl)?,
                target: None,
                format,
            })
        }
    }

    unsafe fn destroy(&mut self, gl: &glow::Context) {
        unsafe {
            for p in [&self.glass, &self.blur, &self.backdrop] {
                gl.delete_program(p.program);
            }
            gl.delete_vertex_array(self.vao);
            gl.delete_framebuffer(self.fbo);
            gl.delete_texture(self.page.texture);
            gl.delete_texture(self.live.texture);
        }
    }

    /// Draw `area` with `p` into whatever is bound, `size` pixels large.
    unsafe fn quad(&self, gl: &glow::Context, p: &Program, area: [f32; 4], size: [i32; 2]) {
        unsafe {
            gl.uniform_4_f32_slice(p.area.as_ref(), &area);
            gl.uniform_2_f32(p.screen.as_ref(), size[0] as f32, size[1] as f32);
            gl.viewport(0, 0, size[0], size[1]);
            gl.bind_vertex_array(Some(self.vao));
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
        }
    }

    unsafe fn page(
        &mut self,
        gl: &glow::Context,
        info: &egui::PaintCallbackInfo,
        page: Color32,
        backdrop: Option<[Rgb; 3]>,
        key: u64,
    ) -> Result<(), String> {
        let size = info.screen_size_px.map(|v| v as i32);
        if let Some(hues) = backdrop {
            unsafe {
                gl.use_program(Some(self.backdrop.program));
                let f = |v: u8| v as f32 / 255.0;
                gl.uniform_3_f32(
                    self.backdrop_page.as_ref(),
                    f(page.r()),
                    f(page.g()),
                    f(page.b()),
                );
                let hues: Vec<f32> = hues.as_flattened().iter().map(|v| f(*v)).collect();
                gl.uniform_3_f32_slice(self.backdrop_hue.as_ref(), &hues);
                let all = [0.0, 0.0, size[0] as f32, size[1] as f32];
                self.quad(gl, &self.backdrop, all, size);
            }
        }
        if self.page.key == Some(key) && self.page.size == size {
            return Ok(());
        }
        unsafe {
            self.page.fit(gl, size, self.format)?;
            self.copy(gl, &self.page, [0, 0, size[0], size[1]], LEVELS);
        }
        self.page.key = Some(key);
        Ok(())
    }

    /// Copy `area` of the screen into `copy` and blur it down to `levels`.
    unsafe fn copy(&self, gl: &glow::Context, copy: &Copy, area: Px, levels: i32) {
        let [w, h] = copy.size;
        unsafe {
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(copy.texture));
            // OpenGL counts rows from the bottom.
            gl.copy_tex_sub_image_2d(
                glow::TEXTURE_2D,
                0,
                area[0],
                h - area[3],
                area[0],
                h - area[3],
                area[2] - area[0],
                area[3] - area[1],
            );
            gl.disable(glow::BLEND);
            gl.use_program(Some(self.blur.program));
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.fbo));
            for level in 1..=levels {
                gl.framebuffer_texture_2d(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::TEXTURE_2D,
                    Some(copy.texture),
                    level,
                );
                // Only the level above can be read while this one is written.
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_BASE_LEVEL, level - 1);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAX_LEVEL, level - 1);
                let size = [(w >> level).max(1), (h >> level).max(1)];
                let (sx, sy) = (size[0] as f32 / w as f32, size[1] as f32 / h as f32);
                let part = [
                    (area[0] as f32 * sx).floor() - 1.0,
                    (area[1] as f32 * sy).floor() - 1.0,
                    (area[2] as f32 * sx).ceil() + 1.0,
                    (area[3] as f32 * sy).ceil() + 1.0,
                ];
                gl.scissor(0, 0, size[0], size[1]);
                self.quad(gl, &self.blur, part, size);
            }
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_BASE_LEVEL, 0);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAX_LEVEL, LEVELS);
            gl.bind_framebuffer(glow::FRAMEBUFFER, self.target);
            gl.enable(glow::BLEND);
        }
    }

    unsafe fn sheet(
        &mut self,
        gl: &glow::Context,
        info: &egui::PaintCallbackInfo,
        s: &Sheet,
    ) -> Result<(), String> {
        let screen = info.screen_size_px.map(|v| v as i32);
        let clip = info.clip_rect_in_pixels();
        if clip.width_px <= 0 || clip.height_px <= 0 {
            return Ok(());
        }
        let k = info.pixels_per_point;
        let m = &s.material;
        let b = s.bounds();
        let area = [b.left() * k, b.top() * k, b.right() * k, b.bottom() * k];
        if s.live {
            // Room for the bend and the blur to look outside the sheet itself.
            let reach = (m.outer_refraction + s.face.blur * 4.0 + 12.0) * k;
            let part = [
                ((area[0] - reach) as i32).clamp(0, screen[0]),
                ((area[1] - reach) as i32).clamp(0, screen[1]),
                ((area[2] + reach) as i32).clamp(0, screen[0]),
                ((area[3] + reach) as i32).clamp(0, screen[1]),
            ];
            if part[2] <= part[0] || part[3] <= part[1] {
                return Ok(());
            }
            unsafe {
                self.live.fit(gl, screen, self.format)?;
                // A clear lens never looks at the blurriest copies.
                let levels = if s.face.blur < 1.0 { 3 } else { LEVELS };
                self.copy(gl, &self.live, part, levels);
            }
        } else if self.page.size != screen {
            // No copy of the page yet at this size: nothing sensible to show.
            return Ok(());
        }
        let u = uniforms(s, k, screen);
        unsafe {
            gl.scissor(
                clip.left_px,
                clip.from_bottom_px,
                clip.width_px,
                clip.height_px,
            );
            gl.use_program(Some(self.glass.program));
            gl.active_texture(glow::TEXTURE0);
            let copy = if s.live { &self.live } else { &self.page };
            gl.bind_texture(glow::TEXTURE_2D, Some(copy.texture));
            gl.uniform_4_f32_slice(self.glass_u.as_ref(), &u);
            self.quad(gl, &self.glass, area, screen);
        }
        Ok(())
    }
}

/// The shader's numbers, in physical pixels. The order matches the defines in `glass.frag`.
fn uniforms(s: &Sheet, k: f32, screen: [i32; 2]) -> [f32; 52] {
    let m = &s.material;
    let size = s.rect.size().max(Vec2::splat(0.5));
    let (radius, power) = corner(size, s.radius);
    // The curved part can't be wider than the sheet, and the bend shrinks with it, so small
    // controls keep the same look.
    let fit = (size.min_elem() * 0.49 / m.depth.max(0.1)).min(1.0);
    let c = s.rect.center();
    let d = if s.dark { 1.0 } else { 0.0 };
    let mix = |a: f32, b: f32| a + (b - a) * d;
    let t = s.tint.to_normalized_gamma_f32();
    let (glow_at, glow) = s.glow.unwrap_or((c, 0.0));
    let glow = glow * 1.7 * (115.0 / size.max_elem().max(1.0)).min(1.0);
    let p = s.presence;
    [
        [0.0; 4],
        [c.x * k, c.y * k, size.x * 0.5 * k, size.y * 0.5 * k],
        [radius.x * k, radius.y * k, power, d],
        [t[0], t[1], t[2], s.tint_alpha],
        [
            m.refraction * fit.max(0.35) * p * k,
            m.depth * fit * k,
            m.outer_refraction * fit * p * k,
            m.outer_depth * fit * k,
        ],
        [
            m.dispersion,
            s.face.blur * k * p.sqrt(),
            p,
            s.face.saturation,
        ],
        [s.face.lo, s.face.hi, s.face.slope, m.light_spill * p],
        [
            (m.rim * mix(1.0, 0.72)).min(1.0),
            m.rim_width * k.max(1.0),
            m.rim_base,
            m.dark_edge,
        ],
        [
            m.edge_sides,
            m.inner_glow * mix(1.0, 0.6),
            m.inner_shadow,
            s.follow,
        ],
        [
            m.shadow * p,
            m.shadow_radius * k,
            m.shadow_y * k,
            m.shadow_tint,
        ],
        [m.shadow_hollow, k, glow * p, 73.0 * k],
        [
            screen[0] as f32,
            screen[1] as f32,
            glow_at.x * k,
            glow_at.y * k,
        ],
        [0.0; 4],
    ]
    .as_flattened()
    .try_into()
    .expect("13 vectors of 4")
}

/// Corner radii along each axis and the exponent of the corner curve. The curvature ramps up
/// instead of jumping where the straight edge ends.
fn corner(size: Vec2, radius: f32) -> (Vec2, f32) {
    let half = size.min_elem() * 0.5;
    if radius >= half - 0.01 {
        // A capsule: extend the curve along the long side.
        let k = ((size.max_elem() / size.min_elem().max(0.1)) - 1.0).clamp(0.0, 0.3) / 0.3;
        let r = Vec2::splat(half * 1.16).min(size * 0.5);
        return (Vec2::splat(half) * (1.0 - k) + r * k, 2.0 + 0.18 * k);
    }
    let radius = radius.max(0.01);
    let k = ((half - radius) / (radius * 0.35)).clamp(0.0, 1.0);
    (Vec2::splat(radius * (1.0 + 0.35 * k)), 2.0 + 0.83 * k)
}

impl Copy {
    unsafe fn new(gl: &glow::Context) -> Result<Self, String> {
        Ok(Self {
            texture: unsafe { gl.create_texture()? },
            size: [0, 0],
            key: None,
        })
    }

    /// Make the texture as large as the screen.
    unsafe fn fit(
        &mut self,
        gl: &glow::Context,
        size: [i32; 2],
        (internal, format, kind): (i32, u32, u32),
    ) -> Result<(), String> {
        if self.size == size {
            return Ok(());
        }
        self.key = None;
        unsafe {
            while gl.get_error() != glow::NO_ERROR {}
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.texture));
            for level in 0..=LEVELS {
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    level,
                    internal,
                    (size[0] >> level).max(1),
                    (size[1] >> level).max(1),
                    0,
                    format,
                    kind,
                    glow::PixelUnpackData::Slice(None),
                );
            }
            for (name, value) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR_MIPMAP_NEAREST),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, name, value as i32);
            }
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAX_LEVEL, LEVELS);
            match gl.get_error() {
                glow::NO_ERROR => {
                    self.size = size;
                    Ok(())
                }
                e => Err(format!("no graphics memory for the glass (0x{e:x})")),
            }
        }
    }
}

unsafe fn build(gl: &glow::Context, vert: &str, frag: &str) -> Result<Program, String> {
    unsafe {
        let program = gl.create_program()?;
        for (kind, source) in [(glow::VERTEX_SHADER, vert), (glow::FRAGMENT_SHADER, frag)] {
            let shader = gl.create_shader(kind)?;
            gl.shader_source(shader, source);
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                let log = gl.get_shader_info_log(shader);
                gl.delete_shader(shader);
                gl.delete_program(program);
                return Err(format!("the driver rejected a shader: {}", log.trim()));
            }
            gl.attach_shader(program, shader);
            // Deleted together with the program.
            gl.delete_shader(shader);
        }
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            let log = gl.get_program_info_log(program);
            gl.delete_program(program);
            return Err(format!("the driver rejected a shader: {}", log.trim()));
        }
        Ok(Program {
            area: gl.get_uniform_location(program, "area"),
            screen: gl.get_uniform_location(program, "screen"),
            program,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_never_leave_the_sheet() {
        for size in [vec2(300.0, 40.0), vec2(40.0, 40.0), vec2(12.0, 90.0)] {
            for radius in [0.0, 5.0, 16.0, 19.9, 20.0, 500.0] {
                let (r, n) = corner(size, radius);
                assert!(
                    r.x <= size.x * 0.5 + 0.01 && r.y <= size.y * 0.5 + 0.01,
                    "{size} {radius} {r}"
                );
                assert!((2.0..=2.84).contains(&n));
            }
        }
        // A square capsule is a circle.
        assert_eq!(corner(vec2(40.0, 40.0), 99.0), (Vec2::splat(20.0), 2.0));
    }
}
