//! Installs `Imp2Plus`, which makes Imperialism II (GOG release) use the monitor's own resolution in
//! fullscreen.
//!
//! The patcher copies `Imp2Plus.dll`, embedded in this program when it is built, into the game folder
//! and makes Imperialism II.exe load it at startup. The patcher only reads and writes files, so it runs
//! anywhere Rust does: Windows, or Linux and macOS for a game installed in a Wine prefix.
//!
//! The first change makes the game load the DLL. Startup code at 0x492208 checks the game's windowed-mode
//! flag (byte 0x759880, never set in the shipped game). The patch replaces that check with a jump to new
//! code placed in unused space at the end of the code section. That code calls
//! LoadLibraryA("Imp2Plus.dll") and then runs the original check. Imp2Plus.dll sets the flag while it
//! loads, so the game takes its windowed path. If the DLL is missing, the flag stays 0 and the game starts
//! as it did originally.
//!
//! The second change corrects the warning about low disk space. The game worked out the free bytes in 32
//! bits, so it warned whenever the free space was just above a multiple of 4 GB. This has to be in the exe
//! because the game checks the disk before it loads the DLL.

mod dlls;

use std::env;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const EXE_NAME: &str = "Imperialism II.exe";
const DLL_FILE: &str = "Imp2Plus.dll";
const BACKUP_SUFFIX: &str = ".original";
/// What the DLL writes while the game runs (see dll/src/log.rs).
const LOG_FILE: &str = "Imp2Plus-log.txt";
const ISSUES: &str = "https://github.com/jjalexander/Imp2Plus/issues";

/// Imp2Plus.dll, embedded at build time (see build.rs).
static DLL: &[u8] = include_bytes!(env!("IMP2PLUS_DLL"));

// The supported executable: the GOG release, linked 1999-06-04.
const EXE_SIZE: usize = 4_024_320;
const EXE_TIMESTAMP: u32 = 0x3757_fa06;
const CRC_ORIGINAL: u32 = 0x90bb_6c38;
const CRC_PATCHED: u32 = 0xf3f6_6316;
/// The exe as an older version patched it: it loads the DLL, but its disk check is the original one.
const CRC_PATCHED_BEFORE: u32 = 0xce0f_02cd;

// The code section, and the bytes the patch changes.
const TEXT_VA: u32 = 0x40_1000;
const TEXT_RAW: u32 = 0x400;
/// `VirtualSize` of .text in the section table; the patch grows it to the section's raw size so the
/// new code is mapped.
const TEXT_VSIZE_FIELD: usize = 0x1a8 + 8;
const TEXT_VSIZE_ORIG: u32 = 0x2e_784f;
const TEXT_VSIZE_NEW: u32 = 0x2e_7a00;

const SITE: u32 = 0x49_2208;
#[rustfmt::skip]
const SITE_ORIG: [u8; 20] = [
    0x38, 0x1d, 0x80, 0x98, 0x75, 0x00, // cmp byte [0x759880], bl
    0x75, 0x0c,                         // jne +12
    0x6a, 0x01,                         // push 1
    0xb9, 0x38, 0x97, 0x75, 0x00,       // mov ecx, 0x759738
    0xe8, 0xc3, 0x4a, 0xf7, 0xff,       // call 0x406cdf
];
const SITE_CALL_TARGET: u32 = 0x40_6cdf;

const CAVE: u32 = 0x6e_8850;
const LOADLIBRARYA_IAT: u32 = 0x76_c21c;
const DLL_NAME_Z: &[u8] = b"Imp2Plus.dll\0";
const CAVE_CODE_LEN: u32 = 36;
const CAVE_LEN: usize = CAVE_CODE_LEN as usize + DLL_NAME_Z.len();

// The new code lies past the end of the original code section and inside the grown one.
const _: () = assert!(CAVE >= TEXT_VA + TEXT_VSIZE_ORIG);
const _: () = assert!(CAVE as usize + CAVE_LEN <= (TEXT_VA + TEXT_VSIZE_NEW) as usize);

