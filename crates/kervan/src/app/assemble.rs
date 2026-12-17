//! `Api::build()` step by step: the app's resources and custom routes become `Route`s, and
//! every check of the way adds to `errors` (all are reported together).

use super::checks;
use super::resource::Resource;
use super::route::{Route, base_path, shape_of};
use crate::context::{EndpointInfo, EndpointKind};
use crate::endpoints::EndpointDef;
use crate::error::BuildError;
use crate::i18n::Languages;
use crate::include::Include;
use crate::route::CustomRoute;
use crate::schema::Table;
use crate::view::{Presenter, RecordMap, View};

pub(crate) struct Assembly<S> {
    /// `Api::prefix`, or `""`.
    pub prefix: &'static str,
    pub languages: Languages,
    /// `Api::map_records`: `None` = every endpoint kind.
    pub maps: Vec<(Option<Vec<EndpointKind>>, RecordMap)>,
    /// SQLite lacks ILIKE and compares NUMERIC as text (E014, E015).
    pub sqlite: bool,
    /// PostgreSQL needs the type name of an enum column (KERVAN-E044).
    pub postgres: bool,
    /// `(table name, column)` of every resource with `.soft_delete(..)`: includes of that table
    /// skip deleted rows.
    pub soft_deletes: Vec<(&'static str, crate::schema::Column)>,
    /// The password columns of the auths (`AuthUsers.password`): never in a response, never
    /// fillable (KERVAN-E076).
    pub secrets: Vec<crate::schema::Column>,
    /// `Api::etag_secret`, for the resources with `.version(..)` (KERVAN-E106).
    pub etag_key: super::version_checks::EtagKey,
    pub errors: Vec<BuildError>,
    pub routes: Vec<Route<S>>,
}

impl<S: Send + Sync + 'static> Assembly<S> {
    /// `Api::route(..)`: the prefix, then the path as written.
    pub fn custom(&mut self, route: CustomRoute<S>) {
        let path = route.path.to_string();
        self.custom_at(route, path);
    }

    /// A custom route at `relative` (after the prefix) instead of its own path: the routes of an
    /// auth, whose paths are made at build.
    pub fn custom_at(&mut self, route: CustomRoute<S>, relative: String) {
        let at = format!("{} {}", route.method, relative);
        self.errors.extend(checks::custom_path(&at, &relative));
        self.errors.extend(checks::has_handler(&at, &route));
        let path = format!("{}{}", self.prefix, relative);
        let middleware = route.middleware.clone();
        let method = route.method.clone();
        let endpoint = EndpointDef::Custom(route);
        let languages = self.languages.clone();
        self.routes
            .push(Route { method, path, resource: "", info: None, languages, middleware, endpoint });
    }

    pub fn resource(&mut self, mut resource: Resource<S>) {
        let at = resource.path.to_string();
        self.errors
            .extend(checks::resource_path(&at, resource.path));
        self.errors
            .extend(checks::soft_delete_column(&at, resource.table, resource.soft_delete));
        self.errors
            .extend(checks::enum_columns(&at, resource.table, self.postgres));
        let base = base_path(self.prefix, &resource.parents, resource.path);
        let id_param = resource.id_param.unwrap_or(resource.table.primary_key.name);
        self.errors
            .extend(checks::parents(&at, resource.table, &resource.parents, id_param, resource.through));
        let version = super::version_checks::resource(
            &at,
            resource.table,
            resource.version,
            resource.require_if_match,
            &resource.endpoints,
            &self.etag_key,
            &mut self.errors,
        );
        let kinds: Vec<_> = resource.endpoints.iter().map(|e| e.kind()).collect();
        self.errors
            .extend(checks::through(&at, resource.table, resource.through, &resource.parents, &kinds));

        for mut endpoint in std::mem::take(&mut resource.endpoints) {
            let kind = endpoint.kind();
            let endpoint_at = format!("{at} · {}", kind.as_str());
            endpoint.set_parents(&resource.parents);
            self.output(&endpoint_at, &resource, &mut endpoint);
            self.errors
                .extend(checks::endpoint(&endpoint_at, resource.table, &endpoint));
            self.errors
                .extend(checks::scope(&endpoint_at, resource.table, endpoint.scope()));
            self.errors
                .extend(checks::needs_soft_delete(&endpoint_at, kind, resource.soft_delete));
            self.errors.extend(checks::upsert_resource(
                &endpoint_at,
                &endpoint,
                resource.soft_delete,
                &resource.parents,
            ));
            self.errors
                .extend(checks::link_not_writable(&endpoint_at, &endpoint, &resource.parents));
            if let Some(rules) = endpoint.query_rules() {
                self.errors.extend(checks::query_rules(
                    &endpoint_at,
                    resource.table,
                    rules,
                    resource.soft_delete,
                    self.sqlite,
                ));
            }
            let (method, path) = match &endpoint {
                EndpointDef::Custom(route) => {
                    self.errors
                        .extend(checks::custom_path(&endpoint_at, route.path));
                    self.errors.extend(checks::has_handler(&endpoint_at, route));
                    // `/` is the resource path itself: `POST /media`, not `/media/`.
                    let rest = if route.path == "/" { "" } else { route.path };
                    (route.method.clone(), format!("{base}{rest}"))
                }
                _ => {
                    let mut shape = shape_of(kind);
                    if let Some(suffix) = endpoint.path_suffix() {
                        shape.suffix = Some(suffix);
                    }
                    (shape.method.clone(), shape.path(&base, id_param))
                }
            };
            let info = EndpointInfo {
                resource: resource.path,
                kind,
                table: resource.table,
                id_param,
                soft_delete: resource.soft_delete,
                through: resource.through,
                version,
            };
            let mut middleware = resource.middleware.clone();
            middleware.extend(endpoint.middleware());
            self.routes.push(Route {
                method,
                path,
                resource: resource.path,
                info: Some(info),
                languages: self.languages.clone(),
                middleware,
                endpoint,
            });
        }
    }

