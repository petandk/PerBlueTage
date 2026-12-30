//! Draws the card with Direct2D (software) into a bitmap for the layered window.
//! Everything is created per draw and released, since draws are rare.

use crate::scan::{Kind, Tile};
use perbluetage::battery::{Charge, Level};
use std::f32::consts::TAU;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow};
use windows::core::{BOOL, HSTRING, Result, w};
use windows_numerics::Vector2;

const COLUMNS: usize = 4;
const EMPTY_W: f32 = 200.0;
const EMPTY_H: f32 = 56.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Classic,
    Modern,
}

/// How the card looks.
#[derive(Clone, Copy)]
pub struct Look {
    pub light: bool,
    pub style: Style,
    /// Opacity of the card background, in percent.
    pub opacity: u8,
}

/// Sizes in 96-DPI units.
struct Layout {
    /// Space around the card for its shadow.
    margin: f32,
    pad: f32,
    tile: (f32, f32),
    radius: f32,
    stroke: f32,
    corner: f32,
    icon: f32,
    /// Top, height and font size of the battery text.
    value: (f32, f32, f32),
    /// Space above the ring, and top of the device name.
    top: f32,
    name: f32,
}

const CLASSIC: Layout = Layout {
    margin: 0.0,
    pad: 10.0,
    tile: (92.0, 116.0),
    radius: 29.0,
    stroke: 6.0,
    corner: 20.0,
    icon: 22.0,
    value: (74.0, 20.0, 15.0),
    top: 0.0,
    name: 95.0,
};

const MODERN: Layout = Layout {
    margin: 12.0,
    pad: 10.0,
    tile: (108.0, 140.0),
    radius: 31.0,
    stroke: 6.0,
    corner: 28.0,
    icon: 21.0,
    value: (88.0, 24.0, 18.0),
    top: 12.0,
    name: 112.0,
};

fn layout(style: Style) -> &'static Layout {
    match style {
        Style::Classic => &CLASSIC,
        Style::Modern => &MODERN,
    }
}

const GREEN: D2D1_COLOR_F = rgb(0x34, 0xC7, 0x59, 1.0);
const YELLOW: D2D1_COLOR_F = rgb(0xFF, 0xC4, 0x0A, 1.0);
const RED: D2D1_COLOR_F = rgb(0xFF, 0x45, 0x3A, 1.0);

/// Start and end colours of a gradient.
type Blend = (D2D1_COLOR_F, D2D1_COLOR_F);

const fn hex(c: u32) -> D2D1_COLOR_F {
    rgb((c >> 16) as u8, (c >> 8) as u8, c as u8, 1.0)
}

fn fade(c: D2D1_COLOR_F, by: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { a: c.a * by, ..c }
}

const fn rgb(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a }
}

/// Size of the card, without its margin.
fn card_dips(tiles: usize, l: &Layout) -> (f32, f32) {
    if tiles == 0 {
        return (EMPTY_W, EMPTY_H);
    }
    let (cols, rows) = (tiles.min(COLUMNS), tiles.div_ceil(COLUMNS));
    (l.pad * 2.0 + l.tile.0 * cols as f32, l.pad * 2.0 + l.tile.1 * rows as f32)
}

/// Window size in pixels.
pub fn size(tiles: usize, dpi: u32, style: Style) -> SIZE {
    let l = layout(style);
    let (w, h) = card_dips(tiles, l);
    let px = |v: f32| ((v + l.margin * 2.0) * dpi as f32 / 96.0).ceil() as i32;
    SIZE { cx: px(w), cy: px(h) }
}

struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    #[cfg(debug_assertions)]
    bits: *const u8,
}

impl Surface {
    fn new(size: SIZE) -> Result<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size.cx,
                biHeight: -size.cy,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let dc = CreateCompatibleDC(None);
            let old = SelectObject(dc, bitmap.into());
            Ok(Self {
                dc,
                bitmap,
                old,
                #[cfg(debug_assertions)]
                bits: bits.cast(),
            })
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

pub fn draw(hwnd: HWND, tiles: &[Tile], origin: POINT, dpi: u32, look: Look) -> Result<()> {
    #[cfg(debug_assertions)]
    export(tiles, look)?;
    let (surface, size) = render(tiles, dpi, look)?;
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
        ..Default::default()
    };
    unsafe {
        UpdateLayeredWindow(
            hwnd, None, Some(&origin), Some(&size), Some(surface.dc), Some(&POINT::default()),
            COLORREF(0), Some(&blend), ULW_ALPHA,
        )
    }
}

