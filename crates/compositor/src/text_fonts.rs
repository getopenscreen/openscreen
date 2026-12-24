//! Les polices du texte (sous-titres et annotations) : celles que l'app embarque, et elles seules.
//!
//! Les trois backends cherchaient la famille demandée parmi les polices INSTALLÉES sur la
//! machine, alors que l'app proposait des familles qu'elle n'installait nulle part. Sur une
//! machine qui ne les avait pas, chaque choix retombait sur la même police de repli, et changer
//! de police ne changeait rien à l'écran.
//!
//! Les fichiers vivent dans `public/fonts`. L'app pose `OPENSCREEN_FONTS_DIR` sur leur dossier
//! avant de charger l'addon (`compositorViewService.ts`, même contrat que `ORT_DYLIB_PATH`), et
//! chaque backend les charge pour ce processus seulement, sans rien installer. Et nos fichiers
//! gagnent toujours contre une police installée du même nom, sinon le rendu dépendrait encore
//! de la machine : collection privée pour DirectWrite, descripteurs tirés des fichiers pour
//! CoreText, faces homonymes du système retirées de la base `fontdb` pour cosmic-text.
//!
//! Les exécutables natifs cherchent les mêmes fichiers dans leur paquet. Un chemin
//! explicite garde la priorité, même si ce dossier est vide. En dernier recours,
//! le moteur utilise les polices du système.

#[cfg(test)]
use std::path::{Path, PathBuf};

pub use openscreen_core::fonts::{embedded_font_files, font_files_in, FONTS_DIR_ENV};

/// `public/fonts` du dépôt, pour les tests des trois backends.
#[cfg(test)]
pub(crate) fn repo_fonts_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../public/fonts")
}

/// Les familles embarquées, telles que l'app les stocke. Miroir de `TEXT_FONT_FAMILIES`
/// (`src/lib/textFonts.ts`), dont le test vérifie que chaque fichier porte bien ce nom.
#[cfg(test)]
pub(crate) const SHIPPED_FAMILIES: [&str; 6] =
    ["Inter", "Lora", "Oswald", "Caveat", "IBM Plex Mono", "Vazirmatn"];

/// Chaque famille se voit : deux familles se confondent quand elles dessinent le même bloc,
/// même largeur ET même hauteur à 2 % près, et un repli commun les confondrait toutes. La
/// largeur seule ne suffit pas : Inter et Lora ne diffèrent que d'1 % sur « Hamburgefonstiv ».
#[cfg(test)]
pub(crate) fn assert_distinct_blocks(blocks: &[(&str, f32, f32)]) {
    let close = |a: f32, b: f32| (a - b).abs() <= a.min(b) * 0.02;
    for (i, (a, wa, ha)) in blocks.iter().enumerate() {
        for (b, wb, hb) in &blocks[i + 1..] {
            assert!(
                !(close(*wa, *wb) && close(*ha, *hb)),
                "{a} et {b} dessinent le même bloc : {blocks:?}"
            );
        }
    }
}

/// Le cadre de sélection d'une annotation (`openscreen_core::annotation_content`) épouse ce que le
/// backend dessine. `drawn` rend le rect de la plaque, ou de l'encre sans plaque, en pixels depuis
/// le coin de la boîte : `[gauche, haut, droite, bas]` ; `None` si la machine ne peut pas dessiner.
#[cfg(test)]
pub(crate) fn assert_the_frame_hugs(drawn: impl Fn(&crate::text::TextSpec) -> Option<[f32; 4]>) {
    use openscreen_core::document::AnnotationStyle;
    // Les fichiers du dépôt, pour le noyau : il les cherche comme l'app le fait.
    std::env::set_var(FONTS_DIR_ENV, repo_fonts_dir());
    let mut wrong = Vec::new();
    for family in SHIPPED_FAMILIES {
        for (content, align, bold, italic, plate) in [
            ("Callout", "center", false, false, true),
            ("Callout", "center", true, false, false),
            ("AVATAR Type, éàç", "left", true, false, false),
            ("Une phrase assez longue pour revenir à la ligne", "center", false, false, true),
            ("Une phrase assez longue pour revenir à la ligne", "right", false, false, false),
            ("Deux\nlignes", "left", true, false, true),
            ("Italique", "center", false, true, false),
        ] {
            let spec = crate::text::TextSpec {
                content: content.into(),
                color: [1.0; 4],
                background: if plate { [1.0; 4] } else { [0.0; 4] },
                font_size_px: 80.0,
                font_family: family.into(),
                bold,
                italic,
                underline: false,
                align: align.into(),
                valign: "center".into(),
                box_px: [900, 500],
            };
            let style: AnnotationStyle = serde_json::from_value(serde_json::json!({
                "color": "#ffffff",
                "backgroundColor": if plate { "#ffffff" } else { "transparent" },
                "fontSize": 24.0,
                "fontFamily": family,
                "fontWeight": if bold { "bold" } else { "normal" },
                "fontStyle": if italic { "italic" } else { "normal" },
                "textDecoration": "none",
                "textAlign": align,
            }))
            .unwrap();
            let Some(real) = drawn(&spec) else { return };
            let frame =
                openscreen_core::annotation_content::text_bounds(content, &style, [900.0, 500.0], 80.0)
                    .unwrap();
            // L'italique simulé penche un peu plus ou un peu moins selon le moteur.
            let tolerance = if italic { 9.0 } else { 4.5 };
            if real.iter().zip(frame).any(|(a, b)| (a - b).abs() > tolerance) {
                wrong.push(format!("{family} {content:?} {align} : {real:?} / {frame:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "dessiné / cadre :\n{}", wrong.join("\n"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_font_files_of_the_directory_are_registered() {
        let dir = repo_fonts_dir();
        let files = font_files_in(&dir);
        // Régulier et gras de chaque famille : les deux graisses qu'un contrôle peut produire.
        assert_eq!(files.len(), SHIPPED_FAMILIES.len() * 2, "{files:?}");
        assert!(files.iter().all(|f| f.extension().is_some_and(|e| e == "ttf")));
        // Les licences sont bien là, et bien écartées.
        let licences = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "txt"))
            .count();
        assert_eq!(licences, SHIPPED_FAMILIES.len());
    }

    #[test]
    fn a_missing_directory_means_system_fonts_not_a_failure() {
        assert!(font_files_in(Path::new("/definitely/not/a/fonts/dir")).is_empty());
    }
}
