use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};

use eframe::egui;
use serde_json::{Map, Value, json};
use wsd_actions::IntegrationProvider;
use wsd_actions::integrations::schema::{
    FieldKind, SelectSource, initial_parameters, number_value, operation, operations,
    source_settings,
};
use wsd_core::IntegrationOperation;
use wsd_net::{Choice, OptionsTarget};

use super::edit_json;
use crate::i18n::{Locale, text};
use crate::widgets::{self, Field};

const QUERY_DELAY: Duration = Duration::from_millis(300);
const RESULT_CACHE: Duration = Duration::from_secs(30);

#[derive(Clone, Debug)]
pub(super) struct OptionsRequest {
    pub request_id: String,
    pub target: OptionsTarget,
    pub settings: Value,
    pub query: String,
}

#[derive(Clone, Debug, Default)]
pub(super) struct OptionsUiState {
    entries: BTreeMap<String, OptionsEntry>,
    pending: BTreeMap<String, PendingOptionsRequest>,
    active: BTreeMap<String, String>,
    queued: VecDeque<OptionsRequest>,
}

#[derive(Clone, Debug)]
struct PendingOptionsRequest {
    key: String,
    target: OptionsTarget,
}

#[derive(Clone, Debug)]
struct OptionsEntry {
    target: OptionsTarget,
    choices: Vec<Choice>,
    error: Option<String>,
    query: String,
    requested_query: Option<String>,
    pending_request: Option<String>,
    last_requested_at: Option<Instant>,
    loaded_at: Option<Instant>,
}

impl OptionsEntry {
    fn new(target: OptionsTarget) -> Self {
        Self {
            target,
            choices: Vec::new(),
            error: None,
            query: String::new(),
            requested_query: None,
            pending_request: None,
            last_requested_at: None,
            loaded_at: None,
        }
    }
}

impl OptionsUiState {
    pub(super) fn take_requests(&mut self) -> Vec<OptionsRequest> {
        self.queued.drain(..).collect()
    }

    pub(super) fn finish(&mut self, request_id: &str, choices: Vec<Choice>, error: Option<String>) {
        let Some(pending) = self.pending.remove(request_id) else {
            return;
        };
        let Some(entry) = self.entries.get_mut(&pending.key) else {
            return;
        };
        if entry.target != pending.target || entry.pending_request.as_deref() != Some(request_id) {
            return;
        }
        entry.pending_request = None;
        entry.choices = choices;
        entry.error = error;
        entry.loaded_at = Some(Instant::now());
    }

    pub(super) fn fail(&mut self, request_id: &str, error: impl Into<String>) {
        self.finish(request_id, Vec::new(), Some(error.into()));
    }

    pub(super) fn invalidate_plugin_requests(&mut self, reason: impl Into<String>) {
        let reason = reason.into();
        let keys = self
            .entries
            .iter()
            .filter(|(_, entry)| matches!(entry.target, OptionsTarget::Plugin { .. }))
            .map(|(key, _)| key.clone())
            .collect::<Vec<_>>();
        for key in &keys {
            self.cancel_request(key);
        }
        self.queued
            .retain(|request| !matches!(request.target, OptionsTarget::Plugin { .. }));
        for key in keys {
            let Some(entry) = self.entries.get_mut(&key) else {
                continue;
            };
            entry.choices.clear();
            entry.error = Some(reason.clone());
            entry.requested_query = None;
            entry.last_requested_at = None;
            entry.loaded_at = None;
        }
    }

    fn entry(&mut self, key: &str, target: OptionsTarget) -> &mut OptionsEntry {
        self.entries
            .entry(key.to_owned())
            .or_insert_with(|| OptionsEntry::new(target))
    }

    fn cancel_request(&mut self, key: &str) {
        let request_id = self
            .entries
            .get_mut(key)
            .and_then(|entry| entry.pending_request.take());
        if let Some(request_id) = request_id {
            self.pending.remove(&request_id);
            self.queued
                .retain(|request| request.request_id != request_id);
        }
    }

