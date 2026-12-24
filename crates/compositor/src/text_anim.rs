//! Animations d'apparition et de disparition des annotations. Écrites pour le texte, elles servent
//! à tous les types (`SceneAnnotation::animation_at`).
//!
//! Port VERBATIM de `src/lib/annotationTextAnimation.ts` : même durée, mêmes easings, mêmes
//! amplitudes. Les sept animations étaient déjà nommées dans le schéma, traduites dans les treize
//! langues et transportées jusqu'ici par la scène — mais rien ne les jouait. Reprendre les
//! constantes du TS plutôt que d'en réinventer garantit qu'un projet fait à l'époque de l'aperçu
//! DOM s'anime toujours pareil.

/// Les décalages ci-dessous sont exprimés en px À CETTE HAUTEUR : l'appelant les met à l'échelle
/// de la sortie, exactement comme la taille de police (cf. `annotationScale.ts`). En pixels
/// absolus, la même animation sauterait de deux fois plus haut dans un rendu 4K que dans l'aperçu.
pub const ANIMATION_REFERENCE_HEIGHT: f32 = 1080.0;

pub const TEXT_ANIMATION_DURATION_MS: f32 = 700.0;

/// Sortie automatique : la même courbe que l'entrée, jouée à rebours et plus vite. Sans elle, la
/// fin de l'annotation est une coupe sèche alors que son arrivée est animée.
pub const TEXT_EXIT_DURATION_MS: f32 = 300.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextAnimationState {
    pub opacity: f32,
    pub scale: f32,
    pub translate_x: f32,
    pub translate_y: f32,
    /// Fraction horizontale du bloc révélée (machine à écrire, selon la direction du texte). 1 = tout visible.
    pub reveal: f32,
}

impl TextAnimationState {
    /// L'état « rien à animer » — aussi celui d'une animation inconnue ou absente.
    pub const IDLE: TextAnimationState =
        TextAnimationState { opacity: 1.0, scale: 1.0, translate_x: 0.0, translate_y: 0.0, reveal: 1.0 };

    /// `dst` (fractions de sortie) déplacé et agrandi par l'animation. Les décalages sont ramenés
    /// à la sortie, comme la taille de police, et l'échelle se prend autour du CENTRE : par son
    /// coin, la boîte glisserait en biais au lieu de gonfler sur place.
    pub fn place(&self, dst: [f32; 4], render_px: [f32; 2]) -> [f32; 4] {
        let anim_px = render_px[1] / ANIMATION_REFERENCE_HEIGHT;
        let (ax, ay) = (
            dst[0] + self.translate_x * anim_px / render_px[0],
            dst[1] + self.translate_y * anim_px / render_px[1],
        );
        if (self.scale - 1.0).abs() <= 1e-4 {
            return [ax, ay, dst[2], dst[3]];
        }
        let (cx, cy) = (ax + dst[2] * 0.5, ay + dst[3] * 0.5);
        let (aw, ah) = (dst[2] * self.scale, dst[3] * self.scale);
        [cx - aw * 0.5, cy - ah * 0.5, aw, ah]
    }

    /// `color` avec l'opacité de l'animation.
    pub fn fade(&self, color: [f32; 4]) -> [f32; 4] {
        [color[0], color[1], color[2], color[3] * self.opacity]
    }
}

fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

fn ease_out_cubic(v: f32) -> f32 {
    let t = clamp01(v);
    1.0 - (1.0 - t).powi(3)
}

fn ease_out_back(v: f32) -> f32 {
    let t = clamp01(v);
    const C1: f32 = 1.70158;
    const C3: f32 = C1 + 1.0;
    1.0 + C3 * (t - 1.0).powi(3) + C1 * (t - 1.0).powi(2)
}