/// Where the game multiplies what GetDiskFreeSpaceA told it. The code after it takes the free bytes from
/// edi:esi, turns them into megabytes and warns if there are fewer than 25.
const SPACE: u32 = 0x49_459c;
#[rustfmt::skip]
const SPACE_ORIG: [u8; 24] = [
    0x8b, 0x74, 0x24, 0x18,             // mov esi, [esp+18h]   bytes per sector
    0x33, 0xff,                         // xor edi, edi
    0x0f, 0xaf, 0x74, 0x24, 0x28,       // imul esi, [esp+28h]  free clusters
    0x0f, 0xaf, 0x74, 0x24, 0x14,       // imul esi, [esp+14h]  sectors per cluster
    0x85, 0xdb,                         // test ebx, ebx        already tested just before
    0x0f, 0x84, 0xd8, 0x01, 0x00, 0x00, // je 0x49478c
];
#[rustfmt::skip]
const SPACE_FIXED: [u8; 24] = [
    0x8b, 0x44, 0x24, 0x18,             // mov eax, [esp+18h]
    0x0f, 0xaf, 0x44, 0x24, 0x14,       // imul eax, [esp+14h]  bytes per cluster
    0xf7, 0x64, 0x24, 0x28,             // mul dword [esp+28h]  64-bit result in edx:eax
    0x8b, 0xf0,                         // mov esi, eax
    0x8b, 0xfa,                         // mov edi, edx
    0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExeState {
    Original,
    Patched,
    PatchedByOlderVersion,
}

fn main() -> ExitCode {
    let args: Vec<OsString> = env::args_os().skip(1).collect();
    let (result, interactive) = run(&args);
    let code = match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("\nError: {e}");
            ExitCode::FAILURE
        }
    };
    // Started by double-clicking or by dropping the game folder on the program: keep the console
    // window open so the result can be read.
    if interactive && cfg!(windows) {
        print!("\nPress Enter to close...");
        let _ = io::stdout().flush();
        let _ = io::stdin().read_line(&mut String::new());
    }
    code
}

/// Runs the command line. Also returns whether it was started without a command.
fn run(args: &[OsString]) -> (Result<(), String>, bool) {
    let first = args.first().and_then(|a| a.to_str());
    let (command, rest) = match first {
        Some("-h" | "--help" | "help") => {
            print_help();
            return (Ok(()), false);
        }
        Some("-V" | "--version") => {
            println!("{} {}", env!("CARGO_BIN_NAME"), env!("CARGO_PKG_VERSION"));
            return (Ok(()), false);
        }
        Some(c @ ("install" | "uninstall" | "status")) => (Some(c), &args[1..]),
        _ => (None, args),
    };
    let interactive = command.is_none();
    let result = (|| {
        let game = match rest {
            [] => None,
            [path] => Some(Path::new(path)),
            _ => return Err("too many arguments (see --help)".to_string()),
        };
        println!("Imp2Plus patcher {}", env!("CARGO_PKG_VERSION"));
        let exe = find_game_exe(game)?;
        println!("Game: {}\n", exe.display());
        match command.unwrap_or("install") {
            "install" => install(&exe, interactive),
            "uninstall" => uninstall(&exe),
            _ => status(&exe),
        }
    })();
    (result, interactive)
}

fn print_help() {
    println!(
        "Imp2Plus patcher {version}
Makes Imperialism II (GOG release) use your monitor's own resolution in fullscreen.

Usage: {program} [COMMAND] [GAME]

Commands:
  install    Install {DLL_FILE} and patch {EXE_NAME} (the default)
  uninstall  Restore the original {EXE_NAME} and remove {DLL_FILE}
  status     Show what is installed

GAME is the game folder or {EXE_NAME}. Without it, the patcher looks in its own folder
and then in the current folder, so on Windows you can put it in the game folder and
double-click it, or drop the game folder on it. On Linux or macOS, give the game folder
inside your Wine prefix. Install saves the original exe as \"{EXE_NAME}{BACKUP_SUFFIX}\".

After installing, start the game as usual. While it runs, Imp2Plus writes the log
{LOG_FILE} into the game folder, or into %LOCALAPPDATA%\\Imp2Plus if Windows
doesn't let the game write there. If you have a problem, report it at
{ISSUES} and attach the log.",
        version = env!("CARGO_PKG_VERSION"),
        program = env!("CARGO_BIN_NAME")
    );
}