    fn ensure_request(
        &mut self,
        scope: &str,
        target: OptionsTarget,
        settings: Value,
        schema: Option<&Value>,
        query: String,
    ) {
        let key = option_cache_key(scope, &target, &settings, schema);
        let previous = self.active.insert(scope.to_owned(), key.clone());
        if let Some(previous) = previous.filter(|previous| previous != &key) {
            self.cancel_request(&previous);
        }
        let entry = self.entry(&key, target.clone());
        entry.query.clone_from(&query);
        if entry.pending_request.is_some() {
            return;
        }
        if entry.requested_query.as_deref() == Some(query.as_str())
            && entry
                .loaded_at
                .is_some_and(|loaded| loaded.elapsed() < RESULT_CACHE)
        {
            return;
        }
        if entry
            .last_requested_at
            .is_some_and(|requested| requested.elapsed() < QUERY_DELAY)
        {
            return;
        }
        let request_id = uuid::Uuid::new_v4().to_string();
        entry.pending_request = Some(request_id.clone());
        entry.requested_query = Some(query.clone());
        entry.last_requested_at = Some(Instant::now());
        entry.error = None;
        self.pending.insert(
            request_id.clone(),
            PendingOptionsRequest {
                key,
                target: target.clone(),
            },
        );
        self.queued.push_back(OptionsRequest {
            request_id,
            target,
            settings,
            query,
        });
    }
}

fn option_cache_key(
    scope: &str,
    target: &OptionsTarget,
    settings: &Value,
    schema: Option<&Value>,
) -> String {
    serde_json::to_string(&(scope, target, settings, schema))
        .expect("options cache identity is serializable")
}

pub(super) fn edit_integration(
    ui: &mut egui::Ui,
    provider: IntegrationProvider,
    value: &mut IntegrationOperation,
    locale: Locale,
    options: &RefCell<OptionsUiState>,
) -> bool {
    let translate = |source: &'static str| text(locale, source);
    let mut changed = false;
    let operation_options = operations(provider)
        .iter()
        .map(|spec| (spec.name.to_owned(), translate(spec.label)))
        .collect::<Vec<_>>();
    let old_name = value.name.clone();
    changed |= widgets::select(
        ui,
        format!("integration-operation:{provider:?}"),
        &translate("Operation"),
        &mut value.name,
        &operation_options,
    );
    if old_name != value.name
        && let Some(spec) = operation(provider, &value.name)
    {
        value.parameters = initial_parameters(spec, &value.parameters);
    }

    let Some(spec) = operation(provider, &value.name) else {
        changed |= edit_json(
            ui,
            "integration-parameters",
            &translate("Parameters"),
            &translate("JSON object, for example {\"scene\": \"Intro\"}"),
            &mut value.parameters,
        );
        return changed;
    };

    for field in spec.fields {
        let previous = value.parameters.get(field.name).cloned();
        let field_changed = match field.kind {
            FieldKind::Text => edit_text_field(
                ui,
                field.name,
                &translate(field.label),
                field.optional,
                &mut value.parameters,
            ),
            FieldKind::Number {
                min,
                max,
                integer,
                initial,
            } => edit_number_field(
                ui,
                field.name,
                &translate(field.label),
                field.optional,
                min,
                max,
                integer,
                initial,
                &mut value.parameters,
            ),
            FieldKind::Bool { default } => edit_bool_field(
                ui,
                field.name,
                &translate(field.label),
                field.optional,
                default,
                &mut value.parameters,
            ),
            FieldKind::Choice { choices } => {
                let choices = choices
                    .iter()
                    .map(|(value, label)| ((*value).to_owned(), translate(label)))
                    .collect::<Vec<_>>();
                edit_fixed_choice(
                    ui,
                    field.name,
                    &translate(field.label),
                    field.optional,
                    &choices,
                    &mut value.parameters,
                )
            }
            FieldKind::Select { source } => edit_options_field(
                ui,
                field.name,
                &translate(field.label),
                field.optional,
                OptionsTarget::Integration {
                    source: source.wire(),
                },
                source_settings(source, &value.parameters),
                None,
                is_search(source),
                &mut value.parameters,
                locale,
                options,
            ),
        };
        changed |= field_changed;
        if !field_changed {
            debug_assert_eq!(value.parameters.get(field.name).cloned(), previous);
        }
    }

    ui.collapsing(translate("Advanced"), |ui| {
        changed |= edit_json(
            ui,
            "integration-parameters-advanced",
            &translate("Parameters"),
            &translate("JSON object"),
            &mut value.parameters,
        );
    });
    changed
}