/// For the README images: writes width, height and premultiplied BGRA pixels at
/// double size to the file named in PERBLUETAGE_EXPORT.
#[cfg(debug_assertions)]
fn export(tiles: &[Tile], look: Look) -> Result<()> {
    let Some(file) = std::env::var_os("PERBLUETAGE_EXPORT") else { return Ok(()) };
    let (surface, size) = render(tiles, 192, look)?;
    let mut data = [size.cx.to_le_bytes(), size.cy.to_le_bytes()].concat();
    unsafe {
        let _ = GdiFlush();
        data.extend_from_slice(std::slice::from_raw_parts(surface.bits, (size.cx * size.cy * 4) as usize));
    }
    let _ = std::fs::write(file, data);
    Ok(())
}

fn render(tiles: &[Tile], dpi: u32, look: Look) -> Result<(Surface, SIZE)> {
    let size = size(tiles.len(), dpi, look.style);
    let surface = Surface::new(size)?;
    unsafe {
        let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let target = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: dpi as f32,
            dpiY: dpi as f32,
            ..Default::default()
        })?;
        target.BindDC(surface.dc, &RECT { left: 0, top: 0, right: size.cx, bottom: size.cy })?;
        target.BeginDraw();
        let painted = Painter::new(&factory, &target, look).and_then(|p| p.card(tiles));
        target.EndDraw(None, None)?;
        painted?;
    }
    Ok((surface, size))
}

struct Painter<'a> {
    factory: &'a ID2D1Factory,
    target: &'a ID2D1DCRenderTarget,
    look: Look,
    layout: &'static Layout,
    round: ID2D1StrokeStyle,
    icons: IDWriteTextFormat,
    small_icons: IDWriteTextFormat,
    value: IDWriteTextFormat,
    message: IDWriteTextFormat,
    label: IDWriteTextFormat,
    /// Card background, from the top left to the bottom right.
    card: [D2D1_COLOR_F; 3],
    track: D2D1_COLOR_F,
    text: D2D1_COLOR_F,
    dim: D2D1_COLOR_F,
}

