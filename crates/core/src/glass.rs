//! Liquid Glass: the optional look where cards, bars and controls are drawn as glass that
//! bends and blurs what is behind them.
//!
//! The material model (its numbers, how the clear/tinted setting changes them, and the
//! springs) is adapted from rust-glass by Mohammad Amara (MasterKPG), used under the MIT
//! license: <https://github.com/MasterKPG/rust-glass>. The materials themselves are data in
//! a downloadable add-on; the app only knows how to draw them.
//!
//! Everything here is plain maths so it can be tested without a GPU, including the part
//! that keeps text readable: see [`card_tint`].

use serde::{Deserialize, Serialize};

use crate::theme::{contrast, luminance, mix, Palette, Rgb};

/// The clear/tinted setting a material is designed for.
pub const DEFAULT_TINT: f32 = 0.35;

/// Brightness ranges of fully tinted glass, light and dark, and how much colour it keeps.
const TINTED_LIGHT: [f32; 2] = [0.689, 0.998];
const TINTED_DARK: [f32; 2] = [0.145, 0.42];
const TINTED_COLOR: [f32; 2] = [0.556, 0.42];

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// The optical parameters of one kind of glass. Lengths are in points. The surface is flat
/// in the middle and curves down near its outline; light through the curved part bends
/// towards the middle.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GlassMaterial {
    /// How far the curved edge bends the backdrop towards the middle.
    pub refraction: f32,
    /// Width of the curved edge.
    pub depth: f32,
    /// Bend the other way, in a thin ring right at the outline.
    pub outer_refraction: f32,
    pub outer_depth: f32,
    /// Separation of colours at the edge, as a fraction of the bend.
    pub dispersion: f32,
    /// Blur radius of the backdrop.
    pub blur: f32,
    /// Brightness that black and white behind light glass turn into.
    pub light_range: [f32; 2],
    /// The same for dark glass.
    pub dark_range: [f32; 2],
    /// How fast brightness rises at the dark end, on light and on dark glass.
    pub range_slope: [f32; 2],
    pub saturation: f32,
    /// The bright edge that catches the light: strength, width, and the part of it that
    /// shows all around whatever the light direction.
    pub rim: f32,
    pub rim_width: f32,
    pub rim_base: f32,
    /// The thin dark line along the outline.
    pub dark_edge: f32,
    /// 1: the dark line sits on the left and right and the light on the top and bottom.
    pub edge_sides: f32,
    /// Light from the surroundings that spills onto the edge.
    pub light_spill: f32,
    pub inner_glow: f32,
    pub inner_shadow: f32,
    pub shadow: f32,
    pub shadow_radius: f32,
    pub shadow_y: f32,
    pub shadow_tint: f32,
    /// 1: only the edge casts the shadow, as with clear glass.
    pub shadow_hollow: f32,
    /// How much the clear/tinted setting changes this material.
    pub tint_response: f32,
}

impl Default for GlassMaterial {
    /// A plain sheet with no bend, edge or shadow. A value missing from an add-on file
    /// simply doesn't draw anything.
    fn default() -> Self {
        Self {
            refraction: 0.0,
            depth: 10.0,
            outer_refraction: 0.0,
            outer_depth: 4.0,
            dispersion: 0.0,
            blur: 4.0,
            light_range: [0.49, 0.99],
            dark_range: [0.114, 0.585],
            range_slope: [0.34, 0.92],
            saturation: 1.0,
            rim: 0.0,
            rim_width: 0.8,
            rim_base: 0.0,
            dark_edge: 0.0,
            edge_sides: 1.0,
            light_spill: 0.0,
            inner_glow: 0.0,
            inner_shadow: 0.0,
            shadow: 0.0,
            shadow_radius: 6.0,
            shadow_y: 4.0,
            shadow_tint: 0.0,
            shadow_hollow: 0.0,
            tint_response: 1.0,
        }
    }
}

