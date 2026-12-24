//! Rastérisation du texte des annotations, via DirectWrite (mise en page) et Direct2D (dessin)
//! sur une surface DXGI partagée avec D3D11.
//!
//! Pourquoi DirectWrite et pas un rasterizer de glyphes maison : l'app expédie en 13 langues,
//! dont l'arabe, et le texte d'une annotation est saisi librement. Le façonnage (ligatures,
//! bidirectionnel, CJK, sélection de police de repli) est un travail que DirectWrite fait
//! correctement et qu'on ne réécrira pas. Le device D3D11 est déjà créé avec
//! `D3D11_CREATE_DEVICE_BGRA_SUPPORT` (cf. `d3d.rs`, dont le commentaire anticipait cet usage),
//! donc l'interop ne coûte aucun changement de pipeline.
//!
//! Pourquoi ça ne coûte rien par frame : le texte d'une annotation est un contenu STATIQUE. On le
//! rastérise une fois dans une texture, et la boucle de rendu ne fait plus qu'un quad texturé de
//! plus. Le travail cher — façonnage, mise en page, rendu des glyphes — sort du chemin chaud, et
//! le cache est invalidé sur le contenu, le style et la taille de boîte, JAMAIS sur la
//! transformation : déplacer, redimensionner ou animer une annotation n'est pas une raison de
//! re-rastériser (c'est l'affaire du vertex shader).

use anyhow::{bail, Result};
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use windows::core::Interface;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_FEATURE_LEVEL_DEFAULT, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
    D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11ShaderResourceView, ID3D11Texture2D, D3D11_BIND_RENDER_TARGET,
    D3D11_BIND_SHADER_RESOURCE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteFactory5, IDWriteFontCollection1,
    IDWriteTextFormat, IDWriteTextLayout, DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL,
    DWRITE_FONT_STYLE_ITALIC, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_FAR,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_READING_DIRECTION_LEFT_TO_RIGHT,
    DWRITE_READING_DIRECTION_RIGHT_TO_LEFT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS,
    DWRITE_TEXT_RANGE,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::Win32::Graphics::Dxgi::IDXGISurface;

/// Tout ce dont le rendu d'un texte dépend. Sert aussi de clé de cache : deux specs égales
/// donnent la même texture, donc `cache_key` couvre exactement ces champs.
#[derive(Clone, PartialEq)]
pub struct TextSpec {
    pub content: String,
    /// RGBA 0..1 (déjà parsé depuis la chaîne CSS côté appelant).
    pub color: [f32; 4],
    /// RGBA 0..1 ; alpha 0 = pas de fond (le CSS `transparent`).
    pub background: [f32; 4],
    pub font_size_px: f32,
    pub font_family: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    /// "left" | "center" | "right".
    pub align: String,
    /// "top" | "center" | "bottom" — quelle arête du bloc est épinglée à la boîte.
    /// "center" est le comportement historique (et celui des annotations) ; les
    /// sous-titres passent "bottom" ou "top" pour que l'arête ancrée ne bouge pas
    /// quand le texte gagne une ligne.
    pub valign: String,
    /// Taille de la boîte en px de sortie — la mise en page en dépend (retours à la ligne).
    pub box_px: [u32; 2],
}

impl TextSpec {
    fn should_fit_arabic(&self) -> bool {
        // Captions pin an edge and retain their configured font size.
        self.valign.is_empty()
            && self.font_family == "Vazirmatn"
            && self
                .content
                .chars()
                .any(|c| unicode_bidi::bidi_class(c) == unicode_bidi::BidiClass::AL)
    }

    /// FNV-1a sur les champs. Utilisé pour décider s'il faut re-rastériser ; volontairement
    /// insensible à tout ce qui n'affecte pas les pixels (position, opacité d'animation…).
    pub fn cache_key(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut mix = |bytes: &[u8]| {
            for b in bytes {
                h ^= *b as u64;
                h = h.wrapping_mul(0x100_0000_01b3);
            }
        };
        mix(self.content.as_bytes());
        mix(self.font_family.as_bytes());
        mix(&self.font_size_px.to_bits().to_le_bytes());
        for c in self.color.iter().chain(self.background.iter()) {
            mix(&c.to_bits().to_le_bytes());
        }
        mix(&[self.bold as u8, self.italic as u8, self.underline as u8]);
        mix(self.align.as_bytes());
        // Juste après `align`, mêmes octets et même position que sur les deux
        // autres backends : deux specs ne différant que par l'alignement vertical
        // rendraient sinon les pixels l'une de l'autre depuis le cache.
        mix(self.valign.as_bytes());
        mix(&self.box_px[0].to_le_bytes());
        mix(&self.box_px[1].to_le_bytes());
        h
    }
}

