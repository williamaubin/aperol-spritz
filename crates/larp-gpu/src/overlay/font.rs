//! The overlay's font: our own glyphs for the printable ASCII characters,
//! five pixels wide and nine high (seven above the baseline, two below
//! it), drawn here by hand. `#` is a pixel set; rows top to bottom, split
//! by `/`. [`glyph`] smooths them to ten by eighteen (Scale2x), which
//! rounds the diagonals.

/// Glyphs from 0x20 (space) to 0x7E (tilde).
const GLYPHS: [&str; 95] = [
    "...../...../...../...../...../...../...../...../.....", // space
    "..#../..#../..#../..#../..#../...../..#../...../.....", // !
    ".#.#./.#.#./...../...../...../...../...../...../.....", // "
    ".#.#./.#.#./#####/.#.#./#####/.#.#./.#.#./...../.....", // #
    "..#../.####/#.#../.###./..#.#/####./..#../...../.....", // $
    "##.../##..#/...#./..#../.#.../#..##/...##/...../.....", // %
    ".##../#..#./#.#../.#.../#.#.#/#..#./.##.#/...../.....", // &
    "..#../..#../...../...../...../...../...../...../.....", // '
    "...#./..#../.#.../.#.../.#.../..#../...#./...../.....", // (
    ".#.../..#../...#./...#./...#./..#../.#.../...../.....", // )
    "...../..#../#.#.#/.###./#.#.#/..#../...../...../.....", // *
    "...../..#../..#../#####/..#../..#../...../...../.....", // +
    "...../...../...../...../...../..#../..#../.#.../.....", // ,
    "...../...../...../#####/...../...../...../...../.....", // -
    "...../...../...../...../...../...../..#../...../.....", // .
    "...../....#/...#./..#../.#.../#..../...../...../.....", // /
    ".###./#...#/#..##/#.#.#/##..#/#...#/.###./...../.....", // 0
    "..#../.##../..#../..#../..#../..#../.###./...../.....", // 1
    ".###./#...#/....#/...#./..#../.#.../#####/...../.....", // 2
    "#####/...#./..#../...#./....#/#...#/.###./...../.....", // 3
    "...#./..##./.#.#./#..#./#####/...#./...#./...../.....", // 4
    "#####/#..../####./....#/....#/#...#/.###./...../.....", // 5
    "..##./.#.../#..../####./#...#/#...#/.###./...../.....", // 6
    "#####/....#/...#./..#../.#.../.#.../.#.../...../.....", // 7
    ".###./#...#/#...#/.###./#...#/#...#/.###./...../.....", // 8
    ".###./#...#/#...#/.####/....#/...#./.##../...../.....", // 9
    "...../...../..#../...../...../..#../...../...../.....", // :
    "...../...../..#../...../...../..#../.#.../...../.....", // ;
    "...#./..#../.#.../#..../.#.../..#../...#./...../.....", // <
    "...../...../#####/...../#####/...../...../...../.....", // =
    ".#.../..#../...#./....#/...#./..#../.#.../...../.....", // >
    ".###./#...#/....#/...#./..#../...../..#../...../.....", // ?
    ".###./#...#/....#/.##.#/#.#.#/#.#.#/.###./...../.....", // @
    ".###./#...#/#...#/#####/#...#/#...#/#...#/...../.....", // A
    "####./#...#/#...#/####./#...#/#...#/####./...../.....", // B
    ".###./#...#/#..../#..../#..../#...#/.###./...../.....", // C
    "###../#..#./#...#/#...#/#...#/#..#./###../...../.....", // D
    "#####/#..../#..../####./#..../#..../#####/...../.....", // E
    "#####/#..../#..../####./#..../#..../#..../...../.....", // F
    ".###./#...#/#..../#.###/#...#/#...#/.####/...../.....", // G
    "#...#/#...#/#...#/#####/#...#/#...#/#...#/...../.....", // H
    ".###./..#../..#../..#../..#../..#../.###./...../.....", // I
    "..###/...#./...#./...#./...#./#..#./.##../...../.....", // J
    "#...#/#..#./#.#../##.../#.#../#..#./#...#/...../.....", // K
    "#..../#..../#..../#..../#..../#..../#####/...../.....", // L
    "#...#/##.##/#.#.#/#.#.#/#...#/#...#/#...#/...../.....", // M
    "#...#/#...#/##..#/#.#.#/#..##/#...#/#...#/...../.....", // N
    ".###./#...#/#...#/#...#/#...#/#...#/.###./...../.....", // O
    "####./#...#/#...#/####./#..../#..../#..../...../.....", // P
    ".###./#...#/#...#/#...#/#.#.#/#..#./.##.#/...../.....", // Q
    "####./#...#/#...#/####./#.#../#..#./#...#/...../.....", // R
    ".####/#..../#..../.###./....#/....#/####./...../.....", // S
    "#####/..#../..#../..#../..#../..#../..#../...../.....", // T
    "#...#/#...#/#...#/#...#/#...#/#...#/.###./...../.....", // U
    "#...#/#...#/#...#/#...#/#...#/.#.#./..#../...../.....", // V
    "#...#/#...#/#...#/#.#.#/#.#.#/#.#.#/.#.#./...../.....", // W
    "#...#/#...#/.#.#./..#../.#.#./#...#/#...#/...../.....", // X
    "#...#/#...#/#...#/.#.#./..#../..#../..#../...../.....", // Y
    "#####/....#/...#./..#../.#.../#..../#####/...../.....", // Z
    ".###./.#.../.#.../.#.../.#.../.#.../.###./...../.....", // [
    "...../#..../.#.../..#../...#./....#/...../...../.....", // backslash
    ".###./...#./...#./...#./...#./...#./.###./...../.....", // ]
    "..#../.#.#./#...#/...../...../...../...../...../.....", // ^
    "...../...../...../...../...../...../#####/...../.....", // _
    ".#.../..#../...../...../...../...../...../...../.....", // `
    "...../...../.###./....#/.####/#...#/.####/...../.....", // a
    "#..../#..../#.##./##..#/#...#/#...#/####./...../.....", // b
    "...../...../.###./#..../#..../#...#/.###./...../.....", // c
    "....#/....#/.##.#/#..##/#...#/#...#/.####/...../.....", // d
    "...../...../.###./#...#/#####/#..../.###./...../.....", // e
    "..##./.#..#/.#.../###../.#.../.#.../.#.../...../.....", // f
    "...../...../.####/#...#/#...#/#...#/.####/....#/.###.", // g
    "#..../#..../#.##./##..#/#...#/#...#/#...#/...../.....", // h
    "..#../...../.##../..#../..#../..#../.###./...../.....", // i
    "...#./...../..##./...#./...#./...#./...#./#..#./.##..", // j
    "#..../#..../#..#./#.#../##.../#.#../#..#./...../.....", // k
    ".##../..#../..#../..#../..#../..#../.###./...../.....", // l
    "...../...../##.#./#.#.#/#.#.#/#.#.#/#.#.#/...../.....", // m
    "...../...../#.##./##..#/#...#/#...#/#...#/...../.....", // n
    "...../...../.###./#...#/#...#/#...#/.###./...../.....", // o
    "...../...../####./#...#/#...#/#...#/####./#..../#....", // p
    "...../...../.####/#...#/#...#/#...#/.####/....#/....#", // q
    "...../...../#.##./##..#/#..../#..../#..../...../.....", // r
    "...../...../.###./#..../.###./....#/####./...../.....", // s
    ".#.../.#.../###../.#.../.#.../.#..#/..##./...../.....", // t
    "...../...../#...#/#...#/#...#/#..##/.##.#/...../.....", // u
    "...../...../#...#/#...#/#...#/.#.#./..#../...../.....", // v
    "...../...../#...#/#...#/#.#.#/#.#.#/.#.#./...../.....", // w
    "...../...../#...#/.#.#./..#../.#.#./#...#/...../.....", // x
    "...../...../#...#/#...#/#...#/#...#/.####/....#/.###.", // y
    "...../...../#####/...#./..#../.#.../#####/...../.....", // z
    "...#./..#../..#../.#.../..#../..#../...#./...../.....", // {
    "..#../..#../..#../..#../..#../..#../..#../...../.....", // |
    ".#.../..#../..#../...#./..#../..#../.#.../...../.....", // }
    "...../...../.#.../#.#.#/...#./...../...../...../.....", // ~
];

