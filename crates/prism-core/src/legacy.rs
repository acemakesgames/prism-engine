//! The variables' old names. Prism Launcher starts other engines too and sets
//! the names those know.

/// Gives each variable that has only its old name (`LARP_X`) its name here
/// (`PRISM_X`). Called first in `main`, before any other thread runs.
pub fn take_old_names() {
    for (name, value) in std::env::vars_os() {
        let Some(rest) = name.to_str().and_then(|n| n.strip_prefix("LARP_")) else { continue };
        let name = format!("PRISM_{rest}");
        if std::env::var_os(&name).is_none() {
            // SAFETY: no other thread runs yet.
            unsafe { std::env::set_var(name, value) };
        }
    }
}