fn layout_bounds(w: f32, h: f32, font_px: f32, has_plate: bool) -> (f32, f32, f32, f32) {
    let (pad_x, pad_y) = crate::text_plate::padding(font_px);
    let inset_y = if has_plate { pad_y } else { 0.0 };
    (
        crate::text_plate::layout_width(w, font_px),
        (h - 2.0 * inset_y).max(1.0),
        pad_x,
        inset_y,
    )
}

unsafe fn fits_box(
    layout: &IDWriteTextLayout,
    bounds: (f32, f32, f32, f32),
) -> windows::core::Result<bool> {
    let (width, height, inset_x, inset_y) = bounds;
    let mut metrics = DWRITE_TEXT_METRICS::default();
    layout.GetMetrics(&mut metrics)?;
    let ink = layout.GetOverhangMetrics()?;
    Ok(metrics.width <= width
        && metrics.height <= height
        && ink.left <= inset_x
        && ink.right <= inset_x
        && ink.top <= inset_y
        && ink.bottom <= inset_y)
}

/// Keep DirectWrite's normal wrapping and alignment. Reduce only the drawn font
/// size if the authored size cannot fit the saved texture.
unsafe fn fit_arabic_layout(
    layout: &IDWriteTextLayout,
    text_len: u32,
    w: f32,
    h: f32,
    font_px: f32,
    has_plate: bool,
) -> windows::core::Result<f32> {
    if fits_box(layout, layout_bounds(w, h, font_px, has_plate))? {
        return Ok(font_px);
    }
    let resize = |size| {
        let bounds = layout_bounds(w, h, size, has_plate);
        layout.SetFontSize(size, DWRITE_TEXT_RANGE { startPosition: 0, length: text_len })?;
        layout.SetMaxWidth(bounds.0)?;
        layout.SetMaxHeight(bounds.1)?;
        Ok::<_, windows::core::Error>(bounds)
    };
    let (mut low, mut high) = (1.0, font_px);
    for _ in 0..10 {
        let size = (low + high) / 2.0;
        if fits_box(layout, resize(size)?)? {
            low = size;
        } else {
            high = size;
        }
    }
    resize(low)?;
    Ok(low)
}

/// Chaîne UTF-16 terminée par un zéro, pour les API Win32 qui prennent un `PCWSTR`.
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// La plaque de fond, en `[left, top, right, bottom]` px dans la boîte, à partir des
/// métriques DirectWrite du bloc mis en page.
///
/// Fonction pure — et volontairement extraite du chemin de dessin : le rasteriseur
/// Windows exige un device D3D, donc tout ce qui reste inline dans `rasterize` n'est
/// couvert par aucun test. macOS a `block_layout` pour la même raison ; ceci met les
/// deux backends au même niveau, sur le calcul qui décide si la plaque se fait rogner.
///
/// Les deux annulations qui portent tout :
/// * horizontalement, le texte est dessiné à `pad_x` et commence donc à `pad_x + m.left` :
///   la plaque part de `m.left`, l'inset de la boîte de mise en page et la marge de
///   plaque se compensent exactement, quel que soit l'alignement ;
/// * verticalement, la plaque n'est dessinée QUE si le fond est opaque, et dans ce cas le
///   texte est dessiné à `pad_y` dans une boîte de mise en page rentrée de `2*pad_y`
///   (`anchor_pad` vaut alors `pad_y`). Son haut réel vaut donc `pad_y + m.top` et la
///   plaque va de `m.top` à `m.top + m.height + 2*pad_y`. Ancré en bas
///   (`DWRITE_PARAGRAPH_ALIGNMENT_FAR`), ce second terme tombe pile sur `box_h` : la
///   marge basse tient tout juste au lieu d'être rognée par le `.min()`, et la plaque
///   respire autant en dessous qu'au-dessus du texte.
///
/// Le bornage à la boîte est ce qui empêche la plaque d'être coupée net par le bord de
/// la texture, où elle perdrait ses coins arrondis.
fn plate_rect(metrics: [f32; 4], box_px: [f32; 2], pad_x: f32, pad_y: f32) -> [f32; 4] {
    let [m_left, m_top, m_width, m_height] = metrics;
    let [box_w, box_h] = box_px;
    [
        m_left.max(0.0),
        m_top.max(0.0),
        (m_left + m_width + pad_x * 2.0).min(box_w),
        (m_top + m_height + pad_y * 2.0).min(box_h),
    ]
}

