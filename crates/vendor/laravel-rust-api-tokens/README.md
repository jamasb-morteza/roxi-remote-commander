# Laravel Rust API Tokens

Programs and devices sign in with a token instead of a password. Each token acts as its holder within its abilities, always expires, and can be revoked at any time.

Personal API tokens for [Laravel for Rust](https://laravel.com/rust/docs) applications, in the spirit of [Laravel Sanctum](https://laravel.com/docs/sanctum)'s API tokens.

This is a community package. It is not made, maintained or endorsed by Laravel. Deutsch: [README.de.md](https://github.com/bastianhenneberg/laravel-rust-api-tokens/blob/main/README.de.md).

**Early release.** This package is young, and its API may still change before 1.0. Versions follow semver: a change that breaks your code comes with a new minor version (0.x) and a note in CHANGELOG.md. It is already in use in a real application. Report vulnerabilities privately as described in [SECURITY.md](https://github.com/bastianhenneberg/laravel-rust-api-tokens/blob/main/SECURITY.md).

```rust,ignore
use laravel_rust_api_tokens::{Ability, ApiTokenGuard, HasApiTokens, RequireAbilities};

pub const READ_POSTS: Ability = Ability::new("posts:read", "Read posts");

let issued = user.create_token("iPhone").abilities([READ_POSTS]).await?;
issued.plain_text_token.expose(); // lrt_42_…, shown once

routing.api(|route| {
    route.middleware(Authenticate::via::<ApiTokenGuard<User>>()).group(|route| {
        route.get("/posts", posts::index).middleware(RequireAbilities::all([READ_POSTS]));
    });
});
```

- **Every token expires.** 90 days unless the holder picks another lifetime, at most 365. There are no tokens that never expire.
- **Recognisable when leaked.** Tokens look like `lrt_42_<secret><checksum>`: a prefix of your choice, so secret scanners know whose token they found, and a CRC32 checksum, so they tell a real token from look-alikes without asking you.
- **Nothing to steal at rest, nothing to leak by accident.** Only a SHA-256 hash of the secret is stored, compared in constant time. The whole token, once issued, is a `PlainTextToken`: no `Display`, no `Serialize`, and `[redacted]` in debug output, so it shows only where your code calls `expose()`.
- **As RFC 6750 asks.** The token comes in `Authorization: Bearer`, never in the URL. A rejected request gets `WWW-Authenticate` with the reason, and every rejected token looks the same from outside.
- **Never more than its holder.** Every request asks again whether the holder may still give the token's abilities: take a right away from a user, and their tokens lose it with the next request.
- **Guessing stops.** After 30 failed tokens a minute from one address, that address waits and nothing more is looked up, also when the guesses arrive at once. Issuing a token asks for the password, 6 attempts a minute.
- **Pages with your application's look.** With the `ui` feature, an Inertia page where users issue and revoke their own tokens.

## Requirements

- Rust 1.99 or newer
- `laravel-rust` 0.2 with a database driver, and the `features` table (`laravel::feature::table!()`), where the package's switch is kept. PostgreSQL, MySQL 8.4, MariaDB 11.8 and SQLite are tested.

| Feature | Default | What it does |
| --- | --- | --- |
| `ui` | no | The page where users look after their tokens, rendered with Inertia, and `laravel api-tokens:ui`. Without it the same routes answer JSON. |

## 1. Install

```sh
cargo add laravel-rust-api-tokens               # the core and JSON routes
cargo add laravel-rust-api-tokens --features ui  # with the page
```

With `ui`, run `laravel api-tokens:ui` afterwards: it writes the page into `resources/js` (see [The page](#the-page)).

The page is built from your application's [shadcn/ui](https://ui.shadcn.com) components `badge`, `button`, `checkbox`, `dialog`, `field`, `input`, `label` and `radio-group`. While one is missing, the command writes nothing and names the ones to add. An application from `laravel new --rust` has no shadcn/ui yet; `init` sets it up first:

```sh
npx shadcn@latest init
npx shadcn@latest add badge button checkbox dialog field input label radio-group
```

## 2. Register the provider

Declare the abilities a token may get, and choose your prefix:

```rust,ignore
use laravel_rust_api_tokens::{Abilities, Ability, ApiTokensServiceProvider};

pub const READ_POSTS: Ability = Ability::new("posts:read", "Read posts").preselected();
pub const WRITE_POSTS: Ability = Ability::new("posts:write", "Write posts");

Application::configure()
    .with_providers(|providers| {
        providers.add(
            ApiTokensServiceProvider::new::<User>()
                .prefix("blog")
                .abilities(Abilities::new([READ_POSTS, WRITE_POSTS])),
        );
    })
```

| Option | Default | What it does |
| --- | --- | --- |
| `prefix(..)` | `lrt` | How every token begins: 1 to 16 lowercase letters and digits. Changing it later ends no token. |
| `abilities(..)` | none | The abilities a token may get, each name once. A label is the text or a key of your translations. |
| `lifetime_in_days(..)` | 90 | How long a token works unless its holder picks another lifetime. |
| `max_lifetime_in_days(..)` | 365 | How long a token may work at most. |
| `max_tokens_per_holder(..)` | 20 | How many working tokens a holder may have at once, also when several are issued at the same moment. |
| `max_lookups_at_once(..)` | 100 | How many tokens from one address are looked up at once; more at the same moment get 429, working ones too. |
| `accept_tokens_without_checksum()` | off | Only for moving over from tokens of your own, see [Moving over](#moving-over). |

A choice that makes no sense, such as a lifetime beyond the longest, stops the application when it boots.

## 3. Migrate

```sh
laravel migrate
```

This creates `api_tokens`. The package's routes ask their [switch](#6-switch-it-on) on every request, which the framework keeps in the `features` table; an application without it answers them with 500. If yours has none yet, add its migration before migrating:

```rust,ignore
// database/migrations/2026_01_01_000000_create_features_table.rs
laravel::feature::table!();
```

## 4. Connect users

Implement `HasApiTokens` for your user model:

```rust,ignore
use laravel_rust_api_tokens::{Ability, HasApiTokens, USER};

impl HasApiTokens for User {
    type Key = u64;

    async fn find_token_holder(kind: &str, id: u64) -> laravel::Result<Option<Self>> {
        if kind != USER {
            return Ok(None);
        }
        User::query().find(id).await
    }

    fn token_holder_id(&self) -> u64 {
        self.id
    }

    async fn may_use_tokens(&self) -> laravel::Result<bool> {
        Ok(self.is_active)
    }

    async fn may_grant(&self, ability: &Ability) -> laravel::Result<bool> {
        self.has_permission(ability.name()).await
    }
}
```

`Key` is the type of the user's id: `u64` in an application from `laravel new --rust`, `i64` where your models use it. Tokens keep it as a signed 64-bit `holder_id`, so an id beyond `i64::MAX` can't hold a token.

Two answers are always yours, and a `User` without them doesn't compile: `may_use_tokens`, asked on every request, so a deactivated account's tokens stop at once; and `may_grant`, whether the user may give a token an ability, such as when they hold the permission it stands for. It is asked when a token is issued and again on every request the token makes, once for each of its abilities: a token keeps only the abilities its holder may still give, so taking a permission away takes it from the user's tokens at once. Keep it cheap, such as a lookup the request has already made; don't cache it across requests, or a right taken away lives on until the cache forgets it. When the answers come from one place, such as the user's permissions, answer them together in `grantable`, which gets the abilities in question at once and otherwise asks `may_grant` for each. A token always acts as its holder, with the holder's own rights.

Another kind of holder, such as a service account, returns a `holder_kind` of its own; its routes take its tokens through `ApiTokenGuard<ServiceAccount>`.

## 5. What only your application knows

Which routes take tokens, and when tokens end. Put the guard in front of your API, and the package's routes under the prefix of your settings. They bring `Authenticate` with them, so a guest is sent to your login page:

```rust,ignore
use laravel::auth::Authenticate;
use laravel_rust_api_tokens::{ApiTokenGuard, RequireAbilities};

routing.api(|route| {
    route.middleware(Authenticate::via::<ApiTokenGuard<User>>()).group(|route| {
        route.get("/posts", posts::index).middleware(RequireAbilities::any([READ_POSTS, WRITE_POSTS]));
        route.post("/posts", posts::store).middleware(RequireAbilities::all([WRITE_POSTS]));
    });
});

routing.web(|route| {
    route.prefix("/settings").group(laravel_rust_api_tokens::routes);
});
```

A new password should end every token. The package doesn't know your password change, so listen for it in `src/app.rs`:

```rust,ignore
use laravel::event::Event;
use laravel::model::Updated;
use laravel_rust_api_tokens::HasApiTokens;

.with_events(|events, _| {
    events.listen(async |event: Event<Updated<User>>| {
        if event.changes.has(User::password) {
            event.model.revoke_tokens().await?;
        }
        Ok::<_, laravel::Error>(())
    });
})
```

This catches `Auth::update_password` and every other save of the password. Tokens keep their holder's kind and key, not a foreign key, so where a holder is deleted, call `user.forget_token_holder()` in the same transaction: it revokes the tokens and dispatches `TokenHolderDeleted`, so packages built on them, such as OAuth, remove what they keep for the holder. The package deletes tokens 24 hours after they expired, every day at 03:17 UTC with `api-tokens:prune-expired`, which it schedules itself on one runner; set `.keep_expired_for(3.days())` and `.prune_daily_at("02:30")` on the provider for others. `api-tokens:list` and `api-tokens:revoke-all` know only holders that exist; revoke a deleted holder's token sooner with `api-tokens:revoke <id>`.

For many holders at once there are two functions, each with one query however many holders and kinds. Each holder's kind comes from its `holder_kind()`, never from a string, so the tokens of another kind with the same key stay untouched:

- `revoke_tokens_of(&holders)` revokes all their tokens and returns how many, such as for the accounts a clean-up deletes. Load them before you delete them, or have the `DELETE … RETURNING *` hand them back.
- `token_use_of(&holders)` tells, for each holder in their order, how many tokens it has (`count`, expired ones too) and when one was last used (`last_used_at`), such as for a page of service accounts.

Each holder is one value the query binds, and databases limit how many a query may bind (65 535 on PostgreSQL). Give tens of thousands of holders in parts; more at once fail with the database's error and change nothing.

```rust
use laravel_rust_api_tokens::token_use_of;

let used = token_use_of(&accounts).await?;
for (account, used) in accounts.iter().zip(used) {
    // used.count, used.last_used_at
}
```

Whether a token may do everything, also what the application declares later, is `token.has_every_ability()`. Ask it rather than looking for `*` among `abilities` yourself.

## 6. Switch it on

API tokens work while the feature flag `api_tokens` is on, which it is by default. Switch it off, and they are gone: the routes answer 404, `menu()` lists nothing, and no token signs anyone in. The check still runs and turns every token away with `401`, also those of MCP clients and agents signed in through OAuth; it never lets a request through unchecked. The tokens stay, and work again once it is back on:

```rust,ignore
laravel::feature::deactivate(laravel_rust_api_tokens::management).await?;
```

`laravel_rust_api_tokens::menu().await?` lists the package's page for your menu, with its label key, link and flag, and nothing while the package is off.

## The page

With the `ui` feature the page comes with the crate. Run `laravel api-tokens:ui` after installing and after every update: it writes it to `resources/js/pages/vendor/api-tokens` and `resources/js/vendor/api-tokens`, replacing what an earlier version wrote, and Vite builds it with your own pages. Check the files in.

The command replaces and removes only files that start with its line `// Generated by laravel-rust-api-tokens …`. A file of your own where the page goes, or a symbolic link on the way, stops it before it writes anything, with a message naming the path.

So that no update goes unnoticed, add a test:

```rust,ignore
#[test]
fn the_pages_of_the_packages_are_current() {
    laravel_rust_api_tokens::assert_ui_current("resources/js");
}
```

The page imports shadcn/ui's components from `@/components/ui` and brings its own page header and form sections. Its list is drawn by your application's table: render the page inside `ApiTokensUi` and hand it your table.

```tsx
import { ApiTokensUi } from '@/vendor/api-tokens/ui';

<ApiTokensUi DataTable={DataTable}>{page}</ApiTokensUi>
```

`DataTable` takes `ApiTokensTableProps` from the same file. The page also needs `react` 19 and `@inertiajs/react` 3.

A new token is shown once, from `flash.api_token` (`name`, `plain_text_token`), until the user says they have it. After a change the package flashes a toast, `flash.toast`, whose `message` is a key of its wording, such as `api-tokens.created`; the wording of the toasts alone is in `@/vendor/api-tokens/toasts`, small enough to load with every page.

## Using tokens

```rust,ignore
use laravel_rust_api_tokens::CurrentToken;

pub async fn index(user: Authenticated<User>, token: CurrentToken) -> laravel::Result<Json<Vec<Post>>> {
    if token.can(WRITE_POSTS) { /* ... */ }
    // ...
}

pub async fn logout(token: CurrentToken) -> laravel::Result<NoContent> {
    token.revoke().await?;

    Ok(NoContent)
}
```

`CurrentToken` is the token the request came with; `current_token()` asks for it anywhere in the request. Its id is in the request's context as `api_token_id`, so it reaches your logs and those of the jobs the request dispatches. The token itself stays with the request: in a queued job `current_token()` is `None`, and nothing written into the context lets a request in.

| The request | The answer |
| --- | --- |
| No token | 401, `WWW-Authenticate: Bearer` |
| A token that is misshapen, unknown, wrong, expired, revoked, or whose holder is gone or may not use tokens | 401, `WWW-Authenticate: Bearer error="invalid_token"` |
| A token in the URL (`?access_token=`), or more than one `Authorization` header | 400, `WWW-Authenticate: Bearer error="invalid_request"` |
| A token without an ability the route needs | 403, `WWW-Authenticate: Bearer error="insufficient_scope", scope="…"` |
| More than 30 failed tokens a minute from one address, or more tokens at once than `max_lookups_at_once` | 429, `Retry-After` |

The limit of 30 failed tokens a minute counts per address, as `request.ip()` gives it: over it, every token gets `429` with `Retry-After` without being looked up, working ones too, and the limit gives one attempt back every two seconds. Every failed token counts, also one looked up past the limit because it arrived at the same moment as others: after a burst, an address stays locked as long as its failures call for, about two seconds for each one over the limit. A token whose shape or checksum is wrong fails without being looked up and doesn't count, so a client sending a broken token locks nobody out. Besides, at most 100 tokens from one address are looked up at once: more at the same moment get `429` as well, working ones included. A working token gives its place back when its lookup ends, also when its client goes away during it; only one that goes away in the very moment its place is being taken leaves that place to come back over the minute, as a failed one does. So clients that send in parallel from one address, such as agents behind a NAT, get in up to that number. A failed one keeps its place, and the places come back over the minute, so guesses sent at once stop after about 100 lookups. Behind a load balancer or another proxy, tell the framework which proxies to trust, or every client shares the proxy's address and 30 failed tokens from anyone lock out everyone:

```rust,ignore
.with_middleware(|middleware, _| {
    middleware.trust_proxies(["10.0.0.0/8"]); // your proxies' networks
})
```

Abilities are constants, so routes, checks and code that issues tokens name them by type: a misspelt ability doesn't compile, and `Ability::new` refuses a name that isn't 1 to 64 lowercase letters, digits and `:`, `.`, `_` or `-` while building. What arrives as text, from the form, a JSON client or the console, goes through `abilities_named` and must be declared. A route needing an ability the provider isn't given fails with 500, naming the ability in the log (and, in debug mode, on the error page) instead of locking the route for every token. A token gets the abilities its holder gives it, or every ability with `every_ability()` (stored as `*`), which only a holder who may give every declared ability may give. A request's token has only the abilities its holder may still give: `token.can`, `RequireAbilities`, `CurrentToken` and `current_token()` see those, while `tokens()` and the page show what was given. A token with every ability keeps `*` while its holder may give every declared ability, and stands for those they still may otherwise. Its use is noted in `last_used_at` at most once a minute, so reading a token costs one query for the token, one for its holder, taking a place in the failed-attempts limit in the cache and giving it back, and what `grantable` asks for its abilities.

### Tokens for one resource

An authorization server, such as [laravel-rust-oauth](https://github.com/bastianhenneberg/laravel-rust-oauth), issues tokens that work for one resource only, such as an MCP endpoint (RFC 8707), and for an hour:

```rust,ignore
let issued = user.create_token("Claude Code").abilities([READ_POSTS])
    .for_resource("https://example.com/mcp")
    .expires_in_minutes(60)
    .await?;

// in the route that is that resource
match laravel_rust_api_tokens::authenticate_for::<User>(&request, "https://example.com/mcp").await? {
    Ok(authentication) => { /* authentication.holder, authentication.token */ }
    Err(rejection) => return Err(rejection.into_error()), // 401 or 400 with WWW-Authenticate
}
```

Only `authenticate_for` with the same resource lets such a token in; the guard and `authenticate` refuse it, so it opens no other route. It doesn't count toward `max_tokens_per_holder`: its issuer keeps limits of its own. A token without a resource, every token issued before 0.3 included, works as it always did, on every route its abilities allow. `resource` on `ApiToken`, `TokenIssued` and `RevokedToken` tells the two apart.

## Moving over

An application that issued tokens of its own, `<prefix>_<id>_<secret>` with a SHA-256 hash of the secret, moves them into `api_tokens` with `issued_without_checksum` set to true, and switches on `accept_tokens_without_checksum()`: their tokens keep working, and new ones get the checksum. Only the marked rows may come without a checksum; a token the package issued, cut short of its checksum, is refused and counts as a failed token. This is a help for moving over, not a second format: a new application leaves it off. Every moved token needs an expiry; give tokens that had none one, such as a year from the move, and tell their holders.

## Events

Issuing a token dispatches `laravel_rust_api_tokens::events::TokenIssued` with its holder, key, name, abilities and
expiry, and revoking dispatches `TokensRevoked` with the holder and the key and name of each token, one for each holder
that had any: from the page, the console, `ApiToken::revoke`, `revoke_tokens`, `revoke_tokens_of` and
`revoke_tokens_held_by` alike. Neither carries the secret or its hash. Both come inside the transaction that issues or
deletes the tokens: listen with `#[listener(at_dispatch)]` to act in it, such as to write an audit log entry that stays
or goes with the change. They don't say who acted: the listener runs in the request, command or job that did, and reads
that from there. `prune_expired` deletes tokens that ran out, which revokes nothing, and dispatches no event.
`ApiToken::revoke` deletes its token as a model, so a listener of `laravel::model::Deleted<ApiToken>` hears of it too;
the ways that revoke several tokens delete them by query and tell them only through `TokensRevoked`.
`forget_token_holder` dispatches `TokenHolderDeleted` with the holder's kind and key after its `TokensRevoked`, also for
a holder that had no tokens, so what is built on tokens and outlives them goes with the holder.

## The routes

| Method | Path | With `ui` | As JSON |
| --- | --- | --- | --- |
| GET | `/api-tokens` | the page | the user's tokens, newest first |
| POST | `/api-tokens` | back to the page | 201 with the token and `plain_text_token`, `Cache-Control: no-store` |
| DELETE | `/api-tokens/{api_token}` | back to the page | 204 |
| DELETE | `/api-tokens` | back to the page | 204, every token of the user revoked |

`POST` takes `name`, `abilities`, `expires_in_days` and `current_password`. A client that asks for JSON (`Accept: application/json`) always gets JSON. Errors come as 422 with the messages by field: `TOO_MANY_TOKENS`, `UNKNOWN_ABILITY`, `ABILITY_NOT_GRANTABLE` and `LIFETIME_OUT_OF_RANGE`. Another user's token answers 404.

## Console

| Command | What it does |
| --- | --- |
| `laravel api-tokens:issue <holder> <name> [--ability …] [--days …] [--kind …]` | Issues a token and shows it once. |
| `laravel api-tokens:list <holder> [--kind …]` | Lists a holder's tokens. |
| `laravel api-tokens:revoke <id>` | Revokes a token. |
| `laravel api-tokens:revoke-all <holder> [--kind …]` | Revokes every token of a holder. |
| `laravel api-tokens:prune-expired [--hours 24]` | Deletes tokens that expired longer ago than the provider keeps them, or than `--hours`; scheduled daily by the package. |
| `laravel api-tokens:ui` | Writes the page into `resources/js` (with `ui`). |

The console acts as the operator, who may give any declared ability, such as for a deployment's token.

## Without Inertia

Leave the `ui` feature off: the same routes answer JSON for a client of your own (see [The routes](#the-routes)), and the Rust functions serve pages of your own. Three handlers with plain HTML views, `resources/views/api_tokens/index.html` and `created.html`:

```rust,ignore
use laravel::auth::Auth;
use laravel::http::header::CACHE_CONTROL;
use laravel::prelude::*;
use laravel::validation::ValidRequest;
use laravel::view::{View, data, view};
use laravel_rust_api_tokens::tokens::NewToken;
use laravel_rust_api_tokens::{ApiToken, HasApiTokens};

pub async fn index(auth: Auth<User>) -> laravel::Result<View> {
    let me = auth.user().await?.or_abort(401)?;
    let tokens = me.tokens().await?;

    Ok(view("api_tokens.index", data! { tokens }))
}

// `NewToken` asks for the user's password, as the package's own route does.
pub async fn store(auth: Auth<User>, input: ValidRequest<NewToken>) -> laravel::Result<Response> {
    let me = auth.user().await?.or_abort(401)?;
    let (form, _) = input.into_parts();
    let mut pending = me.create_token(form.name).abilities_named(form.abilities.unwrap_or_default());
    if let Some(days) = form.expires_in_days {
        pending = pending.expires_in_days(days);
    }
    let issued = pending.await?;

    // The only time the whole token is shown, so no cache may keep the page.
    Ok(view("api_tokens.created", data! { plain_text_token => issued.plain_text_token.expose() })
        .into_response()
        .with_header(CACHE_CONTROL, "no-store"))
}

pub async fn destroy(auth: Auth<User>, api_token: ApiToken) -> laravel::Result<Redirect> {
    let me = auth.user().await?.or_abort(401)?;
    laravel::abort_unless(api_token.is_held_by(&me), 404)?;
    api_token.revoke().await?;

    Ok(Redirect::to("/settings/api-tokens"))
}
```

A route that binds `ApiToken` names its parameter `{api_token}`. `me.revoke_tokens()` revokes all of them at once.

## Testing

`acting_as` signs a user in without a token, so the guard lets the request through, but `CurrentToken` and `RequireAbilities` find no token and answer 401. Test token routes with a real token:

```rust,ignore
let token = user.create_token("test").abilities([READ_POSTS]).await?.plain_text_token.expose().to_owned();

app.get("/api/posts").token(&token).await.assert_ok();
```

## Translations

The package's errors are English sentences, which [laravel-rust-localization](https://github.com/bastianhenneberg/laravel-rust-localization) translates by their text. `MESSAGES` lists every one of them by a name with the package's prefix, such as `api_tokens_too_many_tokens`, so your translations can take the list instead of a copy, and a test of yours notices a message an update adds. The German ones are in [README.de.md](https://github.com/bastianhenneberg/laravel-rust-api-tokens/blob/main/README.de.md#übersetzungen).

## Updating

After `cargo update`, run `laravel api-tokens:ui` with `ui`, so the page in `resources/js` matches the new version; `assert_ui_current` fails until you do.

## Limitations

- **No cookies.** Tokens are for programs and devices; a single-page application of your own signs in with the session.
- **One holder type per guard.** A route takes the tokens of one kind of holder.
- **The limit on a holder's tokens holds per database.** Tokens are counted and stored in one transaction, under an advisory lock for the holder on PostgreSQL and a lock on the holder's tokens and the gap after them on MySQL and MariaDB; SQLite writes one transaction at a time, and issuing at the same moment may fail there with a database error instead of waiting. On MySQL and MariaDB that gap lock needs the default isolation level, `REPEATABLE READ`; on PostgreSQL the advisory lock needs its default, `READ COMMITTED`: under `REPEATABLE READ` the count reads from before the lock and more tokens than the limit get through, under `SERIALIZABLE` the limit holds but issuing at the same moment fails with a server error.
- **Bound to the framework's rate limiter.** The limit on lookups at once takes and gives back places with `Bucket` from `laravel-rust-cache`, which the framework brings but doesn't re-export. The package asks for the same version as `laravel-rust`, so it is the framework's own copy, counting in the application's default cache store, and checks it with every framework release. Failed tokens count with `laravel::rate_limit`, which allows its 30 attempts at once and then gives one back every two seconds. With the database cache store, tokens arriving at once from one address cost some 50 cache queries each, and up to some 200 when hundreds arrive together, as the places they take and give back keep changing under each other; a token whose place or failure can't be counted for that reason gets `429` with `Retry-After: 1`.

## Developing

```sh
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test --all-features --locked             # against the database at DATABASE_URL: postgres://, mysql://, mariadb:// or sqlite://
cargo test --no-default-features --locked      # the core alone
cargo deny check
scripts/rust-like-ci.sh                        # CI's Rust jobs with the Rust CI pins, in Docker, with its own PostgreSQL, MySQL, MariaDB and SQLite
npm ci && npm run types:check && npm run check && npm test   # the page, against stand-ins for shadcn/ui
```

## License

MIT. See `LICENSE`.
