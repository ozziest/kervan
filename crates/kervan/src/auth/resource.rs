//! `api.auth(name, guard)`: an auth and its routes. Each route method adds one route, as
//! endpoint methods do on a resource; a route that is not written does not exist.

use std::sync::Arc;
use std::time::Duration;

use axum::http::Method;

use super::context::{AuthCtx, RegisterCtx, TokenMail};
use super::{AuthUsers, Guard};
use crate::context::RequestCtx;
use crate::form::Form;
use crate::hooks::{Event, Hook, Slot};
use crate::rate_limit::RateLimit;
use crate::rules::{Rule, Rules};
use crate::schema::Column;
use crate::view::View;

/// Every route an auth can have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RouteKind {
    Login,
    Refresh,
    Logout,
    LogoutEverywhere,
    Me,
    Register,
    PasswordForgot,
    PasswordReset,
    PasswordChange,
    SendVerification,
    VerifyEmail,
    Sessions,
    EndSession,
    CreateKey,
    Keys,
    DeleteKey,
}

impl RouteKind {
    pub fn method(self) -> Method {
        match self {
            RouteKind::Me | RouteKind::Sessions | RouteKind::Keys => Method::GET,
            RouteKind::EndSession | RouteKind::DeleteKey => Method::DELETE,
            _ => Method::POST,
        }
    }

    /// The path after the auth's name.
    pub fn default_path(self) -> &'static str {
        match self {
            RouteKind::Login => "/login",
            RouteKind::Refresh => "/refresh",
            RouteKind::Logout => "/logout",
            RouteKind::LogoutEverywhere => "/logout-all",
            RouteKind::Me => "/me",
            RouteKind::Register => "/register",
            RouteKind::PasswordForgot => "/password/forgot",
            RouteKind::PasswordReset => "/password/reset",
            RouteKind::PasswordChange => "/password/change",
            RouteKind::SendVerification => "/email/send",
            RouteKind::VerifyEmail => "/email/verify",
            RouteKind::Sessions => "/sessions",
            RouteKind::EndSession => "/sessions/{id}",
            RouteKind::CreateKey | RouteKind::Keys => "/keys",
            RouteKind::DeleteKey => "/keys/{id}",
        }
    }

    pub fn method_name(self) -> &'static str {
        match self {
            RouteKind::Login => "login",
            RouteKind::Refresh => "refresh",
            RouteKind::Logout => "logout",
            RouteKind::LogoutEverywhere => "logout_everywhere",
            RouteKind::Me => "me",
            RouteKind::Register => "register",
            RouteKind::PasswordForgot => "password_forgot",
            RouteKind::PasswordReset => "password_reset",
            RouteKind::PasswordChange => "password_change",
            RouteKind::SendVerification => "send_verification_email",
            RouteKind::VerifyEmail => "verify_email",
            RouteKind::Sessions => "sessions",
            RouteKind::EndSession => "end_session",
            RouteKind::CreateKey => "create_key",
            RouteKind::Keys => "keys",
            RouteKind::DeleteKey => "delete_key",
        }
    }

    /// The handler name `--explain` shows.
    pub fn handler_name(self) -> &'static str {
        match self {
            RouteKind::Login => "kervan::auth::login",
            RouteKind::Refresh => "kervan::auth::refresh",
            RouteKind::Logout => "kervan::auth::logout",
            RouteKind::LogoutEverywhere => "kervan::auth::logout_everywhere",
            RouteKind::Me => "kervan::auth::me",
            RouteKind::Register => "kervan::auth::register",
            RouteKind::PasswordForgot => "kervan::auth::password_forgot",
            RouteKind::PasswordReset => "kervan::auth::password_reset",
            RouteKind::PasswordChange => "kervan::auth::password_change",
            RouteKind::SendVerification => "kervan::auth::send_verification_email",
            RouteKind::VerifyEmail => "kervan::auth::verify_email",
            RouteKind::Sessions => "kervan::auth::sessions",
            RouteKind::EndSession => "kervan::auth::end_session",
            RouteKind::CreateKey => "kervan::auth::create_key",
            RouteKind::Keys => "kervan::auth::keys",
            RouteKind::DeleteKey => "kervan::auth::delete_key",
        }
    }

    /// Routes that write run in a transaction.
    pub fn writes(self) -> bool {
        !matches!(self, RouteKind::Me | RouteKind::Sessions | RouteKind::Keys)
    }
}

