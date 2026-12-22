//! The server's own messages, in the player's language. Files live in `lang/` and are built in: to
//! add a language, add its file and list it in [`LANGUAGES`].

use std::collections::HashMap;
use std::sync::OnceLock;

const FALLBACK: &str = "en_US";

/// Each language's client locale and file.
const LANGUAGES: [(&str, &str); 1] = [(FALLBACK, include_str!("../lang/en_US.lang"))];

type Table = HashMap<&'static str, &'static str>;

fn parse(text: &'static str) -> Table {
    text.lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim(), value.trim()))
        .collect()
}

fn tables() -> &'static HashMap<&'static str, Table> {
    static TABLES: OnceLock<HashMap<&'static str, Table>> = OnceLock::new();
    TABLES.get_or_init(|| LANGUAGES.iter().map(|&(name, text)| (name, parse(text))).collect())
}

/// Where en_US.lang's own messages start: the keys after it are Basalt's, which the client has no
/// text for.
const OWN_SECTION: &str = "# Basalt's own messages";

/// Whether the client has its own text for a key, so a message may be sent as the key and its
/// values for the client to fill in, as BDS sends command output.
pub fn client_knows(key: &str) -> bool {
    static OWN: OnceLock<std::collections::HashSet<&'static str>> = OnceLock::new();
    let own = OWN.get_or_init(|| {
        let text = LANGUAGES[0].1;
        let start = text.find(OWN_SECTION).unwrap_or(text.len());
        parse(&text[start..]).into_keys().collect()
    });
    !own.contains(key)
}

/// The message under a key in a language, or en_US, or the key itself if nothing has it.
pub fn get<'a>(locale: &str, key: &'a str) -> &'a str {
    let found = |language: &str| tables().get(language).and_then(|table| table.get(key)).copied();
    found(locale).or_else(|| found(FALLBACK)).unwrap_or(key)
}

/// A message with its values put in. A value starting with `%` is a key, translated too, as the
/// client does.
pub fn format(locale: &str, key: &str, values: &[&str]) -> String {
    let mut message = get(locale, key).to_string();
    // Backwards, so %1 doesn't match the start of %10.
    for (index, value) in values.iter().enumerate().rev() {
        let value = match value.strip_prefix('%').map(|key| (key, get(locale, key))) {
            Some((key, found)) if found != key => found,
            _ => value,
        };
        message = message.replace(&format!("%{}", index + 1), value);
    }
    message
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_fill_in_their_values() {
        let message = format("en_US", "commands.gamemode.success.self", &["Creative"]);
        assert_eq!(message, "Set own game mode to Creative");
    }

    #[test]
    fn the_client_knows_its_own_keys_but_not_basalts() {
        assert!(client_knows("commands.gamemode.success.self"));
        assert!(!client_knows("commands.generic.lines"));
        assert!(!client_knows("commands.status.header"));
    }

    #[test]
    fn unknown_languages_and_keys_fall_back() {
        assert_eq!(get("xx_XX", "gameMode.creative"), "Creative Mode");
        assert_eq!(get("en_US", "no.such.key"), "no.such.key");
    }
}