impl GlassMaterial {
    /// Clamp every value into a range the shader can draw sensibly and cheaply, so a
    /// hand-edited file can't stall the GPU or produce NaNs.
    pub fn sanitized(self) -> Self {
        let d = Self::default();
        let c = |v: f32, lo: f32, hi: f32, fallback: f32| {
            if v.is_finite() {
                v.clamp(lo, hi)
            } else {
                fallback
            }
        };
        let range = |r: [f32; 2], f: [f32; 2]| {
            let lo = c(r[0], 0.0, 1.0, f[0]);
            [lo, c(r[1], 0.0, 1.0, f[1]).max(lo)]
        };
        Self {
            refraction: c(self.refraction, 0.0, 80.0, d.refraction),
            depth: c(self.depth, 0.5, 60.0, d.depth),
            outer_refraction: c(self.outer_refraction, 0.0, 30.0, d.outer_refraction),
            outer_depth: c(self.outer_depth, 0.5, 30.0, d.outer_depth),
            dispersion: c(self.dispersion, 0.0, 1.0, d.dispersion),
            blur: c(self.blur, 0.0, 24.0, d.blur),
            light_range: range(self.light_range, d.light_range),
            dark_range: range(self.dark_range, d.dark_range),
            range_slope: [
                c(self.range_slope[0], 0.0, 4.0, 0.0),
                c(self.range_slope[1], 0.0, 4.0, 0.0),
            ],
            saturation: c(self.saturation, 0.0, 3.0, d.saturation),
            rim: c(self.rim, 0.0, 1.0, d.rim),
            rim_width: c(self.rim_width, 0.2, 4.0, d.rim_width),
            rim_base: c(self.rim_base, 0.0, 1.0, d.rim_base),
            dark_edge: c(self.dark_edge, 0.0, 0.9, d.dark_edge),
            edge_sides: c(self.edge_sides, 0.0, 1.0, d.edge_sides),
            light_spill: c(self.light_spill, 0.0, 1.0, d.light_spill),
            inner_glow: c(self.inner_glow, 0.0, 1.0, d.inner_glow),
            inner_shadow: c(self.inner_shadow, 0.0, 1.0, d.inner_shadow),
            shadow: c(self.shadow, 0.0, 0.6, d.shadow),
            shadow_radius: c(self.shadow_radius, 0.5, 40.0, d.shadow_radius),
            shadow_y: c(self.shadow_y, -20.0, 20.0, d.shadow_y),
            shadow_tint: c(self.shadow_tint, 0.0, 1.0, d.shadow_tint),
            shadow_hollow: c(self.shadow_hollow, 0.0, 1.0, d.shadow_hollow),
            tint_response: c(self.tint_response, 0.0, 1.0, d.tint_response),
        }
    }

    /// This material with the clear/tinted `setting` (0 clear, 1 tinted) applied, on light
    /// or dark glass.
    pub fn face(&self, setting: f32, dark: bool) -> Face {
        let setting = setting.clamp(0.0, 1.0);
        // The lower half of the setting only changes the blur; brightness and colour change
        // over the upper half.
        let frost = (setting * 2.0 - 1.0).clamp(0.0, 1.0) * self.tint_response;
        let more = ((setting - DEFAULT_TINT) / (1.0 - DEFAULT_TINT)).max(0.0) * self.tint_response;
        let clear = ((DEFAULT_TINT - setting) / DEFAULT_TINT).max(0.0) * self.tint_response;
        let i = usize::from(dark);
        let (range, tinted) = if dark {
            (self.dark_range, TINTED_DARK)
        } else {
            (self.light_range, TINTED_LIGHT)
        };
        let lo = lerp(range[0], tinted[0], frost);
        let hi = lerp(range[1], tinted[1], frost);
        let asked = self.range_slope[i];
        let gentle = asked > 0.0 && asked < range[1] - range[0];
        let span = hi - lo;
        Face {
            lo,
            hi,
            slope: if gentle {
                lerp(asked, span, frost)
            } else {
                (asked * (1.0 - frost)).max(span)
            },
            blur: self.blur * (1.0 + more * 1.5) * (1.0 - 0.62 * clear),
            saturation: self.saturation * lerp(1.0, TINTED_COLOR[i], frost),
        }
    }
}