/// A glyph's size before smoothing.
pub(crate) const WIDTH: usize = 5;
pub(crate) const HEIGHT: usize = 9;

/// The glyph of `c` as rows of bits (bit 4 the left column), a box for
/// what the font does not have.
fn rows(c: char) -> [u8; HEIGHT] {
    let code = c as u32;
    if !(0x20..0x7F).contains(&code) {
        return [0x1F, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1F, 0, 0];
    }
    let mut out = [0u8; HEIGHT];
    for (row, text) in GLYPHS[(code - 0x20) as usize]
        .split('/')
        .enumerate()
        .take(HEIGHT)
    {
        out[row] = text
            .bytes()
            .fold(0, |bits, b| (bits << 1) | u8::from(b == b'#'));
    }
    out
}

/// The glyph of `c` smoothed to twice its size: `2 * HEIGHT` rows of
/// `2 * WIDTH` pixels, true where set.
pub(crate) fn glyph(c: char) -> [[bool; 2 * WIDTH]; 2 * HEIGHT] {
    let rows = rows(c);
    let at = |x: isize, y: isize| {
        (0..WIDTH as isize).contains(&x)
            && (0..HEIGHT as isize).contains(&y)
            && rows[y as usize] >> (WIDTH as isize - 1 - x) & 1 != 0
    };
    let mut out = [[false; 2 * WIDTH]; 2 * HEIGHT];
    for y in 0..HEIGHT as isize {
        for x in 0..WIDTH as isize {
            // Scale2x: each pixel becomes four, a corner taking the colour
            // of the two neighbours beside it when those agree and the two
            // across disagree.
            let p = at(x, y);
            let (up, left, right, down) = (at(x, y - 1), at(x - 1, y), at(x + 1, y), at(x, y + 1));
            let e0 = if left == up && left != down && up != right {
                up
            } else {
                p
            };
            let e1 = if up == right && up != left && right != down {
                right
            } else {
                p
            };
            let e2 = if down == left && down != right && left != up {
                left
            } else {
                p
            };
            let e3 = if right == down && right != up && down != left {
                down
            } else {
                p
            };
            let (ox, oy) = (2 * x as usize, 2 * y as usize);
            out[oy][ox] = e0;
            out[oy][ox + 1] = e1;
            out[oy + 1][ox] = e2;
            out[oy + 1][ox + 1] = e3;
        }
    }
    out
}