/// État de l'animation `animation` après `elapsed_ms` depuis le début d'une annotation qui dure
/// `region_ms` au total.
///
/// L'entrée dure `TEXT_ANIMATION_DURATION_MS`, la sortie `TEXT_EXIT_DURATION_MS` et rejoue la même
/// courbe à rebours. Une région plus courte que les deux réunies partage son temps entre elles au
/// prorata : le texte atteint son état plein à la jonction au lieu d'être coupé en pleine entrée.
/// `pulse` est une emphase, pas une entrée : il n'a pas de sortie.
pub fn text_animation_state(
    animation: Option<&str>,
    elapsed_ms: f32,
    region_ms: f32,
) -> TextAnimationState {
    let name = animation.unwrap_or("none");
    if name == "none" {
        return TextAnimationState::IDLE;
    }
    let region_ms = region_ms.max(0.0);
    let ramp = |t: f32, len: f32| if len > 0.0 { clamp01(t / len) } else { 1.0 };
    let progress = if name == "pulse" {
        // Pas de sortie à qui céder du temps : le pulse garde sa durée pleine, comme avant.
        ramp(elapsed_ms.max(0.0), TEXT_ANIMATION_DURATION_MS)
    } else {
        let share = (region_ms / (TEXT_ANIMATION_DURATION_MS + TEXT_EXIT_DURATION_MS)).min(1.0);
        let enter = ramp(elapsed_ms.max(0.0), TEXT_ANIMATION_DURATION_MS * share);
        let exit = ramp(region_ms - elapsed_ms, TEXT_EXIT_DURATION_MS * share);
        // Les deux rampes valent 1 à la jonction : prendre la plus petite suffit à les enchaîner.
        enter.min(exit)
    };
    let eased = ease_out_cubic(progress);
    match name {
        "fade" => TextAnimationState { opacity: eased, ..TextAnimationState::IDLE },
        "rise" => TextAnimationState {
            opacity: eased,
            translate_y: (1.0 - eased) * 18.0,
            ..TextAnimationState::IDLE
        },
        "pop" => TextAnimationState {
            opacity: eased,
            scale: ease_out_back(progress).max(0.72),
            ..TextAnimationState::IDLE
        },
        "slide-left" => TextAnimationState {
            opacity: eased,
            translate_x: (1.0 - eased) * -28.0,
            ..TextAnimationState::IDLE
        },
        "typewriter" => TextAnimationState { reveal: progress, ..TextAnimationState::IDLE },
        "pulse" => TextAnimationState {
            scale: 1.0 + (progress * std::f32::consts::PI).sin() * 0.06,
            ..TextAnimationState::IDLE
        },
        // Un nom inconnu (projet plus récent que ce binaire) montre le texte tel quel plutôt que
        // de le faire disparaître.
        _ => TextAnimationState::IDLE,
    }
}

/// Resolve the reveal direction from the first non-neutral paragraph (UAX #9 P2/P3).
/// Isolated text does not determine the direction; captions without a strong character reveal LTR.
pub fn is_rtl_text(s: &str) -> bool {
    unicode_bidi::get_base_direction_full(s) == unicode_bidi::Direction::Rtl
}

/// Computes `(dst, src)` rectangles for horizontal reveal (`typewriter`), where `dst` is
/// `[x, y, w, h]` and `src` is UV endpoints `[u0, v0, u1, v1]`, revealing from left to right for
/// LTR paragraphs and right to left (`1.0 - reveal .. 1.0`) for RTL paragraphs.
pub fn reveal_quad(ax: f32, ay: f32, aw: f32, ah: f32, reveal: f32, is_rtl: bool) -> ([f32; 4], [f32; 4]) {
    let r = clamp01(reveal);
    if is_rtl && r < 1.0 {
        let offset = 1.0 - r;
        (
            [ax + aw * offset, ay, aw * r, ah],
            [offset, 0.0, 1.0, 1.0],
        )
    } else {
        (
            [ax, ay, aw * r, ah],
            [0.0, 0.0, r, 1.0],
        )
    }
}