impl<'a> Painter<'a> {
    unsafe fn new(factory: &'a ID2D1Factory, target: &'a ID2D1DCRenderTarget, look: Look) -> Result<Self> {
        unsafe {
            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let mut fonts = None;
            write.GetSystemFontCollection(&mut fonts, false)?;
            // Windows 11 has Segoe Fluent Icons; Windows 10 has MDL2 with the same symbols.
            let (mut index, mut fluent) = (0, BOOL(0));
            if let Some(fonts) = &fonts {
                fonts.FindFamilyName(w!("Segoe Fluent Icons"), &mut index, &mut fluent)?;
            }
            let icon_font = if fluent.as_bool() { w!("Segoe Fluent Icons") } else { w!("Segoe MDL2 Assets") };
            let format = |font, weight, size: f32| -> Result<IDWriteTextFormat> {
                let f = write.CreateTextFormat(
                    font, None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!(""),
                )?;
                f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                Ok(f)
            };
            let label = format(w!("Segoe UI"), DWRITE_FONT_WEIGHT_NORMAL, 11.0)?;
            let dots = write.CreateEllipsisTrimmingSign(&label)?;
            label.SetTrimming(
                &DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() }, &dots,
            )?;
            let round = factory.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    miterLimit: 10.0,
                    ..Default::default()
                },
                None,
            )?;
            // ClearType needs an opaque background.
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let layout = layout(look.style);
            let a = look.opacity as f32 / 100.0;
            let (card, ink) = match (look.style, look.light) {
                (Style::Classic, true) => ([0xF6F6F8; 3], 0x1C1C1C),
                (Style::Classic, false) => ([0x1E1E20; 3], 0xFFFFFF),
                (Style::Modern, true) => ([0xCFE6FF, 0xE6DBFF, 0xFFDCEB], 0x251B4D),
                (Style::Modern, false) => ([0x16204A, 0x3A2380, 0x6A2A86], 0xFFFFFF),
            };
            let card = card.map(|c| fade(hex(c), a));
            // Windows 11's newer text font, for the modern look only.
            let mut variable = BOOL(0);
            if let Some(fonts) = &fonts {
                fonts.FindFamilyName(w!("Segoe UI Variable Display"), &mut index, &mut variable)?;
            }
            let modern = look.style == Style::Modern && variable.as_bool();
            let text_font = if modern { w!("Segoe UI Variable Display") } else { w!("Segoe UI") };
            let ink = |a| fade(hex(ink), a);
            Ok(Self {
                factory, target, look, layout, round, label, card,
                icons: format(icon_font, DWRITE_FONT_WEIGHT_NORMAL, layout.icon)?,
                small_icons: format(icon_font, DWRITE_FONT_WEIGHT_NORMAL, 11.0)?,
                value: format(text_font, DWRITE_FONT_WEIGHT_SEMI_BOLD, layout.value.2)?,
                message: format(w!("Segoe UI"), DWRITE_FONT_WEIGHT_SEMI_BOLD, 15.0)?,
                track: ink(0.16),
                text: ink(1.0),
                dim: ink(0.65),
            })
        }
    }

    unsafe fn card(&self, tiles: &[Tile]) -> Result<()> {
        unsafe {
            self.target.Clear(Some(&D2D1_COLOR_F::default()));
            let l = self.layout;
            let (w, h) = card_dips(tiles.len(), l);
            let rect = D2D_RECT_F { left: l.margin, top: l.margin, right: l.margin + w, bottom: l.margin + h };
            self.background(rect)?;
            if tiles.is_empty() {
                return self.write("No devices connected", &self.label, rect, self.dim);
            }
            for (i, tile) in tiles.iter().enumerate() {
                let x = l.margin + l.pad + l.tile.0 * (i % COLUMNS) as f32;
                let y = l.margin + l.pad + l.tile.1 * (i / COLUMNS) as f32;
                self.tile(tile, x, y)?;
            }
            Ok(())
        }
    }

    unsafe fn background(&self, rect: D2D_RECT_F) -> Result<()> {
        let corner = self.layout.corner;
        // Positive `by` grows the shape, negative shrinks it.
        let shape = |by: f32| D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: rect.left - by, top: rect.top - by, right: rect.right + by, bottom: rect.bottom + by,
            },
            radiusX: corner + by,
            radiusY: corner + by,
        };
        unsafe {
            let [a, b, c] = self.card;
            let fill = self.gradient(&[a, b, c], rect)?;
            self.target.FillRoundedRectangle(&shape(0.0), &fill);
            if self.look.style == Style::Classic {
                return Ok(());
            }
            // The shadow is drawn only outside, so it does not darken a see-through card.
            let steps = self.layout.margin as i32;
            for i in 0..steps {
                let fade = 1.0 - i as f32 / steps as f32;
                let shadow = self.target.CreateSolidColorBrush(&rgb(0, 0, 0, 0.16 * fade * fade), None)?;
                self.target.DrawRoundedRectangle(&shape(i as f32 + 0.5), &shadow, 1.0, None);
            }
            let edge = rgb(0xFF, 0xFF, 0xFF, if self.look.light { 0.8 } else { 0.2 });
            let edge = self.target.CreateSolidColorBrush(&edge, None)?;
            self.target.DrawRoundedRectangle(&shape(-0.5), &edge, 1.0, None);
            Ok(())
        }
    }

    /// Gradient from the top left to the bottom right of `rect`.
    unsafe fn gradient(&self, colors: &[D2D1_COLOR_F], rect: D2D_RECT_F) -> Result<ID2D1LinearGradientBrush> {
        let last = (colors.len() - 1) as f32;
        let stops: Vec<_> = (0..)
            .zip(colors)
            .map(|(i, &color)| D2D1_GRADIENT_STOP { position: i as f32 / last, color })
            .collect();
        unsafe {
            let stops = self.target.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
            let line = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { x: rect.left, y: rect.top },
                endPoint: Vector2 { x: rect.right, y: rect.bottom },
            };
            self.target.CreateLinearGradientBrush(&line, None, &stops)
        }
    }

    /// Modern look: a frosted panel, and a coloured badge for the kind of device.
    unsafe fn panel(&self, tile: &Tile, x: f32, y: f32, center: Vector2) -> Result<()> {
        let Layout { tile: (w, h), .. } = *self.layout;
        let rect = D2D_RECT_F { left: x + 4.0, top: y + 4.0, right: x + w - 4.0, bottom: y + h - 4.0 };
        let shape = D2D1_ROUNDED_RECT { rect, radiusX: 20.0, radiusY: 20.0 };
        let white = |a| rgb(0xFF, 0xFF, 0xFF, a);
        let (glass, edge) = if self.look.light {
            ([white(0.75), white(0.35)], [white(1.0), white(0.4)])
        } else {
            ([white(0.17), white(0.05)], [white(0.38), white(0.06)])
        };
        let (from, to) = match tile.kind {
            Kind::Gamepad => (0xA78BFA, 0x6D28D9),
            Kind::Headphones => (0xFF7AB8, 0xDB2777),
            Kind::Keyboard => (0xFFB057, 0xEA580C),
            Kind::Mouse => (0x5CC8FF, 0x2563EB),
            Kind::Phone => (0x5EEAD4, 0x0D9488),
            Kind::Other => (0x93A5FF, 0x4F46E5),
        };
        let by = if tile.last_known() { 0.4 } else { 1.0 };
        let r = 22.0;
        let badge = D2D_RECT_F { left: center.x - r, top: center.y - r, right: center.x + r, bottom: center.y + r };
        unsafe {
            self.target.FillRoundedRectangle(&shape, &self.gradient(&glass, rect)?);
            self.target.DrawRoundedRectangle(&shape, &self.gradient(&edge, rect)?, 1.0, None);
            let fill = self.gradient(&[fade(hex(from), by), fade(hex(to), by)], badge)?;
            self.target.FillEllipse(&D2D1_ELLIPSE { point: center, radiusX: r, radiusY: r }, &fill);
        }
        Ok(())
    }

    unsafe fn tile(&self, tile: &Tile, x: f32, y: f32) -> Result<()> {
        let l = self.layout;
        let center = Vector2 { x: x + l.tile.0 / 2.0, y: y + l.top + l.radius + l.stroke };
        let modern = self.look.style == Style::Modern;
        let charging = tile.reading.is_some_and(|r| r.charging == Some(true));
        let charge = tile.reading.map(|r| r.charge);
        let value = tile.value();
        let old = tile.last_known();
        let shade = |c: D2D1_COLOR_F| if old { fade(c, 0.4) } else { c };
        let ring = |b: Band| {
            let (from, to) = if modern { blend(b) } else { (color(b), color(b)) };
            (shade(from), shade(to))
        };
        let track = (self.track, self.track);
        let line = |top: f32, height: f32| D2D_RECT_F {
            left: x + 4.0, top: y + top, right: x + l.tile.0 - 4.0, bottom: y + top + height,
        };
        let around = |dy: f32| D2D_RECT_F {
            left: center.x - 20.0, right: center.x + 20.0, top: center.y + dy - 14.0, bottom: center.y + dy + 14.0,
        };
        unsafe {
            if modern {
                self.panel(tile, x, y, center)?;
            }
            match charge {
                // Coarse levels: four separate segments, so they never look like a percentage.
                Some(Charge::Level(l)) => {
                    let lit = match l {
                        Level::Empty => 0,
                        Level::Critical => 1,
                        Level::Low => 2,
                        Level::Medium => 3,
                        Level::Full => 4,
                    };
                    for i in 0..4 {
                        let color = if i < lit { ring(level_band(l)) } else { track };
                        self.arc(center, i as f32 / 4.0 + 0.033, 0.25 - 0.066, color)?;
                    }
                }
                _ => {
                    self.arc(center, 0.0, 1.0, track)?;
                    if let Some(Charge::Percent(p)) = charge
                        && p > 0
                    {
                        self.arc(center, 0.0, p as f32 / 100.0, ring(band(p)))?;
                    }
                }
            }
            let icon = match tile.kind {
                Kind::Gamepad => "\u{E7FC}",
                Kind::Headphones => "\u{E7F6}",
                Kind::Keyboard => "\u{E765}",
                Kind::Mouse => "\u{E962}",
                Kind::Phone => "\u{E8EA}",
                Kind::Other => "\u{E702}",
            };
            if modern {
                self.write(icon, &self.icons, around(0.0), shade(rgb(0xFF, 0xFF, 0xFF, 1.0)))?;
                if charging {
                    // A small badge on the ring's lower right.
                    let c = Vector2 { x: center.x + 23.0, y: center.y + 23.0 };
                    let dot = D2D1_ELLIPSE { point: c, radiusX: 10.0, radiusY: 10.0 };
                    let fill = self.target.CreateSolidColorBrush(&rgb(0xFF, 0xFF, 0xFF, 1.0), None)?;
                    self.target.FillEllipse(&dot, &fill);
                    let rect = D2D_RECT_F { left: c.x - 10.0, top: c.y - 10.0, right: c.x + 10.0, bottom: c.y + 10.0 };
                    self.write("\u{E945}", &self.small_icons, rect, hex(0x059669))?;
                }
            } else {
                self.write(icon, &self.icons, around(if charging { -5.0 } else { 0.0 }), shade(self.text))?;
                if charging {
                    self.write("\u{E945}", &self.small_icons, around(13.0), GREEN)?;
                }
            }
            let font = if charge.is_some() { &self.value } else { &self.message };
            self.write(&value, font, line(l.value.0, l.value.1), if old { self.dim } else { self.text })?;
            let mut name = line(l.name, 16.0);
            if modern {
                (name.left, name.right) = (name.left + 6.0, name.right - 6.0);
            }
            self.write(&tile.name, &self.label, name, self.dim)
        }
    }

    /// Arc clockwise from the top. `start` and `length` are fractions of a turn.
    unsafe fn arc(&self, c: Vector2, start: f32, length: f32, (from, to): Blend) -> Result<()> {
        let Layout { radius, stroke, .. } = *self.layout;
        unsafe {
            let bounds =
                D2D_RECT_F { left: c.x - radius, top: c.y - radius, right: c.x + radius, bottom: c.y + radius };
            let brush = self.gradient(&[from, to], bounds)?;
            // Only the coloured part of a modern ring glows, not its grey track.
            let glow = self.look.style == Style::Modern && from != self.track;
            let halo = self.gradient(&[fade(from, 0.22), fade(to, 0.22)], bounds)?;
            if length >= 0.999 {
                let ring = D2D1_ELLIPSE { point: c, radiusX: radius, radiusY: radius };
                if glow {
                    self.target.DrawEllipse(&ring, &halo, stroke + 6.0, None);
                }
                self.target.DrawEllipse(&ring, &brush, stroke, None);
                return Ok(());
            }
            let at = |t: f32| {
                let (s, k) = (t * TAU).sin_cos();
                Vector2 { x: c.x + radius * s, y: c.y - radius * k }
            };
            let path = self.factory.CreatePathGeometry()?;
            let sink = path.Open()?;
            sink.BeginFigure(at(start), D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: at(start + length),
                size: D2D_SIZE_F { width: radius, height: radius },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: if length > 0.5 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            sink.Close()?;
            if glow {
                self.target.DrawGeometry(&path, &halo, stroke + 6.0, &self.round);
            }
            self.target.DrawGeometry(&path, &brush, stroke, &self.round);
            Ok(())
        }
    }

    unsafe fn write(&self, s: &str, f: &IDWriteTextFormat, rect: D2D_RECT_F, color: D2D1_COLOR_F) -> Result<()> {
        unsafe {
            let brush = self.target.CreateSolidColorBrush(&color, None)?;
            let s = HSTRING::from(s);
            self.target.DrawText(&s, f, &rect, &brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            Ok(())
        }
    }
}

#[derive(Clone, Copy)]
enum Band {
    Good,
    Low,
    Critical,
}

fn band(percent: u8) -> Band {
    match percent {
        0..=10 => Band::Critical,
        11..=20 => Band::Low,
        _ => Band::Good,
    }
}

fn level_band(level: Level) -> Band {
    match level {
        Level::Empty | Level::Critical => Band::Critical,
        Level::Low => Band::Low,
        Level::Medium | Level::Full => Band::Good,
    }
}

fn color(band: Band) -> D2D1_COLOR_F {
    match band {
        Band::Good => GREEN,
        Band::Low => YELLOW,
        Band::Critical => RED,
    }
}

/// Ring colours of the modern look. They mean the same as the plain ones.
fn blend(band: Band) -> Blend {
    match band {
        Band::Good => (hex(0x5EF2C2), hex(0x10B981)),
        Band::Low => (hex(0xFFE066), hex(0xFF9500)),
        Band::Critical => (hex(0xFF8A7A), hex(0xFF2D55)),
    }
}
