//! Où trouver les polices que l'app embarque : le compositeur les dessine, le noyau les mesure
//! ([`crate::annotation_content`]). Voir `compositor/src/text_fonts.rs`.

use std::path::{Path, PathBuf};

/// Posée par l'app : le dossier des polices embarquées.
pub const FONTS_DIR_ENV: &str = "OPENSCREEN_FONTS_DIR";

/// Le GUI, la CLI et le serveur MCP partagent un dossier par plateforme.
/// La résolution reste indépendante du dossier courant choisi par le client.
fn bundled_font_dir(exe: &Path, platform: &str) -> Option<PathBuf> {
    let bin = exe.parent()?;
    match platform {
        "windows" => Some(bin.join("public/fonts")),
        "macos" => Some(bin.parent()?.join("Resources/fonts")),
        "linux" => Some(bin.parent()?.join("share/openscreen/public/fonts")),
        _ => None,
    }
}

/// Cherche d'abord le répertoire explicite, puis celui du paquet natif.
pub fn embedded_font_files() -> Vec<PathBuf> {
    std::env::var_os(FONTS_DIR_ENV)
        .map(PathBuf::from)
        .or_else(|| bundled_font_dir(&std::env::current_exe().ok()?, std::env::consts::OS))
        .map(|dir| font_files_in(&dir))
        .unwrap_or_default()
}

/// Les `.ttf` et `.otf` de `dir`, triés. Le dossier porte aussi les licences OFL, qui ne sont
/// pas des polices. Un dossier illisible donne une liste vide : mieux vaut les polices du
/// système que pas de texte du tout.
pub fn font_files_in(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            let ext = path.extension().and_then(|ext| ext.to_str()).unwrap_or_default();
            ext.eq_ignore_ascii_case("ttf") || ext.eq_ignore_ascii_case("otf")
        })
        .collect();
    files.sort();
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_tools_resolve_fonts_relative_to_their_binaries() {
        for (os, bin, expected) in [
            (
                "windows",
                "OpenScreen/openscreen-cli.exe",
                "OpenScreen/public/fonts",
            ),
            (
                "macos",
                "OpenScreen.app/Contents/MacOS/openscreen-mcp",
                "OpenScreen.app/Contents/Resources/fonts",
            ),
            (
                "linux",
                "usr/bin/openscreen-linux",
                "usr/share/openscreen/public/fonts",
            ),
        ] {
            assert_eq!(
                bundled_font_dir(Path::new(bin), os).as_deref(),
                Some(Path::new(expected))
            );
        }
        assert_eq!(bundled_font_dir(Path::new("other/app"), "unknown"), None);
    }
}
