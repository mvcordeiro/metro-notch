//! Self-installer: `MetroNotch-Setup.exe` (or `notch.exe --install`) copies the app to
//! %LOCALAPPDATA%\Programs\Metro Notch, adds a Start menu shortcut and an "Installed apps" entry with an uninstaller
//! (`notch.exe --uninstall`). Per-user, no admin rights. Settings in %APPDATA%\Notch are kept on uninstall.
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;

use windows::core::{w, PCWSTR};
use windows::Win32::System::Registry::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::win::{wide, NO_WINDOW};
const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\MetroNotch";

fn pt() -> bool {
    crate::win::user_locale_is_portuguese()
}

fn msg(text: &str, flags: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let (t, c) = (wide(text), wide("Metro Notch"));
    unsafe { MessageBoxW(None, PCWSTR(t.as_ptr()), PCWSTR(c.as_ptr()), flags) }
}

fn install_dir() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    if base.is_empty() {
        return None;
    }
    Some(PathBuf::from(base).join("Programs").join("Metro Notch"))
}

fn shortcut() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA")?;
    if base.is_empty() {
        return None;
    }
    Some(PathBuf::from(base).join(r"Microsoft\Windows\Start Menu\Programs\Metro Notch.lnk"))
}

fn is_safe_cmd_path(path: &std::path::Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    let s = path.to_string_lossy();
    !s.is_empty()
        && !s
            .chars()
            .any(|c| matches!(c, '"' | '&' | '|' | '%' | '<' | '>' | '^' | '\r' | '\n'))
}

fn set_reg(name: &str, kind: REG_VALUE_TYPE, data: &[u8]) {
    let (k, n) = (wide(KEY), wide(name));
    unsafe {
        let _ = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            PCWSTR(k.as_ptr()),
            PCWSTR(n.as_ptr()),
            kind.0,
            Some(data.as_ptr() as *const _),
            data.len() as u32,
        );
    }
}

fn set_str(name: &str, v: &str) {
    let w16 = wide(v);
    let bytes = unsafe { std::slice::from_raw_parts(w16.as_ptr() as *const u8, w16.len() * 2) };
    set_reg(name, REG_SZ, bytes);
}

fn kill_running() {
    let _ = Command::new("taskkill")
        .args(["/F", "/IM", "notch.exe"])
        .creation_flags(NO_WINDOW)
        .status();
    std::thread::sleep(std::time::Duration::from_millis(600));
}

/// True when this process should act as the installer instead of the app.
pub fn wants_install(args: &[String]) -> bool {
    if args.iter().any(|a| a == "--install") {
        return true;
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().to_lowercase()))
        .is_some_and(|n| n.contains("setup"))
}

pub fn install(quiet: bool) {
    let pt = pt();
    let ask = if pt {
        "Instalar o Metro Notch neste usuário? Ele aparecerá em Aplicativos instalados e no menu Iniciar."
    } else {
        "Install Metro Notch for your account? It will appear in Installed apps and the Start menu."
    };
    if !quiet && msg(ask, MB_YESNO | MB_ICONQUESTION) != IDYES {
        return;
    }
    let Ok(src) = std::env::current_exe() else {
        return;
    };
    let Some(dir) = install_dir() else { return };
    let dst = dir.join("notch.exe");
    if std::env::var_os("NOTCH_ALLOW_MULTI").is_none() {
        kill_running(); // a running copy would block the file and the single-instance guard
    }
    let ok = std::fs::create_dir_all(&dir).is_ok() && std::fs::copy(&src, &dst).is_ok();
    if !ok {
        msg(
            if pt {
                "Não foi possível copiar os arquivos."
            } else {
                "Could not copy the files."
            },
            MB_OK | MB_ICONERROR,
        );
        return;
    }
    let exe = dst.to_string_lossy().to_string();
    set_str("DisplayName", "Metro Notch");
    set_str("DisplayVersion", env!("CARGO_PKG_VERSION"));
    set_str("Publisher", "Metro Notch");
    set_str("DisplayIcon", &exe);
    set_str("InstallLocation", &dir.to_string_lossy());
    set_str("UninstallString", &format!("\"{exe}\" --uninstall"));
    set_str(
        "QuietUninstallString",
        &format!("\"{exe}\" --uninstall --quiet"),
    );
    set_reg("NoModify", REG_DWORD, &1u32.to_le_bytes());
    set_reg("NoRepair", REG_DWORD, &1u32.to_le_bytes());
    let kb = (std::fs::metadata(&dst).map(|m| m.len()).unwrap_or(0) / 1024) as u32;
    set_reg("EstimatedSize", REG_DWORD, &kb.to_le_bytes());
    if let Some(lnk) = shortcut() {
        let ps = format!(
            "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{}');$s.TargetPath='{}';$s.WorkingDirectory='{}';$s.Description='Metro Notch';$s.Save()",
            lnk.display().to_string().replace('\'', "''"),
            exe.replace('\'', "''"),
            dir.display().to_string().replace('\'', "''")
        );
        let _ = Command::new("powershell")
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
            .creation_flags(NO_WINDOW)
            .status();
    }
    let _ = Command::new(&dst).current_dir(&dir).spawn();
    if !quiet {
        msg(
            if pt {
                "Metro Notch instalado e em execução. Procure o ícone na bandeja."
            } else {
                "Metro Notch is installed and running. Look for its icon in the tray."
            },
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

pub fn uninstall(quiet: bool) {
    let pt = pt();
    if !quiet
        && msg(
            if pt {
                "Remover o Metro Notch? Suas configurações são mantidas."
            } else {
                "Remove Metro Notch? Your settings are kept."
            },
            MB_YESNO | MB_ICONQUESTION,
        ) != IDYES
    {
        return;
    }
    let me = std::process::id().to_string();
    // stop every other running copy (this process is the uninstaller and lives in the folder being removed)
    if std::env::var_os("NOTCH_ALLOW_MULTI").is_none() {
        let _ = Command::new("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &format!("Get-Process notch -ErrorAction SilentlyContinue | Where-Object {{ $_.Id -ne {me} }} | Stop-Process -Force")])
        .creation_flags(NO_WINDOW)
        .status();
    }
    let k = wide(KEY);
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()));
        let _ = windows::Win32::System::Registry::RegDeleteKeyValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Run"),
            w!("Notch"),
        );
    }
    if let Some(lnk) = shortcut() {
        let _ = std::fs::remove_file(lnk);
    }
    // delete the folder after this process has exited
    if let Some(dir) = install_dir().filter(|d| is_safe_cmd_path(d)) {
        let _ = Command::new("cmd")
            .raw_arg(format!(
                "/C ping -n 3 127.0.0.1 >nul & rmdir /s /q \"{}\"",
                dir.display()
            ))
            .creation_flags(NO_WINDOW)
            .spawn();
    }
    if !quiet {
        msg(
            if pt {
                "Metro Notch foi removido."
            } else {
                "Metro Notch was removed."
            },
            MB_OK | MB_ICONINFORMATION,
        );
    }
}