/// Anti-aliased TrueType glyph bitmap (`cell_w * glyph_h` alpha bytes in `0..=255`),
/// rendered via Windows GDI (`Cascadia Mono` / `Consolas` / `Lucida Console`) and cached.
/// Returns `None` if `LARP_OVERLAY_FONT=bitmap`, on non-Windows, or if GDI is unavailable.
#[cfg(windows)]
pub(crate) fn raster_truetype(
    c: char,
    cell_w: u32,
    glyph_h: u32,
    bold: bool,
) -> Option<std::sync::Arc<Vec<u8>>> {
    truetype::raster(c, cell_w, glyph_h, bold)
}

#[cfg(not(windows))]
pub(crate) fn raster_truetype(
    _c: char,
    _cell_w: u32,
    _glyph_h: u32,
    _bold: bool,
) -> Option<std::sync::Arc<Vec<u8>>> {
    None
}

#[cfg(windows)]
mod truetype {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Fixed {
        fract: u16,
        value: i16,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Mat2 {
        e_m11: Fixed,
        e_m12: Fixed,
        e_m21: Fixed,
        e_m22: Fixed,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct GlyphMetrics {
        black_box_x: u32,
        black_box_y: u32,
        glyph_origin: Point,
        cell_inc_x: i16,
        cell_inc_y: i16,
    }

    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn CreateCompatibleDC(hdc: isize) -> isize;
        fn DeleteDC(hdc: isize) -> i32;
        fn CreateFontW(
            height: i32,
            width: i32,
            escapement: i32,
            orientation: i32,
            weight: i32,
            italic: u32,
            underline: u32,
            strikeout: u32,
            charset: u32,
            out_precision: u32,
            clip_precision: u32,
            quality: u32,
            pitch_and_family: u32,
            face_name: *const u16,
        ) -> isize;
        fn SelectObject(hdc: isize, obj: isize) -> isize;
        fn DeleteObject(obj: isize) -> i32;
        fn GetGlyphOutlineW(
            hdc: isize,
            u_char: u32,
            fu_format: u32,
            lpgm: *mut GlyphMetrics,
            cj_buffer: u32,
            pv_buffer: *mut u8,
            lpmat2: *const Mat2,
        ) -> u32;
    }

