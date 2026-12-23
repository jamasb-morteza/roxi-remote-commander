//! Every message the package answers with, each written once: the macro makes its constant and its entry in
//! [`MESSAGES`], so the list can't miss one.

/// Declares each message as a `pub const` and lists it in [`MESSAGES`] under its name.
macro_rules! messages {
    ($($(#[$doc:meta])* $constant:ident as $name:literal = $text:literal;)*) => {
        $($(#[$doc])* pub const $constant: &str = $text;)*

        /// Every message the package answers with, by a name with the package's prefix.
        ///
        /// A name is `api_tokens_` and its constant's name in lowercase, such as `api_tokens_too_many_tokens`, so it
        /// can't collide with another package's in the application's translations.
        ///
        /// They are the errors of the guard, the middleware and issuing, as English sentences. An application
        /// translates them by their text, such as by handing this list to its translations, so a new message in an
        /// update is never missed.
        pub const MESSAGES: &[(&str, &str)] = &[$(($name, $constant)),*];

        #[cfg(test)]
        const CONSTANTS: &[(&str, &str)] = &[$((stringify!($constant), $name)),*];
    };
}

messages! {
    /// The message of a `401`: the request carries no token, or one that doesn't work. Translate it by this text.
    UNAUTHENTICATED as "api_tokens_unauthenticated" = "Unauthenticated.";
    /// The message of the `400` for a token in the URL. Translate it by this text.
    TOKEN_IN_URL as "api_tokens_token_in_url" = "Send the token in the Authorization header, not in the URL.";
    /// The message of the `400` for a request with more than one `Authorization` header. Translate it by this text.
    SEVERAL_TOKENS as "api_tokens_several_tokens" = "Send one Authorization header.";
    /// The message of a `403` for a token without the ability a route needs. Translate it by this text.
    MISSING_ABILITY as "api_tokens_missing_ability" = "The token may not do this.";
    /// The error under `name` when the holder already has as many working tokens as allowed. Translate it by this
    /// text.
    TOO_MANY_TOKENS as "api_tokens_too_many_tokens" = "There are as many tokens as allowed. Revoke one first.";
    /// The error under `abilities` for one the application doesn't declare. Translate it by this text.
    UNKNOWN_ABILITY as "api_tokens_unknown_ability" = "This ability doesn't exist.";
    /// The error under `abilities` for one the holder may not give a token. Translate it by this text.
    ABILITY_NOT_GRANTABLE as "api_tokens_ability_not_grantable" = "You may not give a token this ability.";
    /// The error under `expires_in_days` when it is 0 or more than the application allows. Translate it by this text.
    LIFETIME_OUT_OF_RANGE as "api_tokens_lifetime_out_of_range" = "Choose a lifetime the application allows.";
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::{CONSTANTS, MESSAGES};

    #[test]
    fn every_name_is_the_constants_with_the_package_prefix_and_used_once() {
        for (constant, name) in CONSTANTS {
            assert_eq!(*name, format!("api_tokens_{}", constant.to_lowercase()));
        }
        let names: BTreeSet<&str> = MESSAGES.iter().map(|(name, _)| *name).collect();
        let texts: BTreeSet<&str> = MESSAGES.iter().map(|(_, text)| *text).collect();

        assert_eq!(names.len(), MESSAGES.len());
        assert_eq!(texts.len(), MESSAGES.len());
    }
}
