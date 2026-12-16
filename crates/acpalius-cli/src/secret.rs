//! `secret-key export` and `import`. Stored tokens are sealed with the key and
//! the passwords of the backups are worked out from it: without a copy, a
//! rebuilt server cannot open its own backups.
//!
//! There is no rotation: a new key would leave every backup unreadable.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

use data_encoding::BASE64;

const KEY_BYTES: usize = 32;

#[derive(Debug, thiserror::Error)]
pub enum KeyError {
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("that is not a key exported by 'secret-key export'")]
    Format,
    #[error("another key is in place; --replace keeps it as secret.key.old and installs yours")]
    Exists,
}

pub fn export(path: &Path) -> Result<String, KeyError> {
    let key = fs::read(path)?;
    if key.len() != KEY_BYTES {
        return Err(KeyError::Format);
    }
    Ok(BASE64.encode(&key))
}

pub fn import(path: &Path, text: &str, replace: bool) -> Result<(), KeyError> {
    let key = BASE64
        .decode(text.trim().as_bytes())
        .map_err(|_| KeyError::Format)?;
    if key.len() != KEY_BYTES {
        return Err(KeyError::Format);
    }
    match fs::read(path) {
        Ok(found) if found == key => return Ok(()),
        Ok(_) if !replace => return Err(KeyError::Exists),
        Ok(_) => fs::rename(path, path.with_extension("key.old"))?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    file.write_all(&key)?;
    file.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_moves_to_another_server_and_never_silently_replaces_one() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("old/secret.key");
        fs::create_dir_all(dir.path().join("old")).unwrap();
        fs::write(&old, [7u8; KEY_BYTES]).unwrap();
        let text = export(&old).unwrap();

        let new = dir.path().join("secret.key");
        import(&new, &text, false).unwrap();
        import(&new, &text, false).unwrap();
        assert_eq!(fs::read(&new).unwrap(), [7u8; KEY_BYTES]);

        let other = BASE64.encode(&[9u8; KEY_BYTES]);
        assert!(matches!(import(&new, &other, false), Err(KeyError::Exists)));
        import(&new, &other, true).unwrap();
        let kept = fs::read(dir.path().join("secret.key.old")).unwrap();
        assert_eq!(kept, [7u8; KEY_BYTES]);
        assert!(matches!(
            import(&new, "nonsense", true),
            Err(KeyError::Format)
        ));
    }
}
