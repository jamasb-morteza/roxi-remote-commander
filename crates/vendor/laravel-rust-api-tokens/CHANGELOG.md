# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project follows
[Semantic Versioning](https://semver.org/).

## 0.4.0 – 2026-12-08

A holder can no longer give a token every ability, or keep tokens working after its account is closed, because the
application didn't think of it: both answers are now the application's own, and the compiler asks for them.

### Upgrading

1. Raise the dependency to `0.4`.
2. Write `may_use_tokens` and `may_grant` in every `impl HasApiTokens`. Until 0.3 both answered yes when left out;
   now a holder without them doesn't compile (`E0046`). Answer what your application already knows:

   ```rust,ignore
   impl HasApiTokens for User {
       // ...

       async fn may_use_tokens(&self) -> laravel::Result<bool> {
           Ok(self.is_active)
       }

       async fn may_grant(&self, ability: &Ability) -> laravel::Result<bool> {
           self.has_permission(ability.name()).await
       }
   }
   ```

   To keep the old behaviour for a holder that may really do everything, answer `Ok(true)` in both, and it says so in
   your code.
3. `routes()` brings the framework's `Authenticate` with it. Take it out of the group you mount them in:

   ```rust,ignore
   // before
   route.prefix("/settings").middleware(Authenticate).group(laravel_rust_api_tokens::routes);
   // now
   route.prefix("/settings").group(laravel_rust_api_tokens::routes);
   ```

4. Call `menu().await?` where you called `menu()`.
5. Take your scheduled task for `api-tokens:prune-expired` out: the package schedules it. Set
   `.keep_expired_for(...)`, such as `3.days()`, and `.prune_daily_at("HH:MM")` on the provider where 24 hours and
   03:17 UTC don't suit you.
6. Mind the switch: switched off, **no token signs anyone in any more**, MCP's and OAuth's included.

### Added

- The provider schedules `api-tokens:prune-expired` daily on one runner, with `keep_expired_for` and
  `prune_daily_at` to set. Without `--hours`, the command keeps tokens as long as the provider says.

### Changed

- **Switched off, no token works.** Until 0.3 the switch only hid the token pages and every token kept signing in.
  Now `ApiTokenGuard` and `authenticate` turn every token away with `401` while `api_tokens` is off: the check runs
  and refuses, it is never skipped. The switch is read once a token works and its holder is found, before the token
  is marked used, so a guess stores no switch and an application that reads its switches together in
  `find_token_holder` pays no query for it. The tokens stay, with their expiry, and work again once it is on.
  `menu()` lists nothing then.
- `menu()` is async and returns a `Result`, as it reads the switch.

- `HasApiTokens::may_use_tokens` and `HasApiTokens::may_grant` have no default any more. They were yes, so a holder
  that left them out could give a token `*` and kept working tokens after being deactivated.
- `routes()` lets only signed-in users through: a guest's browser is sent to the login page and comes back after
  signing in, a client that asks for JSON gets `401` as before. Mounted without `Authenticate`, they used to answer
  every guest `401`.

## 0.3.1 – 2026-12-07

### Added

- `HasApiTokens::forget_token_holder()` for a holder that is being deleted: it revokes the holder's tokens and then
  dispatches the new event `TokenHolderDeleted` with the holder's kind and key, also for a holder without tokens. Call
  it in the transaction that deletes the holder, so packages built on tokens, such as OAuth, remove what they keep for
  it in that transaction too.

## 0.3.0 – 2026-12-07

A token can be bound to one resource, as an OAuth authorization server issues them for an MCP endpoint, and can live
minutes instead of days.

### Upgrading

1. Raise the dependency to `0.3` and run `laravel migrate`: the migration adds the nullable column `resource` to
   `api_tokens`. Until it ran, every query of the tokens fails, which is why this is a minor release and not a patch.
2. Nothing else changes for the tokens you have. `resource` is `NULL` for every token issued before and for every token
   issued without `for_resource`, and such a token opens every route its abilities allow, as before: the guard,
   `authenticate` and `authenticate_for` let it in.
3. Code that builds an `ApiToken` by its fields, rather than through the package, names the new field `resource`.

### Added

- `PendingToken::for_resource(resource)`: binds the token to one resource (RFC 8707). Only
  `authenticate_for(request, resource)` with that resource lets it in; the guard and `authenticate` refuse it, so it
  opens no other route. Its issuer keeps its own limits: it doesn't count toward `max_tokens_per_holder`.
- `PendingToken::expires_in_minutes(minutes)`, for short-lived tokens such as an hour, at most as long as
  `max_lifetime_days` allows; outside it fails with `LIFETIME_OUT_OF_RANGE` under `expires_in_minutes`.
- `authenticate_for(request, resource)`: `authenticate` for the route that is `resource`.
- `ApiToken::find_token(plain_text)`: the working token a client presents, such as to revoke it (RFC 7009), without
  counting failures or noting it as used.
- The field `resource` on `ApiToken`, and on the events `TokenIssued` and `RevokedToken`, so a listener can tell an
  authorization server's tokens, which it replaces every hour, from those people issue.

### Semver

A minor release: a migration that must run, and a new public field on `ApiToken`, which isn't `#[non_exhaustive]`.
Every function and its signature stay.

## 0.2.3 – 2026-12-06

Issuing and revoking tokens is told as events, for an audit log or anything else that needs to know.

### Added

- The module `events`: `TokenIssued` with the token's holder, key, name, abilities and expiry, and `TokensRevoked` with
  the holder and the key and name of each revoked token (`RevokedToken`), one for each holder that had any. Neither
  carries the secret or its hash. They are dispatched inside the transaction that issues or deletes the tokens, from the
  page, the console commands, `HasApiTokens::create_token`, `ApiToken::revoke`, `HasApiTokens::revoke_tokens` and
  `revoke_tokens_of`. A listener with `#[listener(at_dispatch)]` acts in that transaction: an error it returns undoes the
  change.
- `revoke_tokens_held_by(kind, id)`: every token of a holder named by kind and key, for a page that looks after the
  tokens of every kind of holder, with the same event.

### Changed

- Revoking the tokens of one or several holders runs in a transaction that reads them under a lock before deleting them
  by key, so the event names exactly the tokens deleted: three queries more (the transaction's start and end, and the
  read), whatever the number of tokens. A token issued while every token of its holder is being revoked stays.
- `ApiToken::revoke` reads its token under a lock in a transaction, three queries more. It still deletes it as a model:
  listeners of `Deleted<ApiToken>` hear of it as before, and `TokensRevoked` follows in the same transaction.

### Semver

A patch release: the module, its types and `revoke_tokens_held_by` are new, the events `#[non_exhaustive]`; no
signature changed.

## 0.2.2 – 2026-12-06

Tested on every database laravel-rust supports: PostgreSQL, MySQL, MariaDB and SQLite.

### Changed

- Tested on PostgreSQL, MySQL 8.4, MariaDB 11.8 and SQLite: CI runs the tests on all four, and so does
  `scripts/rust-like-ci.sh`. The code needed no change; the test of the lock for a holder's tokens expects each
  database's own queries.

## 0.2.1 – 2026-12-05

### Added

- `revoke_tokens_of(&holders)` revokes the tokens of many holders at once, such as of the accounts a clean-up deletes, with one query and returns how many there were. `token_use_of(&holders)` reads for each holder, in their order, how many tokens it has and when one was last used, as a `TokenUse`, with one query, such as for a page of service accounts. Both take the holders themselves, so each holder's kind comes from its `holder_kind()` and can't name another kind's tokens, also when one type, such as an enum of users and service accounts, stands for several kinds. Applications no longer need to query `api_tokens` themselves for either.
- The README points to `ApiToken::has_every_ability()` for telling a token given every ability, rather than looking for the stored `*`.

## 0.2.0 – 2026-12-05

### Changed (breaking)

- `NewAccessToken::plain_text_token` is a `PlainTextToken` instead of a `String`. It has no `Display` and no `Serialize`, and its debug output is `PlainTextToken([redacted])`, so the whole token reaches a log line, a page or JSON only where the code asks for it. Call `expose()` where you show it or hand it to a client: `issued.plain_text_token.expose()`, or `.expose().to_owned()` for a `String` of your own.
- `accept_tokens_without_checksum()` lets in only tokens issued without a checksum: rows marked in the new column `issued_without_checksum`, which a migration of the package adds (false for every existing row). Before, it let in every token cut short of its checksum, also one the package issued, so a leaked token could be passed on in a form secret scanners don't recognise. An application that moved tokens of its own into `api_tokens` sets `issued_without_checksum = true` on those rows, such as in the migration that moved them; until then they are refused like a wrong token.
- Two `Ability` values are equal, and hash alike, when their names are, whatever their labels or `preselected` say: the name is what a token stores. Compare abilities with `==` instead of comparing their names; a `HashSet` of abilities holds each name once.

### Added

- `stored_holder_id`, a holder's key as its tokens store it in `holder_id`, such as for a log of what a token did, failing for a key that doesn't fit a signed 64-bit integer as issuing does.

## 0.1.2 – 2026-12-05

### Security

- `current_token()` and `CurrentToken` answer only for the request a token let in. They read the token's id from the request's context, which a queued job starts with, so in a job dispatched from such a request they still named the token, and any code writing `api_token_id` into the context decided what they held. Now the token is kept with the request alone: in a job they find none. `api_token_id` stays in the context for the log lines.
- The limit on a holder's working tokens holds when several are issued at the same moment. Counting and storing now run in one transaction under a lock for the holder: an advisory lock on PostgreSQL (with its default isolation level, `READ COMMITTED`; under `REPEATABLE READ` the count reads from before the lock and more get through, under `SERIALIZABLE` issuing at the same moment fails with a server error), a lock on the holder's tokens and the gap after them on MySQL and MariaDB (with the default isolation level, `REPEATABLE READ`); SQLite writes one transaction at a time. Before, two at once could both count one below the limit and both be stored.

### Changed

- A token whose shape or checksum is wrong no longer counts against its address's limit of 30 failed tokens a minute, and no longer takes a place among the lookups: it fails before anything is looked up, so it costs the database nothing. Behind a shared address, a client sending a broken token locked out everyone else for a minute. Tokens of the right shape whose id or secret is wrong count as before.

### Fixed

- `assert_ui_current` names a folder of the package's pages it can't read instead of taking it for empty.
- The README names the one moment a lookup's place isn't given back at once: when the client goes away while the cache is taking it. The place then comes back over the minute, as a failed token's does.
- The migration's comment names `revoke_tokens`, as `revoke_all_of` is no longer public.

### Internal

- The guard looks for a token in the URL with `form_urlencoded`, as the framework parses query strings, instead of a decoder of its own; the stored hash is written with `hex`. Both come with the framework already.
- The routes' switch is the framework's `RequireFeature`, answering `404` through `otherwise`; the menu takes the flag's name from `Feature::NAME`.
- The messages and `MESSAGES` come from one list, so the list can't miss one; the toasts are an enum and the shown token a struct instead of loose strings and JSON.
- `serde_json` is needed by the tests only.

## 0.1.1 – 2026-12-05

### Added

- `HasApiTokens::grantable`, which of several abilities the holder may give, for an application that answers them together, such as from the holder's permissions loaded once. It asks `may_grant` for each unless the application implements it.
- `ApiTokensServiceProvider::max_lookups_at_once`: how many tokens from one address are looked up at once, 100 unless set.

### Security

- A token keeps only the abilities its holder may still give. `may_grant` was asked only when a token was issued, so a token kept an ability after its holder lost the right to give it. Now the guard asks `may_grant` on every request, once for each of the token's abilities, and `ApiToken::can`, `RequireAbilities`, `CurrentToken` and `current_token()` see only what is still given: taking a right away from a holder takes it from their tokens with the next request. A token with every ability keeps `*` only while its holder may give every declared ability. If your `may_grant` is slow or cached across requests, make it cheap and drop the cache, or answer the abilities together in `grantable`.
- Failed tokens sent at once no longer pass the limit of 30 a minute per address. At most 100 tokens from one address are now looked up at once; more at the same moment get `429`, working ones too. A working token gives its place back when its lookup ends and a failed one keeps it, so a burst of guesses stops after about 100 lookups, and once 30 have failed nothing more is looked up. Clients that send in parallel from one address, such as agents or integrations behind a NAT or a company proxy, get in up to 100 at once and should stay below that, or raise it with `max_lookups_at_once`. When more arrive at once than the cache can hand out places for, those left without one, or whose failure can't be counted for the same reason, get `429` with `Retry-After: 1`, not an error. Every failure counts, so guesses that slip in a few at a time are held to 30 a minute too, and after a burst an address waits about two seconds for each failure over the limit. This uses the framework's `laravel-rust-cache` directly, for its `Bucket` that gives a place back, with the same requirement as `laravel-rust`, so it is the framework's own copy (see Limitations in the README).
- A token's name can't hold any character Unicode marks as default ignorable any more, such as the combining grapheme joiner (U+034F), variation selectors (U+FE0F) or the Hangul fillers, nor line or paragraph separators (U+2028, U+2029) or the blank braille pattern (U+2800), as it already couldn't hold control or format characters: such a name looked empty or like another one. Zero-width joiners and non-joiners stay allowed, as emoji and some scripts need them. A name with an emoji that carries U+FE0F, such as ❤️, is refused, too.
- A token never gains an ability through an application's `grantable`: the package keeps only the abilities it asked about, whatever `grantable` returns.
- The token page answers with `Cache-Control: no-store`, as the JSON answer with a new token already did: right after issuing it holds the token in plain text.

### Fixed

- The README names the `features` table the package's switch needs; without it the package's routes answer 500.
- The README's listener that revokes tokens on a new password imports `HasApiTokens`, without which it doesn't compile.
- The README says the limit on failed tokens counts per address, and that behind a proxy the application sets `trust_proxies`, or every client shares the proxy's address.
- `api-tokens:revoke-all` with a holder that doesn't exist, such as under a misspelt `--kind`, fails and names it instead of reporting 0 tokens revoked. Like `api-tokens:list`, it knows only holders that exist: a deleted holder's tokens go one by one with `api-tokens:revoke <id>`, or with `api-tokens:prune-expired` once they expire.
- The README says that an application from `laravel new --rust` runs `npx shadcn@latest init` before adding the page's components.

## 0.1.0 – 2026-12-05

First release. The tokens grew inside laravel-rust-mcp-access and moved into a package of their own, for any API.

### Added

- Personal API tokens held by users and other kinds of holder through `HasApiTokens`, keyed by the holder's own id type (`u64` as `laravel new --rust` makes it, or `i64`): `create_token` with abilities and a lifetime (`abilities` for the application's `Ability` constants, `abilities_named` for names arriving as text, `every_ability()`), `tokens`, and `revoke_tokens` on the holder itself, such as when it is deleted or its password changes. The holder's kind comes from `holder_kind()` alone, so one type, such as an enum of users and service accounts, can stand for several kinds.
- Tokens in the form `<prefix>_<id>_<secret><checksum>` with a prefix of the application's choice and a CRC32 checksum for secret scanners; only a SHA-256 hash of the secret is stored and compared in constant time. `accept_tokens_without_checksum()` lets in tokens without a checksum while an application moves over.
- Every token expires: 90 days unless chosen otherwise, at most 365, both set on the provider and checked when the application boots. A limit on working tokens per holder.
- `ApiTokenGuard` for `Authenticate::via`, answering as RFC 6750 asks: `WWW-Authenticate` with the reason, a token in the URL or a second `Authorization` header refused, every rejected token alike, 30 failed tokens a minute per address. `CurrentToken`, `current_token()` and `api_token_id` in the request's context.
- Abilities as `Ability` constants, checked as the application builds: `ApiToken::can`/`cant` and `RequireAbilities` take them, so a misspelt ability doesn't compile, and `Ability::new` refuses a misshapen name. A name declared twice stops the application when it boots; a route needing an ability the provider isn't given fails with 500 and names it in the log.
- `RequireAbilities` middleware with `all` and `any`, answering 403 with `insufficient_scope`.
- `MESSAGES`, every message the package answers with by a name with the package's prefix (`api_tokens_too_many_tokens`), for the application's translations.
- Routes for the signed-in user's tokens that answer JSON, and with the `ui` feature an Inertia page, written into the application with `laravel api-tokens:ui` and checked with `assert_ui_current`. Issuing asks for the password, 6 attempts a minute. The wording of the toasts is in `vendor/api-tokens/toasts.ts` of its own, to load with every page.
- The feature flag `api_tokens` (`management`) for the routes; tokens keep working while it is off.
- Console commands: `api-tokens:issue`, `api-tokens:list`, `api-tokens:revoke`, `api-tokens:revoke-all` and `api-tokens:prune-expired`.
- `menu()`, the package's page as data for the application's menu.