/// Installs Imp2Plus. If a DLL that the game needs is missing, says how to get it: always in the console, and
/// in a dialog box too when the patcher was started without a command.
fn install(exe: &Path, interactive: bool) -> Result<(), String> {
    let dir = parent_dir(exe);
    let data = read(exe)?;
    let state = identify(&data).map_err(|why| format!("{}: {why}", exe.display()))?;

    // The DLL goes in first: if writing stops halfway, an unpatched exe never loads it, while a
    // patched exe without it would start as it did originally.
    let dll = find_in_dir(dir, DLL_FILE).unwrap_or_else(|| dir.join(DLL_FILE));
    if fs::read(&dll).is_ok_and(|existing| existing == DLL) {
        println!("{DLL_FILE} is already up to date.");
    } else {
        write_file(&dll, DLL).map_err(|e| io_error("write", &dll, &e))?;
        println!("Installed {}", dll.display());
    }

    if state == ExeState::Patched {
        println!("{EXE_NAME} is already patched.");
    } else {
        let original = patch(&data, ExeState::Original)?;
        let backup = backup_path(exe);
        match fs::read(&backup) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                write_file(&backup, &original).map_err(|e| io_error("write", &backup, &e))?;
                println!("Saved the original exe as {}", backup.display());
            }
            Ok(old) if identify(&old) == Ok(ExeState::Original) => {
                println!("A backup of the original exe already exists: {}", backup.display());
            }
            _ => println!("Left {} unchanged: it is not a copy of the original exe.", backup.display()),
        }
        let patched = patch(&data, ExeState::Patched)?;
        write_file(exe, &patched).map_err(|e| io_error("write", exe, &e))?;
        println!("Patched {}", exe.display());
    }

    let problems = dlls::problems(dir, dlls::system_dir().as_deref());
    if problems.is_empty() {
        println!("\nDone. Start the game as usual.");
        println!("\nIf you have a problem, report it at {ISSUES}");
        println!("and attach {LOG_FILE} from the game folder or from %LOCALAPPDATA%\\Imp2Plus.");
    } else {
        println!("\nImp2Plus is installed, but the game can't start yet.");
    }
    for problem in &problems {
        println!("\n{problem}");
        if interactive {
            dlls::show(problem);
        }
    }
    Ok(())
}

fn uninstall(exe: &Path) -> Result<(), String> {
    let dir = parent_dir(exe);
    let data = read(exe)?;
    let backup = backup_path(exe);

    match identify(&data) {
        Ok(ExeState::Original) => println!("{EXE_NAME} is already the original."),
        Ok(ExeState::Patched | ExeState::PatchedByOlderVersion) => {
            let original = patch(&data, ExeState::Original)?;
            write_file(exe, &original).map_err(|e| io_error("write", exe, &e))?;
            println!("Restored the original {}", exe.display());
        }
        Err(why) => match fs::read(&backup) {
            Ok(saved) if identify(&saved) == Ok(ExeState::Original) => {
                write_file(exe, &saved).map_err(|e| io_error("write", exe, &e))?;
                println!("{EXE_NAME} was not recognised ({why}).");
                println!("Restored it from {}", backup.display());
            }
            _ => {
                return Err(format!(
                    "{}: {why}. There is no backup of the original to restore it from, so it was left unchanged.",
                    exe.display()
                ));
            }
        },
    }

    // The exe is now the original, so a backup that is also the original holds nothing new.
    if fs::read(&backup).is_ok_and(|saved| identify(&saved) == Ok(ExeState::Original)) {
        fs::remove_file(&backup).map_err(|e| io_error("delete", &backup, &e))?;
        println!("Deleted the backup {} (the exe is the same again).", backup.display());
    }
    if let Some(dll) = find_in_dir(dir, DLL_FILE) {
        fs::remove_file(&dll).map_err(|e| io_error("delete", &dll, &e))?;
        println!("Deleted {}", dll.display());
    }
    if let Some(log) = find_log(dir) {
        println!("Left the log {}", log.display());
        println!("Attach it if you report a problem at {ISSUES}");
        println!("Otherwise you can delete it.");
    }
    println!("\nDone. The game is as it was before Imp2Plus.");
    Ok(())
}