/// The settings of one auth route. Each route type below exposes the ones that apply to it.
pub(crate) struct RouteSpec<S> {
    pub kind: RouteKind,
    pub calls: u32,
    pub path: Option<&'static str>,
    pub middleware: Slot<RequestCtx<S>>,
    pub rate_limits: Vec<RateLimit>,
    pub before: Slot<AuthCtx<S>>,
    pub after: Slot<AuthCtx<S>>,
    pub before_register: Slot<RegisterCtx<S>>,
    pub require_verified: bool,
    pub view: Option<View>,
    pub form: Form,
    pub password_rules: Option<Vec<Rule>>,
    pub timestamps: Vec<Column>,
    pub send: Option<Arc<dyn Event<TokenMail<S>>>>,
    pub ttl: Option<Duration>,
}

impl<S: Send + Sync + 'static> RouteSpec<S> {
    fn new(kind: RouteKind) -> Self {
        Self {
            kind,
            calls: 0,
            path: None,
            middleware: Slot::new("middleware"),
            rate_limits: Vec::new(),
            before: Slot::new(match kind {
                RouteKind::Refresh => "before_refresh",
                _ => "before_login",
            }),
            after: Slot::new(match kind {
                RouteKind::Register => "after_register",
                _ => "after_login",
            }),
            before_register: Slot::new("before_register"),
            require_verified: false,
            view: None,
            form: Form::new(),
            password_rules: None,
            timestamps: Vec::new(),
            send: None,
            ttl: None,
        }
    }

    pub fn relative_path(&self) -> &'static str {
        self.path.unwrap_or(self.kind.default_path())
    }

    /// The password rules: the route's, else `required(), min(8), max(128)`.
    pub fn password_rules(&self) -> Vec<Rule> {
        match &self.password_rules {
            Some(rules) => rules.clone(),
            None => vec![crate::rules::required(), crate::rules::min(8), crate::rules::max(128)],
        }
    }
}

macro_rules! auth_route {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        pub struct $name<S>(pub(crate) RouteSpec<S>);

        impl<S: Send + Sync + 'static> $name<S> {
            /// Another path after the auth's name, e.g. `.path("/signin")` (replaces the default).
            pub fn path(&mut self, path: &'static str) -> &mut Self {
                self.0.path = Some(path);
                self
            }

            /// A middleware before the route runs (appends), as on endpoints.
            pub fn middleware(&mut self, middleware: impl Hook<RequestCtx<S>>) -> &mut Self {
                self.0.middleware.push_hook(middleware);
                self
            }

            /// Counts each request against `limit` first (appends): over it, `429`.
            pub fn rate_limit(&mut self, limit: RateLimit) -> &mut Self {
                self.0.rate_limits.push(limit);
                self
            }

            /// Runs `f` on this route: `.with(preset)`.
            pub fn with(&mut self, f: impl FnOnce(&mut Self)) -> &mut Self {
                f(self);
                self
            }
        }
    };
}

macro_rules! password_rules {
    ($name:ident) => {
        impl<S: Send + Sync + 'static> $name<S> {
            /// The rules of the `password` field (replaces the default `required(), min(8),
            /// max(128)`). `confirmed()` compares it with `password_confirmation`.
            pub fn password_rules(&mut self, rules: impl IntoIterator<Item = Rule>) -> &mut Self {
                self.0.password_rules = Some(rules.into_iter().collect());
                self
            }
        }
    };
}