/// DirectWrite laisse `LEFT_TO_RIGHT` tant qu'on ne le change pas (contrairement à CoreText
/// `kCTWritingDirectionNatural` et `cosmic-text`) : une légende arabe mêlée de latin ou de
/// ponctuation finale (`"مرحبا OpenScreen!"`, `"تسجيل الشاشة!"`) gardait l'ordre de phrase LTR,
/// plaçant `!` et le latin à droite où le balayage RTL les dévoilait en premier. En réglant
/// `SetReadingDirection` selon `is_rtl_text`, `LEADING` devient le bord droit et `TRAILING` le
/// bord gauche : inverser `"left"`/`"right"` conserve l'alignement physique des autres backends.
unsafe fn configure_horizontal_layout(
    format: &IDWriteTextFormat,
    content: &str,
    align: &str,
) -> windows::core::Result<()> {
    let is_rtl = crate::text_anim::is_rtl_text(content);
    format.SetReadingDirection(if is_rtl {
        DWRITE_READING_DIRECTION_RIGHT_TO_LEFT
    } else {
        DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
    })?;
    format.SetTextAlignment(match (align, is_rtl) {
        ("left", false) | ("right", true) => DWRITE_TEXT_ALIGNMENT_LEADING,
        ("right", false) | ("left", true) => DWRITE_TEXT_ALIGNMENT_TRAILING,
        _ => DWRITE_TEXT_ALIGNMENT_CENTER,
    })
}

/// Une collection DirectWrite faite des seuls `files` (`crate::text_fonts`), sans rien installer
/// sur la machine. `None` quand il n'y a rien à charger.
///
/// PRIVÉE, et c'est voulu : une famille absente n'y tombe pas sur une police installée du même
/// nom, donc le rendu ne dépend plus de la machine. Les caractères qu'aucune police embarquée
/// ne couvre (CJK, arabe…) passent toujours par le repli du système, que la mise en page
/// applique quelle que soit la collection de base.
unsafe fn private_font_collection(
    dwrite: &IDWriteFactory,
    files: &[PathBuf],
) -> windows::core::Result<Option<IDWriteFontCollection1>> {
    if files.is_empty() {
        return Ok(None);
    }
    // `IDWriteFactory5` : Windows 10 1703 et après. Plus ancien, le `cast` échoue et
    // l'appelant retombe sur les polices du système.
    let factory: IDWriteFactory5 = dwrite.cast()?;
    let builder = factory.CreateFontSetBuilder()?;
    for path in files {
        let wide_path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let file =
            factory.CreateFontFileReference(windows::core::PCWSTR(wide_path.as_ptr()), None)?;
        builder.AddFontFile(&file)?;
    }
    Ok(Some(factory.CreateFontCollectionFromFontSet(&builder.CreateFontSet()?)?))
}

pub struct TextRasterizer {
    d2d: ID2D1Factory,
    dwrite: IDWriteFactory,
    /// Les polices embarquées, cf. `private_font_collection`. `None` : collection du système.
    fonts: Option<IDWriteFontCollection1>,
}

impl TextRasterizer {
    pub fn new() -> Result<TextRasterizer> {
        unsafe {
            // SINGLE_THREADED : tout le rendu du compositeur vit sur un seul thread, et le mode
            // multithread ajoute un verrou par appel pour rien.
            let d2d: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            // Un échec ne coûte que les polices embarquées, pas le texte : on le dit et on
            // continue sur celles du système.
            let fonts = private_font_collection(&dwrite, &crate::text_fonts::embedded_font_files())
                .unwrap_or_else(|e| {
                    eprintln!("[text] bundled fonts not loaded ({e}): using system fonts");
                    None
                });
            Ok(TextRasterizer { d2d, dwrite, fonts })
        }
    }