fn status(exe: &Path) -> Result<(), String> {
    let dir = parent_dir(exe);
    let exe_state = match identify(&read(exe)?) {
        Ok(ExeState::Original) => "original (not patched)".to_string(),
        Ok(ExeState::Patched) => "patched".to_string(),
        Ok(ExeState::PatchedByOlderVersion) => "patched by an older version".to_string(),
        Err(why) => format!("not recognised: {why}"),
    };
    let dll_state = match find_in_dir(dir, DLL_FILE) {
        None => "not installed",
        Some(dll) if fs::read(&dll).is_ok_and(|d| d == DLL) => "installed (the version in this patcher)",
        Some(_) => "installed (a different version from the one in this patcher)",
    };
    let backup = backup_path(exe);
    let backup_state = match fs::read(&backup) {
        Err(_) => "none",
        Ok(saved) if identify(&saved) == Ok(ExeState::Original) => "present (the original exe)",
        Ok(_) => "present, but not the original exe",
    };
    println!("{EXE_NAME}: {exe_state}");
    println!("{DLL_FILE}: {dll_state}");
    println!("Backup {}: {backup_state}", file_name(&backup));
    println!("Log: {}", find_log(dir).map_or("none yet".into(), |log| log.display().to_string()));
    Ok(())
}

/// The log that the game wrote last. It is in the second place if Windows doesn't let the game write to its folder.
fn find_log(dir: &Path) -> Option<PathBuf> {
    let second = env::var_os("LOCALAPPDATA").map(|local| Path::new(&local).join("Imp2Plus").join(LOG_FILE));
    let written = |path: &PathBuf| fs::metadata(path).and_then(|data| data.modified()).ok();
    let logs = find_in_dir(dir, LOG_FILE).into_iter().chain(second);
    logs.filter(|path| path.is_file()).max_by_key(written)
}

/// Recognises the original and the patched GOG executable; anything else is refused.
fn identify(data: &[u8]) -> Result<ExeState, String> {
    if data.len() != EXE_SIZE || pe_timestamp(data) != Some(EXE_TIMESTAMP) {
        return Err("this is not the GOG release of Imperialism II, the only supported version".into());
    }
    match crc32(data) {
        CRC_ORIGINAL => Ok(ExeState::Original),
        CRC_PATCHED => Ok(ExeState::Patched),
        CRC_PATCHED_BEFORE => Ok(ExeState::PatchedByOlderVersion),
        _ => Err("this is the GOG release, but another patch or tool has changed it".into()),
    }
}

/// Returns a copy of the exe that is the original or patched, checked against the known file.
fn patch(data: &[u8], to: ExeState) -> Result<Vec<u8>, String> {
    let (site, cave, space, vsize) = if to == ExeState::Original {
        (SITE_ORIG, vec![0; CAVE_LEN], SPACE_ORIG, TEXT_VSIZE_ORIG)
    } else {
        (site_patch(), cave_patch(), SPACE_FIXED, TEXT_VSIZE_NEW)
    };
    let mut out = data.to_vec();
    for (va, bytes) in [(SITE, &site[..]), (CAVE, &cave), (SPACE, &space)] {
        let at = file_offset(va);
        out[at..at + bytes.len()].copy_from_slice(bytes);
    }
    out[TEXT_VSIZE_FIELD..TEXT_VSIZE_FIELD + 4].copy_from_slice(&vsize.to_le_bytes());
    if identify(&out) != Ok(to) {
        return Err("internal error: the result does not match the expected file; nothing was written".into());
    }
    Ok(out)
}

/// `jmp CAVE`, then NOPs over the rest of the original check.
fn site_patch() -> [u8; 20] {
    let mut b = [0x90; 20];
    b[0] = 0xe9;
    b[1..5].copy_from_slice(&rel32(SITE + 5, CAVE));
    b
}

/// LoadLibraryA("Imp2Plus.dll"), the original check, a jump back, then the DLL name.
fn cave_patch() -> Vec<u8> {
    let mut c = Vec::with_capacity(CAVE_LEN);
    c.push(0x68); // push offset "Imp2Plus.dll"
    c.extend((CAVE + CAVE_CODE_LEN).to_le_bytes());
    c.extend([0xff, 0x15]); // call [LoadLibraryA]
    c.extend(LOADLIBRARYA_IAT.to_le_bytes());
    c.extend(&SITE_ORIG[..15]); // cmp / jne / push / mov, as at the site
    c.push(0xe8); // call 0x406cdf
    c.extend(rel32(CAVE + 31, SITE_CALL_TARGET));
    c.push(0xe9); // jmp to the instruction after the site
    c.extend(rel32(CAVE + 36, SITE + 20));
    debug_assert_eq!(c.len(), CAVE_CODE_LEN as usize);
    c.extend(DLL_NAME_Z);
    c
}

fn file_offset(va: u32) -> usize {
    (va - TEXT_VA + TEXT_RAW) as usize
}