macro_rules! sends {
    ($name:ident, $default:literal) => {
        impl<S: Send + Sync + 'static> $name<S> {
            /// Sends the token: `async fn(mail: TokenMail) -> TaskResult` (replaces). Runs on its
            /// own task after the response is ready, so how long it takes never shows. Required
            /// (`KERVAN-E075`).
            pub fn send_with(&mut self, sender: impl Event<TokenMail<S>>) -> &mut Self {
                self.0.send = Some(Arc::new(sender));
                self
            }

            #[doc = concat!("How long the token lives (default ", $default, ").")]
            pub fn ttl(&mut self, ttl: Duration) -> &mut Self {
                self.0.ttl = Some(ttl);
                self
            }
        }
    };
}

auth_route!(
    /// `POST /{auth}/login`: `{"<login column>": .., "password": ..}`.
    LoginRoute
);
auth_route!(
    /// `POST /{auth}/refresh`: trades a refresh token for a new access token.
    RefreshRoute
);
auth_route!(
    /// `POST /{auth}/logout`: ends the caller's sign-in.
    LogoutRoute
);
auth_route!(
    /// `POST /{auth}/logout-all`: ends every sign-in of the caller.
    LogoutEverywhereRoute
);
auth_route!(
    /// `GET /{auth}/me`: the caller's user row.
    MeRoute
);
auth_route!(
    /// `POST /{auth}/register`: a new user, signed in.
    RegisterRoute
);
auth_route!(
    /// `POST /{auth}/password/forgot`: `{"<login column>": ..}`; mails a reset token. Always `204`.
    PasswordForgotRoute
);
auth_route!(
    /// `POST /{auth}/password/reset`: `{"token": .., "password": ..}`.
    PasswordResetRoute
);
auth_route!(
    /// `POST /{auth}/password/change`: `{"current_password": .., "password": ..}` for the caller.
    PasswordChangeRoute
);
auth_route!(
    /// `POST /{auth}/email/send`: mails the caller a verification token.
    SendVerificationRoute
);
auth_route!(
    /// `POST /{auth}/email/verify`: `{"token": ..}`; sets the user's `verified_at`.
    VerifyEmailRoute
);
auth_route!(
    /// `GET /{auth}/sessions`: the caller's sign-ins.
    SessionsRoute
);
auth_route!(
    /// `DELETE /{auth}/sessions/{id}`: ends one of the caller's sign-ins.
    EndSessionRoute
);
auth_route!(
    /// `POST /{auth}/keys`: `{"label": ..}`; a new API key for the caller, shown once.
    CreateKeyRoute
);
auth_route!(
    /// `GET /{auth}/keys`: the caller's API keys (never the keys themselves).
    KeysRoute
);
auth_route!(
    /// `DELETE /{auth}/keys/{id}`: deletes one of the caller's API keys.
    DeleteKeyRoute
);

password_rules!(RegisterRoute);
password_rules!(PasswordResetRoute);
password_rules!(PasswordChangeRoute);
sends!(PasswordForgotRoute, "1 hour");
sends!(SendVerificationRoute, "24 hours");

impl<S: Send + Sync + 'static> LoginRoute<S> {
    /// Runs after the password matched, before anything is handed out (appends): refuse banned
    /// users, record the sign-in time... `Err` stops the sign-in.
    pub fn before_login(&mut self, hook: impl Hook<AuthCtx<S>>) -> &mut Self {
        self.0.before.push_hook(hook);
        self
    }

    /// Starts `event` after a successful sign-in (not awaited; appends).
    pub fn after_login_event(&mut self, event: impl Event<AuthCtx<S>>) -> &mut Self {
        self.0.after.push_event(event);
        self
    }

    /// Users whose `verified_at` is empty cannot sign in: `403 auth.unverified` (after the
    /// password matched, so it says nothing to someone who does not know the password).
    pub fn require_verified(&mut self) -> &mut Self {
        self.0.require_verified = true;
        self
    }
}

impl<S: Send + Sync + 'static> RefreshRoute<S> {
    /// Runs with the user of the refresh token before a new access token is handed out
    /// (appends): `Err` refuses it (e.g. the user was banned since signing in).
    pub fn before_refresh(&mut self, hook: impl Hook<AuthCtx<S>>) -> &mut Self {
        self.0.before.push_hook(hook);
        self
    }
}

