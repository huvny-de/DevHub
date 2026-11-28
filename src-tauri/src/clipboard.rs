use std::time::Duration;

use zeroize::Zeroizing;

use crate::error::{AppResult, other};

/// Copy text, keep it out of Windows clipboard history / cloud sync, and clear
/// it after `clear_after_secs` if nothing else was copied in the meantime.
pub fn copy(text: &str, clear_after_secs: u32) -> AppResult<()> {
    let mut cb = arboard::Clipboard::new().map_err(|e| other(format!("clipboard: {e}")))?;
    #[cfg(windows)]
    {
        use arboard::SetExtWindows;
        cb.set()
            .exclude_from_history()
            .exclude_from_cloud()
            .text(text.to_string())
            .map_err(|e| other(format!("clipboard: {e}")))?;
    }
    #[cfg(not(windows))]
    cb.set_text(text.to_string())
        .map_err(|e| other(format!("clipboard: {e}")))?;

    let expected = Zeroizing::new(text.to_string());
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(u64::from(clear_after_secs)));
        if let Ok(mut cb) = arboard::Clipboard::new()
            && cb.get_text().ok().as_deref() == Some(expected.as_str())
        {
            let _ = cb.clear();
        }
    });
    Ok(())
}
