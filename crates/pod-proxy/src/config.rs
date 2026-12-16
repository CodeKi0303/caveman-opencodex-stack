//! Authentication-free HTTPS settings for the current login's personal Pod.
//! Only the line created by Hub on an otherwise unmanaged proxy may be removed.
use super::*;
use sha2::{Digest, Sha256};

const MARKER: &str = "# CaveCodex Hub HTTPS proxy v1 ";
pub const LIMIT: usize = 16 * 1024;

fn stamp(id: &str, previous: &str, tail: &str) -> String {
    let mut h = Sha256::new();
    for text in ["proxy-v1", id, previous, tail] {
        h.update((text.len() as u64).to_le_bytes());
        h.update(text.as_bytes());
    }
    format!("{:x}", h.finalize())
}

fn free(file: &str) -> bool {
    file.len() <= LIMIT
        && !file.contains(MARKER)
        && file.lines().map(str::trim).all(|line| {
            line.is_empty()
                || line.starts_with('#')
                || line
                    .split_once('=')
                    .is_some_and(|(k, _)| k.eq_ignore_ascii_case("NO_PROXY"))
        })
}

pub fn install(id: &str, file: &str, address: &str) -> Option<String> {
    if !free(file) || endpoint(address).ok()?.as_str() != address {
        return None;
    }
    let tail = format!("HTTPS_PROXY={address}\n");
    let digest = stamp(id, file, &tail);
    let result = format!("{file}\n{MARKER}{digest}\n{tail}");
    (result.len() <= LIMIT).then_some(result)
}

fn managed<'a>(id: &str, file: &'a str) -> Option<(&'a str, &'a str)> {
    let (old, entry) = file.rsplit_once(MARKER)?;
    let old = old.strip_suffix('\n')?;
    let (_, tail) = entry.split_once('\n')?;
    let address = tail.strip_prefix("HTTPS_PROXY=")?.strip_suffix('\n')?;
    if install(id, old, address)?.as_str() != file {
        return None;
    }
    Some((old, address))
}

pub fn previous<'a>(id: &str, file: &'a str) -> Option<&'a str> {
    managed(id, file).map(|(old, _)| old)
}

pub fn inspect(id: &str, file: &str, hint: &str) -> Plan {
    let (mode, address) = if let Some((_, v)) = managed(id, file) {
        (Mode::Managed, Some(v.to_owned()))
    } else if file.contains(MARKER) {
        (Mode::Conflict, None)
    } else if !free(file) {
        (Mode::Custom, None)
    } else if hint.is_empty() {
        (Mode::None, None)
    } else {
        match endpoint(hint) {
            Ok(v) => (Mode::Available, Some(v)),
            Err(Invalid::Credentials) => (Mode::Protected, None),
            Err(Invalid::Local) => (Mode::Local, None),
            Err(_) => (Mode::Unsupported, None),
        }
    };
    let mut review = [0u8; 32];
    if !matches!(mode, Mode::Custom | Mode::Conflict) {
        let seed = format!("{mode:?}:{}", address.as_deref().unwrap_or_default());
        review = Sha256::digest(stamp(id, file, &seed)).into();
    }
    Plan {
        mode,
        address,
        review,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_no_proxy_comments_and_exact_prior_bytes() {
        for file in [
            "",
            "# prior",
            "# new\nNO_PROXY=example.local\n",
            "no_proxy=local\r\n",
        ] {
            let first = inspect("a", file, "http://work:8080/");
            assert_eq!(first.mode, Mode::Available);
            let new = install("a", file, first.address.as_deref().unwrap()).unwrap();
            let after = inspect("a", &new, "http://other:8080");
            assert_eq!(after.mode, Mode::Managed);
            assert!(after.can_undo());
            assert_eq!(previous("a", &new), Some(file));
            assert_eq!(previous("b", &new), None);
            assert_eq!(previous("a", &format!("{new}# edit")), None);
            assert_eq!(previous("a", &new.replace("work:", "other:")), None);
            assert_ne!(first.review, inspect("b", file, "http://work:8080").review);
            assert_ne!(first.review, inspect("a", file, "http://work:8081").review);
            assert_ne!(first.review, after.review);
        }
    }
    #[test]
    fn refuses_manual_settings_and_keeps_secrets_out_of_plan() {
        for old in [
            "HTTPS_PROXY=http://office",
            "http_proxy=http://x",
            "other=unknown",
        ] {
            assert!(!inspect("a", old, "").can_set());
            assert!(install("a", old, "http://new").is_none());
        }
        let plan = inspect("a", "", "http://user:private@proxy.example");
        assert_eq!(plan.mode, Mode::Protected);
        assert!(plan.address.is_none());
        assert!(install("a", "", "http://user:private@proxy.example").is_none());
        assert!(install("a", &"#".repeat(LIMIT), "http://proxy").is_none());
    }
}