impl<S: Send + Sync + 'static> MeRoute<S> {
    /// The view of the user row (replaces). The password column is removed whatever the view says.
    pub fn view(&mut self, view: View) -> &mut Self {
        self.0.view = Some(view);
        self
    }
}

impl<S: Send + Sync + 'static> RegisterRoute<S> {
    /// The other columns a sign-up may set (appends), as on `insert()`. The login and the
    /// password are always read.
    pub fn fillable(&mut self, columns: impl IntoIterator<Item = Column>) -> &mut Self {
        self.0.form = std::mem::take(&mut self.0.form).fillable(columns);
        self
    }

    /// Rules of the fillable columns and the login (replaces), as on `insert()`.
    pub fn validation(&mut self, rules: Rules) -> &mut Self {
        self.0.form = std::mem::take(&mut self.0.form).validation(rules);
        self
    }

    /// Columns set to the current time on the new row.
    pub fn timestamps(&mut self, columns: impl IntoIterator<Item = Column>) -> &mut Self {
        self.0.timestamps.extend(columns);
        self
    }

    /// Runs on the form before the row is written (appends): normalize the login, refuse a
    /// domain...
    pub fn before_register(&mut self, hook: impl Hook<RegisterCtx<S>>) -> &mut Self {
        self.0.before_register.push_hook(hook);
        self
    }

    /// Runs with the new row, inside the transaction (appends).
    pub fn after_register(&mut self, hook: impl Hook<AuthCtx<S>>) -> &mut Self {
        self.0.after.push_hook(hook);
        self
    }

    /// Starts `event` with the new row (not awaited; appends). For mail, prefer
    /// `send_verification_email()` with `.send_with(..)`.
    pub fn after_register_event(&mut self, event: impl Event<AuthCtx<S>>) -> &mut Self {
        self.0.after.push_event(event);
        self
    }
}

/// An auth: its guard, its users table, its routes. Made by `api.auth(name, guard)`.
///
/// ```ignore
/// let auth = api.auth("auth", guard).users(USERS);
/// auth.login().rate_limit(login_limit());
/// auth.logout();
/// auth.me().view(public_user());
/// ```
pub struct AuthResource<S> {
    pub(crate) name: &'static str,
    pub(crate) guard: Guard,
    pub(crate) users: Option<AuthUsers>,
    pub(crate) login: Option<LoginRoute<S>>,
    pub(crate) refresh: Option<RefreshRoute<S>>,
    pub(crate) logout: Option<LogoutRoute<S>>,
    pub(crate) logout_everywhere: Option<LogoutEverywhereRoute<S>>,
    pub(crate) me: Option<MeRoute<S>>,
    pub(crate) register: Option<RegisterRoute<S>>,
    pub(crate) password_forgot: Option<PasswordForgotRoute<S>>,
    pub(crate) password_reset: Option<PasswordResetRoute<S>>,
    pub(crate) password_change: Option<PasswordChangeRoute<S>>,
    pub(crate) send_verification: Option<SendVerificationRoute<S>>,
    pub(crate) verify_email: Option<VerifyEmailRoute<S>>,
    pub(crate) sessions: Option<SessionsRoute<S>>,
    pub(crate) end_session: Option<EndSessionRoute<S>>,
    pub(crate) create_key: Option<CreateKeyRoute<S>>,
    pub(crate) keys: Option<KeysRoute<S>>,
    pub(crate) delete_key: Option<DeleteKeyRoute<S>>,
}