/// How a material changes the colours behind it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Face {
    pub lo: f32,
    pub hi: f32,
    pub slope: f32,
    pub blur: f32,
    pub saturation: f32,
}

impl Face {
    /// The colour of the glass over `behind`, coloured with `tint` at strength `alpha`. The
    /// same steps as the shader, away from the edge.
    pub fn over(&self, behind: Rgb, tint: Rgb, alpha: f32) -> Rgb {
        let f = |c: Rgb| c.map(|v| v as f32 / 255.0);
        let (c, t) = (f(behind), f(tint));
        let l = 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
        let toned = self.tone(l);
        std::array::from_fn(|i| {
            let face = (toned + (c[i] - l) * self.saturation).clamp(0.0, 1.0);
            let tinted = t[i] * (0.86 + 0.26 * l) + 0.05 * l;
            (lerp(face, tinted, alpha).clamp(0.0, 1.0) * 255.0).round() as u8
        })
    }

    fn tone(&self, l: f32) -> f32 {
        let range = (self.hi - self.lo).max(0.001);
        if self.slope < range {
            return self.lo + self.slope * l + (range - self.slope) * l * l;
        }
        let r = self.slope / range;
        self.lo + self.slope * l / (1.0 + (r * r * r - 1.0) * l * l * l).cbrt()
    }
}

/// Whether a theme needs dark glass.
pub fn is_dark(p: &Palette) -> bool {
    luminance(p.panel) < 0.25
}

/// How strongly glass is coloured with the theme's card colour. The setting asks for an
/// amount; more is added when text would otherwise be hard to read over any of the colours
/// in `behind` (the rules are the ones themes have to pass, see [`crate::theme`]).
pub fn card_tint(p: &Palette, m: &GlassMaterial, setting: f32, behind: &[Rgb]) -> f32 {
    let face = m.face(setting, is_dark(p));
    let mut alpha = lerp(0.12, 0.82, setting.clamp(0.0, 1.0));
    while alpha < 1.0 {
        let readable = behind.iter().all(|b| {
            let c = face.over(*b, p.card, alpha);
            contrast(p.text, c) >= 4.5 && contrast(p.muted, c) >= 3.0
        });
        if readable {
            return alpha;
        }
        alpha += 0.04;
    }
    1.0
}

/// The colours of the backdrop drawn behind the glass when a theme has none of its own:
/// glass over one flat colour has nothing to bend. Derived from the theme, and kept close
/// enough to the page colour that text placed straight on it stays readable.
pub fn backdrop_colors(p: &Palette) -> [Rgb; 3] {
    // The accent and two neighbours on the same side of the colour wheel, so they blend
    // into each other without going muddy.
    let hues = [p.accent, rotate(p.accent, -50.0), rotate(p.accent, -100.0)];
    // Text loses at most this much of the contrast it has on the plain page, so a
    // high-contrast theme stays one and a light theme stays light.
    let needed = (contrast(p.text, p.panel) * 0.62).clamp(4.5, 10.0);
    hues.map(|hue| {
        let mut k: f32 = if is_dark(p) { 0.46 } else { 0.40 };
        while k > 0.02 {
            let c = mix(p.panel, hue, k);
            if contrast(p.text, c) >= needed && contrast(p.muted, c) >= 3.0 {
                return c;
            }
            k -= 0.02;
        }
        p.panel
    })
}

