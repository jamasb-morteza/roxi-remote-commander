//! Routes that need abilities.

use laravel::http::header::WWW_AUTHENTICATE;
use laravel::http::{Middleware, Next};
use laravel::prelude::*;

use crate::Ability;
use crate::guard::{Rejection, current_token};
use crate::messages::MISSING_ABILITY;
use crate::settings::Settings;

/// Lets a request through only when its token has the abilities a route needs; put it after the guard.
///
/// ```ignore
/// route.middleware(Authenticate::via::<ApiTokenGuard<User>>()).group(|route| {
///     route.get("/posts", posts::index).middleware(RequireAbilities::any([READ_POSTS, WRITE_POSTS]));
///     route.post("/posts", posts::store).middleware(RequireAbilities::all([WRITE_POSTS]));
/// });
/// ```
///
/// A token without them gets `403` with `WWW-Authenticate: Bearer error="insufficient_scope", scope="…"` (RFC 6750
/// §3.1), naming what the route needs. A request let in without a token, such as by `acting_as` in a test, gets
/// `401`: it has no abilities to show. An ability the application doesn't declare to the provider fails the request
/// with `500`, its name in the log and, in debug mode, on the error page, so a forgotten declaration shows at the
/// first request instead of locking the route for every token.
#[derive(Debug, Clone)]
pub struct RequireAbilities {
    abilities: Vec<Ability>,
    needs: Needs,
}

#[derive(Debug, Clone, Copy)]
enum Needs {
    All,
    Any,
}

impl RequireAbilities {
    /// The token needs every one of `abilities`.
    #[must_use]
    pub fn all(abilities: impl IntoIterator<Item = Ability>) -> Self {
        Self::new(abilities, Needs::All)
    }

    /// The token needs at least one of `abilities`.
    #[must_use]
    pub fn any(abilities: impl IntoIterator<Item = Ability>) -> Self {
        Self::new(abilities, Needs::Any)
    }

    fn new(abilities: impl IntoIterator<Item = Ability>, needs: Needs) -> Self {
        Self {
            abilities: abilities.into_iter().collect(),
            needs,
        }
    }

    /// Fails for the first ability the application doesn't declare.
    async fn declared(&self) -> laravel::Result<()> {
        let settings = laravel::resolve::<Settings>().await?;
        match self
            .abilities
            .iter()
            .find(|ability| settings.abilities.find(ability.name()).is_none())
        {
            Some(undeclared) => Err(laravel::Error::msg(format!(
                "A route needs the ability `{}`, which isn't among the abilities given to ApiTokensServiceProvider.",
                undeclared.name()
            ))),
            None => Ok(()),
        }
    }
}

impl Middleware for RequireAbilities {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        self.declared().await?;
        let Some(token) = current_token().await? else {
            return Err(Rejection::Missing.into_error());
        };
        let allowed = match self.needs {
            Needs::All => self.abilities.iter().all(|ability| token.can(*ability)),
            Needs::Any => self.abilities.iter().any(|ability| token.can(*ability)),
        };
        if !allowed {
            let names: Vec<&str> = self.abilities.iter().map(Ability::name).collect();
            let challenge = format!(r#"Bearer error="insufficient_scope", scope="{}""#, names.join(" "));
            return Err(laravel::abort_with(403, MISSING_ABILITY).with_header(WWW_AUTHENTICATE, challenge));
        }

        Ok(next.run(request).await)
    }
}