macro_rules! route_method {
    ($(#[$doc:meta])* $method:ident, $field:ident, $ty:ident, $kind:ident) => {
        $(#[$doc])*
        pub fn $method(&mut self) -> &mut $ty<S> {
            let route = self.$field.get_or_insert_with(|| $ty(RouteSpec::new(RouteKind::$kind)));
            route.0.calls += 1;
            route
        }
    };
}

impl<S: Send + Sync + 'static> AuthResource<S> {
    pub(crate) fn new(name: &'static str, guard: Guard) -> Self {
        Self {
            name,
            guard,
            users: None,
            login: None,
            refresh: None,
            logout: None,
            logout_everywhere: None,
            me: None,
            register: None,
            password_forgot: None,
            password_reset: None,
            password_change: None,
            send_verification: None,
            verify_email: None,
            sessions: None,
            end_session: None,
            create_key: None,
            keys: None,
            delete_key: None,
        }
    }

    /// The users table (replaces). Needed by every route that reads or writes users.
    pub fn users(&mut self, users: AuthUsers) -> &mut Self {
        self.users = Some(users);
        self
    }

    route_method!(
        /// `POST /{auth}/login`.
        login, login, LoginRoute, Login
    );
    route_method!(
        /// `POST /{auth}/refresh` (a guard with `.refresh(..)`).
        refresh, refresh, RefreshRoute, Refresh
    );
    route_method!(
        /// `POST /{auth}/logout`.
        logout, logout, LogoutRoute, Logout
    );
    route_method!(
        /// `POST /{auth}/logout-all`.
        logout_everywhere, logout_everywhere, LogoutEverywhereRoute, LogoutEverywhere
    );
    route_method!(
        /// `GET /{auth}/me`.
        me, me, MeRoute, Me
    );
    route_method!(
        /// `POST /{auth}/register`.
        register, register, RegisterRoute, Register
    );
    route_method!(
        /// `POST /{auth}/password/forgot` (needs `.send_with(..)`).
        password_forgot, password_forgot, PasswordForgotRoute, PasswordForgot
    );
    route_method!(
        /// `POST /{auth}/password/reset`.
        password_reset, password_reset, PasswordResetRoute, PasswordReset
    );
    route_method!(
        /// `POST /{auth}/password/change`.
        password_change, password_change, PasswordChangeRoute, PasswordChange
    );
    route_method!(
        /// `POST /{auth}/email/send` (needs `.send_with(..)` and `AuthUsers::verified_at`).
        send_verification_email, send_verification, SendVerificationRoute, SendVerification
    );
    route_method!(
        /// `POST /{auth}/email/verify` (needs `AuthUsers::verified_at`).
        verify_email, verify_email, VerifyEmailRoute, VerifyEmail
    );
    route_method!(
        /// `GET /{auth}/sessions`.
        sessions, sessions, SessionsRoute, Sessions
    );
    route_method!(
        /// `DELETE /{auth}/sessions/{id}`.
        end_session, end_session, EndSessionRoute, EndSession
    );
    route_method!(
        /// `POST /{auth}/keys` (an `api_key` guard). The caller comes from the route's
        /// middleware: `.middleware(auth::required("web"))`.
        create_key, create_key, CreateKeyRoute, CreateKey
    );
    route_method!(
        /// `GET /{auth}/keys` (an `api_key` guard; the caller from the route's middleware).
        keys, keys, KeysRoute, Keys
    );
    route_method!(
        /// `DELETE /{auth}/keys/{id}` (an `api_key` guard; the caller from the route's middleware).
        delete_key, delete_key, DeleteKeyRoute, DeleteKey
    );

    /// Every written route's settings, in a fixed order.
    pub(crate) fn into_specs(self) -> (super::AuthParts, Vec<RouteSpec<S>>) {
        let parts = super::AuthParts { name: self.name, guard: self.guard, users: self.users };
        let mut specs = Vec::new();
        macro_rules! take {
            ($($field:ident),*) => { $( if let Some(route) = self.$field { specs.push(route.0); } )* };
        }
        take!(
            login,
            refresh,
            logout,
            logout_everywhere,
            me,
            register,
            password_forgot,
            password_reset,
            password_change,
            send_verification,
            verify_email,
            sessions,
            end_session,
            create_key,
            keys,
            delete_key
        );
        (parts, specs)
    }
}
