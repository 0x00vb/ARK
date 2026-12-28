//! The country the person's computer is set to, for how numbers are written and read.

/// Two capital letters (`AR`), as the person set it in macOS or Windows. `None` elsewhere: a
/// server's language says nothing about who looks at it.
pub fn country() -> Option<String> {
    let code = system()?;
    (code.len() == 2 && code.bytes().all(|b| b.is_ascii_uppercase())).then_some(code)
}

#[cfg(target_os = "macos")]
fn system() -> Option<String> {
    use core_foundation::base::{CFType, TCFType};
    use core_foundation::string::CFString;
    use core_foundation_sys::locale::{
        kCFLocaleCountryCode, CFLocaleCopyCurrent, CFLocaleGetValue,
    };
    // SAFETY: the copied locale is owned and outlives the borrowed value, which is retained
    // before it is read. Either may be null.
    unsafe {
        let locale = CFLocaleCopyCurrent();
        if locale.is_null() {
            return None;
        }
        let _locale = CFType::wrap_under_create_rule(locale.cast());
        let code = CFLocaleGetValue(locale, kCFLocaleCountryCode);
        if code.is_null() {
            return None;
        }
        CFType::wrap_under_get_rule(code)
            .downcast::<CFString>()
            .map(|code| code.to_string())
    }
}

#[cfg(windows)]
fn system() -> Option<String> {
    use windows_sys::Win32::Globalization::GetUserDefaultGeoName;
    let mut name = [0u16; 8];
    // SAFETY: the buffer is ours and its length is given.
    let length = unsafe { GetUserDefaultGeoName(name.as_mut_ptr(), name.len() as i32) };
    let length = usize::try_from(length).ok()?.checked_sub(1)?;
    String::from_utf16(name.get(..length)?).ok()
}

#[cfg(not(any(target_os = "macos", windows)))]
fn system() -> Option<String> {
    None
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    #[test]
    fn it_is_the_country_of_the_system_settings() {
        let said = std::process::Command::new("defaults")
            .args(["read", "-g", "AppleLocale"])
            .output()
            .unwrap();
        let said = String::from_utf8(said.stdout).unwrap();
        let said = said.trim().split('@').next().unwrap().rsplit_once('_');
        assert_eq!(super::country().as_deref(), said.map(|(_, code)| code));
    }
}