    const GGO_GRAY8_BITMAP: u32 = 6;
    const GDI_ERROR: u32 = 0xFFFF_FFFF;
    const DEFAULT_CHARSET: u32 = 1;
    const OUT_TT_ONLY_PRECIS: u32 = 7;
    const CLIP_DEFAULT_PRECIS: u32 = 0;
    const ANTIALIASED_QUALITY: u32 = 4;
    const FIXED_PITCH_MODERN: u32 = 1 | (3 << 4);
    const FW_NORMAL: i32 = 400;
    const FW_BOLD: i32 = 700;

    fn utf16z(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn identity_mat2() -> Mat2 {
        Mat2 {
            e_m11: Fixed { fract: 0, value: 1 },
            e_m12: Fixed::default(),
            e_m21: Fixed::default(),
            e_m22: Fixed { fract: 0, value: 1 },
        }
    }

    fn face_choice() -> Option<&'static [u16]> {
        static FACE: OnceLock<Option<Vec<u16>>> = OnceLock::new();
        FACE.get_or_init(|| {
            let env_val = std::env::var("LARP_OVERLAY_FONT").unwrap_or_default();
            let trimmed = env_val.trim();
            if matches!(
                trimmed.to_ascii_lowercase().as_str(),
                "0" | "off" | "bitmap" | "legacy" | "pixel"
            ) {
                return None;
            }
            let mut candidates: Vec<&str> = Vec::with_capacity(5);
            if !trimmed.is_empty() {
                candidates.push(trimmed);
            }
            // Prefer Consolas first for crisp small-size GDI hinting, falling back to Cascadia Mono.
            candidates.extend(["Consolas", "Cascadia Mono", "Lucida Console", "Courier New"]);

            // SAFETY: temporary memory DC used strictly to probe TrueType font availability.
            let hdc = unsafe { CreateCompatibleDC(0) };
            if hdc == 0 {
                return None;
            }
            let mat = identity_mat2();
            let mut chosen: Option<Vec<u16>> = None;
            for name in candidates {
                let wide = utf16z(name);
                let hfont = unsafe {
                    CreateFontW(
                        -18,
                        0,
                        0,
                        0,
                        FW_NORMAL,
                        0,
                        0,
                        0,
                        DEFAULT_CHARSET,
                        OUT_TT_ONLY_PRECIS,
                        CLIP_DEFAULT_PRECIS,
                        ANTIALIASED_QUALITY,
                        FIXED_PITCH_MODERN,
                        wide.as_ptr(),
                    )
                };
                if hfont == 0 {
                    continue;
                }
                let prev = unsafe { SelectObject(hdc, hfont) };
                let mut gm = GlyphMetrics::default();
                let bytes = unsafe {
                    GetGlyphOutlineW(
                        hdc,
                        u32::from(b'A'),
                        GGO_GRAY8_BITMAP,
                        &mut gm,
                        0,
                        std::ptr::null_mut(),
                        &mat,
                    )
                };
                unsafe {
                    SelectObject(hdc, prev);
                    DeleteObject(hfont);
                }
                if bytes != GDI_ERROR && bytes > 0 {
                    tracing::info!(font = name, "overlay: TrueType anti-aliased font active (LARP_OVERLAY_FONT=bitmap for classic)");
                    chosen = Some(wide);
                    break;
                }
            }
            unsafe { DeleteDC(hdc) };
            chosen
        })
        .as_deref()
    }

    struct FontFace {
        hfont: isize,
    }

    struct Cache {
        hdc: isize,
        fonts: HashMap<(u32, bool), FontFace>,
        glyphs: HashMap<(u32, u32, bool, char), Arc<Vec<u8>>>,
        scratch: Vec<u8>,
    }

    // SAFETY: `Cache` is only ever accessed under the `CACHE` mutex.
    unsafe impl Send for Cache {}

    impl Drop for Cache {
        fn drop(&mut self) {
            for (_, f) in self.fonts.drain() {
                if f.hfont != 0 {
                    unsafe { DeleteObject(f.hfont) };
                }
            }
            if self.hdc != 0 {
                unsafe { DeleteDC(self.hdc) };
            }
        }
    }

    static CACHE: OnceLock<Mutex<Option<Cache>>> = OnceLock::new();