pub(super) fn edit_plugin_settings(
    ui: &mut egui::Ui,
    plugin_id: &str,
    action_id: &str,
    schema: &Value,
    settings: &mut Value,
    locale: Locale,
    options: &RefCell<OptionsUiState>,
) -> bool {
    let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
        return false;
    };
    let changed_to_object = if settings.is_object() {
        false
    } else {
        *settings = Value::Object(Map::new());
        true
    };
    let required = schema
        .get("required")
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |values| {
            values.iter().filter_map(Value::as_str).collect::<Vec<_>>()
        });
    let parameters = settings
        .as_object_mut()
        .expect("settings converted to object");
    let mut changed = changed_to_object;
    for (name, definition) in properties {
        let label = definition
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or(name)
            .to_owned();
        let optional = !required.contains(&name.as_str());
        if definition.get("x-wsd-options").and_then(Value::as_str) == Some("dynamic") {
            changed |= edit_options_field(
                ui,
                name,
                &label,
                optional,
                OptionsTarget::Plugin {
                    plugin_id: plugin_id.to_owned(),
                    action_id: action_id.to_owned(),
                    field: name.to_owned(),
                },
                Value::Object(parameters.clone()),
                Some(schema),
                true,
                parameters,
                locale,
                options,
            );
            continue;
        }
        if let Some(choices) = definition.get("enum").and_then(Value::as_array) {
            let fixed = choices
                .iter()
                .filter_map(Value::as_str)
                .map(|choice| (choice.to_owned(), choice.to_owned()))
                .collect::<Vec<_>>();
            if !fixed.is_empty() {
                changed |= edit_fixed_choice(ui, name, &label, optional, &fixed, parameters);
                continue;
            }
        }
        changed |= match definition.get("type").and_then(Value::as_str) {
            Some("string") => edit_text_field(ui, name, &label, optional, parameters),
            Some("integer") => edit_number_field(
                ui,
                name,
                &label,
                optional,
                definition
                    .get("minimum")
                    .and_then(Value::as_f64)
                    .unwrap_or(-1e9),
                definition
                    .get("maximum")
                    .and_then(Value::as_f64)
                    .unwrap_or(1e9),
                true,
                definition
                    .get("default")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0),
                parameters,
            ),
            Some("number") => edit_number_field(
                ui,
                name,
                &label,
                optional,
                definition
                    .get("minimum")
                    .and_then(Value::as_f64)
                    .unwrap_or(-1e9),
                definition
                    .get("maximum")
                    .and_then(Value::as_f64)
                    .unwrap_or(1e9),
                false,
                definition
                    .get("default")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0),
                parameters,
            ),
            Some("boolean") => edit_bool_field(
                ui,
                name,
                &label,
                optional,
                definition.get("default").and_then(Value::as_bool),
                parameters,
            ),
            _ => false,
        };
    }
    changed
}