/// Turn a colour around the colour wheel, keeping its brightness.
fn rotate(c: Rgb, degrees: f32) -> Rgb {
    // Rotation in YIQ space: cheap, and grey stays grey.
    let [r, g, b] = c.map(|v| v as f32 / 255.0);
    let y = 0.299 * r + 0.587 * g + 0.114 * b;
    let i = 0.596 * r - 0.274 * g - 0.322 * b;
    let q = 0.211 * r - 0.523 * g + 0.312 * b;
    let (s, k) = degrees.to_radians().sin_cos();
    let (i, q) = (i * k - q * s, i * s + q * k);
    [
        y + 0.956 * i + 0.621 * q,
        y - 0.272 * i - 0.647 * q,
        y - 1.106 * i + 1.703 * q,
    ]
    .map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// A glass add-on file: the materials, by what they are used for.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GlassFile {
    pub version: u32,
    pub name: String,
    pub author: String,
    pub materials: GlassMaterials,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GlassMaterials {
    /// Cards, the side bar and buttons.
    pub regular: GlassMaterial,
    /// Things that float above the page: dialogs, notifications, the apply bar.
    pub thick: GlassMaterial,
    /// The lens a switch or selection turns into while it moves.
    pub lens: GlassMaterial,
}

impl GlassFile {
    pub fn from_toml(text: &str) -> Result<GlassFile, String> {
        let mut f: GlassFile = toml::from_str(text).map_err(|e| e.to_string())?;
        if f.version != 1 {
            return Err("it was made for a different version of Rewind".into());
        }
        let m = &mut f.materials;
        for m in [&mut m.regular, &mut m.thick, &mut m.lens] {
            *m = m.sanitized();
        }
        Ok(f)
    }
}

/// A damped spring, solved exactly, so motion looks the same at any frame rate and a long
/// frame can't make it blow up.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
}

impl Spring {
    pub fn at(value: f32) -> Self {
        Self {
            value,
            velocity: 0.0,
        }
    }

