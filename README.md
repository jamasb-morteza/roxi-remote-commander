<p align="center"><a href="https://laravel.com" target="_blank"><img src="https://raw.githubusercontent.com/laravel/art/master/logo-lockup/5%20SVG/2%20CMYK/1%20Full%20Color/laravel-logolockup-cmyk-red.svg" width="400" alt="Laravel Logo"></a></p>

> This is a fork of the official [Laravel Rust app template](https://github.com/laravel/rust) with [@ui-sdk/react](https://www.npmjs.com/package/@ui-sdk/react) components and their theme added under `resources/js/components/ui`.

## About Laravel

Laravel for Rust is a full-stack web framework built for ambitious applications. We believe building software should be a productive, rewarding experience from day one. Laravel gives you everything you need out of the box by handling the foundational pieces of modern web development, such as:

- [Simple, fast routing engine](https://laravel.com/rust/docs/routing).
- Modern frontends in React or Vue with [Inertia](https://laravel.com/rust/docs/inertia).
- Expressive [request validation](https://laravel.com/rust/docs/validation).
- Multiple back-ends for [session](https://laravel.com/rust/docs/session) and [cache](https://laravel.com/rust/docs/cache) storage.
- Expressive, intuitive [database ORM](https://laravel.com/rust/docs/models).
- Database agnostic [schema migrations](https://laravel.com/rust/docs/migrations).
- [Robust background job processing](https://laravel.com/rust/docs/queues).
- [Concurrent task management](https://laravel.com/rust/docs/tasks).
- [Durable, fault-tolerant workflows](https://laravel.com/rust/docs/workflows).
- [Real-time event broadcasting](https://laravel.com/rust/docs/broadcasting).

Laravel is accessible, powerful, and provides tools required for large, robust applications.

## RoxiCommander planned features

- Managed custom MCP tools, scoped discovery and reusable composite workflows (TOOL-01).
- Optional MCP Code Mode with Direct, Hybrid and Code Mode connections, sandboxed tool composition and compact structured results (TOOL-02, Post-Alpha; disabled by default when implemented).

See the [roadmap](ROADMAP.md) and [Code Mode architecture decision](docs/adr/0010-optional-mcp-code-mode.md). These are planned capabilities, not currently available runtime features.

## Local testing

The application integration tests require the isolated local PostgreSQL cluster on `127.0.0.1:16432`, database `roxi_remote_commander_testing`, and login role `roxi_test`. Do not point `.env.testing` at the application or production database on port `5432`.

Create `.env.testing` from `.env.testing.example` and set `DATABASE_URL` to the password configured for the local `roxi_test` role. Then run:

```bash
scripts/test.sh
```

A focused test can be run with the same guard, for example `scripts/test.sh --test project_workspaces`. Native agent tests do not require PostgreSQL:

```bash
cargo test --manifest-path crates/roxi-agent/Cargo.toml --locked -j 2
```

The test runner verifies the database name, role, and port before invoking Cargo, and refuses database routing overrides.

## Learning Laravel

Laravel for Rust has extensive and thorough [documentation](https://laravel.com/rust/docs), making it a breeze to get started with the framework. If you're new to Laravel for Rust, start with the [installation guide](https://laravel.com/rust/docs/installation).

## Code of Conduct

In order to ensure that the Laravel community is welcoming to all, please review and abide by the [Code of Conduct](https://laravel.com/docs/contributions#code-of-conduct).

## Security Vulnerabilities

Please review [our security policy](https://github.com/laravel/rust/security/policy) on how to report security vulnerabilities.

## License

Laravel for Rust is open-sourced software licensed under the [MIT license](https://opensource.org/licenses/MIT).