fn edit_text_field(
    ui: &mut egui::Ui,
    name: &str,
    label: &str,
    optional: bool,
    parameters: &mut impl ParameterMap,
) -> bool {
    let mut value = parameters
        .get_value(name)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let changed = widgets::text_field(ui, label, &mut value, "").changed();
    if changed {
        if optional && value.is_empty() {
            parameters.remove_value(name);
        } else {
            parameters.insert_value(name.to_owned(), json!(value));
        }
    }
    changed
}

#[allow(clippy::too_many_arguments)]
fn edit_number_field(
    ui: &mut egui::Ui,
    name: &str,
    label: &str,
    optional: bool,
    min: f64,
    max: f64,
    integer: bool,
    initial: f64,
    parameters: &mut impl ParameterMap,
) -> bool {
    let mut value = parameters
        .get_value(name)
        .and_then(Value::as_f64)
        .unwrap_or(initial);
    let changed = Field::new(label)
        .show(ui, |ui| {
            ui.add(
                egui::DragValue::new(&mut value)
                    .range(min..=max)
                    .speed(if integer { 1.0 } else { 0.1 }),
            )
        })
        .changed();
    if changed {
        parameters.insert_value(name.to_owned(), number_value(value, integer));
    } else if !parameters.contains_value(name) && !optional {
        parameters.insert_value(name.to_owned(), number_value(value, integer));
        return true;
    }
    changed
}

fn edit_bool_field(
    ui: &mut egui::Ui,
    name: &str,
    label: &str,
    optional: bool,
    default: Option<bool>,
    parameters: &mut impl ParameterMap,
) -> bool {
    let current = parameters.get_value(name).and_then(Value::as_bool);
    if optional {
        let mut chosen = current;
        let options = [
            (None, "Default".to_owned()),
            (Some(true), "On".to_owned()),
            (Some(false), "Off".to_owned()),
        ];
        let changed = widgets::select(ui, ("bool", name), label, &mut chosen, &options);
        if changed {
            if let Some(chosen) = chosen {
                parameters.insert_value(name.to_owned(), json!(chosen));
            } else {
                parameters.remove_value(name);
            }
        }
        changed
    } else {
        let mut chosen = current.or(default).unwrap_or(false);
        let changed = ui.checkbox(&mut chosen, label).changed();
        if changed || !parameters.contains_value(name) {
            parameters.insert_value(name.to_owned(), json!(chosen));
            true
        } else {
            false
        }
    }
}