/// Le contrat des animations, vérifié sur les vrais pixels de chaque backend. `compose` rend en
/// RGBA la scène donnée au temps source donné.
#[cfg(test)]
pub(crate) fn assert_every_type_animates(compose: impl Fn(crate::scene::Scene, f32) -> Vec<u8>) {
    let render = |annotations: serde_json::Value, t: f32| {
        let scene = serde_json::json!({
            "clips": [],
            "layout": {"preset":"no-webcam","webcamSize":1,"webcamShape":"rectangle","webcamMirror":false,"webcamPosition":null,"webcamReactiveZoom":false},
            "effects": {"padding":0.5,"blur":false,"shadow":0,"roundnessFrac":0,"motionBlur":0},
            "background": {"kind":"color","color":"#ff0000"},
            "zoomRegions": [],
            "annotations": annotations,
            "cursor": {"show":false,"size":1,"smoothing":0,"motionBlur":0,"clickBounce":0,"clipToBounds":false,"theme":"default"},
            "cropByClip": [],
            "output": {"width":320,"height":180,"fps":null},
        });
        compose(crate::scene::Scene::from_json(&scene.to_string()).expect("scène"), t)
    };
    let picture = std::env::temp_dir().join(format!("openscreen-anim-{}.png", std::process::id()));
    image::RgbaImage::from_pixel(8, 8, image::Rgba([0, 255, 0, 255])).save(&picture).expect("png");
    let annotation = |kind: &str, animation: Option<&str>| {
        serde_json::json!([{
            "id": kind, "startSec": 2.0, "endSec": 6.0, "kind": kind,
            "x": 0.2, "y": 0.2, "w": 0.6, "h": 0.6, "zIndex": 0, "animation": animation,
            "figure": {"direction": "right", "color": "#ffffff", "strokeWidth": 30},
            "imagePath": picture.to_string_lossy(),
            "blur": {"style": "mosaic", "shape": "rectangle", "color": "black", "intensity": 12, "blockSize": 12},
        }])
    };
    let change = |annotations: &serde_json::Value, t: f32| -> u64 {
        let (with, without) = (render(annotations.clone(), t), render(serde_json::json!([]), t));
        with.iter().zip(&without).map(|(a, b)| a.abs_diff(*b) as u64).sum()
    };

    for kind in ["figure", "image"] {
        for animation in ["fade", "rise", "pop", "slide-left"] {
            let annotations = annotation(kind, Some(animation));
            let full = change(&annotations, 4.0);
            assert!(full > 0, "{kind} : rien n'est dessiné");
            assert_eq!(render(annotations.clone(), 4.0), render(annotation(kind, None), 4.0));
            for t in [2.05, 5.9] {
                let partial = change(&annotations, t);
                assert!(partial > 0 && partial < full * 9 / 10, "{kind} {animation} à {t} s : {partial} / {full}");
            }
            assert_eq!(change(&annotations, 1.95), 0, "{kind} {animation} avant son début");
            assert_eq!(change(&annotations, 6.05), 0, "{kind} {animation} après sa fin");
        }
    }

    // Un flou masque TOUT pendant sa durée, bords compris ; le fondu se joue autour.
    let (faded, plain) = (annotation("blur", Some("fade")), annotation("blur", None));
    for t in [2.0, 2.01, 2.3, 4.0, 5.8, 5.99] {
        assert_eq!(render(faded.clone(), t), render(plain.clone(), t), "flou à {t} s");
    }
    let full = change(&faded, 4.0);
    assert!(full > 0, "flou : rien n'est dessiné");
    for t in [1.4, 6.15] {
        let partial = change(&faded, t);
        assert!(partial > 0 && partial < full, "fondu du flou à {t} s : {partial} / {full}");
        assert_eq!(change(&plain, t), 0, "un flou sans animation n'a pas de fondu");
    }
    for t in [1.2, 6.35] {
        assert_eq!(change(&faded, t), 0, "flou à {t} s");
    }
    let _ = std::fs::remove_file(&picture);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Une région assez longue pour que ni l'entrée ni la sortie ne soient raccourcies.
    const LONG: f32 = 10_000.0;

    #[test]
    fn no_animation_shows_the_text_as_is() {
        for at in [0.0, 350.0, 5000.0] {
            assert_eq!(text_animation_state(None, at, LONG), TextAnimationState::IDLE);
            assert_eq!(text_animation_state(Some("none"), at, LONG), TextAnimationState::IDLE);
        }
    }

    #[test]
    fn an_unknown_name_shows_the_text_rather_than_hiding_it() {
        // Le pire comportement serait une opacité 0 : l'annotation disparaîtrait sans explication.
        assert_eq!(text_animation_state(Some("kenburns"), 0.0, LONG), TextAnimationState::IDLE);
    }

    #[test]
    fn every_animation_settles_on_the_plain_text() {
        // Propriété qui compte le plus : passée la durée, aucune animation ne laisse de trace.
        for name in ["fade", "rise", "pop", "slide-left", "typewriter", "pulse"] {
            let end = text_animation_state(Some(name), TEXT_ANIMATION_DURATION_MS + 1.0, LONG);
            assert!((end.opacity - 1.0).abs() < 1e-3, "{name} : opacité {}", end.opacity);
            assert!((end.scale - 1.0).abs() < 1e-3, "{name} : échelle {}", end.scale);
            assert!(end.translate_x.abs() < 1e-3 && end.translate_y.abs() < 1e-3, "{name} : décalé");
            assert!((end.reveal - 1.0).abs() < 1e-3, "{name} : révélation {}", end.reveal);
        }
    }

    #[test]
    fn fade_and_rise_start_invisible_and_below() {
        let fade = text_animation_state(Some("fade"), 0.0, LONG);
        assert_eq!(fade.opacity, 0.0);
        let rise = text_animation_state(Some("rise"), 0.0, LONG);
        assert_eq!(rise.opacity, 0.0);
        assert!((rise.translate_y - 18.0).abs() < 1e-3, "part de 18px plus bas");
    }

    #[test]
    fn slide_left_enters_from_the_right() {
        // Signe négatif = le texte commence décalé vers la gauche et revient, comme le TS.
        let s = text_animation_state(Some("slide-left"), 0.0, LONG);
        assert!((s.translate_x + 28.0).abs() < 1e-3, "translate_x = {}", s.translate_x);
    }

    #[test]
    fn pop_overshoots_then_comes_back() {
        // easeOutBack dépasse 1 avant de retomber : c'est ce qui donne le « pop ».
        let mid = (0..=100)
            .map(|i| text_animation_state(Some("pop"), i as f32 * 7.0, LONG).scale)
            .fold(0.0f32, f32::max);
        assert!(mid > 1.0, "aucun dépassement : échelle max {mid}");
        assert!(text_animation_state(Some("pop"), 0.0, LONG).scale >= 0.72, "plancher du TS respecté");
    }

    #[test]
    fn pulse_swells_in_the_middle_and_never_moves() {
        let mid = text_animation_state(Some("pulse"), TEXT_ANIMATION_DURATION_MS * 0.5, LONG);
        assert!((mid.scale - 1.06).abs() < 1e-3, "échelle {}", mid.scale);
        assert_eq!(mid.opacity, 1.0);
        assert_eq!(mid.translate_x, 0.0);
    }

    #[test]
    fn typewriter_reveals_linearly_without_fading() {
        for (at, expected) in [(0.0, 0.0), (175.0, 0.25), (350.0, 0.5), (700.0, 1.0)] {
            let s = text_animation_state(Some("typewriter"), at, LONG);
            assert!((s.reveal - expected).abs() < 1e-3, "à {at}ms : {}", s.reveal);
            // Le texte reste opaque : c'est la largeur qui se dévoile, pas l'alpha (l'aperçu DOM
            // faisait exactement ça avec un `inset()`).
            assert_eq!(s.opacity, 1.0);
        }
    }

    #[test]
    fn a_negative_elapsed_time_is_the_start_not_the_end() {
        // Peut arriver d'une frame calculée juste avant le début de l'annotation.
        assert_eq!(text_animation_state(Some("fade"), -50.0, LONG).opacity, 0.0);
    }

    #[test]
    fn every_entrance_leaves_the_way_it_came() {
        // La sortie rejoue l'entrée à rebours : en fin de région, on retrouve l'état initial.
        for name in ["fade", "rise", "pop", "slide-left", "typewriter"] {
            let start = text_animation_state(Some(name), 0.0, LONG);
            let end = text_animation_state(Some(name), LONG, LONG);
            assert_eq!(start, end, "{name}");
            // Et à mi-sortie, on retrouve l'entrée au même avancement.
            let half_exit =
                text_animation_state(Some(name), LONG - TEXT_EXIT_DURATION_MS * 0.5, LONG);
            let half_enter =
                text_animation_state(Some(name), TEXT_ANIMATION_DURATION_MS * 0.5, LONG);
            assert_eq!(half_exit, half_enter, "{name}");
        }
    }

    #[test]
    fn the_exit_only_starts_in_the_last_300ms() {
        let before = text_animation_state(Some("fade"), LONG - TEXT_EXIT_DURATION_MS, LONG);
        assert_eq!(before, TextAnimationState::IDLE);
        let during = text_animation_state(Some("fade"), LONG - 100.0, LONG);
        assert!(during.opacity > 0.0 && during.opacity < 1.0, "opacité {}", during.opacity);
    }

    #[test]
    fn a_short_region_splits_its_time_between_entrance_and_exit() {
        // 500 ms < 700 + 300 : entrée 350 ms, sortie 150 ms, texte plein à la jonction.
        // Avant, la région s'arrêtait aux 5/7 de l'entrée : jamais pleinement visible.
        let region = 500.0;
        let at_join = text_animation_state(Some("fade"), 350.0, region);
        assert!((at_join.opacity - 1.0).abs() < 1e-3, "opacité {}", at_join.opacity);
        let rising = text_animation_state(Some("fade"), 175.0, region);
        let falling = text_animation_state(Some("fade"), 425.0, region);
        assert!((rising.opacity - falling.opacity).abs() < 1e-3, "{rising:?} / {falling:?}");
        assert_eq!(text_animation_state(Some("fade"), region, region).opacity, 0.0);
    }

    #[test]
    fn pulse_has_no_exit() {
        let s = text_animation_state(Some("pulse"), LONG - 10.0, LONG);
        assert_eq!(s, TextAnimationState::IDLE);
    }

    #[test]
    fn a_short_region_does_not_speed_up_pulse() {
        // Sans sortie, rien à partager : dans 500 ms, le pulse culmine toujours à 350 ms
        // (mi-course de ses 700 ms) au lieu de s'achever là.
        let mid = text_animation_state(Some("pulse"), TEXT_ANIMATION_DURATION_MS * 0.5, 500.0);
        assert!((mid.scale - 1.06).abs() < 1e-3, "échelle {}", mid.scale);
    }

    #[test]
    fn an_empty_region_does_not_divide_by_zero() {
        assert!(text_animation_state(Some("fade"), 0.0, 0.0).opacity.is_finite());
    }

    #[test]
    fn reveal_direction_uses_unicode_bidi_classes() {
        assert!(!is_rtl_text("१. مرحبا"), "U+0967 is strong L");
        assert!(is_rtl_text("\u{0345}مرحبا"), "U+0345 is a nonspacing mark");
        assert!(is_rtl_text("\u{2066}English\u{2069} مرحبا"), "skip isolated text");
    }

    #[test]
    fn arabic_rtl_text_is_detected_and_reveals_from_the_right() {
        assert!(is_rtl_text("تسجيل الشاشة: الإصدار 2.2"));
        assert!(is_rtl_text("1. تسجيل الشاشة"));
        assert!(is_rtl_text("\u{feff}مرحبا"));
        assert!(!is_rtl_text("OpenScreen 2.2 — Release"));
        assert!(!is_rtl_text("\u{feff}OpenScreen 2.2 — Release"));
        // First strong character wins (UAX #9 P2): an English sentence quoting one Arabic word stays LTR.
        assert!(!is_rtl_text("Welcome to مرحبا world!"));
        assert!(is_rtl_text("مرحبا OpenScreen!"));

        let (dst_ltr, src_ltr) = reveal_quad(100.0, 50.0, 400.0, 80.0, 0.25, false);
        assert!((dst_ltr[0] - 100.0).abs() < 1e-4 && (dst_ltr[2] - 100.0).abs() < 1e-4);
        assert!((src_ltr[0] - 0.0).abs() < 1e-4 && (src_ltr[2] - 0.25).abs() < 1e-4);

        let (dst_rtl, src_rtl) = reveal_quad(100.0, 50.0, 400.0, 80.0, 0.25, true);
        assert!((dst_rtl[0] - 400.0).abs() < 1e-4 && (dst_rtl[2] - 100.0).abs() < 1e-4);
        assert!((src_rtl[0] - 0.75).abs() < 1e-4 && (src_rtl[2] - 1.0).abs() < 1e-4);

        let (dst_half, src_half) = reveal_quad(100.0, 50.0, 400.0, 80.0, 0.5, true);
        assert!((dst_half[0] - 300.0).abs() < 1e-4 && (dst_half[2] - 200.0).abs() < 1e-4);
        assert!((src_half[0] - 0.5).abs() < 1e-4 && (src_half[2] - 1.0).abs() < 1e-4);
    }
}