    pub(super) fn raster(c: char, cell_w: u32, glyph_h: u32, bold: bool) -> Option<Arc<Vec<u8>>> {
        if cell_w == 0 || glyph_h < 6 {
            return None;
        }
        let face = face_choice()?;
        let slot = CACHE.get_or_init(|| {
            let hdc = unsafe { CreateCompatibleDC(0) };
            if hdc == 0 {
                Mutex::new(None)
            } else {
                Mutex::new(Some(Cache {
                    hdc,
                    fonts: HashMap::new(),
                    glyphs: HashMap::new(),
                    scratch: Vec::with_capacity(2048),
                }))
            }
        });
        let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
        let cache = guard.as_mut()?;

        let key = (cell_w, glyph_h, bold, c);
        if let Some(hit) = cache.glyphs.get(&key) {
            return Some(Arc::clone(hit));
        }

        // Request negative em-height (~0.80x cell height) with native Regular/Bold weight
        // so small monospace glyphs keep open counters (0, e, a, 8) and descenders never clip.
        let req_h = ((glyph_h as f32 * 0.80).round() as i32).max(9);
        let font_key = (glyph_h, bold);
        let hfont = if let Some(f) = cache.fonts.get(&font_key) {
            f.hfont
        } else {
            let weight = if bold { FW_BOLD } else { FW_NORMAL };
            let hfont = unsafe {
                CreateFontW(
                    -req_h,
                    0,
                    0,
                    0,
                    weight,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_TT_ONLY_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    ANTIALIASED_QUALITY,
                    FIXED_PITCH_MODERN,
                    face.as_ptr(),
                )
            };
            if hfont == 0 {
                return None;
            }
            cache.fonts.insert(font_key, FontFace { hfont });
            hfont
        };

        let prev = unsafe { SelectObject(cache.hdc, hfont) };
        let mat = identity_mat2();
        let mut gm = GlyphMetrics::default();
        let needed = unsafe {
            GetGlyphOutlineW(
                cache.hdc,
                c as u32,
                GGO_GRAY8_BITMAP,
                &mut gm,
                0,
                std::ptr::null_mut(),
                &mat,
            )
        };
        let mut out = vec![0u8; (cell_w * glyph_h) as usize];
        if needed != GDI_ERROR && needed > 0 && gm.black_box_x > 0 && gm.black_box_y > 0 {
            let needed_usize = needed as usize;
            if cache.scratch.len() < needed_usize {
                cache.scratch.resize(needed_usize, 0);
            }
            let got = unsafe {
                GetGlyphOutlineW(
                    cache.hdc,
                    c as u32,
                    GGO_GRAY8_BITMAP,
                    &mut gm,
                    needed,
                    cache.scratch.as_mut_ptr(),
                    &mat,
                )
            };
            if got != GDI_ERROR {
                let stride = ((gm.black_box_x as usize) + 3) & !3;
                // Align baseline cleanly to `14/18` of `glyph_h` (matches `Band::Head` baseline math).
                let target_baseline = ((glyph_h as f32) * (14.0 / 18.0)).round() as i32;
                let cell_adv = i32::from(gm.cell_inc_x).max(gm.black_box_x as i32);
                let x_pad = (cell_w as i32 - cell_adv) / 2;
                let mut dst_x0 = x_pad + gm.glyph_origin.x;
                if gm.black_box_x <= cell_w {
                    dst_x0 = dst_x0.clamp(0, cell_w as i32 - gm.black_box_x as i32);
                }
                let dst_y0 = target_baseline - gm.glyph_origin.y;

                for gy in 0..gm.black_box_y as i32 {
                    let dy = dst_y0 + gy;
                    if dy < 0 || dy >= glyph_h as i32 {
                        continue;
                    }
                    let src_row = gy as usize * stride;
                    let dst_row = dy as usize * cell_w as usize;
                    for gx in 0..gm.black_box_x as i32 {
                        let dx = dst_x0 + gx;
                        if dx < 0 || dx >= cell_w as i32 {
                            continue;
                        }
                        let raw = cache.scratch[src_row + gx as usize];
                        if raw > 2 {
                            // `GGO_GRAY8_BITMAP` spans 0..=64; drop faint sub-pixel haze and apply
                            // mild gamma lift so 1px stems render sharply on dark overlay panels.
                            let norm = (f32::from(raw) / 64.0).clamp(0.0, 1.0);
                            let a = (norm.powf(0.76) * 255.0).round().clamp(0.0, 255.0) as u8;
                            out[dst_row + dx as usize] = a;
                        }
                    }
                }
            }
        }
        unsafe { SelectObject(cache.hdc, prev) };

        // Cap cache size to prevent unbounded growth across arbitrary scales.
        if cache.glyphs.len() > 2048 {
            cache.glyphs.clear();
        }
        let arc = Arc::new(out);
        cache.glyphs.insert(key, Arc::clone(&arc));
        Some(arc)
    }
}