fn edit_fixed_choice(
    ui: &mut egui::Ui,
    name: &str,
    label: &str,
    optional: bool,
    choices: &[(String, String)],
    parameters: &mut impl ParameterMap,
) -> bool {
    let mut chosen = parameters
        .get_value(name)
        .and_then(Value::as_str)
        .unwrap_or_else(|| choices.first().map_or("", |choice| choice.0.as_str()))
        .to_owned();
    let options = choices.to_vec();
    let changed = widgets::select(ui, ("choice", name), label, &mut chosen, &options);
    if changed || (!optional && !parameters.contains_value(name)) {
        parameters.insert_value(name.to_owned(), json!(chosen));
        return true;
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn edit_options_field(
    ui: &mut egui::Ui,
    name: &str,
    label: &str,
    optional: bool,
    target: OptionsTarget,
    settings: Value,
    schema: Option<&Value>,
    searchable: bool,
    parameters: &mut impl ParameterMap,
    locale: Locale,
    options: &RefCell<OptionsUiState>,
) -> bool {
    let translate = |source: &'static str| text(locale, source);
    let scope = format!("{:?}:{name}", ui.scope_id());
    let mut query = {
        let state = options.borrow();
        state
            .active
            .get(&scope)
            .and_then(|key| state.entries.get(key))
            .map(|entry| entry.query.clone())
            .unwrap_or_default()
    };
    if searchable {
        let changed = widgets::text_field(ui, &translate("Search"), &mut query, "").changed();
        if changed {
            let active_key = options.borrow().active.get(&scope).cloned();
            if let Some(key) = active_key
                && let Some(entry) = options.borrow_mut().entries.get_mut(&key)
            {
                entry.query.clone_from(&query);
            }
        }
    }

    options
        .borrow_mut()
        .ensure_request(&scope, target, settings, schema, query);
    let (choices, error, loading) = {
        let state = options.borrow();
        state
            .active
            .get(&scope)
            .and_then(|key| state.entries.get(key))
            .map_or_else(
                || (Vec::new(), None, true),
                |entry| {
                    (
                        entry.choices.clone(),
                        entry.error.clone(),
                        entry.pending_request.is_some(),
                    )
                },
            )
    };
    let mut value = parameters
        .get_value(name)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let mut changed = false;
    Field::new(label).show(ui, |ui| {
        let selected = choices
            .iter()
            .find(|choice| choice.value == value)
            .map_or_else(|| value.clone(), |choice| choice.label.clone());
        let width = ui.available_width();
        let response = egui::ComboBox::from_id_salt(("option-list", name))
            .selected_text(selected)
            .width(width)
            .show_ui(ui, |ui| {
                for choice in &choices {
                    if ui
                        .selectable_label(choice.value == value, &choice.label)
                        .clicked()
                        && choice.value != value
                    {
                        value.clone_from(&choice.value);
                        changed = true;
                    }
                }
            })
            .response;
        if loading {
            ui.spinner();
        }
        response
    });
    if changed {
        if optional && value.is_empty() {
            parameters.remove_value(name);
        } else {
            parameters.insert_value(name.to_owned(), json!(value));
        }
    }

    if let Some(error) = error {
        ui.label(widgets::meta(
            ui,
            format!("{}: {error}", translate("List unavailable")),
        ));
        let fallback = Field::new(&translate("Manual value"))
            .hint(&translate(
                "Enter an ID or name if the list cannot be loaded.",
            ))
            .show(ui, |ui| {
                ui.add(egui::TextEdit::singleline(&mut value).desired_width(f32::INFINITY))
            })
            .changed();
        if fallback {
            if optional && value.is_empty() {
                parameters.remove_value(name);
            } else {
                parameters.insert_value(name.to_owned(), json!(value));
            }
        }
        changed || fallback
    } else {
        changed
    }
}

fn is_search(source: SelectSource) -> bool {
    matches!(source, SelectSource::TwitchCategories)
}

trait ParameterMap {
    fn get_value(&self, name: &str) -> Option<&Value>;
    fn contains_value(&self, name: &str) -> bool;
    fn insert_value(&mut self, name: String, value: Value) -> Option<Value>;
    fn remove_value(&mut self, name: &str) -> Option<Value>;
}

impl ParameterMap for BTreeMap<String, Value> {
    fn get_value(&self, name: &str) -> Option<&Value> {
        self.get(name)
    }

    fn contains_value(&self, name: &str) -> bool {
        self.contains_key(name)
    }

    fn insert_value(&mut self, name: String, value: Value) -> Option<Value> {
        self.insert(name, value)
    }

    fn remove_value(&mut self, name: &str) -> Option<Value> {
        self.remove(name)
    }
}

impl ParameterMap for Map<String, Value> {
    fn get_value(&self, name: &str) -> Option<&Value> {
        self.get(name)
    }

    fn contains_value(&self, name: &str) -> bool {
        self.contains_key(name)
    }

    fn insert_value(&mut self, name: String, value: Value) -> Option<Value> {
        self.insert(name, value)
    }

    fn remove_value(&mut self, name: &str) -> Option<Value> {
        self.remove(name)
    }
}

#[cfg(test)]
mod tests {
    use wsd_net::OptionSource;

    use super::*;

    #[test]
    fn option_result_completes_pending_request_and_is_cached() {
        let mut state = OptionsUiState::default();
        state.ensure_request(
            "obs-scenes",
            OptionsTarget::Integration {
                source: OptionSource::ObsScenes,
            },
            Value::Null,
            None,
            String::new(),
        );
        let request = state.take_requests().pop().unwrap();
        state.finish(
            &request.request_id,
            vec![Choice::new("intro", "Intro")],
            None,
        );
        state.ensure_request(
            "obs-scenes",
            OptionsTarget::Integration {
                source: OptionSource::ObsScenes,
            },
            Value::Null,
            None,
            String::new(),
        );
        assert!(state.take_requests().is_empty());
        let key = &state.active["obs-scenes"];
        assert_eq!(state.entries[key].choices[0].label, "Intro");
    }

    #[test]
    fn unknown_option_response_is_ignored() {
        let mut state = OptionsUiState::default();
        state.fail("unknown", "should not panic");
        assert!(state.entries.is_empty());
    }

    #[test]
    fn option_cache_separates_full_plugin_targets_for_same_field_and_settings() {
        let mut state = OptionsUiState::default();
        let settings = serde_json::json!({"choice": "alpha"});
        for (scope, plugin_id) in [("first", "plugin-a"), ("second", "plugin-b")] {
            state.ensure_request(
                scope,
                OptionsTarget::Plugin {
                    plugin_id: plugin_id.into(),
                    action_id: "run".into(),
                    field: "choice".into(),
                },
                settings.clone(),
                None,
                String::new(),
            );
        }
        let requests = state.take_requests();
        assert_eq!(requests.len(), 2);
        assert_ne!(state.active["first"], state.active["second"]);
        for request in requests {
            let plugin_id = match &request.target {
                OptionsTarget::Plugin { plugin_id, .. } => plugin_id.clone(),
                OptionsTarget::Integration { .. } => unreachable!(),
            };
            state.finish(
                &request.request_id,
                vec![Choice::new(&plugin_id, "Result")],
                None,
            );
        }
        assert_eq!(
            state.entries[&state.active["first"]].choices[0].value,
            "plugin-a"
        );
        assert_eq!(
            state.entries[&state.active["second"]].choices[0].value,
            "plugin-b"
        );
    }

    #[test]
    fn stale_target_response_is_ignored_after_scope_changes() {
        let mut state = OptionsUiState::default();
        state.ensure_request(
            "same-scope",
            OptionsTarget::Plugin {
                plugin_id: "plugin-a".into(),
                action_id: "run".into(),
                field: "choice".into(),
            },
            Value::Null,
            None,
            String::new(),
        );
        let stale = state.take_requests().pop().unwrap();
        state.ensure_request(
            "same-scope",
            OptionsTarget::Plugin {
                plugin_id: "plugin-b".into(),
                action_id: "run".into(),
                field: "choice".into(),
            },
            Value::Null,
            None,
            String::new(),
        );
        let current = state.take_requests().pop().unwrap();
        state.finish(&stale.request_id, vec![Choice::new("stale", "Stale")], None);
        state.finish(
            &current.request_id,
            vec![Choice::new("current", "Current")],
            None,
        );
        let current_entry = &state.entries[&state.active["same-scope"]];
        assert_eq!(current_entry.choices[0].value, "current");
    }

    #[test]
    fn plugin_invalidation_cancels_requests_and_ignores_old_results() {
        let mut state = OptionsUiState::default();
        state.ensure_request(
            "plugin",
            OptionsTarget::Plugin {
                plugin_id: "sample".into(),
                action_id: "echo".into(),
                field: "choice".into(),
            },
            Value::Null,
            None,
            String::new(),
        );
        let request = state.take_requests().pop().unwrap();
        state.invalidate_plugin_requests("plugin reloaded");
        state.finish(
            &request.request_id,
            vec![Choice::new("stale", "Stale")],
            None,
        );
        let entry = &state.entries[&state.active["plugin"]];
        assert!(entry.pending_request.is_none());
        assert!(entry.choices.is_empty());
        assert_eq!(entry.error.as_deref(), Some("plugin reloaded"));
    }
}