    /// The output step of one endpoint (view, app maps, fields) and of its includes.
    fn output(&mut self, at: &str, resource: &Resource<S>, endpoint: &mut EndpointDef<S>) {
        let kind = endpoint.kind();
        let view = endpoint.view().or(resource.view.as_ref()).cloned();
        let presenter = Presenter {
            view: without_secrets(view, resource.table, &self.secrets),
            app_maps: self
                .maps
                .iter()
                .filter(|(kinds, _)| kinds.as_ref().is_none_or(|k| k.contains(&kind)))
                .map(|(_, map)| map.clone())
                .collect(),
            fields_of: endpoint.opens_fields().then_some(resource.table),
        };
        self.errors
            .extend(checks::view(at, resource.table, presenter.view.as_ref()));
        self.errors
            .extend(checks::secrets(at, endpoint, &self.secrets));
        if let Some(rules) = endpoint.query_rules_mut() {
            self.errors
                .extend(checks::includes(at, resource.table, &rules.includes));
            prepare_includes(&mut rules.includes, &presenter.app_maps, &self.soft_deletes, &self.secrets);
            if let Some(filters) = &mut rules.filters {
                filters.soft_deletes = self.soft_deletes.clone();
            }
        }
        let nested_list = match endpoint {
            EndpointDef::Insert(e) => Some(&mut e.nested),
            EndpointDef::Update(e) => Some(&mut e.nested),
            EndpointDef::Patch(e) => Some(&mut e.nested),
            _ => None,
        };
        if let Some(list) = nested_list {
            for nested in list.iter_mut() {
                let table = nested.view.table;
                self.errors.extend(checks::view(
                    &format!("{at} · nested {}", nested.name()),
                    table,
                    Some(&nested.view),
                ));
                if let Some(view) = without_secrets(Some(nested.view.clone()), table, &self.secrets) {
                    nested.view = view;
                }
                nested.soft_delete = self
                    .soft_deletes
                    .iter()
                    .find(|(name, _)| *name == table.name)
                    .map(|(_, column)| *column);
                nested.presenter = Presenter {
                    view: Some(nested.view.clone()),
                    app_maps: presenter.app_maps.clone(),
                    fields_of: None,
                };
            }
        }
        endpoint.set_presenter(presenter);
    }
}

/// Each include's output step: its view, the app maps, and field picking when it opened `{..}`
/// fields; and the soft delete column of the related table when a resource of it has one.
/// Recursive.
fn prepare_includes(
    includes: &mut [Include],
    app_maps: &[RecordMap],
    soft_deletes: &[(&'static str, crate::schema::Column)],
    secrets: &[crate::schema::Column],
) {
    for include in includes {
        let table = include.view.table;
        if let Some(view) = without_secrets(Some(include.view.clone()), table, secrets) {
            include.view = view;
        }
        if include.soft_delete.is_none() {
            include.soft_delete = soft_deletes
                .iter()
                .find(|(table, _)| *table == include.view.table.name)
                .map(|(_, column)| *column);
        }
        include.presenter = Presenter {
            view: Some(include.view.clone()),
            app_maps: app_maps.to_vec(),
            fields_of: include.fields.is_some().then_some(include.view.table),
        };
        prepare_includes(&mut include.children, app_maps, soft_deletes, secrets);
    }
}

/// `view` with the secret columns of `table` hidden (a view is made when there is none).
fn without_secrets(view: Option<View>, table: &'static Table, secrets: &[crate::schema::Column]) -> Option<View> {
    let own: Vec<_> = secrets
        .iter()
        .copied()
        .filter(|c| table.columns.contains(c))
        .collect();
    if own.is_empty() {
        return view;
    }
    let mut view = view.unwrap_or_else(|| View::new(table));
    for column in own {
        if !view.secrets.contains(&column) {
            view.secrets.push(column);
        }
    }
    Some(view)
}
