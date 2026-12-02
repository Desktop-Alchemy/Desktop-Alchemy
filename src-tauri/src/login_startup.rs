use std::ffi::OsStr;

const ARGUMENT: &str = "--login-startup";

pub fn requested(args: impl IntoIterator<Item = impl AsRef<OsStr>>) -> bool {
    let mut args = args.into_iter().skip(1);
    args.next().is_some_and(|arg| arg.as_ref() == ARGUMENT) && args.next().is_none()
}

pub fn status() -> anyhow::Result<Option<bool>> {
    #[cfg(windows)]
    if !cfg!(debug_assertions) {
        return registry::status().map(Some);
    }
    Ok(None)
}

pub fn set_enabled(enabled: bool) -> anyhow::Result<bool> {
    #[cfg(windows)]
    if !cfg!(debug_assertions) {
        registry::set_enabled(enabled)?;
        return Ok(enabled);
    }
    let _ = enabled;
    anyhow::bail!("Login startup is unavailable in this build")
}

#[cfg(windows)]
mod registry {
    use super::ARGUMENT;
    use anyhow::Result;
    use std::{io, os::windows::ffi::OsStrExt, path::Path, ptr};
    use windows_sys::{
        core::w,
        Win32::{
            Foundation::{
                ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS, ERROR_UNSUPPORTED_TYPE,
                WIN32_ERROR,
            },
            Globalization::{CompareStringOrdinal, CSTR_EQUAL},
            System::Registry::{
                RegCloseKey, RegCreateKeyExW, RegDeleteKeyValueW, RegGetValueW, RegSetValueExW,
                HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_SZ,
            },
        },
    };

    // The NSIS uninstall hook uses the same name and command line.
    const RUN_KEY: windows_sys::core::PCWSTR =
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    const VALUE_NAME: windows_sys::core::PCWSTR = w!("Desktop Alchemy");
    const MAX_COMMAND_LENGTH: usize = 260;

    pub(super) fn status() -> Result<bool> {
        let command = command_for(&std::env::current_exe()?);
        matches_registration(RUN_KEY, &command)
    }

    pub(super) fn set_enabled(enabled: bool) -> Result<()> {
        if enabled {
            let command = command_for(&std::env::current_exe()?);
            write_registration(RUN_KEY, &command)
        } else {
            remove_registration(RUN_KEY)
        }
    }

    fn command_for(executable: &Path) -> Vec<u16> {
        "\"".encode_utf16()
            .chain(executable.as_os_str().encode_wide())
            .chain("\" ".encode_utf16())
            .chain(ARGUMENT.encode_utf16())
            .chain([0])
            .collect()
    }

    fn matches_registration(key: windows_sys::core::PCWSTR, command: &[u16]) -> Result<bool> {
        let mut buffer = [0u16; MAX_COMMAND_LENGTH + 1];
        let mut bytes = size_of_val(&buffer) as u32;
        let result = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key,
                VALUE_NAME,
                RRF_RT_REG_SZ,
                ptr::null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        match result {
            ERROR_SUCCESS if bytes as usize == size_of_val(command) => {
                let length = command.len() as i32;
                Ok(unsafe {
                    CompareStringOrdinal(buffer.as_ptr(), length, command.as_ptr(), length, 1)
                } == CSTR_EQUAL)
            }
            ERROR_SUCCESS | ERROR_FILE_NOT_FOUND | ERROR_MORE_DATA | ERROR_UNSUPPORTED_TYPE => {
                Ok(false)
            }
            error => Err(io::Error::from_raw_os_error(error as i32).into()),
        }
    }

    fn write_registration(key: windows_sys::core::PCWSTR, command: &[u16]) -> Result<()> {
        anyhow::ensure!(
            command.len() <= MAX_COMMAND_LENGTH + 1,
            "The login startup command exceeds the Windows Run key limit"
        );
        let mut handle = ptr::null_mut();
        check(unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                key,
                0,
                ptr::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                ptr::null(),
                &mut handle,
                ptr::null_mut(),
            )
        })?;
        let result = unsafe {
            let result = RegSetValueExW(
                handle,
                VALUE_NAME,
                0,
                REG_SZ,
                command.as_ptr().cast(),
                size_of_val(command) as u32,
            );
            RegCloseKey(handle);
            result
        };
        check(result)
    }

    fn remove_registration(key: windows_sys::core::PCWSTR) -> Result<()> {
        let result = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key, VALUE_NAME) };
        if result == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        check(result)
    }

    fn check(result: WIN32_ERROR) -> Result<()> {
        if result != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(result as i32).into());
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use windows_sys::Win32::System::Registry::RegDeleteKeyW;

        #[test]
        fn persists_reads_and_removes_the_startup_command() {
            let key = format!(r"Software\DesktopAlchemyTest-{}", uuid::Uuid::new_v4())
                .encode_utf16()
                .chain([0])
                .collect();
            struct Cleanup(Vec<u16>);
            impl Drop for Cleanup {
                fn drop(&mut self) {
                    unsafe {
                        RegDeleteKeyW(HKEY_CURRENT_USER, self.0.as_ptr());
                    }
                }
            }
            let key = Cleanup(key);
            let key_ptr = key.0.as_ptr();
            let command = command_for(Path::new(r"C:\Program Files\炼金术\desktop-alchemy.exe"));
            assert_eq!(
                String::from_utf16_lossy(&command[..command.len() - 1]),
                r#""C:\Program Files\炼金术\desktop-alchemy.exe" --login-startup"#
            );
            assert!(!matches_registration(key_ptr, &command).unwrap());
            write_registration(key_ptr, &command).unwrap();
            assert!(matches_registration(key_ptr, &command).unwrap());
            let moved = command_for(Path::new(r"D:\Portable\desktop-alchemy.exe"));
            assert!(!matches_registration(key_ptr, &moved).unwrap());
            remove_registration(key_ptr).unwrap();
            remove_registration(key_ptr).unwrap();
            assert!(!matches_registration(key_ptr, &command).unwrap());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_dedicated_startup_invocation_stays_in_the_tray() {
        assert!(requested(["desktop-alchemy.exe", ARGUMENT]));
        assert!(!requested(["desktop-alchemy.exe"]));
        assert!(!requested(["desktop-alchemy.exe", "my-package.m18plugin"]));
        assert!(!requested([
            "desktop-alchemy.exe",
            ARGUMENT,
            "my-package.m18plugin"
        ]));
    }
}
