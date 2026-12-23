//! What a token may be used for, declared in code by the application.

use serde::Serialize;

/// How a token that may do everything stores it, among the names of its abilities.
pub(crate) const EVERY_ABILITY: &str = "*";

/// Something a token may be allowed to do, such as `posts:read`, declared in code like a permission, usually as a
/// `const`. Routes and checks take the constant, so a misspelt ability doesn't compile.
///
/// ```
/// use laravel_rust_api_tokens::Ability;
///
/// pub const READ_POSTS: Ability = Ability::new("posts:read", "Read posts").preselected();
/// ```
///
/// A name is 1 to 64 lowercase letters, digits and `:`, `.`, `_` or `-`; one that isn't stops the build:
///
/// ```compile_fail
/// use laravel_rust_api_tokens::Ability;
///
/// pub const READ_POSTS: Ability = Ability::new("Posts read", "Read posts");
/// ```
///
/// Two abilities are the same when their names are, whatever their labels say: the name is what a token stores.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Ability {
    pub(crate) name: &'static str,
    pub(crate) label: &'static str,
    pub(crate) preselected: bool,
}

impl PartialEq for Ability {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}

impl Eq for Ability {}

impl std::hash::Hash for Ability {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.name.hash(state);
    }
}

/// The longest name of an ability.
const LONGEST_NAME: usize = 64;

impl Ability {
    /// Declare an ability: `name` is the stable key stored with each token, `label` what people read on the token
    /// page, or the key of its translation. The token page leaves it unticked: a new token gets what its holder
    /// chooses, nothing more.
    ///
    /// # Panics
    ///
    /// When `name` isn't 1 to 64 lowercase letters, digits and `:`, `.`, `_` or `-`; in a `const`, that stops the
    /// build.
    #[must_use]
    pub const fn new(name: &'static str, label: &'static str) -> Self {
        assert!(
            is_name(name),
            "An ability's name is 1 to 64 lowercase letters, digits and `:`, `.`, `_` or `-`."
        );

        Self {
            name,
            label,
            preselected: false,
        }
    }

    /// The token page ticks it for a new token, such as reading, which almost every token needs.
    #[must_use]
    pub const fn preselected(self) -> Self {
        Self {
            preselected: true,
            ..self
        }
    }

    /// The stable key stored with each token, such as `posts:read`.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// What people read on the token page, such as "Read posts", or the key of its translation.
    #[must_use]
    pub const fn label(&self) -> &'static str {
        self.label
    }

    /// Whether the token page ticks it for a new token.
    #[must_use]
    pub const fn is_preselected(&self) -> bool {
        self.preselected
    }
}

/// Whether `name` may name an ability.
const fn is_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > LONGEST_NAME {
        return false;
    }
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if !(byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b':' | b'.' | b'_' | b'-')) {
            return false;
        }
        index += 1;
    }

    true
}

/// Every ability the application declares, in the order the token page shows them.
#[derive(Debug, Clone, Default)]
pub struct Abilities {
    abilities: Vec<Ability>,
}

impl Abilities {
    /// The abilities, in this order. Two with the same name stop the application when it boots.
    #[must_use]
    pub fn new(abilities: impl IntoIterator<Item = Ability>) -> Self {
        Self {
            abilities: abilities.into_iter().collect(),
        }
    }

    /// Every ability, in this order.
    pub fn iter(&self) -> impl Iterator<Item = &Ability> {
        self.abilities.iter()
    }

    /// How many abilities the application declares.
    pub(crate) fn len(&self) -> usize {
        self.abilities.len()
    }

    /// The ability stored under `name`, if the application declares it.
    pub(crate) fn find(&self, name: &str) -> Option<&Ability> {
        self.abilities.iter().find(|ability| ability.name == name)
    }

    /// The first name declared twice, if any.
    pub(crate) fn duplicate(&self) -> Option<&'static str> {
        self.abilities
            .iter()
            .enumerate()
            .find(|(index, ability)| self.abilities[..*index].iter().any(|earlier| earlier == *ability))
            .map(|(_, ability)| ability.name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_short_lowercase_and_plain() {
        for name in ["posts:read", "admin", "users.write", "a_b-c", "x1"] {
            assert!(is_name(name), "{name}");
        }
        for name in ["", "*", "Posts:read", "posts read", "posts/read", "ä", &"a".repeat(65)] {
            assert!(!is_name(name), "{name:?}");
        }
    }

    #[test]
    fn abilities_are_the_same_when_their_names_are() {
        use std::collections::HashSet;

        let read = Ability::new("posts:read", "Read posts");
        let relabelled = Ability::new("posts:read", "Read the posts").preselected();
        let write = Ability::new("posts:write", "Write posts");

        assert_eq!(read, relabelled);
        assert_ne!(read, write);
        assert_eq!(HashSet::from([read, relabelled, write]).len(), 2);
    }

    #[test]
    fn a_name_declared_twice_is_found() {
        let read = Ability::new("posts:read", "Read posts");
        let again = Ability::new("posts:read", "Read the posts");
        let write = Ability::new("posts:write", "Write posts");

        assert_eq!(Abilities::new([read, write]).duplicate(), None);
        assert_eq!(Abilities::new([read, write, again]).duplicate(), Some("posts:read"));
    }
}