/// The rel32 operand of a jump or call whose next instruction is at `next`.
fn rel32(next: u32, target: u32) -> [u8; 4] {
    target.wrapping_sub(next).to_le_bytes()
}

fn pe_timestamp(data: &[u8]) -> Option<u32> {
    let pe = read_u32(data, 0x3c)? as usize;
    if data.get(pe..pe + 4)? != b"PE\0\0" {
        return None;
    }
    read_u32(data, pe + 8)
}

fn read_u32(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

/// CRC-32 (IEEE), as zip and zlib compute it.
fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (entry, i) in table.iter_mut().zip(0u32..) {
        let mut c = i;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
        }
        *entry = c;
    }
    !data.iter().fold(!0u32, |c, &b| table[((c ^ u32::from(b)) & 0xff) as usize] ^ (c >> 8))
}

fn find_game_exe(game: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(path) = game {
        if path.is_file() {
            return Ok(path.to_path_buf());
        }
        if path.is_dir() {
            return find_in_dir(path, EXE_NAME)
                .ok_or_else(|| format!("{EXE_NAME} is not in {}", path.display()));
        }
        return Err(format!("{} does not exist", path.display()));
    }
    let own_dir = env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf));
    let current_dir = env::current_dir().ok();
    [own_dir, current_dir]
        .iter()
        .flatten()
        .find_map(|dir| find_in_dir(dir, EXE_NAME))
        .ok_or_else(|| {
            format!(
                "{EXE_NAME} was not found in this program's folder or the current folder.\n\
                 Put this program in the game folder, or give the game folder on the command line (see --help)."
            )
        })
}

/// Finds a file by name, ignoring case, as Windows and Wine do.
fn find_in_dir(dir: &Path, name: &str) -> Option<PathBuf> {
    let exact = dir.join(name);
    if exact.is_file() {
        return Some(exact);
    }
    fs::read_dir(dir).ok()?.flatten().map(|entry| entry.path()).find(|path| {
        path.is_file()
            && path.file_name().and_then(OsStr::to_str).is_some_and(|n| n.eq_ignore_ascii_case(name))
    })
}

fn backup_path(exe: &Path) -> PathBuf {
    let name = format!("{}{BACKUP_SUFFIX}", file_name(exe));
    find_in_dir(parent_dir(exe), &name).unwrap_or_else(|| exe.with_file_name(name))
}

fn parent_dir(path: &Path) -> &Path {
    match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|e| io_error("read", path, &e))
}

/// Writes a file through a temporary file and a rename, so it is never left half written.
fn write_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut tmp_name = path.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(".imp2plus-tmp");
    let tmp = path.with_file_name(tmp_name);
    let result = File::create(&tmp)
        .and_then(|mut f| f.write_all(bytes).and_then(|()| f.sync_all()))
        .and_then(|()| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn io_error(action: &str, path: &Path, e: &io::Error) -> String {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    let denied = e.kind() == io::ErrorKind::PermissionDenied
        || (cfg!(windows) && e.raw_os_error() == Some(ERROR_SHARING_VIOLATION));
    let hint = match (denied, cfg!(windows)) {
        (false, _) => "",
        (true, true) => "\nClose the game if it is running, or run this program as administrator.",
        (true, false) => "\nCheck that you have permission to write to the game folder.",
    };
    format!("could not {action} {}: {e}{hint}", path.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_matches_the_standard_check_value() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }

    #[test]
    fn cave_code_matches_the_original_check() {
        let cave = cave_patch();
        assert_eq!(cave.len(), CAVE_LEN);
        assert_eq!(&cave[11..26], &SITE_ORIG[..15]);
        assert_eq!(&cave[CAVE_CODE_LEN as usize..], DLL_NAME_Z);
        // The original call, re-targeted from the cave, still reaches 0x406cdf.
        let site_rel = i32::from_le_bytes(SITE_ORIG[16..20].try_into().unwrap());
        assert_eq!((SITE + 20).wrapping_add_signed(site_rel), SITE_CALL_TARGET);
    }

    #[test]
    fn patch_refuses_a_result_that_is_not_the_known_file() {
        // Right size and original site bytes, but otherwise zeros: the result can't match the
        // known patched exe, so patch() must refuse it.
        let mut data = vec![0u8; EXE_SIZE];
        let at = file_offset(SITE);
        data[at..at + 20].copy_from_slice(&SITE_ORIG);
        assert!(patch(&data, ExeState::Patched).is_err());
    }
}