    /// Rastérise `spec` dans une texture neuve et rend sa SRV. Le fond éventuel est dessiné
    /// derrière le texte, ajusté aux métriques de la mise en page — comme le CSS, où
    /// `backgroundColor` est porté par le `<span>` et épouse donc le texte, pas la boîte —
    /// avec la marge et les coins arrondis de `crate::text_plate`, partagés avec CoreText.
    pub unsafe fn rasterize(
        &self,
        dev: &ID3D11Device,
        spec: &TextSpec,
    ) -> Result<ID3D11ShaderResourceView> {
        let (w, h) = (spec.box_px[0].max(1), spec.box_px[1].max(1));
        if spec.content.is_empty() {
            bail!("empty text");
        }

        // B8G8R8A8 : le format qu'exige une cible de rendu D2D. DXGI expose déjà les composantes
        // dans l'ordre RGBA au shader, donc rien à ré-échanger côté HLSL.
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut tex: Option<ID3D11Texture2D> = None;
        dev.CreateTexture2D(&desc, None, Some(&mut tex))?;
        let tex = tex.unwrap();

        let surface: IDXGISurface = tex.cast()?;
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                // PREMULTIPLIED : ce que D2D produit sur une surface DXGI. Le shader ne doit donc
                // PAS re-multiplier par l'alpha (cf. mode 11 dans shaders.hlsl).
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            // 96 dpi = 1 unité D2D pour 1 pixel : la mise en page se fait donc directement en
            // pixels de sortie, ce qui rend `font_size_px` littéral.
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        let rt = self.d2d.CreateDxgiSurfaceRenderTarget(&surface, &props)?;

        let family = wide(&spec.font_family);
        let locale = wide("");
        let format = self.dwrite.CreateTextFormat(
            windows::core::PCWSTR(family.as_ptr()),
            self.fonts.as_deref(),
            if spec.bold { DWRITE_FONT_WEIGHT_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL },
            if spec.italic { DWRITE_FONT_STYLE_ITALIC } else { DWRITE_FONT_STYLE_NORMAL },
            DWRITE_FONT_STRETCH_NORMAL,
            spec.font_size_px.max(1.0),
            windows::core::PCWSTR(locale.as_ptr()),
        )?;
        configure_horizontal_layout(&format, &spec.content, &spec.align)?;
        // ANCRAGE vertical. `center` reproduit `alignItems: center` de l'overlay web et
        // reste le comportement des annotations ; les sous-titres épinglent une arête,
        // parce qu'un bloc centré voit ses DEUX arêtes bouger quand il gagne une ligne.
        format.SetParagraphAlignment(match spec.valign.as_str() {
            "top" | "start" => DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            "bottom" | "end" => DWRITE_PARAGRAPH_ALIGNMENT_FAR,
            _ => DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        })?;

        let text: Vec<u16> = spec.content.encode_utf16().collect();
        // La boîte de mise en page est rentrée de la marge de plaque (cf. `text_plate`), et
        // le texte se dessine à `pad_x` : sans cet inset, un texte aligné à gauche ou à
        // droite colle au bord de la boîte et sa plaque se fait rogner du côté où elle
        // devrait respirer.
        let font_px = spec.font_size_px.max(1.0);
        // La boîte de mise en page est aussi rentrée VERTICALEMENT de la marge de plaque,
        // et le texte se dessine à `anchor_pad`. Sans ça, un ancrage bas colle les glyphes
        // au bord de la boîte : la plaque pose alors toute sa marge du côté opposé et zéro
        // du côté ancré, et le `.min(h)` plus bas rogne net sa marge basse. Ce qui doit
        // toucher le bord de la boîte est la PLAQUE, pas les glyphes.
        //
        // Conditionné à la présence d'une plaque, comme sur les deux autres backends :
        // sans fond il n'y a pas de marge à réserver, et réserver quand même décalerait
        // le texte de `pad_y` par rapport à Linux et macOS. Le centrage est rigoureusement
        // inchangé dans les deux cas (l'inset et le décalage s'annulent), donc les
        // annotations ne bougent pas d'un pixel.
        let has_plate = spec.background[3] > 0.0;
        let (layout_w, layout_h, pad_x, anchor_pad) =
            layout_bounds(w as f32, h as f32, font_px, has_plate);
        let layout = self
            .dwrite
            .CreateTextLayout(&text, &format, layout_w, layout_h)?;
        if spec.underline {
            layout.SetUnderline(
                true,
                DWRITE_TEXT_RANGE { startPosition: 0, length: text.len() as u32 },
            )?;
        }
        let (font_px, pad_x, anchor_pad) = if spec.should_fit_arabic() {
            let fitted =
                fit_arabic_layout(&layout, text.len() as u32, w as f32, h as f32, font_px, has_plate)?;
            let (_, _, pad_x, anchor_pad) = layout_bounds(w as f32, h as f32, fitted, has_plate);
            (fitted, pad_x, anchor_pad)
        } else {
            (font_px, pad_x, anchor_pad)
        };
        let (_, pad_y) = crate::text_plate::padding(font_px);

        let color = D2D1_COLOR_F {
            r: spec.color[0],
            g: spec.color[1],
            b: spec.color[2],
            a: spec.color[3],
        };
        let brush = rt.CreateSolidColorBrush(&color, None)?;

        rt.BeginDraw();
        rt.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
        if spec.background[3] > 0.0 {
            let mut m = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut m)?;
            let bg = D2D1_COLOR_F {
                r: spec.background[0],
                g: spec.background[1],
                b: spec.background[2],
                a: spec.background[3],
            };
            let bg_brush = rt.CreateSolidColorBrush(&bg, None)?;
            let [pl, pt, pr, pb] =
                plate_rect([m.left, m.top, m.width, m.height], [w as f32, h as f32], pad_x, pad_y);
            let rect = D2D_RECT_F { left: pl, top: pt, right: pr, bottom: pb };
            let radius = crate::text_plate::radius(
                font_px,
                (rect.right - rect.left).max(0.0),
                (rect.bottom - rect.top).max(0.0),
            );
            rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect,
                    radiusX: radius,
                    radiusY: radius,
                },
                &bg_brush,
            );
        }
        rt.DrawTextLayout(
            D2D_POINT_2F { x: pad_x, y: anchor_pad },
            &layout,
            &brush,
            D2D1_DRAW_TEXT_OPTIONS_NONE,
        );
        // `EndDraw` rapporte une perte de device par son HRESULT plutôt qu'en échouant tout de
        // suite : on le propage pour que l'appelant sache que la texture n'est pas exploitable.
        rt.EndDraw(None, None)?;

        let mut srv: Option<ID3D11ShaderResourceView> = None;
        dev.CreateShaderResourceView(&tex, None, Some(&mut srv))?;
        Ok(srv.unwrap())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(content: &str) -> TextSpec {
        TextSpec {
            content: content.into(),
            color: [1.0, 1.0, 1.0, 1.0],
            background: [0.0, 0.0, 0.0, 0.0],
            font_size_px: 32.0,
            font_family: "Inter".into(),
            bold: true,
            italic: false,
            underline: false,
            align: "center".into(),
            valign: "center".into(),
            box_px: [400, 120],
        }
    }

    /// Métriques DirectWrite telles que `SetParagraphAlignment` les produit, pour un
    /// bloc de `text_h` px dans une boîte de `box_h` : la mise en page se fait dans
    /// `box_h - 2*pad_y` (cf. `rasterize`), et l'alignement décide de `m.top` dedans.
    fn metrics_for(valign: &str, box_h: f32, text_h: f32, pad_y: f32) -> [f32; 4] {
        let layout_h = (box_h - pad_y * 2.0).max(1.0);
        let slack = (layout_h - text_h).max(0.0);
        let top = match valign {
            "top" => 0.0,
            "bottom" => slack,
            _ => slack * 0.5,
        };
        [0.0, top, 200.0, text_h]
    }

    #[test]
    fn the_plate_survives_the_bottom_anchor_instead_of_being_clipped() {
        // LE risque de la bascule d'ancrage sous Windows. Avec l'ancienne mise en page
        // (boîte pleine hauteur, dessin à y=0), `FAR` collait les glyphes au bord et le
        // `.min(box_h)` rognait net la marge basse de la plaque. Ici elle doit tomber
        // pile sur le bord, marge comprise.
        let (box_w, box_h, pad_y) = (400.0f32, 120.0f32, 4.8f32);
        let m = metrics_for("bottom", box_h, 56.0, pad_y);
        let [_, top, _, bottom] = plate_rect(m, [box_w, box_h], 9.6, pad_y);

        assert!(
            (bottom - box_h).abs() < 0.01,
            "la plaque ancrée en bas devrait finir sur le bord de la boîte, pas à {bottom}"
        );
        assert!(top >= 0.0, "plaque hors boîte par le haut : {top}");
        // Et elle fait bien la hauteur du bloc plus ses deux marges — donc rien n'a été rogné.
        assert!(
            ((bottom - top) - (56.0 + pad_y * 2.0)).abs() < 0.01,
            "la marge de la plaque a été rognée : {}px pour un bloc de 56 + 2*{pad_y}",
            bottom - top
        );
    }

    #[test]
    fn the_centred_plate_is_exactly_where_it_was_before_the_anchor_landed() {
        // La bascule d'ancrage a rentré la boîte de mise en page de 2*pad_y ET décalé le
        // dessin de pad_y. Les deux DOIVENT s'annuler pour le centrage, sinon toutes les
        // annotations existantes bougent. Référence : l'ancien calcul, boîte pleine
        // hauteur, `top = m.top - pad_y`, `bottom = m.top + m.height + pad_y`.
        let (box_w, box_h, pad_y, text_h) = (400.0f32, 120.0f32, 4.8f32, 56.0f32);

        let legacy_top = (box_h - text_h) * 0.5 - pad_y;
        let legacy_bottom = (box_h - text_h) * 0.5 + text_h + pad_y;

        let m = metrics_for("center", box_h, text_h, pad_y);
        let [_, top, _, bottom] = plate_rect(m, [box_w, box_h], 9.6, pad_y);

        assert!(
            (top - legacy_top).abs() < 0.01 && (bottom - legacy_bottom).abs() < 0.01,
            "le centrage a bougé : ({top}, {bottom}) au lieu de ({legacy_top}, {legacy_bottom})"
        );
    }

    #[test]
    fn the_plate_never_leaves_the_box() {
        // Un bloc plus grand que sa boîte : la plaque se contente de la boîte plutôt que
        // d'être coupée net par le bord de la texture (elle y perdrait ses coins arrondis).
        let (box_w, box_h) = (200.0f32, 60.0f32);
        for valign in ["top", "center", "bottom"] {
            let m = metrics_for(valign, box_h, 400.0, 4.8);
            let [l, t, r, b] = plate_rect(m, [box_w, box_h], 9.6, 4.8);
            assert!(l >= 0.0 && t >= 0.0, "{valign} : coin haut-gauche hors boîte ({l}, {t})");
            assert!(r <= box_w + 0.01 && b <= box_h + 0.01, "{valign} : plaque hors boîte");
        }
    }

    /// Bloc mis en page de « Hamburgefonstiv » à 100 px, `(largeur, hauteur de ligne)`. Pas de
    /// device D3D : la mise en page DirectWrite suffit pour savoir quelle police a été prise.
    unsafe fn laid_out_block(
        dwrite: &IDWriteFactory,
        fonts: &IDWriteFontCollection1,
        family: &str,
    ) -> (f32, f32) {
        let (family, locale) = (wide(family), wide("en-us"));
        let format = dwrite
            .CreateTextFormat(
                windows::core::PCWSTR(family.as_ptr()),
                Some(&**fonts),
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                100.0,
                windows::core::PCWSTR(locale.as_ptr()),
            )
            .unwrap();
        let text: Vec<u16> = "Hamburgefonstiv".encode_utf16().collect();
        let layout = dwrite.CreateTextLayout(&text, &format, 10_000.0, 1_000.0).unwrap();
        let mut m = DWRITE_TEXT_METRICS::default();
        layout.GetMetrics(&mut m).unwrap();
        (m.width, m.height)
    }

    /// L'index de `family` dans `fonts`, ou `None` si elle n'y est pas.
    unsafe fn family_index(fonts: &IDWriteFontCollection1, family: &str) -> Option<u32> {
        let name = wide(family);
        let (mut index, mut exists) = (0u32, windows::Win32::Foundation::BOOL(0));
        fonts
            .FindFamilyName(windows::core::PCWSTR(name.as_ptr()), &mut index, &mut exists)
            .unwrap();
        exists.as_bool().then_some(index)
    }

    #[test]
    fn every_shipped_family_draws_from_its_own_files_never_from_the_system() {
        use windows::Win32::Graphics::DirectWrite::DWRITE_FONT_SIMULATIONS_NONE;
        unsafe {
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).unwrap();
            let files = crate::text_fonts::font_files_in(&crate::text_fonts::repo_fonts_dir());
            let fonts = private_font_collection(&dwrite, &files).unwrap().expect("collection");
            // Privée : une police installée n'y est pas, donc aucun nom ne s'y résout en douce
            // vers ce que la machine se trouve avoir.
            assert!(family_index(&fonts, "Arial").is_none(), "la collection voit le système");

            let mut blocks = Vec::new();
            for family in crate::text_fonts::SHIPPED_FAMILIES {
                let index = family_index(&fonts, family)
                    .unwrap_or_else(|| panic!("{family} absente de la collection embarquée"));
                // Le réglage Gras prend un VRAI fichier gras, pas une simulation : DirectWrite
                // épaissit, CoreText et cosmic-text non, et le rendu divergerait.
                let bold = fonts
                    .GetFontFamily(index)
                    .unwrap()
                    .GetFirstMatchingFont(
                        DWRITE_FONT_WEIGHT_BOLD,
                        DWRITE_FONT_STRETCH_NORMAL,
                        DWRITE_FONT_STYLE_NORMAL,
                    )
                    .unwrap();
                assert_eq!(bold.GetWeight(), DWRITE_FONT_WEIGHT_BOLD, "{family} : pas de gras");
                assert_eq!(bold.GetSimulations(), DWRITE_FONT_SIMULATIONS_NONE, "{family}");
                let (w, h) = laid_out_block(&dwrite, &fonts, family);
                blocks.push((family, w, h));
            }
            crate::text_fonts::assert_distinct_blocks(&blocks);
        }
    }

    #[test]
    fn the_selection_frame_hugs_the_drawn_text() {
        unsafe {
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).unwrap();
            let files = crate::text_fonts::font_files_in(&crate::text_fonts::repo_fonts_dir());
            let fonts = private_font_collection(&dwrite, &files).unwrap().expect("collection");
            crate::text_fonts::assert_the_frame_hugs(|spec| {
                let (family, locale) = (wide(&spec.font_family), wide(""));
                let format = dwrite
                    .CreateTextFormat(
                        windows::core::PCWSTR(family.as_ptr()),
                        Some(&*fonts),
                        if spec.bold { DWRITE_FONT_WEIGHT_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL },
                        if spec.italic { DWRITE_FONT_STYLE_ITALIC } else { DWRITE_FONT_STYLE_NORMAL },
                        DWRITE_FONT_STRETCH_NORMAL,
                        spec.font_size_px,
                        windows::core::PCWSTR(locale.as_ptr()),
                    )
                    .unwrap();
                configure_horizontal_layout(&format, &spec.content, &spec.align).unwrap();
                format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER).unwrap();
                let text: Vec<u16> = spec.content.encode_utf16().collect();
                let (w, h) = (spec.box_px[0] as f32, spec.box_px[1] as f32);
                let has_plate = spec.background[3] > 0.0;
                let (lw, lh, inset_x, inset_y) = layout_bounds(w, h, spec.font_size_px, has_plate);
                let layout = dwrite.CreateTextLayout(&text, &format, lw, lh).unwrap();
                if has_plate {
                    let mut m = DWRITE_TEXT_METRICS::default();
                    layout.GetMetrics(&mut m).unwrap();
                    let (pad_x, pad_y) = crate::text_plate::padding(spec.font_size_px);
                    return Some(plate_rect([m.left, m.top, m.width, m.height], [w, h], pad_x, pad_y));
                }
                let ink = layout.GetOverhangMetrics().unwrap();
                Some([
                    inset_x - ink.left,
                    inset_y - ink.top,
                    inset_x + lw + ink.right,
                    inset_y + lh + ink.bottom,
                ])
            });
        }
    }

    #[test]
    fn identical_specs_share_a_cache_key() {
        assert_eq!(spec("Bonjour").cache_key(), spec("Bonjour").cache_key());
    }

    #[test]
    fn the_key_changes_with_anything_that_changes_the_pixels() {
        let base = spec("Bonjour").cache_key();
        let mut other = spec("Bonsoir");
        assert_ne!(other.cache_key(), base, "contenu");
        other = spec("Bonjour");
        other.font_size_px = 33.0;
        assert_ne!(other.cache_key(), base, "taille");
        other = spec("Bonjour");
        other.italic = true;
        assert_ne!(other.cache_key(), base, "style");
        other = spec("Bonjour");
        other.color = [1.0, 0.0, 0.0, 1.0];
        assert_ne!(other.cache_key(), base, "couleur");
        other = spec("Bonjour");
        other.align = "left".into();
        assert_ne!(other.cache_key(), base, "alignement");
        other = spec("Bonjour");
        // Sans ça, deux sous-titres ne différant que par l'ancrage se partageraient
        // une texture et rendraient les pixels l'un de l'autre.
        other.valign = "bottom".into();
        assert_ne!(other.cache_key(), base, "ancrage vertical");
        other = spec("Bonjour");
        // La taille de boîte compte : elle décide des retours à la ligne, donc des pixels.
        other.box_px = [401, 120];
        assert_ne!(other.cache_key(), base, "boîte");
    }

    #[test]
    fn the_key_is_stable_across_unicode_content() {
        // Le façonnage est délégué à DirectWrite ; la clé ne doit pas pour autant se briser sur
        // du non-ASCII (l'app expédie en 13 langues).
        for text in ["مرحبا", "こんにちは", "Grüße", "Здравствуйте"] {
            assert_eq!(spec(text).cache_key(), spec(text).cache_key());
        }
        assert_ne!(spec("مرحبا").cache_key(), spec("こんにちは").cache_key());
    }

    #[test]
    fn saved_mixed_script_fits_the_original_texture() {
        unsafe {
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).unwrap();
            let files = crate::text_fonts::font_files_in(&crate::text_fonts::repo_fonts_dir());
            let fonts = private_font_collection(&dwrite, &files).unwrap().unwrap();
            let (family, locale) = (wide("Vazirmatn"), wide(""));
            let format = dwrite
                .CreateTextFormat(
                    windows::core::PCWSTR(family.as_ptr()),
                    Some(&*fonts),
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    48.0,
                    windows::core::PCWSTR(locale.as_ptr()),
                )
                .unwrap();
            let content = "OpenScreen مَرْحَبًا!";
            let mut annotation = spec(content);
            annotation.font_family = "Vazirmatn".into();
            annotation.valign.clear();
            assert!(annotation.should_fit_arabic());
            annotation.valign = "bottom".into();
            assert!(!annotation.should_fit_arabic());

            configure_horizontal_layout(&format, content, "center").unwrap();
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER).unwrap();
            let text: Vec<u16> = content.encode_utf16().collect();

            for (w, h) in [(140.0, 60.0), (600.0, 160.0)] {
                let bounds = layout_bounds(w, h, 48.0, true);
                let layout = dwrite.CreateTextLayout(&text, &format, bounds.0, bounds.1).unwrap();
                let originally_fits = w > 140.0;
                assert_eq!(fits_box(&layout, bounds).unwrap(), originally_fits);
                let size = fit_arabic_layout(&layout, text.len() as u32, w, h, 48.0, true).unwrap();
                assert_eq!(size == 48.0, originally_fits);
                assert!(fits_box(&layout, layout_bounds(w, h, size, true)).unwrap());
            }
        }
    }

    #[test]
    fn rtl_reading_direction_orders_mixed_and_punctuated_captions_and_keeps_physical_alignment() {
        use windows::Win32::Foundation::BOOL;
        use windows::Win32::Graphics::DirectWrite::DWRITE_HIT_TEST_METRICS;
        unsafe {
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).unwrap();
            let fonts: Option<IDWriteFontCollection1> = None;
            let (family, locale) = (wide("Segoe UI"), wide(""));
            let make_layout = |content: &str, align: &str| {
                let format = dwrite
                    .CreateTextFormat(
                        windows::core::PCWSTR(family.as_ptr()),
                        fonts.as_deref(),
                        DWRITE_FONT_WEIGHT_NORMAL,
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        48.0,
                        windows::core::PCWSTR(locale.as_ptr()),
                    )
                    .unwrap();
                configure_horizontal_layout(&format, content, align).unwrap();
                let utf16: Vec<u16> = content.encode_utf16().collect();
                let layout = dwrite.CreateTextLayout(&utf16, &format, 800.0, 120.0).unwrap();
                let mut m = DWRITE_TEXT_METRICS::default();
                layout.GetMetrics(&mut m).unwrap();
                (layout, utf16.len() as u32, m)
            };

            let (_, _, m_left) = make_layout("مرحبا بالعالم", "left");
            let (_, _, m_center) = make_layout("مرحبا بالعالم", "center");
            let (_, _, m_right) = make_layout("مرحبا بالعالم", "right");
            assert!(m_left.left < 8.0, "left RTL déplacé : {}", m_left.left);
            assert!(
                m_center.left > m_left.left + 40.0 && m_right.left > m_center.left + 40.0,
                "les trois alignements RTL ne restent pas gauche/centre/droite : {} / {} / {}",
                m_left.left,
                m_center.left,
                m_right.left,
            );

            for caption in ["مرحبا OpenScreen!", "تسجيل الشاشة!"] {
                let (layout, len, _) = make_layout(caption, "left");
                let (mut x_first, mut y_first, mut hit_first) =
                    (0.0f32, 0.0f32, DWRITE_HIT_TEST_METRICS::default());
                let (mut x_bang, mut y_bang, mut hit_bang) =
                    (0.0f32, 0.0f32, DWRITE_HIT_TEST_METRICS::default());
                layout
                    .HitTestTextPosition(0, BOOL(0), &mut x_first, &mut y_first, &mut hit_first)
                    .unwrap();
                layout
                    .HitTestTextPosition(len - 1, BOOL(0), &mut x_bang, &mut y_bang, &mut hit_bang)
                    .unwrap();
                assert!(
                    hit_first.left > hit_bang.left + 20.0,
                    "{caption} : le premier mot arabe ({}) doit précéder `!` ({}) depuis la droite",
                    hit_first.left,
                    hit_bang.left,
                );
            }

            let (ltr, len, m_ltr) = make_layout("Hello OpenScreen!", "left");
            let (mut x0, mut y0, mut h0) = (0.0f32, 0.0f32, DWRITE_HIT_TEST_METRICS::default());
            let (mut x1, mut y1, mut h1) = (0.0f32, 0.0f32, DWRITE_HIT_TEST_METRICS::default());
            ltr.HitTestTextPosition(0, BOOL(0), &mut x0, &mut y0, &mut h0).unwrap();
            ltr.HitTestTextPosition(len - 1, BOOL(0), &mut x1, &mut y1, &mut h1).unwrap();
            assert!(m_ltr.left < 8.0 && h0.left + 20.0 < h1.left);
        }
    }
}
