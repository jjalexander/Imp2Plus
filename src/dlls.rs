//! Finds out whether a DLL that the game needs is missing, and tells the player how to get it.
//!
//! The GOG release plays its music through DLLs of GOG's, and these need a library of Microsoft's. If one of
//! them is missing, Windows doesn't start the game at all. Imp2Plus.dll is not loaded then either, so only
//! the patcher can say what to do.

use std::env;
use std::path::{Path, PathBuf};

use crate::find_in_dir;

/// GOG's DLLs, which belong in the game folder.
const GOG_DLLS: [&str; 3] = ["_inmm.dll", "libvorbisfile.dll", "libvorbis.dll"];
/// The library that they need. It is in the x86 version of Microsoft's Visual C++ 2013 Redistributable.
const RUNTIME_DLL: &str = "MSVCR120.dll";

/// The folder where Windows looks for the DLLs of a 32-bit program such as the game. None on other systems:
/// Wine has its own version of Microsoft's library.
pub fn system_dir() -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    let windows = PathBuf::from(env::var_os("SystemRoot")?);
    // 64-bit Windows has both folders, and the first is the one for 32-bit programs.
    ["SysWOW64", "System32"].iter().map(|name| windows.join(name)).find(|dir| dir.is_dir())
}

/// Looks for the DLLs in the game folder and in the system's. Returns what is missing and what to do, as one
/// text for each problem.
pub fn problems(game: &Path, system: Option<&Path>) -> Vec<String> {
    let mut problems = Vec::new();

    let missing: Vec<&str> = GOG_DLLS.into_iter().filter(|dll| find_in_dir(game, dll).is_none()).collect();
    if !missing.is_empty() {
        problems.push(format!(
            "Missing from the game folder: {}\n\
             The game needs GOG's files for the music, and can't start without them.\n\n\
             To fix this:\n\
             1. Repair the game in GOG Galaxy (Manage installation > Verify / Repair), or install it again \
             with GOG's installer.\n\
             2. Run this program again.",
            missing.join(", ")
        ));
    }

    if system.is_some_and(|system| [game, system].iter().all(|dir| find_in_dir(dir, RUNTIME_DLL).is_none())) {
        problems.push(format!(
            "Missing on this PC: {RUNTIME_DLL}\n\
             It is part of Microsoft's Visual C++ 2013 Redistributable. GOG's files for the music need it, and \
             the game can't start without it.\n\n\
             To fix this:\n\
             1. On Microsoft's website, search for \"Visual C++ 2013 Redistributable\".\n\
             2. Download vcredist_x86.exe. The game needs this x86 version on 64-bit Windows too.\n\
             3. Run it and follow its steps.\n\
             4. Start the game."
        ));
    }

    problems
}

/// Shows a problem in a dialog box.
#[cfg(windows)]
pub fn show(problem: &str) {
    use std::ffi::c_void;
    use std::ptr::null;

    #[link(name = "user32", kind = "raw-dylib")]
    unsafe extern "system" {
        fn MessageBoxW(owner: *const c_void, text: *const u16, title: *const u16, kind: u32) -> i32;
    }
    const MB_ICONWARNING: u32 = 0x30;
    const MB_SETFOREGROUND: u32 = 0x1_0000;

    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (text, title) = (wide(problem), wide("Imp2Plus: the game can't start yet"));
    // SAFETY: both texts end with a zero and live until the box is closed.
    unsafe { MessageBoxW(null(), text.as_ptr(), title.as_ptr(), MB_ICONWARNING | MB_SETFOREGROUND) };
}

/// Other systems have the text in the terminal only.
#[cfg(not(windows))]
pub fn show(_: &str) {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// Runs the check on a new game folder and a new system folder with these files in them.
    fn check(name: &str, game_files: &[&str], system_files: &[&str]) -> Vec<String> {
        let root = env::temp_dir().join(format!("imp2plus-test-{}-{name}", std::process::id()));
        let (game, system) = (root.join("game"), root.join("system"));
        for (dir, files) in [(&game, game_files), (&system, system_files)] {
            fs::create_dir_all(dir).unwrap();
            for file in files {
                fs::write(dir.join(file), "").unwrap();
            }
        }
        let found = problems(&game, Some(&system));
        fs::remove_dir_all(&root).unwrap();
        found
    }

    #[test]
    fn finds_no_problem_when_all_dlls_are_there() {
        assert!(check("system", &GOG_DLLS, &["msvcr120.dll"]).is_empty());
        let mut game = GOG_DLLS.to_vec();
        game.push(RUNTIME_DLL);
        assert!(check("game", &game, &[]).is_empty());
    }

    #[test]
    fn says_what_to_install_when_the_runtime_is_missing() {
        let found = check("runtime", &GOG_DLLS, &[]);
        assert_eq!(found.len(), 1);
        assert!(found[0].starts_with("Missing on this PC: MSVCR120.dll\n"));
        assert!(found[0].contains("vcredist_x86.exe"));
    }

    #[test]
    fn names_only_the_missing_files_of_gog() {
        let found = check("gog", &["_INMM.dll", "libvorbis.dll"], &[RUNTIME_DLL]);
        assert_eq!(found.len(), 1);
        assert!(found[0].starts_with("Missing from the game folder: libvorbisfile.dll\n"));
    }
}