    /// Move towards `target` for `dt` seconds. `response` is the time of one swing in
    /// seconds, `damping` 1 never overshoots. Stops within `precision` of the target and
    /// returns whether it is still moving.
    pub fn step(
        &mut self,
        target: f32,
        response: f32,
        damping: f32,
        dt: f32,
        precision: f32,
    ) -> bool {
        if self.value == target && self.velocity == 0.0 {
            return false;
        }
        let w = std::f32::consts::TAU / response.max(0.01);
        // Critical damping is a special case of the solution; just under it looks the same.
        let z = damping.clamp(0.05, 0.998);
        let (x0, v0) = (self.value - target, self.velocity);
        let wd = w * (1.0 - z * z).sqrt();
        let e = (-z * w * dt).exp();
        let (s, c) = (wd * dt).sin_cos();
        let b = (v0 + z * w * x0) / wd;
        let x = e * (x0 * c + b * s);
        let v = e * (v0 * c - (z * w * b + wd * x0) * s);
        // The envelope of what is left of the motion.
        if x.hypot((v + z * w * x) / wd) < precision {
            *self = Self::at(target);
            return false;
        }
        self.value = target + x;
        self.velocity = v;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeFile;

    fn pack() -> GlassFile {
        GlassFile::from_toml(include_str!("../../../addons/glass-liquid.toml")).unwrap()
    }

    fn themes() -> Vec<(String, Palette)> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../themes");
        let mut all = vec![("default".to_string(), Palette::default_dark())];
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let text = std::fs::read_to_string(e.path()).unwrap();
            let p = ThemeFile::from_toml(&text).unwrap().to_palette().unwrap();
            all.push((e.file_name().to_string_lossy().into_owned(), p));
        }
        all
    }

    #[test]
    fn the_bundled_pack_is_valid_and_really_glass() {
        let f = pack();
        assert!(!f.name.is_empty() && !f.author.is_empty());
        for m in [f.materials.regular, f.materials.thick, f.materials.lens] {
            assert_eq!(m, m.sanitized(), "the pack must already be in range");
            assert!(m.refraction > 0.0 && m.rim > 0.0);
        }
    }

    #[test]
    fn text_is_readable_on_glass_in_every_theme_at_every_setting() {
        let m = pack().materials;
        for (name, p) in themes() {
            let mut behind = backdrop_colors(&p).to_vec();
            behind.push(p.panel);
            for c in &behind {
                assert!(contrast(p.text, *c) >= 4.5, "{name}: text on the backdrop");
                assert!(contrast(p.muted, *c) >= 3.0, "{name}: hints on backdrop");
            }
            for material in [m.regular, m.thick] {
                for step in 0..=10 {
                    let s = step as f32 / 10.0;
                    let a = card_tint(&p, &material, s, &behind);
                    let face = material.face(s, is_dark(&p));
                    for b in &behind {
                        let c = face.over(*b, p.card, a);
                        assert!(
                            contrast(p.text, c) >= 4.4 && contrast(p.muted, c) >= 2.9,
                            "{name} at {s}: tint {a}, {c:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_bright_photo_behind_the_glass_gets_more_tint() {
        let p = Palette::default_dark();
        let m = pack().materials.regular;
        let calm = card_tint(&p, &m, 0.0, &[p.panel]);
        let photo = card_tint(&p, &m, 0.0, &[[255, 255, 255], [0, 0, 0]]);
        assert!(photo > calm, "{photo} {calm}");
    }

    #[test]
    fn the_setting_runs_from_clear_to_tinted() {
        let m = pack().materials.regular;
        let (clear, preset, tinted) = (
            m.face(0.0, true),
            m.face(DEFAULT_TINT, true),
            m.face(1.0, true),
        );
        assert!(clear.blur < preset.blur && preset.blur < tinted.blur);
        assert_eq!(preset.lo, m.dark_range[0]);
        assert!(tinted.hi < preset.hi);
        // The lens must stay clear whatever the setting.
        let lens = pack().materials.lens;
        assert_eq!(lens.face(1.0, true).hi, lens.dark_range[1]);
    }

    #[test]
    fn hostile_numbers_are_tamed() {
        let f = GlassFile::from_toml(
            "version = 1\n[materials.regular]\nrefraction = 1e30\nblur = nan\ndepth = -4\ndark_range = [0.9, 0.1]\n",
        )
        .unwrap();
        let m = f.materials.regular;
        assert_eq!(m.refraction, 80.0);
        assert!(m.blur.is_finite() && m.depth > 0.0);
        assert!(m.dark_range[1] >= m.dark_range[0]);
        assert!(GlassFile::from_toml("version = 2").is_err());
        assert!(GlassFile::from_toml("version = ").is_err());
    }

    #[test]
    fn springs_arrive_and_do_not_depend_on_the_frame_rate() {
        let run = |fps: usize| {
            let mut s = Spring::at(0.0);
            for _ in 0..fps / 4 {
                s.step(1.0, 0.3, 0.8, 1.0 / fps as f32, 0.0);
            }
            s.value
        };
        assert!((run(60) - run(240)).abs() < 1e-3);
        let mut s = Spring::at(0.0);
        let mut n = 0;
        while s.step(1.0, 0.3, 0.8, 1.0 / 60.0, 0.002) {
            n += 1;
            assert!(n < 120, "never settles");
        }
        assert_eq!(s, Spring::at(1.0));
        // One very long frame lands on the target instead of exploding.
        let mut s = Spring::at(0.0);
        s.step(1.0, 0.3, 0.5, 30.0, 0.002);
        assert_eq!(s.value, 1.0);
    }

    #[test]
    fn rotating_a_colour_keeps_grey_grey() {
        assert_eq!(rotate([128, 128, 128], 60.0), [128, 128, 128]);
        assert_ne!(rotate([74, 214, 167], 60.0), [74, 214, 167]);
    }
}
